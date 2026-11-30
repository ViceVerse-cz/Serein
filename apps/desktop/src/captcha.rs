//! One temporary, user-operated verification view, tied to one session and one pending write.
use client_core::{Command, State, captcha::Verification};
use eframe::egui;
use std::{sync::Arc, time::Duration};

#[derive(Default)]
pub struct Captcha {
	view: Option<(u64, Verification, platform::captcha::CaptchaView)>,
}
impl Captcha {
	/// Closes the temporary verification view, if one is open.
	pub fn close(&mut self) {
		self.view = None;
	}
	/// Advances the one active challenge: opens, positions, polls and resolves the provider view.
	pub fn sync(
		&mut self,
		state: &mut State,
		messaging: &mut ui::MessagingUi,
		window: &Arc<winit::window::Window>,
		ctx: &egui::Context,
		allowed: bool,
		route: Option<&discord_api::proxy::ApiProxy>,
	) -> Option<Command> {
		let allowed = allowed && !state.demo;
		let panel = &mut messaging.verification;
		if !allowed {
			if !state.demo {
				panel.active = false;
			}
			panel.start_requested = false;
		}
		let scope = state
			.verification()
			.map(|(flow, _)| (state.generation, flow));
		if !allowed
			|| !panel.active
			|| self
				.view
				.as_ref()
				.is_some_and(|(generation, flow, _)| scope != Some((*generation, *flow)))
		{
			self.close();
		}
		let start = panel.bounds.is_some() && std::mem::take(&mut panel.start_requested);
		if start
			&& allowed
			&& let Some((flow, challenge)) = state.verification()
			&& panel.verification == Some(flow)
		{
			self.close();
			let wake = ctx.clone();
			match platform::captcha::CaptchaView::open(
				window.clone(),
				challenge,
				ctx.theme() == egui::Theme::Dark,
				webview_proxy(route).as_ref(),
				move || wake.request_repaint(),
			) {
				Ok(view) => self.view = Some((state.generation, flow, view)),
				Err(error) => {
					panel.active = false;
					panel.error = Some(error);
				}
			}
		}
		let (_, flow, view) = self.view.as_ref()?;
		let flow = *flow;
		let Some(bounds) = panel.bounds else {
			self.close();
			panel.active = false;
			return None;
		};
		let scale = ctx.pixels_per_point();
		view.set_bounds(
			(bounds.left() * scale).round() as i32,
			(bounds.top() * scale).round() as i32,
			(bounds.width() * scale).round() as u32,
			(bounds.height() * scale).round() as u32,
		);
		ctx.request_repaint_after(if cfg!(target_os = "linux") {
			Duration::from_millis(20)
		} else {
			Duration::from_secs(1)
		});
		let result = if view.expired() {
			Some(Err("Verification expired. Start the check again."))
		} else {
			view.poll()
		};
		if let Some(result) = result {
			self.close();
			panel.active = false;
			match result {
				Ok(solution) => {
					let command = state.resume_verification(flow, solution);
					if command.is_none() {
						panel.error = Some("Verification expired. Start the check again.");
					}
					return command;
				}
				Err(error) => panel.error = Some(error),
			}
		}
		None
	}
}

fn parse_webview_proxy(value: &str) -> Option<platform::captcha::Proxy> {
	if value.len() > 2048
		|| value.contains('@')
		|| value
			.bytes()
			.any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control() || byte == b'\\')
	{
		return None;
	}
	let address = if value.contains("://") {
		value.to_owned()
	} else {
		format!("http://{value}")
	};
	let url = url::Url::parse(&address).ok()?;
	if url.scheme() != "http"
		|| url.host_str().is_none()
		|| !url.username().is_empty()
		|| url.password().is_some()
		|| url.path() != "/"
		|| url.query().is_some()
		|| url.fragment().is_some()
	{
		return None;
	}
	Some(platform::captcha::Proxy {
		host: url.host_str()?.to_owned(),
		port: url.port_or_known_default()?,
	})
}

fn no_proxy_matches_discord(value: &str) -> bool {
	value.split(',').map(str::trim).any(|entry| {
		if entry == "*" {
			return true;
		}
		let entry = entry.strip_suffix(":443").unwrap_or(entry);
		let domain = entry.strip_prefix('.').unwrap_or(entry);
		domain.eq_ignore_ascii_case("discord.com")
	})
}

fn environment_webview_proxy() -> Option<platform::captcha::Proxy> {
	if std::env::var("NO_PROXY")
		.or_else(|_| std::env::var("no_proxy"))
		.is_ok_and(|value| no_proxy_matches_discord(&value))
	{
		return None;
	}
	["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"]
		.into_iter()
		.filter_map(|name| std::env::var(name).ok())
		.find_map(|value| parse_webview_proxy(&value))
}

/// The webview follows only a plain HTTP CONNECT proxy; anything else stays on the OS route.
pub(super) fn webview_proxy(
	route: Option<&discord_api::proxy::ApiProxy>,
) -> Option<platform::captcha::Proxy> {
	match route? {
		discord_api::proxy::ApiProxy::Automatic => environment_webview_proxy(),
		discord_api::proxy::ApiProxy::Url { url } => parse_webview_proxy(url),
		discord_api::proxy::ApiProxy::Direct
		| discord_api::proxy::ApiProxy::Authenticated { .. } => None,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn webview_proxy_accepts_bare_http_proxy_and_rejects_credentials_and_paths() {
		let proxy = parse_webview_proxy("192.168.1.1:3128").unwrap();
		assert_eq!(proxy.host, "192.168.1.1");
		assert_eq!(proxy.port, 3128);
		assert!(parse_webview_proxy("user:secret@proxy.example:3128").is_none());
		assert!(parse_webview_proxy("proxy.example:3128/path").is_none());
		assert!(parse_webview_proxy("https://proxy.example:3128").is_none());
	}

	#[test]
	fn no_proxy_bypasses_discord_host() {
		assert!(no_proxy_matches_discord("discord.com,localhost"));
		assert!(no_proxy_matches_discord(".discord.com"));
		assert!(no_proxy_matches_discord("example.com,discord.com:443"));
		assert!(no_proxy_matches_discord("Discord.COM"));
		assert!(!no_proxy_matches_discord("notdiscord.com"));
		assert!(!no_proxy_matches_discord("discord.net"));
	}
}
