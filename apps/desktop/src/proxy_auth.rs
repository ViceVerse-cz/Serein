//! Loads and saves proxy credentials off rendering. They live only in the OS credential store.
use client_core::network_bypass::Credentials;
use platform::proxy_credentials::Credentials as Stored;
use std::sync::{Arc, mpsc};

type Result = std::result::Result<Option<Stored>, &'static str>;

/// Credentials for the applied proxy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
	/// Loading or saving; requests wait.
	Pending,
	/// The credential store failed; requests fail until Save or Remove succeeds.
	Failed,
	Ready(Option<Credentials>),
}

#[derive(Default)]
pub struct Authentication {
	/// Normalized proxy URL whose credentials are loaded or loading.
	endpoint: Option<String>,
	/// `Some` once loaded for `endpoint`; `Some(None)` when none are saved.
	loaded: Option<Option<Credentials>>,
	pending: Option<(String, mpsc::Receiver<Result>)>,
}
/// Saved entries from the old API Proxy plugin used a different URL spelling.
fn matches(stored: &Stored, endpoint: &str) -> bool {
	model::network_bypass::parse_proxy_url(&stored.endpoint)
		.is_ok_and(|saved| saved.url == endpoint)
}
/// RFC 1929 carries each field in one length byte and needs a password.
fn fits_socks(value: &Stored) -> bool {
	!value.endpoint.starts_with("socks5")
		|| value.username.len() <= 255 && (1..=255).contains(&value.password.len())
}
fn usable(stored: Stored) -> Credentials {
	Credentials {
		username: Arc::new(stored.username),
		password: Arc::new(stored.password),
	}
}
impl Authentication {
	fn start(
		&mut self,
		endpoint: String,
		runtime: &tokio::runtime::Runtime,
		ctx: &eframe::egui::Context,
		work: impl FnOnce() -> Result + Send + 'static,
	) {
		self.loaded = None;
		let (send, receive) = mpsc::sync_channel(1);
		self.pending = Some((endpoint, receive));
		let ctx = ctx.clone();
		runtime.spawn_blocking(move || {
			let _ = send.send(work());
			ctx.request_repaint();
		});
	}
	/// Credentials for `endpoint`, the applied proxy URL.
	pub fn tick(
		&mut self,
		endpoint: Option<&str>,
		form: &mut ui::proxy_auth::Form,
		runtime: &tokio::runtime::Runtime,
		ctx: &eframe::egui::Context,
		demo: bool,
	) -> State {
		if let Some((url, receive)) = &self.pending {
			match receive.try_recv() {
				Ok(result) => {
					if self.endpoint.as_ref() == Some(url) {
						match result {
							Ok(credentials) => {
								self.loaded = Some(
									credentials.filter(|value| matches(value, url)).map(usable),
								);
								// `form.saved` reports whether this proxy has credentials.
								form.status = None;
							}
							Err(error) => {
								self.loaded = None;
								form.status = Some(error);
							}
						}
					}
					self.pending = None;
				}
				Err(mpsc::TryRecvError::Disconnected) => {
					self.loaded = None;
					self.pending = None;
					form.status = Some("network-auth-store-failed");
				}
				Err(mpsc::TryRecvError::Empty) => {}
			}
		}
		let Some(endpoint) = endpoint else {
			if self.endpoint.is_some() {
				form.clear_draft();
				form.status = None;
			}
			self.endpoint = None;
			self.loaded = None;
			form.busy = self.pending.is_some();
			return State::Ready(None);
		};
		if self.endpoint.as_deref() != Some(endpoint) {
			// A draft typed for another proxy must never be saved for this one.
			if self.endpoint.is_some() {
				form.clear_draft();
				form.status = None;
			}
			self.loaded = None;
			// A load for the previous endpoint finishes first; its answer is then discarded.
			if self.pending.is_none() {
				self.endpoint = Some(endpoint.to_owned());
				self.start(endpoint.to_owned(), runtime, ctx, move || {
					if demo {
						return Ok(None);
					}
					match platform::proxy_credentials::load() {
						Ok(value) => Ok(value),
						Err(platform::CredentialError::NoStore) => Ok(None),
						Err(_) => Err("network-auth-store-unavailable"),
					}
				});
			}
		}
		if let Some(request) = form.request.take() {
			if demo {
				form.status = Some("network-auth-demo");
			} else if self.pending.is_some() {
				form.status = Some("network-auth-busy");
			} else if request.endpoint != endpoint {
				form.status = Some("network-auth-apply-first");
			} else {
				let value = request.credentials.map(|(username, password)| Stored {
					endpoint: endpoint.to_owned(),
					username,
					password,
				});
				if value
					.as_ref()
					.is_some_and(|value| value.validate().is_err() || !fits_socks(value))
				{
					form.status = Some("network-auth-invalid");
				} else {
					form.clear_draft();
					let owner = endpoint.to_owned();
					self.start(endpoint.to_owned(), runtime, ctx, move || {
						let result = match &value {
							Some(value) => platform::proxy_credentials::save(value),
							// One entry is shared by every proxy: delete it only once it is known
							// to be this proxy's or unreadable by any, so another proxy's
							// credentials survive a failed read.
							None => match platform::proxy_credentials::load() {
								Ok(Some(saved)) if !matches(&saved, &owner) => Ok(()),
								Ok(None) | Err(platform::CredentialError::NoStore) => Ok(()),
								Ok(Some(_)) | Err(platform::CredentialError::Invalid) => {
									platform::proxy_credentials::forget()
								}
								Err(error) => Err(error),
							},
						};
						result
							.map(|()| value)
							.map_err(|_| "network-auth-store-failed")
					});
				}
			}
		}
		form.busy = self.pending.is_some();
		form.saved = self.loaded.as_ref().is_some_and(Option::is_some);
		match (&self.pending, &self.loaded) {
			(Some(_), _) => State::Pending,
			(None, Some(loaded)) => State::Ready(loaded.clone()),
			(None, None) => State::Failed,
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn credential_removal_pauses_immediately_and_failed_deletion_stays_paused() {
		let runtime = tokio::runtime::Runtime::new().unwrap();
		let ctx = eframe::egui::Context::default();
		let mut form = ui::proxy_auth::Form::default();
		let url = "http://proxy.invalid:80".to_owned();
		let mut auth = Authentication {
			endpoint: Some(url.clone()),
			loaded: Some(Some(Credentials {
				username: Arc::new(zeroize::Zeroizing::new("owner".into())),
				password: Arc::new(zeroize::Zeroizing::new("synthetic".into())),
			})),
			pending: None,
		};
		let (release, hold) = mpsc::sync_channel(1);
		auth.start(url.clone(), &runtime, &ctx, move || {
			hold.recv_timeout(std::time::Duration::from_secs(2))
				.unwrap_or(Err("Timed out"))
		});
		assert_eq!(
			auth.tick(Some(&url), &mut form, &runtime, &ctx, false),
			State::Pending
		);
		release.send(Err("network-auth-store-failed")).unwrap();
		let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
		while auth.pending.is_some() {
			assert_ne!(
				auth.tick(Some(&url), &mut form, &runtime, &ctx, false),
				State::Ready(None)
			);
			assert!(std::time::Instant::now() < deadline);
			std::thread::yield_now();
		}
		assert_eq!(
			auth.tick(Some(&url), &mut form, &runtime, &ctx, false),
			State::Failed
		);
		assert_eq!(form.status, Some("network-auth-store-failed"));
	}

	#[test]
	fn changed_endpoint_waits_and_direct_discards_late_credentials() {
		let runtime = tokio::runtime::Runtime::new().unwrap();
		let ctx = eframe::egui::Context::default();
		let mut form = ui::proxy_auth::Form::default();
		let (send, receive) = mpsc::sync_channel(1);
		let old = "http://old.invalid:80".to_owned();
		let mut auth = Authentication {
			endpoint: Some(old.clone()),
			loaded: Some(None),
			pending: Some((old, receive)),
		};
		assert_eq!(
			auth.tick(
				Some("http://new.invalid:80"),
				&mut form,
				&runtime,
				&ctx,
				true
			),
			State::Pending
		);
		assert_eq!(
			auth.tick(None, &mut form, &runtime, &ctx, true),
			State::Ready(None)
		);
		send.send(Ok(Some(Stored {
			endpoint: "http://old.invalid/".into(),
			username: zeroize::Zeroizing::new("owner".into()),
			password: zeroize::Zeroizing::new("synthetic".into()),
		})))
		.unwrap();
		assert_eq!(
			auth.tick(None, &mut form, &runtime, &ctx, true),
			State::Ready(None)
		);
		assert!(auth.loaded.is_none() && auth.pending.is_none());
	}
}
