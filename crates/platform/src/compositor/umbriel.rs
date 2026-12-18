//! Umbriel hiding through its IPC socket. Umbriel only minimizes floating windows that are not
//! pinned or in a scratchpad, so a tiled Serein window cannot leave the screen that way. Its
//! scratchpad admits tiled windows however, and hiding the pad leaves them out of sight.
//! `window-focus` summons a parked window again, and restoring it returns it to its workspace.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const TIMEOUT: std::time::Duration = std::time::Duration::from_millis(500);
/// Umbriel replies with one JSON line; window listings stay far below this.
const REPLY_LIMIT: u64 = 4 * 1024 * 1024;
const LISTING_LIMIT: usize = 256;
const OWN_LIMIT: usize = 16;
/// The scratchpad Umbriel provides when the user defines no named ones.
const IMPLICIT_SCRATCHPAD: &str = "default";

/// Hide and show requests go to one worker in order, so a Show can never be overtaken by an
/// earlier Hide. Clones share the worker.
#[derive(Clone, Debug)]
pub struct Umbriel(std::sync::mpsc::Sender<Request>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Request {
	Hide,
	Show,
}

impl Umbriel {
	pub fn detect() -> Option<Self> {
		let socket = std::env::var_os("UMBRIEL_SOCKET")
			.filter(|value| !value.is_empty())
			.map(PathBuf::from)
			.or_else(|| {
				let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
				let display = std::env::var_os("WAYLAND_DISPLAY")?;
				if runtime.is_empty() || display.is_empty() {
					return None;
				}
				Some(
					PathBuf::from(runtime)
						.join(format!("umbriel-{}.sock", display.to_string_lossy())),
				)
			})?;
		if socket.as_os_str().len() > 100 || !socket.exists() {
			return None;
		}
		let (send, receive) = std::sync::mpsc::channel();
		// Local socket traffic stays off the render thread; a stalled compositor must not stall the UI.
		let spawned = std::thread::Builder::new()
			.name("umbriel-hider".into())
			.spawn(move || {
				while let Ok(first) = receive.recv() {
					let result = match latest(first, &receive) {
						Request::Hide => park(&socket, std::process::id()),
						Request::Show => restore(&socket, std::process::id()),
					};
					if let Err(error) = result {
						eprintln!("umbriel window hiding failed: {error}");
					}
				}
			})
			.is_ok();
		if spawned { Some(Self(send)) } else { None }
	}

	/// Parks this process's windows: floats minimize natively, everything else moves into a
	/// scratchpad that is then hidden.
	pub fn hide(&self) {
		let _ = self.0.send(Request::Hide);
	}

	/// Brings this process's windows back: focusing unminimizes and reveals a hidden pad, and a
	/// parked window is then restored to the workspace it was parked from.
	pub fn show(&self) {
		let _ = self.0.send(Request::Show);
	}
}

/// Requests that queued up while the worker was busy collapse to the newest one: only the
/// final hidden or shown state matters.
fn latest(first: Request, queue: &std::sync::mpsc::Receiver<Request>) -> Request {
	queue.try_iter().last().unwrap_or(first)
}

#[derive(Clone, Debug)]
struct OwnWindow {
	id: String,
	floating: bool,
	minimizable: bool,
	minimized: bool,
	scratchpad: String,
	visible: bool,
	active: bool,
}

fn park(socket: &Path, pid: u32) -> Result<()> {
	let listed = windows(socket)?;
	let own = own_windows(&listed, pid);
	if own.is_empty() {
		return Err("umbriel reported no window for this process".into());
	}
	let pad = scratchpad_name(socket, &listed)?;
	let mut leaving = Vec::new();
	for window in &own {
		if !window.scratchpad.is_empty() || window.minimized {
			continue;
		}
		if window.floating && window.minimizable {
			let minimized = act(
				socket,
				json!({ "cmd": "action", "action": "window-minimize", "window": window.id }),
			)
			.is_ok()
				&& windows(socket)?.iter().any(|entry| {
					entry["id"].as_str() == Some(window.id.as_str())
						&& entry["minimized"].as_bool() == Some(true)
				});
			if minimized {
				continue;
			}
		}
		leaving.push(window.clone());
	}
	for window in &leaving {
		if !window.active {
			act(
				socket,
				json!({ "cmd": "action", "action": "window-focus", "window": window.id }),
			)?;
		}
		// Moving to a scratchpad acts on the workspace's focused window, which that focus set.
		act(
			socket,
			json!({ "cmd": "action", "action": "window-move-to-scratchpad", "scratchpad": pad }),
		)?;
	}
	// A pad shows a window admitted while it was visible; hide it so nothing stays on screen.
	// A pad holding the user's own windows is left alone.
	let listed = windows(socket)?;
	if listed
		.iter()
		.any(|entry| entry_visible_serein(entry, pid, &pad))
	{
		act(
			socket,
			json!({ "cmd": "action", "action": "scratchpad-toggle", "scratchpad": pad }),
		)?;
	}
	verify_hidden(socket, pid)
}

fn entry_visible_serein(entry: &Value, pid: u32, pad: &str) -> bool {
	entry["pid"].as_i64() == Some(i64::from(pid))
		&& entry["scratchpad"].as_str() == Some(pad)
		&& entry["visible"].as_bool() == Some(true)
}

fn verify_hidden(socket: &Path, pid: u32) -> Result<()> {
	let own = own_windows(&windows(socket)?, pid);
	let still = own.iter().filter(|window| window.visible).count();
	if still > 0 {
		return Err(format!("umbriel left {still} Serein window(s) on screen").into());
	}
	Ok(())
}

fn restore(socket: &Path, pid: u32) -> Result<()> {
	let own = own_windows(&windows(socket)?, pid);
	if own.is_empty() {
		return Err("umbriel reported no window for this process".into());
	}
	for window in &own {
		act(
			socket,
			json!({ "cmd": "action", "action": "window-focus", "window": window.id }),
		)?;
	}
	// Focusing a parked window reveals its pad but leaves it there; hand it back to its workspace.
	let own = own_windows(&windows(socket)?, pid);
	let mut pads: Vec<String> = Vec::new();
	for window in &own {
		if !window.scratchpad.is_empty() && !pads.iter().any(|pad| pad == &window.scratchpad) {
			pads.push(window.scratchpad.clone());
		}
	}
	for pad in &pads {
		act(
			socket,
			json!({ "cmd": "action", "action": "window-restore-from-scratchpad", "scratchpad": pad }),
		)?;
	}
	Ok(())
}

/// This process's placement roots: dialogs ride with their parent, so moving the root moves them.
fn own_windows(listed: &[Value], pid: u32) -> Vec<OwnWindow> {
	let parse = |entry: &Value| {
		let text = |key: &str| entry[key].as_str().unwrap_or_default().to_owned();
		let flag = |key: &str| entry[key].as_bool() == Some(true);
		OwnWindow {
			id: text("id"),
			floating: flag("floating"),
			minimizable: flag("minimizable"),
			minimized: flag("minimized"),
			scratchpad: text("scratchpad"),
			visible: flag("visible"),
			active: flag("active"),
		}
	};
	let parsed: Vec<(String, OwnWindow)> = listed
		.iter()
		.filter(|entry| entry["pid"].as_i64() == Some(i64::from(pid)))
		.map(|entry| {
			(
				entry["parent"].as_str().unwrap_or_default().to_owned(),
				parse(entry),
			)
		})
		.filter(|(_, window)| !window.id.is_empty())
		.collect();
	let roots: Vec<OwnWindow> = parsed
		.iter()
		.filter(|(parent, _)| parent.is_empty())
		.map(|(_, window)| window.clone())
		.take(OWN_LIMIT)
		.collect();
	if !roots.is_empty() {
		return roots;
	}
	parsed
		.into_iter()
		.map(|(_, window)| window)
		.take(OWN_LIMIT)
		.collect()
}

/// A scratchpad Serein may park in: any one already holding Serein where the pad as a whole is
/// hidden, else a configured one, else the implicit pad Umbriel guarantees only while the user
/// defines none.
fn scratchpad_name(socket: &Path, listed: &[Value]) -> Result<String> {
	let mut pads: Vec<String> = Vec::new();
	for entry in listed.iter().take(LISTING_LIMIT) {
		if let Some(name) = entry["scratchpad"].as_str().filter(|name| valid_pad(name))
			&& !pads.iter().any(|pad| pad == name)
		{
			pads.push(name.to_owned());
		}
	}
	for pad in &pads {
		let members: Vec<&Value> = listed
			.iter()
			.take(LISTING_LIMIT)
			.filter(|entry| entry["scratchpad"].as_str() == Some(pad.as_str()))
			.collect();
		if !members.is_empty()
			&& members
				.iter()
				.all(|entry| entry["visible"].as_bool() != Some(true))
		{
			return Ok(pad.clone());
		}
	}
	if let Ok(dump) = request(socket, &json!({ "cmd": "config-dump" })) {
		for layer in ["effective", "base"] {
			if let Some(names) = dump[layer]["scratchpad"].as_array() {
				for entry in names.iter().take(LISTING_LIMIT) {
					if let Some(name) = entry["name"].as_str().filter(|name| valid_pad(name)) {
						return Ok(name.to_owned());
					}
				}
			}
		}
	}
	Ok(IMPLICIT_SCRATCHPAD.to_owned())
}

fn valid_pad(name: &str) -> bool {
	!name.is_empty() && name.len() <= 128 && !name.chars().any(char::is_control)
}

fn windows(socket: &Path) -> Result<Vec<Value>> {
	match request(socket, &json!({ "cmd": "windows" }))? {
		Value::Array(items) => Ok(items.into_iter().take(LISTING_LIMIT).collect()),
		_ => Err("malformed umbriel windows reply".into()),
	}
}

fn act(socket: &Path, action: Value) -> Result<()> {
	request(socket, &action).map(drop)
}

fn request(socket: &Path, request: &Value) -> Result<Value> {
	let mut stream = UnixStream::connect(socket)?;
	stream.set_read_timeout(Some(TIMEOUT))?;
	stream.set_write_timeout(Some(TIMEOUT))?;
	stream.write_all(format!("{request}\n").as_bytes())?;
	stream.flush()?;
	let mut line = String::new();
	BufReader::new(stream.take(REPLY_LIMIT)).read_line(&mut line)?;
	let reply: Value = serde_json::from_str(&line)?;
	if let Some(error) = reply.get("err").and_then(Value::as_str) {
		return Err(format!("umbriel refused the request: {error}").into());
	}
	reply
		.get("ok")
		.cloned()
		.ok_or_else(|| "malformed umbriel reply".into())
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::os::unix::net::UnixListener;

	/// Serves one reply per connection and returns the requests umbriel would have received.
	fn serve(name: &str, replies: Vec<Value>) -> (PathBuf, std::thread::JoinHandle<Vec<Value>>) {
		let path =
			std::env::temp_dir().join(format!("serein-umbriel-{}-{name}.sock", std::process::id()));
		let _ = std::fs::remove_file(&path);
		let listener = UnixListener::bind(&path).unwrap();
		let server = std::thread::spawn(move || {
			let mut received = Vec::new();
			for reply in replies {
				let (stream, _) = listener.accept().unwrap();
				let mut line = String::new();
				BufReader::new(&stream).read_line(&mut line).unwrap();
				received.push(serde_json::from_str(&line).unwrap());
				(&stream)
					.write_all(format!("{reply}\n").as_bytes())
					.unwrap();
			}
			received
		});
		(path, server)
	}

	fn window(
		id: &str,
		floating: bool,
		minimizable: bool,
		minimized: bool,
		pad: &str,
		visible: bool,
	) -> Value {
		json!({
			"id": id, "pid": 42, "parent": "", "floating": floating, "output": "DP-1",
			"minimizable": minimizable, "minimized": minimized,
			"scratchpad": pad, "visible": visible, "active": false,
		})
	}

	#[test]
	fn tiled_park_focuses_then_moves_to_the_implicit_scratchpad() {
		let ok = json!({ "ok": null });
		let parked = window("w1", false, false, false, "default", false);
		let (path, server) = serve(
			"park-tiled",
			vec![
				json!({ "ok": [window("w1", false, false, false, "", true)] }),
				json!({ "ok": { "effective": {} } }),
				ok.clone(),
				ok.clone(),
				json!({ "ok": [parked.clone()] }),
				json!({ "ok": [parked] }),
			],
		);
		park(&path, 42).unwrap();
		let received = server.join().unwrap();
		std::fs::remove_file(path).unwrap();
		assert_eq!(
			received[2],
			json!({ "cmd": "action", "action": "window-focus", "window": "w1" })
		);
		assert_eq!(
			received[3],
			json!({ "cmd": "action", "action": "window-move-to-scratchpad", "scratchpad": "default" })
		);
	}

	#[test]
	fn floating_minimizable_window_minimizes_instead_of_the_scratchpad() {
		let ok = json!({ "ok": null });
		let minimized = window("w1", true, true, true, "", false);
		let (path, server) = serve(
			"park-floating",
			vec![
				json!({ "ok": [window("w1", true, true, false, "", true)] }),
				json!({ "ok": { "effective": {} } }),
				ok,
				json!({ "ok": [minimized.clone()] }),
				json!({ "ok": [minimized.clone()] }),
				json!({ "ok": [minimized] }),
			],
		);
		park(&path, 42).unwrap();
		let received = server.join().unwrap();
		std::fs::remove_file(path).unwrap();
		assert_eq!(
			received[2],
			json!({ "cmd": "action", "action": "window-minimize", "window": "w1" })
		);
	}

	#[test]
	fn restore_focuses_then_returns_the_window_to_its_workspace() {
		let ok = json!({ "ok": null });
		let (path, server) = serve(
			"restore",
			vec![
				json!({ "ok": [window("w1", false, false, false, "default", false)] }),
				ok.clone(),
				json!({ "ok": [window("w1", false, false, false, "default", true)] }),
				ok,
			],
		);
		restore(&path, 42).unwrap();
		let received = server.join().unwrap();
		std::fs::remove_file(path).unwrap();
		assert_eq!(
			received[1],
			json!({ "cmd": "action", "action": "window-focus", "window": "w1" })
		);
		assert_eq!(
			received[3],
			json!({ "cmd": "action", "action": "window-restore-from-scratchpad", "scratchpad": "default" })
		);
	}

	#[test]
	fn park_uses_the_configured_named_scratchpad() {
		let ok = json!({ "ok": null });
		let parked = window("w1", false, false, false, "terminals", false);
		let (path, server) = serve(
			"park-named",
			vec![
				json!({ "ok": [window("w1", false, false, false, "", true)] }),
				json!({ "ok": { "effective": { "scratchpad": [{ "name": "terminals" }] } } }),
				ok.clone(),
				ok.clone(),
				json!({ "ok": [parked.clone()] }),
				json!({ "ok": [parked] }),
			],
		);
		park(&path, 42).unwrap();
		let received = server.join().unwrap();
		std::fs::remove_file(path).unwrap();
		assert_eq!(
			received[3],
			json!({ "cmd": "action", "action": "window-move-to-scratchpad", "scratchpad": "terminals" })
		);
	}

	#[test]
	fn park_hides_a_scratchpad_left_visible_by_admission() {
		let ok = json!({ "ok": null });
		let shown = window("w1", false, false, false, "default", true);
		let hidden = window("w1", false, false, false, "default", false);
		let (path, server) = serve(
			"park-visible-pad",
			vec![
				json!({ "ok": [window("w1", false, false, false, "", true)] }),
				json!({ "ok": { "effective": {} } }),
				ok.clone(),
				ok.clone(),
				json!({ "ok": [shown] }),
				ok,
				json!({ "ok": [hidden] }),
			],
		);
		park(&path, 42).unwrap();
		let received = server.join().unwrap();
		std::fs::remove_file(path).unwrap();
		assert_eq!(
			received[5],
			json!({ "cmd": "action", "action": "scratchpad-toggle", "scratchpad": "default" })
		);
	}

	#[test]
	fn refused_scratchpad_move_is_an_error() {
		let (path, server) = serve(
			"refused",
			vec![
				json!({ "ok": [window("w1", false, false, false, "", true)] }),
				json!({ "ok": { "effective": {} } }),
				ok_focus(),
				json!({ "err": "unknown scratchpad: default" }),
			],
		);
		assert!(park(&path, 42).is_err());
		server.join().unwrap();
		std::fs::remove_file(path).unwrap();
	}

	fn ok_focus() -> Value {
		json!({ "ok": null })
	}
}
