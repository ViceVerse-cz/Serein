//! Umbriel hiding through its IPC socket. Umbriel minimizes only floating windows that are not
//! pinned or in a scratchpad, so a tiled Serein window cannot leave the screen that way.
//! `window-toggle-floating` accepts a window id, so a tiled window is floated by id and then
//! minimized by id; showing it focuses it (which unminimizes) and tiles it again. A Serein window
//! already visible in a scratchpad is hidden with that pad, provided no other application's
//! window is showing there.

use serde_json::{Value, json};
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const TIMEOUT: std::time::Duration = std::time::Duration::from_millis(500);
/// Umbriel replies with one JSON line; window listings stay far below this.
const REPLY_LIMIT: u64 = 4 * 1024 * 1024;
const LISTING_LIMIT: usize = 256;
const OWN_LIMIT: usize = 16;

/// The outcome of one park, published with its request sequence so a stale completion can
/// never be consumed against a newer hide.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HideResult {
	Hidden,
	/// The window was confirmed still on screen after the park.
	StillVisible,
	/// The park could not be verified; the window may already be hidden.
	Unknown,
}

/// Hide, show and retile requests collapse into one pending slot, so at most the newest
/// request is ever retained and queueing from the render thread never blocks. Clones share
/// the slot. Each request carries a sequence; queueing a newer one supersedes older ones.
#[derive(Clone, Debug)]
pub struct Umbriel {
	pending: Arc<Pending>,
	outcome: Arc<Mutex<Option<(u64, HideResult)>>>,
}

#[derive(Debug, Default)]
struct Pending {
	/// Newest request and its sequence, moved together so callers can never interleave
	/// an older sequence into the slot after a newer one.
	request: Mutex<(u64, Option<Request>)>,
	ready: Condvar,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Request {
	Hide,
	Show,
	RestoreTiling,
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
		let pending = Arc::new(Pending::default());
		let outcome = Arc::new(Mutex::new(None));
		let worker_pending = Arc::clone(&pending);
		let worker_outcome = Arc::clone(&outcome);
		// Local socket traffic stays off the render thread; a stalled compositor must not stall the UI.
		let spawned = std::thread::Builder::new()
			.name("umbriel-hider".into())
			.spawn(move || {
				let mut floated: HashSet<String> = HashSet::new();
				while let Some((sequence, request)) = worker_pending.take() {
					match request {
						Request::Hide => {
							let result = match park(&socket, std::process::id(), &mut floated) {
								Ok(result) => result,
								Err(error) => {
									eprintln!("umbriel window hiding failed: {error}");
									// A park that failed partway may already have minimized the
									// window; only a recheck can call it confirmed-visible.
									match any_visible(&socket, std::process::id()) {
										Ok(false) => HideResult::Hidden,
										Ok(true) => HideResult::StillVisible,
										Err(_) => HideResult::Unknown,
									}
								}
							};
							// A newer request superseded this hide while it ran; its outcome
							// belongs to a window state that no longer exists.
							if worker_pending.current() == sequence {
								*worker_outcome.lock().unwrap() = Some((sequence, result));
							}
						}
						Request::Show => {
							if let Err(error) = restore(&socket, std::process::id(), &mut floated) {
								eprintln!("umbriel window showing failed: {error}");
							}
						}
						Request::RestoreTiling => {
							if let Err(error) =
								retile_floated(&socket, std::process::id(), &mut floated)
							{
								eprintln!("umbriel window retiling failed: {error}");
							}
						}
					}
				}
			})
			.is_ok();
		if spawned {
			Some(Self { pending, outcome })
		} else {
			None
		}
	}

	/// Parks this process's windows: floats minimize natively, tiled windows are floated first.
	/// Returns the sequence identifying this park's outcome.
	pub fn hide(&self) -> u64 {
		self.pending.set(Request::Hide)
	}

	/// Brings this process's windows back, tiling again any window floated only to park it.
	pub fn show(&self) {
		self.pending.set(Request::Show);
	}

	/// Tiles again windows floated only to park them, for a window the user brought back
	/// without tray Show. Windows still out of sight keep their floated record.
	pub fn restore_tiling(&self) {
		self.pending.set(Request::RestoreTiling);
	}

	/// Whether a newer request superseded the park with this sequence before its outcome
	/// was published, so the outcome will never arrive.
	pub fn park_superseded(&self, sequence: u64) -> bool {
		sequence != 0
			&& self.pending.current() > sequence
			&& self
				.outcome
				.lock()
				.unwrap()
				.is_none_or(|(published, _)| published != sequence)
	}

	/// The outcome of the park with this sequence, once published. A result left over from a
	/// superseded request is discarded rather than consumed.
	pub fn take_hide_result(&self, sequence: u64) -> Option<HideResult> {
		let mut outcome = self.outcome.lock().unwrap();
		match *outcome {
			Some((published, result)) if published == sequence => {
				*outcome = None;
				Some(result)
			}
			Some((published, _)) if published < sequence => None,
			_ => None,
		}
	}
}

impl Pending {
	fn set(&self, request: Request) -> u64 {
		let mut slot = self.request.lock().unwrap();
		slot.0 += 1;
		slot.1 = Some(request);
		let sequence = slot.0;
		drop(slot);
		self.ready.notify_one();
		sequence
	}

	/// The newest sequence queued so far; a running request publishes its outcome only while
	/// it is still the newest.
	fn current(&self) -> u64 {
		self.request.lock().unwrap().0
	}

	/// Blocks until a request is queued, then takes the newest one queued so far.
	fn take(&self) -> Option<(u64, Request)> {
		let mut slot = self.request.lock().unwrap();
		while slot.1.is_none() {
			slot = self.ready.wait(slot).unwrap();
		}
		Some((slot.0, slot.1.take().unwrap()))
	}
}

#[derive(Clone, Debug)]
struct OwnWindow {
	id: String,
	floating: bool,
	minimizable: bool,
	minimized: bool,
	scratchpad: String,
	visible: bool,
}

fn park(socket: &Path, pid: u32, floated: &mut HashSet<String>) -> Result<HideResult> {
	let listed = windows(socket)?;
	let own = own_windows(&listed, pid);
	if own.is_empty() {
		return Err("umbriel reported no window for this process".into());
	}
	let own_ids: HashSet<&str> = own.iter().map(|window| window.id.as_str()).collect();
	floated.retain(|id| own_ids.contains(id.as_str()));
	let mut just_floated: Vec<String> = Vec::new();
	for window in &own {
		if window.minimized || !window.scratchpad.is_empty() {
			continue;
		}
		if window.floating && window.minimizable {
			let _ = act(
				socket,
				json!({ "cmd": "action", "action": "window-minimize", "window": window.id }),
			);
			continue;
		}
		if window.floating {
			let _ = act(
				socket,
				json!({ "cmd": "action", "action": "window-minimize", "window": window.id }),
			);
			continue;
		}
		// Tiled: float by id so it can minimize. On a stacking workspace this is rejected, but
		// those windows already float and took the branches above.
		if act(
			socket,
			json!({ "cmd": "action", "action": "window-toggle-floating", "window": window.id }),
		)
		.is_ok()
		{
			floated.insert(window.id.clone());
			just_floated.push(window.id.clone());
			if let Err(error) = act(
				socket,
				json!({ "cmd": "action", "action": "window-minimize", "window": window.id }),
			) {
				// Minimizing is known to have failed: tile again now, before any further
				// fallible listing can strand the window as a float. If tiling back fails
				// too, the floated record below keeps ownership for the rollback pass.
				eprintln!("umbriel minimize after float failed: {error}");
				if act(
					socket,
					json!({ "cmd": "action", "action": "window-toggle-floating", "window": window.id }),
				)
				.is_ok()
				{
					floated.remove(&window.id);
					just_floated.retain(|id| id != &window.id);
				}
			}
		}
	}
	// A window floated above that did not minimize (pinned, fullscreen, moving) goes back to
	// tiling rather than staying a visible float the user never asked for.
	let listed = windows(socket)?;
	for id in &just_floated {
		let minimized = listed.iter().any(|entry| {
			entry["id"].as_str() == Some(id.as_str()) && entry["minimized"].as_bool() == Some(true)
		});
		if !minimized
			&& act(
				socket,
				json!({ "cmd": "action", "action": "window-toggle-floating", "window": id }),
			)
			.is_ok()
		{
			floated.remove(id);
		}
	}
	// A Serein window already showing in a scratchpad cannot minimize there. Hiding the pad
	// hides it too, but only when no other application's window is showing in that pad.
	let mut pads: Vec<String> = Vec::new();
	for entry in &listed {
		if entry["pid"].as_i64() == Some(i64::from(pid))
			&& entry["visible"].as_bool() == Some(true)
			&& let Some(pad) = entry["scratchpad"].as_str().filter(|pad| valid_pad(pad))
			&& !pads.iter().any(|known| known == pad)
		{
			pads.push(pad.to_owned());
		}
	}
	for pad in &pads {
		let foreign_visible = listed.iter().any(|entry| {
			entry["pid"].as_i64() != Some(i64::from(pid))
				&& entry["scratchpad"].as_str() == Some(pad.as_str())
				&& entry["visible"].as_bool() == Some(true)
		});
		// A listing cut at the limit may hide a foreign member past the cut; toggling
		// would hide it too, so only toggle a listing known to be complete.
		if !foreign_visible && listed.len() < LISTING_LIMIT {
			let _ = act(
				socket,
				json!({ "cmd": "action", "action": "scratchpad-toggle", "scratchpad": pad }),
			);
		}
	}
	match any_visible(socket, pid)? {
		true => Ok(HideResult::StillVisible),
		false => Ok(HideResult::Hidden),
	}
}

/// Whether any of this process's windows is on screen in a fresh listing.
fn any_visible(socket: &Path, pid: u32) -> Result<bool> {
	let own = own_windows(&windows(socket)?, pid);
	Ok(own.iter().any(|window| window.visible))
}

/// Tiles again windows floated only to park them. A window still out of sight keeps its
/// floated record for the next restore; a window the user tiled meanwhile is left alone.
fn retile_floated(socket: &Path, pid: u32, floated: &mut HashSet<String>) -> Result<()> {
	if floated.is_empty() {
		return Ok(());
	}
	// Recheck each window immediately before toggling: the floated set proves *we* floated
	// it to park, but only a fresh listing proves it is still that float, still visible,
	// and not one the user re-floated or retiled by hand in the meantime.
	let candidates: Vec<String> = floated.iter().cloned().collect();
	for id in &candidates {
		let own = own_windows(&windows(socket)?, pid);
		let Some(window) = own.iter().find(|window| &window.id == id) else {
			floated.remove(id);
			continue;
		};
		if !window.floating || !window.visible {
			continue;
		}
		act(
			socket,
			json!({ "cmd": "action", "action": "window-toggle-floating", "window": window.id }),
		)?;
		floated.remove(id);
	}
	Ok(())
}

fn restore(socket: &Path, pid: u32, floated: &mut HashSet<String>) -> Result<()> {
	let own = own_windows(&windows(socket)?, pid);
	if own.is_empty() {
		return Err("umbriel reported no window for this process".into());
	}
	let own_ids: HashSet<&str> = own.iter().map(|window| window.id.as_str()).collect();
	floated.retain(|id| own_ids.contains(id.as_str()));
	// One window failing must not strand the others: record the first failure and keep going.
	let mut failure: Option<String> = None;
	for window in &own {
		if let Err(error) = act(
			socket,
			json!({ "cmd": "action", "action": "window-focus", "window": window.id }),
		) {
			failure.get_or_insert_with(|| error.to_string());
			continue;
		}
		// Focusing unminimizes and summons a pad; a window floated only to park tiles again,
		// unless the user tiled or untiled it meanwhile.
		if floated.contains(&window.id) {
			match windows(socket) {
				Ok(listed) => {
					let still_floating = listed.iter().any(|entry| {
						entry["id"].as_str() == Some(window.id.as_str())
							&& entry["floating"].as_bool() == Some(true)
					});
					if still_floating {
						match act(
							socket,
							json!({ "cmd": "action", "action": "window-toggle-floating", "window": window.id }),
						) {
							Ok(()) => {
								floated.remove(&window.id);
							}
							Err(error) => {
								failure.get_or_insert_with(|| error.to_string());
							}
						}
					} else {
						floated.remove(&window.id);
					}
				}
				Err(error) => {
					failure.get_or_insert_with(|| error.to_string());
				}
			}
		}
	}
	match failure {
		Some(error) => Err(error.into()),
		None => Ok(()),
	}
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
		pid: i64,
		floating: bool,
		minimizable: bool,
		minimized: bool,
		pad: &str,
		visible: bool,
	) -> Value {
		json!({
			"id": id, "pid": pid, "parent": "", "floating": floating,
			"minimizable": minimizable, "minimized": minimized,
			"scratchpad": pad, "visible": visible,
		})
	}

	fn own(
		id: &str,
		floating: bool,
		minimizable: bool,
		minimized: bool,
		pad: &str,
		visible: bool,
	) -> Value {
		window(id, 42, floating, minimizable, minimized, pad, visible)
	}

	#[test]
	fn tiled_park_floats_then_minimizes_by_id() {
		let ok = json!({ "ok": null });
		let minimized = own("w1", true, true, true, "", false);
		let (path, server) = serve(
			"park-tiled",
			vec![
				json!({ "ok": [own("w1", false, false, false, "", true)] }),
				ok.clone(),
				ok,
				json!({ "ok": [minimized.clone()] }),
				json!({ "ok": [minimized] }),
			],
		);
		let mut floated = HashSet::new();
		assert_eq!(park(&path, 42, &mut floated).unwrap(), HideResult::Hidden);
		let received = server.join().unwrap();
		std::fs::remove_file(path).unwrap();
		assert_eq!(
			received[1],
			json!({ "cmd": "action", "action": "window-toggle-floating", "window": "w1" })
		);
		assert_eq!(
			received[2],
			json!({ "cmd": "action", "action": "window-minimize", "window": "w1" })
		);
		assert!(
			floated.contains("w1"),
			"restore must tile this window again"
		);
	}

	#[test]
	fn floating_minimizable_window_minimizes_without_floating() {
		let ok = json!({ "ok": null });
		let minimized = own("w1", true, true, true, "", false);
		let (path, server) = serve(
			"park-floating",
			vec![
				json!({ "ok": [own("w1", true, true, false, "", true)] }),
				ok,
				json!({ "ok": [minimized.clone()] }),
				json!({ "ok": [minimized] }),
			],
		);
		let mut floated = HashSet::new();
		assert_eq!(park(&path, 42, &mut floated).unwrap(), HideResult::Hidden);
		let received = server.join().unwrap();
		std::fs::remove_file(path).unwrap();
		assert_eq!(
			received[1],
			json!({ "cmd": "action", "action": "window-minimize", "window": "w1" })
		);
		assert!(floated.is_empty());
	}

	#[test]
	fn refused_float_reports_still_visible_and_skips_minimize() {
		let visible = own("w1", false, false, false, "", true);
		let (path, server) = serve(
			"park-refused-float",
			vec![
				json!({ "ok": [visible.clone()] }),
				json!({ "err": "window-toggle-floating needs a tiling layout" }),
				json!({ "ok": [visible.clone()] }),
				json!({ "ok": [visible] }),
			],
		);
		let mut floated = HashSet::new();
		assert_eq!(
			park(&path, 42, &mut floated).unwrap(),
			HideResult::StillVisible
		);
		let received = server.join().unwrap();
		std::fs::remove_file(path).unwrap();
		assert_eq!(
			received.len(),
			4,
			"no minimize may follow the refused float: {received:?}"
		);
		assert!(floated.is_empty());
	}

	#[test]
	fn visible_scratchpad_window_hides_its_pad_when_no_foreign_window_shows() {
		let ok = json!({ "ok": null });
		let shown = own("w1", false, false, false, "chat", true);
		let hidden = own("w1", false, false, false, "chat", false);
		let (path, server) = serve(
			"park-visible-pad",
			vec![
				json!({ "ok": [shown.clone()] }),
				json!({ "ok": [shown] }),
				ok,
				json!({ "ok": [hidden] }),
			],
		);
		let mut floated = HashSet::new();
		assert_eq!(park(&path, 42, &mut floated).unwrap(), HideResult::Hidden);
		let received = server.join().unwrap();
		std::fs::remove_file(path).unwrap();
		assert_eq!(
			received[2],
			json!({ "cmd": "action", "action": "scratchpad-toggle", "scratchpad": "chat" })
		);
	}

	#[test]
	fn visible_scratchpad_window_with_a_foreign_showing_window_is_not_toggled() {
		let foreign = window("other", 99, true, true, false, "chat", true);
		let shown = own("w1", false, false, false, "chat", true);
		let (path, server) = serve(
			"park-foreign-pad",
			vec![
				json!({ "ok": [shown.clone(), foreign.clone()] }),
				json!({ "ok": [shown.clone(), foreign.clone()] }),
				json!({ "ok": [shown, foreign] }),
			],
		);
		let mut floated = HashSet::new();
		assert_eq!(
			park(&path, 42, &mut floated).unwrap(),
			HideResult::StillVisible
		);
		let received = server.join().unwrap();
		std::fs::remove_file(path).unwrap();
		assert_eq!(
			received.len(),
			3,
			"the shared pad must not be toggled: {received:?}"
		);
	}

	#[test]
	fn restore_focuses_then_tiles_a_window_floated_for_parking() {
		let ok = json!({ "ok": null });
		let parked = own("w1", true, true, true, "", false);
		let focused = own("w1", true, true, false, "", true);
		let (path, server) = serve(
			"restore",
			vec![
				json!({ "ok": [parked] }),
				ok.clone(),
				json!({ "ok": [focused] }),
				ok,
			],
		);
		let mut floated = HashSet::from(["w1".to_owned()]);
		restore(&path, 42, &mut floated).unwrap();
		let received = server.join().unwrap();
		std::fs::remove_file(path).unwrap();
		assert_eq!(
			received[1],
			json!({ "cmd": "action", "action": "window-focus", "window": "w1" })
		);
		assert_eq!(
			received[3],
			json!({ "cmd": "action", "action": "window-toggle-floating", "window": "w1" })
		);
		assert!(
			floated.is_empty(),
			"a retiled window leaves the floated set"
		);
	}

	#[test]
	fn restore_continues_past_one_failed_focus() {
		let ok = json!({ "ok": null });
		let parked = vec![
			own("w1", true, true, true, "", false),
			own("w2", true, true, true, "", false),
		];
		let (path, server) = serve(
			"restore-partial",
			vec![
				json!({ "ok": parked }),
				json!({ "err": "unknown window: w1" }),
				ok,
			],
		);
		let mut floated = HashSet::new();
		assert!(restore(&path, 42, &mut floated).is_err());
		let received = server.join().unwrap();
		std::fs::remove_file(path).unwrap();
		assert_eq!(
			received[2],
			json!({ "cmd": "action", "action": "window-focus", "window": "w2" }),
			"the second window must still be focused after the first focus failed"
		);
	}
}
