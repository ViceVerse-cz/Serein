//! Compositor-level window hiding for Wayland sessions where winit cannot hide or minimize.
//!
//! Hyprland has no minimize concept and ignores `xdg_toplevel.set_minimized`, and winit's Wayland
//! backend cannot unmap a surface. Its IPC socket can still park this process's windows on a
//! named special workspace, which is the established Hyprland way to hide a window to the tray.
//! KWin minimizes, but keeps the taskbar entry; its scripting interface can skip the taskbar.
//! niri has neither minimize nor hidden workspaces; its IPC parks windows on the bottom workspace.
//! Umbriel minimizes only floating windows; its IPC floats a tiled window by id, then minimizes it.

#[cfg(target_os = "linux")]
#[path = "compositor/kwin.rs"]
mod kwin;
#[cfg(target_os = "linux")]
#[path = "compositor/niri.rs"]
mod niri;
#[cfg(target_os = "linux")]
#[path = "compositor/umbriel.rs"]
mod umbriel;

/// The outcome of one compositor park, tagged with its request sequence so a stale
/// completion can never be consumed against a newer hide.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HideResult {
	Hidden,
	/// The window was confirmed still on screen after the park.
	StillVisible,
	/// The park could not be verified; the window may already be hidden.
	Unknown,
}

/// Commands the running compositor to hide or restore this process's windows.
#[derive(Clone, Debug)]
pub struct Hider {
	#[cfg(target_os = "linux")]
	backend: Backend,
}

#[cfg(target_os = "linux")]
#[derive(Clone, Debug)]
enum Backend {
	Hyprland(std::path::PathBuf),
	KWin(kwin::KWin),
	Niri(niri::Niri),
	Umbriel(umbriel::Umbriel),
}

#[cfg(not(target_os = "linux"))]
impl Hider {
	/// Other platforms hide windows through winit, so nothing is detected here.
	pub fn detect() -> Option<Self> {
		None
	}
	pub fn set_on_publish(&self, _wake: std::sync::Arc<dyn Fn() + Send + Sync>) {}
	pub fn available(&self) -> bool {
		false
	}
	pub fn hide(&self) -> u64 {
		0
	}
	pub fn show(&self) {}
	pub fn minimize(&self) -> (bool, u64) {
		(false, 0)
	}
	pub fn parks_in_reach(&self) -> bool {
		false
	}
	pub fn take_hide_result(&self, _sequence: u64) -> Option<HideResult> {
		None
	}
	pub fn restore_tiling(&self) {}
	pub fn park_superseded(&self, _sequence: u64) -> bool {
		false
	}
}

#[cfg(target_os = "linux")]
const WORKSPACE: &str = "special:serein-tray";
#[cfg(target_os = "linux")]
const TIMEOUT: std::time::Duration = std::time::Duration::from_millis(500);

#[cfg(target_os = "linux")]
impl Hider {
	/// Detects a compositor that needs and supports IPC hiding. `None` means winit's own
	/// visibility or minimize commands are the only option. KWin needs a Tokio runtime
	/// context and is probed before Umbriel: a stale Umbriel-named path in a KDE session
	/// must not shadow a working KWin backend.
	pub fn detect() -> Option<Self> {
		std::env::var_os("WAYLAND_DISPLAY")?;
		let backend = hyprland_socket()
			.map(Backend::Hyprland)
			.or_else(|| niri::Niri::detect().map(Backend::Niri))
			.or_else(|| kwin::KWin::detect().map(Backend::KWin))
			.or_else(|| umbriel::Umbriel::detect().map(Backend::Umbriel))?;
		Some(Self { backend })
	}

	/// A parked window stays on an ordinary workspace the user can switch to (niri), or in a
	/// scratchpad the user can summon (Umbriel), so it may be on screen again without
	/// [`Hider::show`].
	pub fn parks_in_reach(&self) -> bool {
		matches!(self.backend, Backend::Niri(_) | Backend::Umbriel(_))
	}

	/// The outcome of the Umbriel park with this sequence, once published. Other backends do
	/// not report park outcomes.
	pub fn take_hide_result(&self, sequence: u64) -> Option<HideResult> {
		match &self.backend {
			Backend::Umbriel(umbriel) => umbriel.take_hide_result(sequence),
			_ => None,
		}
	}

	/// Whether a newer Umbriel request superseded the park with this sequence, so its
	/// outcome will never be published. Other backends publish no outcomes.
	pub fn park_superseded(&self, sequence: u64) -> bool {
		match &self.backend {
			Backend::Umbriel(umbriel) => umbriel.park_superseded(sequence),
			_ => false,
		}
	}

	/// Umbriel only: wakes the UI whenever a park outcome is published, so tray logic
	/// runs even if the refused park produced no window event.
	pub fn set_on_publish(&self, wake: std::sync::Arc<dyn Fn() + Send + Sync>) {
		if let Backend::Umbriel(umbriel) = &self.backend {
			umbriel.set_on_publish(wake);
		}
	}

	/// Umbriel only: tiles again windows floated only to park them, for a window the user
	/// brought back without tray Show.
	pub fn restore_tiling(&self) {
		if let Backend::Umbriel(umbriel) = &self.backend {
			umbriel.restore_tiling();
		}
	}

	/// KWin's scripting interface is probed in the background and may be denied (Flatpak).
	pub fn available(&self) -> bool {
		match &self.backend {
			Backend::Hyprland(_) | Backend::Niri(_) | Backend::Umbriel(_) => true,
			Backend::KWin(kwin) => kwin.available(),
		}
	}

	/// Moves this process's windows out of sight without focusing the hidden workspace.
	/// Returns the park sequence where the backend publishes outcomes, else 0.
	pub fn hide(&self) -> u64 {
		match &self.backend {
			Backend::Hyprland(socket) => {
				run(socket, move |socket| {
					move_window(socket, WORKSPACE, Some(WORKSPACE))
				});
				0
			}
			Backend::KWin(kwin) => {
				kwin.set(kwin::State::Hidden);
				0
			}
			Backend::Niri(niri) => {
				niri.hide();
				0
			}
			Backend::Umbriel(umbriel) => umbriel.hide(),
		}
	}

	/// Tray Minimize; returns whether the window also left the taskbar, and the park sequence
	/// where the backend publishes one. Hyprland has no minimize, so it parks the window instead.
	pub fn minimize(&self) -> (bool, u64) {
		match &self.backend {
			Backend::Hyprland(_) | Backend::Niri(_) | Backend::Umbriel(_) => (true, self.hide()),
			Backend::KWin(kwin) => {
				kwin.set(kwin::State::Minimized);
				(false, 0)
			}
		}
	}

	/// Brings this process's windows back to the workspace the user is looking at.
	pub fn show(&self) {
		let socket = match &self.backend {
			Backend::Hyprland(socket) => socket,
			Backend::KWin(kwin) => return kwin.set(kwin::State::Shown),
			Backend::Niri(niri) => return niri.show(),
			Backend::Umbriel(umbriel) => return umbriel.show(),
		};
		run(socket, move |socket| {
			let active = request(socket, "j/activeworkspace")?;
			let active: serde_json::Value = serde_json::from_slice(&active)?;
			let id = active
				.get("id")
				.and_then(|value| value.as_i64())
				.map(|id| id.to_string());
			let workspace = active
				.get("address")
				.and_then(|value| value.as_str())
				.or(id.as_deref())
				.ok_or("active workspace has no address or id")?;
			move_window(socket, workspace, id.as_deref())
		});
	}
}

/// The running Wayland compositor has no minimized state and ignores `xdg_toplevel.set_minimized`:
/// niri and Sway. Hyprland also lacks minimize. [`Hider`] parks windows on Hyprland, niri and
/// Umbriel instead (Umbriel minimizes only floating windows, so its backend floats tiled
/// windows first); Sway offers no IPC hide that it uses.
#[cfg(target_os = "linux")]
pub fn ignores_minimize() -> bool {
	static IGNORES: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
	*IGNORES.get_or_init(|| {
		let set = |name: &str| std::env::var_os(name).is_some_and(|value| !value.is_empty());
		set("WAYLAND_DISPLAY") && (set("NIRI_SOCKET") || set("SWAYSOCK"))
	})
}

#[cfg(not(target_os = "linux"))]
pub fn ignores_minimize() -> bool {
	false
}

#[cfg(target_os = "linux")]
fn hyprland_socket() -> Option<std::path::PathBuf> {
	let signature = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
	if signature.is_empty() || signature.contains(['/', '\0']) {
		return None;
	}
	let runtime = std::env::var_os("XDG_RUNTIME_DIR")
		.map(std::path::PathBuf::from)
		.map(|dir| dir.join("hypr"));
	runtime
		.into_iter()
		.chain(std::iter::once(std::path::PathBuf::from("/tmp/hypr")))
		.map(|dir| dir.join(&signature).join(".socket.sock"))
		.find(|path| path.exists())
}

#[cfg(target_os = "linux")]
fn run(
	socket: &std::path::Path,
	command: impl FnOnce(&std::path::Path) -> Result<(), Box<dyn std::error::Error>> + Send + 'static,
) {
	let socket = socket.to_owned();
	// Local socket traffic stays off the render thread; a stalled compositor must not stall the UI.
	std::thread::spawn(move || {
		if let Err(error) = command(&socket) {
			eprintln!("Hyprland window hiding failed: {error}");
		}
	});
}

#[cfg(target_os = "linux")]
fn move_window(
	socket: &std::path::Path,
	workspace: &str,
	legacy_workspace: Option<&str>,
) -> Result<(), Box<dyn std::error::Error>> {
	if workspace.is_empty() || workspace.len() > 1024 || workspace.chars().any(char::is_control) {
		return Err("invalid workspace address".into());
	}
	// Workspace names are data, never Lua source. Control characters are rejected above.
	let pid = std::process::id();
	let native_workspace = legacy_workspace.unwrap_or(workspace);
	let reply = request(
		socket,
		&format!("dispatch movetoworkspacesilent {native_workspace},pid:{pid}"),
	)?;
	if reply.trim_ascii() == b"ok" {
		return Ok(());
	}
	let quoted = workspace.replace('\\', "\\\\").replace('"', "\\\"");
	let command = format!(
		"dispatch hl.dsp.window.move({{ window = \"pid:{pid}\", workspace = \"{quoted}\", follow = false }})"
	);
	let reply = request(socket, &command)?;
	if reply.trim_ascii() == b"ok" {
		return Ok(());
	}
	Err("Hyprland rejected window move".into())
}

#[cfg(target_os = "linux")]
fn request(socket: &std::path::Path, command: &str) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
	use std::io::{Read, Write};
	let mut stream = std::os::unix::net::UnixStream::connect(socket)?;
	stream.set_read_timeout(Some(TIMEOUT))?;
	stream.set_write_timeout(Some(TIMEOUT))?;
	stream.write_all(command.as_bytes())?;
	stream.flush()?;
	let mut reply = Vec::with_capacity(256);
	stream.take(64 * 1024).read_to_end(&mut reply)?;
	Ok(reply)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
	use super::*;
	use std::io::{Read, Write};
	use std::os::unix::net::UnixListener;

	#[test]
	fn native_move_uses_id_and_lua_fallback_keeps_address() {
		for (index, (workspace, legacy, reject)) in [
			(WORKSPACE, Some(WORKSPACE), false),
			("0xabc", Some("3"), false),
			("0xabc", Some("3"), true),
			("3", None, false),
		]
		.into_iter()
		.enumerate()
		{
			let pid = std::process::id();
			let path = std::env::temp_dir().join(format!("serein-move-{pid}-{index}.sock"));
			let listener = UnixListener::bind(&path).unwrap();
			let server = std::thread::spawn(move || {
				let mut commands = vec![format!(
					"dispatch movetoworkspacesilent {},pid:{pid}",
					legacy.unwrap_or(workspace)
				)];
				if reject {
					commands.push(format!(
						"dispatch hl.dsp.window.move({{ window = \"pid:{pid}\", workspace = \"{workspace}\", follow = false }})"
					));
				}
				for (i, command) in commands.iter().enumerate() {
					let (mut stream, _) = listener.accept().unwrap();
					stream.set_read_timeout(Some(TIMEOUT)).unwrap();
					let mut received = vec![0; command.len()];
					stream.read_exact(&mut received).unwrap();
					assert_eq!(received, command.as_bytes());
					stream
						.write_all(if reject && i == 0 {
							b"invalid dispatcher"
						} else {
							b"ok"
						})
						.unwrap();
				}
			});
			let result = move_window(&path, workspace, legacy);
			server.join().unwrap();
			std::fs::remove_file(path).unwrap();
			result.unwrap();
		}
	}
}
