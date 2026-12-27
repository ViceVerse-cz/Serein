//! Shared window-close routing for all tray adapters. Exit checks remain in the desktop's rendered UI.
use super::egui;

pub struct State {
	pub hidden: bool,
	/// GNOME Wayland can detach the root buffer and recreate the window on Show.
	pub park_unmapped: bool,
	/// A hidden Wayland window must present once before Mutter can minimize it.
	minimize_after_show: bool,
	/// The tray's Minimize action parked this window through compositor IPC where
	/// minimization does not exist (Hyprland). Media treats it like a taskbar
	/// minimize, not like hiding to the tray.
	pub tray_minimized: bool,
	exiting: bool,
	close_after_show: bool,
	/// The close came from the system (a session logout), so it must not stop at exit checks.
	system_close: bool,
	/// A winit hide was issued to park the window in the tray and has not been
	/// confirmed yet. Compositor IPC hides are trusted; winit visibility and
	/// minimize commands are ignored by some compositors (Hyprland), so their
	/// effect is verified before the close stays cancelled. The check reads
	/// winit's own visibility: egui derives `ViewportInfo::visible` from
	/// minimized/occluded alone, so it never reports an unmapped window.
	hide_pending: bool,
	hide_wait: u8,
	/// Compositor IPC for Wayland sessions where winit cannot hide (Hyprland, KWin).
	compositor: Option<platform::compositor::Hider>,
	/// The compositor drops minimize requests (niri, Sway), so a Wayland window cannot leave
	/// the screen and closing must exit instead of hiding to the tray.
	minimize_ignored: bool,
	/// Next automatic retry deadline after an unmapped Wayland restore failure.
	restore_retry_after: Option<std::time::Instant>,
	/// Logout notice: a close while the session ends must exit, never hide to the tray.
	session: Option<platform::session::Monitor>,
	/// A parked window stays on a workspace the user can switch to (niri), or minimized
	/// by Umbriel, so regaining focus there means it is on screen again.
	parks_in_reach: bool,
	/// Window focus in the previous pass, to notice it coming back.
	focused: bool,
}

/// Frames a winit hide gets to take effect before it counts as failed.
const HIDE_CONFIRM_FRAMES: u8 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HideOutcome {
	Pending,
	Hidden,
	Failed,
}

fn hide_outcome(waited: u8, visible: Option<bool>, minimized: Option<bool>) -> HideOutcome {
	if visible == Some(false) || minimized == Some(true) {
		HideOutcome::Hidden
	} else if waited >= HIDE_CONFIRM_FRAMES {
		HideOutcome::Failed
	} else {
		HideOutcome::Pending
	}
}

impl Default for State {
	fn default() -> Self {
		Self {
			hidden: false,
			park_unmapped: false,
			minimize_after_show: false,
			tray_minimized: false,
			exiting: false,
			close_after_show: false,
			system_close: false,
			hide_pending: false,
			hide_wait: 0,
			compositor: None,
			minimize_ignored: platform::compositor::ignores_minimize(),
			restore_retry_after: None,
			session: None,
			parks_in_reach: false,
			focused: true,
		}
		.with_compositor(platform::compositor::Hider::detect())
	}
}

impl State {
	fn with_compositor(mut self, compositor: Option<platform::compositor::Hider>) -> Self {
		self.parks_in_reach = compositor
			.as_ref()
			.is_some_and(platform::compositor::Hider::parks_in_reach);
		self.compositor = compositor;
		self
	}
	/// Follows the desktop session so logout can exit a window hidden to the tray. Needs a Tokio
	/// runtime context.
	#[allow(dead_code)]
	pub fn watch_session(&mut self, ctx: &egui::Context) {
		let wake = ctx.clone();
		self.session = platform::session::Monitor::start(move || wake.request_repaint());
	}
	/// Brings back a parked window from any thread. Hyprland sends no frames to a parked
	/// window, so events that must show it cannot wait for the UI to run.
	pub fn restorer(&self) -> impl Fn() + Send + Sync + 'static {
		let compositor = self.compositor.clone();
		move || {
			if let Some(compositor) = &compositor {
				compositor.unpark();
			}
		}
	}
	/// Puts the window on screen for the user, focusing it where it is unless it is parked.
	pub fn show(&mut self, ctx: &egui::Context) {
		self.reveal(ctx, platform::compositor::Hider::show);
	}
	/// Makes a window hidden to the tray visible without moving one the user placed elsewhere,
	/// for when the tray can no longer bring it back.
	pub fn restore(&mut self, ctx: &egui::Context) {
		self.reveal(ctx, platform::compositor::Hider::unpark);
	}
	fn reveal(&mut self, ctx: &egui::Context, compositor_show: fn(&platform::compositor::Hider)) {
		self.hidden = false;
		self.minimize_after_show = false;
		self.tray_minimized = false;
		self.hide_pending = false;
		self.restore_retry_after = None;
		if let Some(compositor) = &self.compositor {
			compositor_show(compositor);
		}
		ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
		ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
		ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
		ctx.request_repaint();
	}
	/// Tray "minimize": hides through the compositor where minimization is ignored, otherwise
	/// restores the window first so the minimize request lands on a mapped surface.
	#[allow(dead_code)]
	pub fn minimize(&mut self, ctx: &egui::Context) {
		if let Some(compositor) = usable(&self.compositor) {
			// The user asked to minimize, not to hide in the tray: media treats the
			// parked window like a taskbar minimize. KWin minimizes through the
			// window itself, which the viewport already reports.
			let left_taskbar = compositor.minimize();
			self.tray_minimized = left_taskbar;
			self.hidden = left_taskbar;
			ctx.request_repaint();
			return;
		}
		let unmap = self.park_unmapped && self.hidden;
		self.show(ctx);
		if unmap {
			self.minimize_after_show = true;
		} else {
			ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
		}
	}
	/// macOS Cmd+W: hides the window without the close path, so it never exits the app.
	#[cfg(target_os = "macos")]
	#[allow(dead_code)]
	pub fn hide(&mut self, ctx: &egui::Context) {
		self.hidden = true;
		ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
	}
	pub fn quit(&mut self, ctx: &egui::Context) {
		self.exiting = true;
		self.close_after_show = true;
		self.show(ctx);
	}
	/// Clears a pending quit; the app no longer cancels one, `tools/tray-debug` resets with it.
	#[allow(dead_code)]
	pub fn cancel_quit(&mut self) {
		self.exiting = false;
		self.close_after_show = false;
		self.system_close = false;
	}
	/// Keeps the window parked with a throttled retry when recreating a Wayland root fails.
	#[cfg(target_os = "linux")]
	#[allow(dead_code)]
	pub fn restore_failed(&mut self, ctx: &egui::Context) {
		const RETRY_DELAY: std::time::Duration = std::time::Duration::from_secs(5);
		self.hidden = true;
		self.minimize_after_show = false;
		self.cancel_quit();
		self.restore_retry_after = Some(std::time::Instant::now() + RETRY_DELAY);
		ctx.request_repaint_after(RETRY_DELAY);
	}
	pub fn system_close(&self) -> bool {
		self.system_close
	}
	/// `native_visible` is winit's `Window::is_visible()`: `None` where the backend
	/// cannot report it (Wayland), which is the same platforms `can_hide` is false on.
	pub fn logic(
		&mut self,
		ctx: &egui::Context,
		tray_available: bool,
		can_hide: bool,
		native_visible: Option<bool>,
	) {
		// Raw focus: a hidden window runs logic passes only, which leave the ui input as it was.
		let focused = ctx.input(|input| input.raw.focused);
		let was_focused = std::mem::replace(&mut self.focused, focused);
		let regained = focused && !was_focused;
		if regained && self.hidden && self.parks_in_reach {
			// The user switched to the workspace the window was parked on: it is on screen,
			// so its close is the user's again and hides it rather than counting as logout.
			self.hidden = false;
			self.tray_minimized = false;
		}
		let was_hidden = self.hidden;
		if self.hidden && !tray_available {
			let now = std::time::Instant::now();
			if let Some(until) = self.restore_retry_after
				&& now < until
			{
				ctx.request_repaint_after(until.saturating_duration_since(now));
			} else {
				self.restore(ctx);
			}
		}
		let ending = self
			.session
			.as_ref()
			.is_some_and(platform::session::Monitor::ending);
		// Like Electron on session end: quit without waiting for the window to be closed.
		if !self.system_close
			&& self
				.session
				.as_ref()
				.is_some_and(platform::session::Monitor::ended)
		{
			self.system_close = true;
			self.exiting = true;
			ctx.send_viewport_cmd(egui::ViewportCommand::Close);
		}
		let (close, minimized) = ctx.input(|input| {
			(
				input.viewport().close_requested(),
				input.viewport().minimized,
			)
		});
		if self.hide_pending {
			match hide_outcome(self.hide_wait, native_visible, minimized) {
				HideOutcome::Hidden => {
					self.hide_pending = false;
					self.hidden = true;
				}
				// Wayland reports neither visibility nor minimization, so an applied hide
				// and an ignored one look identical there. Without a positive confirmation
				// leave the hide unverified rather than closing a window the user asked to
				// put in the tray.
				HideOutcome::Pending | HideOutcome::Failed if !can_hide => {
					self.hide_pending = false;
				}
				HideOutcome::Pending => {
					self.hide_wait += 1;
					ctx.request_repaint();
				}
				HideOutcome::Failed => {
					// The compositor ignored the hide, so keeping the close cancelled would
					// strand a visible window that cannot be closed. Close for real instead:
					// ViewportCommand::Close raises a close request for a later frame, which
					// the desktop's exit checks still see and can cancel.
					self.hide_pending = false;
					self.exiting = true;
					ctx.send_viewport_cmd(egui::ViewportCommand::Close);
				}
			}
		}
		if !close {
			return;
		}
		let unseen = was_hidden || native_visible == Some(false);
		// Wayland cannot confirm a minimize, so a compositor known to drop it would keep the
		// close cancelled forever with the window still on screen.
		let can_park = can_hide || usable(&self.compositor).is_some() || !self.minimize_ignored;
		if tray_available && can_park && !self.exiting && !unseen && !ending {
			// Native Wayland cannot hide surfaces through winit, Hyprland ignores minimization
			// and KWin keeps minimized windows in the taskbar, so their IPC hides the window
			// instead. Elsewhere never label a possibly visible window hidden; the compositor
			// may ignore minimization.
			if let Some(compositor) = usable(&self.compositor) {
				self.hidden = true;
				compositor.hide();
			} else if self.park_unmapped && !can_hide {
				self.hidden = true;
			} else {
				self.hide_pending = true;
				self.hide_wait = 0;
				ctx.send_viewport_cmd(if can_hide {
					egui::ViewportCommand::Visible(false)
				} else {
					egui::ViewportCommand::Minimized(true)
				});
			}
		} else {
			// Nobody can close a window they cannot see: a hidden window's close comes from the
			// session ending (Plasma closes every window at logout), so exit instead of blocking it.
			// The portal also reports logout while the window is visible.
			self.system_close |= ending || (!self.exiting && unseen);
			// Registration can finish while the existing exit dialog is open.
			self.exiting = true;
			// A hidden window runs only logic passes, and KWin does not show it again while the
			// session ends, so let this close through instead of waiting for a ui pass.
			if self.system_close {
				return;
			}
			if unseen || self.close_after_show {
				self.close_after_show = true;
				self.show(ctx);
			} else {
				return;
			}
		}
		ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
		ctx.input_mut(|input| {
			let viewport = input.raw.viewport_id;
			if let Some(info) = input.raw.viewports.get_mut(&viewport) {
				info.events
					.retain(|event| *event != egui::ViewportEvent::Close);
			}
		});
	}
	pub fn ui(&mut self, ctx: &egui::Context) {
		if std::mem::take(&mut self.close_after_show) {
			ctx.send_viewport_cmd(egui::ViewportCommand::Close);
		} else if std::mem::take(&mut self.minimize_after_show) {
			ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
		}
	}
}

/// Usable compositor IPC; KWin answers asynchronously and may be denied by a sandbox.
fn usable(
	compositor: &Option<platform::compositor::Hider>,
) -> Option<&platform::compositor::Hider> {
	compositor
		.as_ref()
		.filter(|compositor| compositor.available())
}

#[cfg(test)]
mod tests {
	use super::{HIDE_CONFIRM_FRAMES, HideOutcome, hide_outcome};

	#[test]
	fn hide_confirmed_when_window_disappears_or_minimizes() {
		assert_eq!(
			hide_outcome(0, Some(false), None),
			HideOutcome::Hidden,
			"an unmapped window is hidden"
		);
		assert_eq!(
			hide_outcome(0, Some(true), Some(true)),
			HideOutcome::Hidden,
			"a minimized window is hidden even though it stays mapped"
		);
	}

	#[test]
	fn hide_stays_pending_within_the_frame_budget() {
		assert_eq!(
			hide_outcome(0, Some(true), Some(false)),
			HideOutcome::Pending,
			"the compositor gets frames to apply the hide"
		);
		assert_eq!(
			hide_outcome(HIDE_CONFIRM_FRAMES - 1, Some(true), None),
			HideOutcome::Pending,
			"unknown minimized state does not fail the hide early"
		);
	}

	#[test]
	fn hide_fails_when_window_stays_visible_past_the_budget() {
		assert_eq!(
			hide_outcome(HIDE_CONFIRM_FRAMES, Some(true), Some(false)),
			HideOutcome::Failed,
			"a still visible window means the compositor ignored the hide"
		);
		assert_eq!(
			hide_outcome(HIDE_CONFIRM_FRAMES, Some(true), None),
			HideOutcome::Failed,
			"missing minimized state cannot confirm a hide either"
		);
	}

	/// niri and Sway drop Wayland minimize requests: hiding to the tray there left the close
	/// cancelled and the window on screen, so nothing could close it.
	#[test]
	fn a_parked_window_reached_again_closes_like_a_visible_one() {
		use super::{State, egui};
		// niri: the parked window sits on a workspace the user can scroll to. Its close only
		// counts as logout while it is out of sight; once it has focus again it is the user's.
		for regained in [false, true] {
			let ctx = egui::Context::default();
			let mut state = State {
				compositor: None,
				minimize_ignored: false,
				hidden: true,
				parks_in_reach: true,
				focused: false,
				..State::default()
			};
			let mut input = egui::RawInput {
				focused: regained,
				..Default::default()
			};
			input
				.viewports
				.get_mut(&egui::ViewportId::ROOT)
				.unwrap()
				.events
				.push(egui::ViewportEvent::Close);
			let _ = ctx.run_logic(&input, |ctx| state.logic(ctx, true, false, None));
			assert_eq!(state.system_close(), !regained);
			assert_eq!(state.hidden, !regained);
		}
	}

	/// Regression: State::default starts focused=true; a focus-loss pass must still store
	/// false so the next focus-gain pass counts as regained.
	#[test]
	fn focus_regain_after_default_state_clears_hidden() {
		use super::{State, egui};
		for (first, second, regained) in [
			(false, true, true),
			(true, true, false),
			(false, false, false),
		] {
			let ctx = egui::Context::default();
			let mut state = State {
				compositor: None,
				hidden: true,
				parks_in_reach: true,
				..State::default()
			};
			assert!(state.focused, "default starts focused");
			let mut pass = |focused: bool, close: bool| {
				let mut input = egui::RawInput {
					focused,
					..Default::default()
				};
				if close {
					input
						.viewports
						.get_mut(&egui::ViewportId::ROOT)
						.unwrap()
						.events
						.push(egui::ViewportEvent::Close);
				}
				let _ = ctx.run_logic(&input, |ctx| state.logic(ctx, true, false, None));
			};
			pass(first, false);
			pass(second, true);
			assert_eq!(state.hidden, !regained, "first={first} second={second}");
			assert_eq!(
				state.system_close(),
				!regained,
				"first={first} second={second}"
			);
		}
	}

	#[test]
	fn unmapped_close_restores_on_show_or_host_loss_without_minimizing() {
		use super::{State, egui};
		let ctx = egui::Context::default();
		let mut state = State {
			compositor: None,
			minimize_ignored: false,
			park_unmapped: true,
			..State::default()
		};
		let mut close = egui::RawInput::default();
		close
			.viewports
			.get_mut(&egui::ViewportId::ROOT)
			.unwrap()
			.events
			.push(egui::ViewportEvent::Close);
		for host in [true, false] {
			let output = ctx.run_logic(&close, |ctx| state.logic(ctx, true, false, None));
			let commands = &output.viewport_commands[&egui::ViewportId::ROOT];
			assert!(commands.contains(&egui::ViewportCommand::CancelClose));
			assert!(!commands.contains(&egui::ViewportCommand::Minimized(true)));
			assert!(state.hidden);
			let _ = ctx.run_logic(&egui::RawInput::default(), |ctx| {
				if host {
					state.show(ctx);
				}
				state.logic(ctx, host, false, None);
			});
			assert!(!state.hidden);
		}
		let result = ctx.run_logic(&close, |ctx| state.logic(ctx, false, false, None));
		assert!(
			!result
				.viewport_commands
				.values()
				.flatten()
				.any(|c| *c == egui::ViewportCommand::CancelClose)
		);

		// Failed restore keeps the window parked with throttled automatic retries, clears pending
		// quit so a later Show doesn't exit, and still lets explicit Show retry immediately.
		#[cfg(target_os = "linux")]
		{
			state.exiting = false;
			state.hidden = true;
			let _ = ctx.run_logic(&egui::RawInput::default(), |ctx| {
				state.quit(ctx);
				state.restore_failed(ctx);
				state.logic(ctx, false, false, None);
			});
			assert!(state.hidden);
			let ui_out = ctx.run_logic(&egui::RawInput::default(), |ctx| {
				state.show(ctx);
				state.ui(ctx);
			});
			assert!(!state.hidden);
			assert!(
				!ui_out
					.viewport_commands
					.values()
					.flatten()
					.any(|c| *c == egui::ViewportCommand::Close)
			);
		}
	}

	#[test]
	fn close_exits_where_wayland_minimize_is_ignored() {
		use super::{State, egui};
		let mut close = egui::RawInput::default();
		close
			.viewports
			.get_mut(&egui::ViewportId::ROOT)
			.unwrap()
			.events
			.push(egui::ViewportEvent::Close);
		for minimize_ignored in [false, true] {
			let ctx = egui::Context::default();
			let mut state = State {
				compositor: None,
				minimize_ignored,
				..State::default()
			};
			// Wayland: winit can neither hide the window nor report its visibility.
			let output = ctx.run_logic(&close, |ctx| state.logic(ctx, true, false, None));
			let cancelled = output
				.viewport_commands
				.get(&egui::ViewportId::ROOT)
				.is_some_and(|cmds| cmds.contains(&egui::ViewportCommand::CancelClose));
			assert_eq!(
				cancelled, !minimize_ignored,
				"only a compositor that minimizes may keep the window open in the tray"
			);
		}
	}
}
