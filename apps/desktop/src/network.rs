//! Applies Settings > Network: runs Auto checks, owns the loopback relay and publishes the
//! route every Serein client reads. Nothing outside the process is changed.
use client_core::network_bypass::{
	self as bypass, Credentials, Probe, ProbeHandle, Relay, Route, SocksUdp,
};
use model::network_bypass::{NetworkBypass, NetworkBypassMode};

#[derive(Default)]
pub struct Network {
	/// The settings last applied from the page; Auto stays Auto here.
	applied: Option<NetworkBypass>,
	/// What routes now: the applied settings, or the result of a finished Auto check.
	effective: Option<NetworkBypass>,
	probe: Option<ProbeHandle>,
	relay: Option<Relay>,
	/// Inputs of the last publish, so unchanged frames do no work.
	published: Option<(NetworkBypass, crate::proxy_auth::State)>,
}

impl Network {
	/// Called every frame. `credentials` loads the OS-stored credentials for an endpoint.
	pub fn tick(
		&mut self,
		ui: &mut ui::MessagingUi,
		runtime: &tokio::runtime::Handle,
		ctx: &eframe::egui::Context,
		credentials: impl FnOnce(Option<&str>, &mut ui::proxy_auth::Form) -> crate::proxy_auth::State,
	) {
		if std::mem::take(&mut ui.network_apply) {
			let draft = ui.network_draft.scrubbed();
			match draft.validate() {
				Ok(()) => {
					ui.network_error = None;
					ui.network_draft = draft.clone();
					ui.network_bypass = draft;
				}
				Err(error) => ui.network_error = Some(error),
			}
		}
		let recheck = std::mem::take(&mut ui.network_recheck);
		if self.applied.as_ref() != Some(&ui.network_bypass) {
			// Saved settings from an older or edited file are checked like a draft.
			let settings = Some(ui.network_bypass.clone()).filter(NetworkBypass::is_valid);
			self.applied = Some(ui.network_bypass.clone());
			self.probe = None;
			ui.network_probe = None;
			match settings {
				Some(settings) if settings.mode == NetworkBypassMode::Auto => {
					self.start_probe(ui, runtime, ctx);
				}
				Some(settings) => self.effective = Some(settings),
				None => {
					self.effective = None;
					ui.network_error = Some("network-error-saved");
					// Fail closed: an unusable saved proxy must not silently go direct.
					self.relay = None;
					bypass::publish(Route::Unavailable, true, None);
					self.published = None;
				}
			}
		} else if recheck
			&& ui.network_bypass.mode == NetworkBypassMode::Auto
			&& self.probe.is_none()
		{
			self.start_probe(ui, runtime, ctx);
		}
		if let Some(probe) = &mut self.probe {
			// A finished check closes its sender; its last value is still readable.
			let status = probe.status.borrow_and_update().clone();
			if status != Probe::Checking {
				// A failed re-check keeps the route that worked before.
				if status != Probe::Failed || self.effective.is_none() {
					self.effective = status.settings();
				}
				self.probe = None;
			}
			ui.network_probe = Some(status);
		}
		let endpoint = self
			.effective
			.as_ref()
			.filter(|settings| settings.mode == NetworkBypassMode::CustomProxy)
			.and_then(|settings| settings.proxy_endpoint().ok().flatten());
		let credentials = credentials(
			endpoint.as_ref().map(|endpoint| endpoint.url.as_str()),
			&mut ui.network_auth,
		);
		let Some(settings) = self.effective.clone() else {
			return;
		};
		let inputs = (settings, credentials);
		if self.published.as_ref() == Some(&inputs) {
			return;
		}
		let (settings, credentials) = &inputs;
		let credentials = match credentials {
			// Nothing dials the proxy without its credentials: REST waits, the rest fails.
			crate::proxy_auth::State::Pending => {
				bypass::publish(Route::Unavailable, false, None);
				self.published = Some(inputs);
				return;
			}
			crate::proxy_auth::State::Failed => {
				bypass::publish(Route::Unavailable, true, None);
				self.published = Some(inputs);
				return;
			}
			crate::proxy_auth::State::Ready(credentials) => credentials.clone(),
		};
		match self.route(settings, credentials, runtime) {
			Ok((route, socks_udp, relay)) => {
				if relay == Relayed::No {
					self.relay = None;
				}
				bypass::publish(route, true, socks_udp);
				if relay == Relayed::Reconfigured {
					bypass::renew();
				}
				if ui.network_error == Some("network-error-relay") {
					ui.network_error = None;
				}
			}
			Err(()) => {
				ui.network_error = Some("network-error-relay");
				bypass::publish(Route::Unavailable, true, None);
				// Not recorded as published, so the next frame retries.
				return;
			}
		}
		self.published = Some(inputs);
	}

	fn start_probe(
		&mut self,
		ui: &mut ui::MessagingUi,
		runtime: &tokio::runtime::Handle,
		ctx: &eframe::egui::Context,
	) {
		// The startup check holds requests until it picks a route; a re-check keeps the
		// current one meanwhile.
		if self.effective.is_none() {
			// Requests that do not wait fail rather than going direct before the check picks.
			bypass::publish(Route::Unavailable, false, None);
			self.published = None;
		}
		let wake = ctx.clone();
		self.probe = Some(bypass::start_probe(runtime, move || wake.request_repaint()));
		ui.network_probe = Some(Probe::Checking);
	}

	/// The route for concrete settings, starting or reconfiguring the relay when SOCKS or the
	/// DPI bypass needs it. SOCKS routes also publish the endpoint voice media dials for
	/// RFC 1928 UDP ASSOCIATE, which the relay's HTTP CONNECT tunnels cannot carry.
	fn route(
		&mut self,
		settings: &NetworkBypass,
		credentials: Option<Credentials>,
		runtime: &tokio::runtime::Handle,
	) -> Result<(Route, Option<SocksUdp>, Relayed), ()> {
		match settings.mode {
			NetworkBypassMode::Direct | NetworkBypassMode::Auto => {
				return Ok((Route::Direct, None, Relayed::No));
			}
			NetworkBypassMode::System => return Ok((Route::System, None, Relayed::No)),
			NetworkBypassMode::DpiBypass => {}
			NetworkBypassMode::CloudflareWarp | NetworkBypassMode::CustomProxy => {
				let endpoint = settings.proxy_endpoint().ok().flatten().ok_or(())?;
				if let Some(route) = Route::upstream(&endpoint, credentials.clone()) {
					return Ok((route, None, Relayed::No));
				}
				let socks_udp = Some(SocksUdp {
					endpoint: endpoint.clone(),
					credentials: credentials.clone(),
				});
				let relayed = match &self.relay {
					Some(relay) => {
						relay.set_upstream(settings, credentials);
						Relayed::Reconfigured
					}
					None => {
						self.relay =
							Some(Relay::start(runtime, settings, credentials).map_err(|_| ())?);
						Relayed::Started
					}
				};
				return Ok((self.relay.as_ref().ok_or(())?.route(), socks_udp, relayed));
			}
		}
		let relayed = match &self.relay {
			Some(relay) => {
				relay.set_upstream(settings, credentials);
				Relayed::Reconfigured
			}
			None => {
				self.relay = Some(Relay::start(runtime, settings, credentials).map_err(|_| ())?);
				Relayed::Started
			}
		};
		Ok((self.relay.as_ref().ok_or(())?.route(), None, relayed))
	}
}

#[derive(PartialEq, Eq)]
enum Relayed {
	No,
	Started,
	/// Same relay URL, new upstream: pooled connections must still be dropped.
	Reconfigured,
}

fn legacy_folder() -> Option<std::path::PathBuf> {
	Some(
		local_store::data_dir()
			.ok()?
			.join("extensions")
			.join("proxy-plugins"),
	)
}

/// The route the removed API Proxy plugin saved in
/// `extensions/proxy-plugins/api-proxy/data.json`, read with a bound. `Err` when the file
/// exists but cannot be read, so the caller keeps it.
pub fn legacy_plugin_route() -> Result<Option<NetworkBypass>, ()> {
	let Some(folder) = legacy_folder() else {
		return Err(());
	};
	// A disabled plugin routed nothing.
	if folder.join("api-proxy.disabled").exists() {
		return Ok(None);
	}
	let file = match std::fs::File::open(folder.join("api-proxy").join("data.json")) {
		Ok(file) => file,
		Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
		Err(_) => return Err(()),
	};
	let mut bytes = Vec::new();
	std::io::Read::read_to_end(&mut std::io::Read::take(file, 8193), &mut bytes).map_err(|_| ())?;
	Ok((bytes.len() <= 8192)
		.then_some(bytes)
		.and_then(|bytes| plugin_route(&bytes)))
}

/// Deletes the removed plugin's folder; call once its route is saved natively or unused.
pub fn remove_legacy_plugin() {
	if let Some(folder) = legacy_folder()
		&& folder.exists()
	{
		let _ = std::fs::remove_dir_all(folder);
	}
}

fn plugin_route(bytes: &[u8]) -> Option<NetworkBypass> {
	#[derive(serde::Deserialize)]
	#[serde(tag = "mode", rename_all = "snake_case")]
	enum Saved {
		Direct,
		Automatic,
		Url { url: String },
	}
	let settings = match serde_json::from_slice::<Saved>(bytes).ok()? {
		Saved::Direct => return None,
		Saved::Automatic => NetworkBypass {
			mode: NetworkBypassMode::System,
			..NetworkBypass::default()
		},
		Saved::Url { url } => NetworkBypass {
			mode: NetworkBypassMode::CustomProxy,
			proxy_url: model::network_bypass::parse_proxy_url(&url).ok()?.url,
			..NetworkBypass::default()
		},
	};
	Some(settings)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn plugin_routes_migrate_to_native_settings() {
		let url = plugin_route(br#"{"mode":"url","url":"http://127.0.0.1:8080/"}"#).unwrap();
		assert_eq!(url.mode, NetworkBypassMode::CustomProxy);
		assert_eq!(url.proxy_url, "http://127.0.0.1:8080");
		assert_eq!(
			plugin_route(br#"{"mode":"automatic"}"#).map(|s| s.mode),
			Some(NetworkBypassMode::System)
		);
		for ignored in [
			&br#"{"mode":"direct"}"#[..],
			br#"{"mode":"url","url":"ftp://x"}"#,
			b"not json",
		] {
			assert!(plugin_route(ignored).is_none());
		}
	}
}
