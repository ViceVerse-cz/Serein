//! Compositor-level window hiding for Wayland sessions where winit cannot hide or minimize.
//!
//! Hyprland has no minimize concept and ignores `xdg_toplevel.set_minimized`, and winit's Wayland
//! backend cannot unmap a surface. Its IPC socket can still park this process's windows on a
//! named special workspace, which is the established Hyprland way to hide a window to the tray.
//! KWin minimizes, but keeps the taskbar entry; its scripting interface can skip the taskbar.
//! niri has neither minimize nor hidden workspaces; its IPC parks windows on the bottom workspace.
//! Umbriel minimizes only floating windows; its IPC floats a tiled window by id, then minimizes it.

use std::sync::Arc;

#[cfg(target_os = "linux")]
#[path = "compositor/kwin.rs"]
mod kwin;
#[cfg(target_os = "linux")]
#[path = "compositor/niri.rs"]
mod niri;
#[cfg(target_os = "linux")]
#[path = "compositor/umbriel.rs"]
mod umbriel;

/// Rechecks whether a deferred show is still wanted. Callers re-evaluate it just before the
/// IPC request that would restore, move or focus the window.
pub type Valid = Arc<dyn Fn() -> bool + Send + Sync>;

/// Collects a bounded batch of queued intents, oldest first. An obsolete conditional entry is
/// evicted before a still-valid tray action, and a conditional entry is evicted before an
/// unconditional one, so a cancelled restore cannot erase an earlier Hide.
#[cfg(target_os = "linux")]
pub(super) fn request_batch<T>(
	requests: impl Iterator<Item = T>,
	valid: impl Fn(&T) -> bool,
	unconditional: impl Fn(&T) -> bool,
) -> std::collections::VecDeque<T> {
	let mut kept = std::collections::VecDeque::new();
	for request in requests {
		if kept.len() == 8 {
			let index = kept
				.iter()
				.position(|queued| !valid(queued))
				.or_else(|| kept.iter().position(|queued| !unconditional(queued)))
				.unwrap_or(0);
			kept.remove(index);
		}
		kept.push_back(request);
	}
	kept
}

/// Removes and returns the newest request whose intent is still valid. The rest of the batch
/// stays queued, so a restore cancelled before it changes anything can fall back to the next
/// intent, such as an earlier tray Hide.
#[cfg(target_os = "linux")]
pub(super) fn take_newest_valid<T>(
	batch: &mut std::collections::VecDeque<T>,
	valid: impl Fn(&T) -> bool,
) -> Option<T> {
	let index = batch.iter().rposition(valid)?;
	batch.remove(index)
}

/// Whether a backend restore changed the window. A cancelled or failed restore ran no IPC to
/// show, move or focus it, so the worker may still apply the next queued intent.
#[cfg(target_os = "linux")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Restored {
	Done,
	Cancelled,
	/// The restore failed before changing the window; a later tray action may still apply.
	Failed(String),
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
	Hyprland(Hyprland),
	KWin(kwin::KWin),
	Niri(niri::Niri),
	Umbriel(umbriel::Umbriel),
}

#[cfg(target_os = "linux")]
#[derive(Clone, Debug)]
struct Hyprland(std::sync::mpsc::Sender<HyprRequest>);

#[cfg(target_os = "linux")]
enum HyprRequest {
	Hide,
	Show { valid: Valid, unconditional: bool },
	Unpark { valid: Valid },
}

#[cfg(target_os = "linux")]
impl HyprRequest {
	/// Hide is unconditional; a notification restore is only wanted while its click holds.
	fn valid(&self) -> bool {
		match self {
			Self::Hide => true,
			Self::Show { valid, .. } | Self::Unpark { valid } => valid(),
		}
	}

	fn unconditional(&self) -> bool {
		matches!(
			self,
			Self::Hide
				| Self::Show {
					unconditional: true,
					..
				}
		)
	}
}

#[cfg(target_os = "linux")]
impl Hyprland {
	fn detect(socket: std::path::PathBuf) -> Option<Self> {
		let (send, receive) = std::sync::mpsc::channel();
		// Local socket traffic stays off the render thread; a stalled compositor must not stall the UI.
		std::thread::Builder::new()
			.name("hyprland-hider".into())
			.spawn(move || worker(receive, socket))
			.ok()?;
		Some(Self(send))
	}

	fn hide(&self) {
		let _ = self.0.send(HyprRequest::Hide);
	}

	fn show(&self) {
		self.show_with(Arc::new(|| true), true);
	}

	fn show_when(&self, valid: Valid) {
		self.show_with(valid, false);
	}

	fn unpark(&self) {
		let _ = self.0.send(HyprRequest::Unpark {
			valid: Arc::new(|| true),
		});
	}

	fn show_with(&self, valid: Valid, unconditional: bool) {
		let _ = self.0.send(HyprRequest::Show {
			valid,
			unconditional,
		});
	}
}

#[cfg(not(target_os = "linux"))]
impl Hider {
	/// Other platforms hide windows through winit, so nothing is detected here.
	pub fn detect() -> Option<Self> {
		None
	}
	pub fn available(&self) -> bool {
		false
	}
	pub fn hide(&self) {}
	pub fn show(&self) {}
	pub fn show_when(&self, _: Valid) {}
	pub fn unpark(&self) {}
	pub fn minimize(&self) -> bool {
		false
	}
	pub fn parks_in_reach(&self) -> bool {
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
	/// visibility or minimize commands are the only option. KWin needs a Tokio runtime context.
	pub fn detect() -> Option<Self> {
		std::env::var_os("WAYLAND_DISPLAY")?;
		let backend = hyprland_socket()
			.and_then(Hyprland::detect)
			.map(Backend::Hyprland)
			.or_else(|| niri::Niri::detect().map(Backend::Niri))
			.or_else(|| kwin::KWin::detect().map(Backend::KWin))
			.or_else(|| umbriel::Umbriel::detect().map(Backend::Umbriel))?;
		Some(Self { backend })
	}

	/// A parked window stays on an ordinary workspace the user can switch to (niri), or
	/// minimized by Umbriel, so it may be on screen again without [`Hider::show`].
	pub fn parks_in_reach(&self) -> bool {
		matches!(self.backend, Backend::Niri(_) | Backend::Umbriel(_))
	}

	/// KWin's scripting interface is probed in the background and may be denied (Flatpak).
	pub fn available(&self) -> bool {
		match &self.backend {
			Backend::Hyprland(_) | Backend::Niri(_) | Backend::Umbriel(_) => true,
			Backend::KWin(kwin) => kwin.available(),
		}
	}

	/// Moves this process's windows out of sight without focusing the hidden workspace.
	pub fn hide(&self) {
		match &self.backend {
			Backend::Hyprland(hyprland) => hyprland.hide(),
			Backend::KWin(kwin) => kwin.set(kwin::State::Hidden),
			Backend::Niri(niri) => niri.hide(),
			Backend::Umbriel(umbriel) => umbriel.hide(),
		}
	}

	/// Tray Minimize; returns whether the window also left the taskbar. Hyprland has no
	/// minimize, so it parks the window instead.
	pub fn minimize(&self) -> bool {
		match &self.backend {
			Backend::Hyprland(_) | Backend::Niri(_) | Backend::Umbriel(_) => {
				self.hide();
				true
			}
			Backend::KWin(kwin) => {
				kwin.set(kwin::State::Minimized);
				false
			}
		}
	}

	/// Brings this process's windows on screen. A parked window moves to the workspace the
	/// user is looking at; any other window is focused where the user put it, which opens its
	/// special workspace. This is a direct tray or UI action, so a queued batch must not evict
	/// it for a conditional restore.
	pub fn show(&self) {
		match &self.backend {
			Backend::Hyprland(hyprland) => hyprland.show(),
			Backend::KWin(kwin) => kwin.set(kwin::State::Shown),
			Backend::Niri(niri) => niri.show(),
			Backend::Umbriel(umbriel) => umbriel.show(),
		}
	}

	/// Like [`Self::show`], but drops the request when `valid` no longer holds. Notification
	/// restore uses this so a dismissed click cannot raise the window later.
	pub fn show_when(&self, valid: Valid) {
		match &self.backend {
			Backend::Hyprland(hyprland) => hyprland.show_when(valid),
			Backend::KWin(kwin) => kwin.set_when_scoped(kwin::State::Shown, valid),
			Backend::Niri(niri) => niri.show_when(valid),
			Backend::Umbriel(umbriel) => umbriel.show_when(valid),
		}
	}

	/// Brings back only windows this process parked, without focusing them. On Hyprland a
	/// window the user placed elsewhere stays where it is.
	pub fn unpark(&self) {
		match &self.backend {
			Backend::Hyprland(hyprland) => hyprland.unpark(),
			Backend::KWin(kwin) => kwin.set(kwin::State::Shown),
			Backend::Niri(niri) => niri.show(),
			Backend::Umbriel(umbriel) => umbriel.show(),
		}
	}
}

/// Whether a window of this process sits on [`WORKSPACE`]. `None` means the request was
/// cancelled before the query could dispatch.
#[cfg(target_os = "linux")]
fn parked(
	socket: &std::path::Path,
	valid: &Valid,
) -> Result<Option<bool>, Box<dyn std::error::Error>> {
	let mut queried = false;
	if !valid() {
		return Ok(None);
	}
	let clients = request(socket, "j/clients", None, &mut queried)?;
	if !valid() {
		return Ok(None);
	}
	parked_in(&clients, std::process::id()).map(Some)
}

/// Whether `clients`, Hyprland's `j/clients` reply, has a window of `pid` on [`WORKSPACE`].
#[cfg(target_os = "linux")]
fn parked_in(clients: &[u8], pid: u32) -> Result<bool, Box<dyn std::error::Error>> {
	let clients: Vec<serde_json::Value> = serde_json::from_slice(clients)?;
	Ok(clients.iter().any(|client| {
		client.get("pid").and_then(serde_json::Value::as_u64) == Some(u64::from(pid))
			&& client
				.pointer("/workspace/name")
				.and_then(serde_json::Value::as_str)
				== Some(WORKSPACE)
	}))
}

/// Focuses this process's window on its own workspace, switching to it or opening it.
#[cfg(target_os = "linux")]
fn focus_window(
	socket: &std::path::Path,
	valid: &Valid,
	sent: &mut bool,
) -> Result<Restored, Box<dyn std::error::Error>> {
	let pid = std::process::id();
	for command in [
		format!("dispatch focuswindow pid:{pid}"),
		format!("dispatch hl.dsp.focus({{ window = \"pid:{pid}\" }})"),
	] {
		let reply = request(socket, &command, Some(valid), sent)?;
		if !valid() {
			return Ok(Restored::Cancelled);
		}
		if reply.trim_ascii() == b"ok" {
			return Ok(Restored::Done);
		}
	}
	Err("Hyprland rejected window focus".into())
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
fn worker(receive: std::sync::mpsc::Receiver<HyprRequest>, socket: std::path::PathBuf) {
	while let Ok(first) = receive.recv() {
		let mut batch = request_batch(
			std::iter::once(first).chain(receive.try_iter()),
			HyprRequest::valid,
			HyprRequest::unconditional,
		);
		while let Some(request) = take_newest_valid(&mut batch, HyprRequest::valid) {
			match request {
				HyprRequest::Hide => {
					if let Err(error) = park(&socket) {
						eprintln!("Hyprland window hiding failed: {error}");
					}
					break;
				}
				HyprRequest::Show {
					valid,
					unconditional,
				} => match restore(&socket, &valid, false) {
					Ok(Restored::Done) => break,
					Ok(Restored::Cancelled) => continue,
					Ok(Restored::Failed(error)) => {
						eprintln!("Hyprland window hiding failed: {error}");
						if unconditional {
							break;
						}
						continue;
					}
					Err(error) => {
						eprintln!("Hyprland window hiding failed: {error}");
						break;
					}
				},
				HyprRequest::Unpark { valid } => match restore(&socket, &valid, true) {
					Ok(Restored::Done) => break,
					Ok(Restored::Cancelled) => continue,
					Ok(Restored::Failed(error)) => {
						eprintln!("Hyprland window hiding failed: {error}");
						continue;
					}
					Err(error) => {
						eprintln!("Hyprland window hiding failed: {error}");
						break;
					}
				},
			}
		}
	}
}

#[cfg(target_os = "linux")]
fn allowed(valid: Option<&Valid>) -> bool {
	valid.is_none_or(|valid| valid())
}

#[cfg(target_os = "linux")]
fn park(socket: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
	let mut sent = false;
	move_window(socket, WORKSPACE, Some(WORKSPACE), false, &mut sent, None)?;
	Ok(())
}

/// Shows this process's windows. A parked window moves to the workspace the user is looking
/// at, following it so it gains focus; `untouched` instead leaves a window the user placed
/// elsewhere exactly where it is and focuses it there.
#[cfg(target_os = "linux")]
fn restore(
	socket: &std::path::Path,
	valid: &Valid,
	untouched: bool,
) -> Result<Restored, Box<dyn std::error::Error>> {
	let mut sent = false;
	let result = (|| -> Result<Restored, Box<dyn std::error::Error>> {
		match parked(socket, valid) {
			Ok(None) => return Ok(Restored::Cancelled),
			Ok(Some(true)) => {}
			Ok(Some(false)) if untouched => return Ok(Restored::Done),
			Ok(Some(false)) => return focus_window(socket, valid, &mut sent),
			// Without a client list the window cannot be classified; moving it to the active
			// workspace is how Hyprland's own front ends recover.
			Err(_) => {}
		}
		let mut queried = false;
		let active = request(socket, "j/activeworkspace", None, &mut queried)?;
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
		if !valid() {
			return Ok(Restored::Cancelled);
		}
		move_window(
			socket,
			workspace,
			id.as_deref(),
			!untouched,
			&mut sent,
			Some(valid),
		)
	})();
	match result {
		Ok(restored) => Ok(restored),
		Err(error) if sent => Err(error),
		Err(_) if !valid() => Ok(Restored::Cancelled),
		Err(error) => Ok(Restored::Failed(error.to_string())),
	}
}

#[cfg(target_os = "linux")]
fn move_window(
	socket: &std::path::Path,
	workspace: &str,
	legacy_workspace: Option<&str>,
	follow: bool,
	sent: &mut bool,
	valid: Option<&Valid>,
) -> Result<Restored, Box<dyn std::error::Error>> {
	if workspace.is_empty() || workspace.len() > 1024 || workspace.chars().any(char::is_control) {
		return Err("invalid workspace address".into());
	}
	// Workspace names are data, never Lua source. Control characters are rejected above.
	let pid = std::process::id();
	let native_workspace = legacy_workspace.unwrap_or(workspace);
	if !allowed(valid) {
		return Ok(Restored::Cancelled);
	}
	// A direct show follows the window so it gains focus and the UI can reconcile tray state.
	let dispatch = if follow {
		"movetoworkspace"
	} else {
		"movetoworkspacesilent"
	};
	let reply = request(
		socket,
		&format!("dispatch {dispatch} {native_workspace},pid:{pid}"),
		valid,
		sent,
	)?;
	if reply.trim_ascii() == b"ok" {
		return Ok(Restored::Done);
	}
	if !allowed(valid) {
		return Ok(Restored::Cancelled);
	}
	let quoted = workspace.replace('\\', "\\\\").replace('"', "\\\"");
	let command = format!(
		"dispatch hl.dsp.window.move({{ window = \"pid:{pid}\", workspace = \"{quoted}\", follow = {follow} }})"
	);
	let reply = request(socket, &command, valid, sent)?;
	if reply.trim_ascii() == b"ok" {
		return Ok(Restored::Done);
	}
	if !allowed(valid) {
		return Ok(Restored::Cancelled);
	}
	Err("Hyprland rejected window move".into())
}

#[cfg(target_os = "linux")]
fn request(
	socket: &std::path::Path,
	command: &str,
	valid: Option<&Valid>,
	sent: &mut bool,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
	use std::io::{Read, Write};
	let mut stream = std::os::unix::net::UnixStream::connect(socket)?;
	stream.set_read_timeout(Some(TIMEOUT))?;
	stream.set_write_timeout(Some(TIMEOUT))?;
	// Last locally cancellable point: a dismissal during socket setup must not dispatch.
	if !allowed(valid) {
		return Ok(Vec::new());
	}
	// From here the request may reach the compositor, so an error is no longer known-unsent.
	*sent = true;
	stream.write_all(command.as_bytes())?;
	stream.flush()?;
	let mut reply = Vec::with_capacity(256);
	stream.take(64 * 1024).read_to_end(&mut reply)?;
	Ok(reply)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
	use super::*;
	use std::io::{ErrorKind, Read, Write};
	use std::os::unix::net::UnixListener;

	fn always() -> Valid {
		Arc::new(|| true)
	}

	#[test]
	fn only_a_window_on_the_tray_workspace_counts_as_parked() {
		let clients = |pid: u32, workspace: &str| {
			format!(
				r#"[{{"pid":1,"workspace":{{"name":"{WORKSPACE}"}}}},{{"pid":{pid},"workspace":{{"id":-98,"name":"{workspace}"}}}}]"#
			)
		};
		assert!(parked_in(clients(7, WORKSPACE).as_bytes(), 7).unwrap());
		assert!(!parked_in(clients(7, "special:discord").as_bytes(), 7).unwrap());
		assert!(!parked_in(clients(7, "3").as_bytes(), 7).unwrap());
		assert!(!parked_in(b"[]", 7).unwrap());
		assert!(parked_in(b"not json", 7).is_err());
	}

	#[test]
	fn focus_falls_back_to_lua_dispatch() {
		for (index, reject) in [false, true].into_iter().enumerate() {
			let pid = std::process::id();
			let path = std::env::temp_dir().join(format!("serein-focus-{pid}-{index}.sock"));
			let listener = UnixListener::bind(&path).unwrap();
			let server = std::thread::spawn(move || {
				let mut commands = vec![format!("dispatch focuswindow pid:{pid}")];
				if reject {
					commands.push(format!(
						"dispatch hl.dsp.focus({{ window = \"pid:{pid}\" }})"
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
			let mut sent = false;
			let result = focus_window(&path, &always(), &mut sent);
			server.join().unwrap();
			std::fs::remove_file(path).unwrap();
			result.unwrap();
		}
	}

	/// A dismissed click must not focus the window, either by dispatch or by a move.
	#[test]
	fn invalid_restore_sends_no_focus() {
		let path = std::env::temp_dir().join(format!("serein-nofocus-{}.sock", std::process::id()));
		let _ = std::fs::remove_file(&path);
		let listener = UnixListener::bind(&path).unwrap();
		listener.set_nonblocking(true).unwrap();
		let invalid: Valid = Arc::new(|| false);
		let mut sent = false;
		let result = focus_window(&path, &invalid, &mut sent);
		std::fs::remove_file(&path).unwrap();
		assert_eq!(result.unwrap(), Restored::Cancelled);
		assert!(!sent, "the click was dismissed before any dispatch");
	}

	#[test]
	fn native_move_uses_id_and_lua_fallback_keeps_address() {
		for (index, (workspace, legacy, reject, follow)) in [
			(WORKSPACE, Some(WORKSPACE), false, false),
			("0xabc", Some("3"), false, false),
			("0xabc", Some("3"), true, false),
			("3", None, false, false),
			("0xabc", Some("3"), false, true),
		]
		.into_iter()
		.enumerate()
		{
			let pid = std::process::id();
			let path = std::env::temp_dir().join(format!("serein-move-{pid}-{index}.sock"));
			let listener = UnixListener::bind(&path).unwrap();
			let server = std::thread::spawn(move || {
				let dispatch = if follow {
					"movetoworkspace"
				} else {
					"movetoworkspacesilent"
				};
				let mut commands = vec![format!(
					"dispatch {dispatch} {},pid:{pid}",
					legacy.unwrap_or(workspace)
				)];
				if reject {
					commands.push(format!(
						"dispatch hl.dsp.window.move({{ window = \"pid:{pid}\", workspace = \"{workspace}\", follow = {follow} }})"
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
			let mut sent = false;
			let result = move_window(&path, workspace, legacy, follow, &mut sent, Some(&always()));
			server.join().unwrap();
			std::fs::remove_file(path).unwrap();
			result.unwrap();
		}
	}

	/// A dismissal before the move must not connect, let alone dispatch a window move.
	#[test]
	fn invalid_restore_sends_no_dispatch() {
		let path = std::env::temp_dir().join(format!("serein-invalid-{}.sock", std::process::id()));
		let _ = std::fs::remove_file(&path);
		let listener = UnixListener::bind(&path).unwrap();
		listener.set_nonblocking(true).unwrap();
		let invalid: Valid = Arc::new(|| false);
		let mut sent = false;
		move_window(
			&path,
			WORKSPACE,
			Some(WORKSPACE),
			false,
			&mut sent,
			Some(&invalid),
		)
		.unwrap();
		assert!(matches!(
			listener.accept(),
			Err(error) if error.kind() == ErrorKind::WouldBlock
		));
		std::fs::remove_file(path).unwrap();
	}

	/// A dismissal during socket setup must not write the stale Hyprland dispatch.
	#[test]
	fn an_invalidated_dispatch_is_not_written_after_connecting() {
		let path =
			std::env::temp_dir().join(format!("serein-hyprland-{}.sock", std::process::id()));
		let _ = std::fs::remove_file(&path);
		let listener = UnixListener::bind(&path).unwrap();
		let invalid: Valid = Arc::new(|| false);
		let mut sent = false;
		let reply = request(
			&path,
			"dispatch movetoworkspacesilent 1,pid:1",
			Some(&invalid),
			&mut sent,
		)
		.unwrap();
		assert!(reply.is_empty(), "the invalidated dispatch was not written");
		drop(listener);
		std::fs::remove_file(path).unwrap();
	}

	/// A restore that is cancelled before it changes anything must not have displaced the
	/// earlier tray hide.
	#[test]
	fn a_cancelled_restore_leaves_the_earlier_hide_queued() {
		let mut batch = request_batch(
			vec![("hide", true), ("show", true)].into_iter(),
			|(_, valid)| *valid,
			|(name, _)| *name == "hide",
		);
		let selected = take_newest_valid(&mut batch, |(_, valid)| *valid);
		assert_eq!(selected.map(|(name, _)| name), Some("show"));
		// The show was cancelled before touching the window, so the hide is still available.
		let fallback = take_newest_valid(&mut batch, |(_, valid)| *valid);
		assert_eq!(fallback.map(|(name, _)| name), Some("hide"));
	}

	/// A full batch must evict a conditional restore, not the unconditional tray Hide.
	#[test]
	fn a_full_batch_evicts_a_restore_before_the_tray_hide() {
		let batch = request_batch(
			std::iter::once(("hide", true)).chain((0..8).map(|_| ("restore", true))),
			|(_, valid)| *valid,
			|(name, _)| *name == "hide",
		);
		assert_eq!(batch.len(), 8);
		assert!(
			batch.iter().any(|(name, _)| *name == "hide"),
			"the unconditional hide stays queued: {batch:?}"
		);
	}
}
