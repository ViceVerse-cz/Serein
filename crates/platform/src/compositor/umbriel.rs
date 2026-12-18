//! Umbriel hiding through its IPC socket. Umbriel minimizes only floating windows that are not
//! pinned or in a scratchpad, so a tiled Serein window cannot leave the screen that way.
//! `window-toggle-floating` accepts a window id, so a tiled window is floated by id and then
//! minimized by id; showing it focuses it (which unminimizes) and tiles it again.

use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const TIMEOUT: std::time::Duration = std::time::Duration::from_millis(500);
/// Umbriel replies with one JSON line; window listings stay far below this.
const REPLY_LIMIT: u64 = 4 * 1024 * 1024;
const OWN_LIMIT: usize = 16;

use super::HideResult;

/// Hide, show and retile requests collapse into one pending slot, so at most the newest
/// request is ever retained and queueing from the render thread never blocks. Clones share
/// the slot. Each request carries a sequence; queueing a newer one supersedes older ones.
#[derive(Clone, Debug)]
pub struct Umbriel {
	pending: Arc<Pending>,
}

impl Drop for Umbriel {
	fn drop(&mut self) {
		// Last public handle gone (strong count falls to the worker's clone): wake it to exit.
		if Arc::strong_count(&self.pending) == 2 {
			self.pending.disconnect();
		}
	}
}

struct Pending {
	on_publish: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
	senders: Mutex<usize>,
	/// Newest request, its sequence and the published park outcome, under one lock so a
	/// sequence can never be interleaved, superseded and published out of order.
	state: Mutex<State>,
	ready: Condvar,
}

impl std::fmt::Debug for Pending {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("Pending")
			.field("state", &self.state.lock().unwrap())
			.field("senders", &self.senders)
			.finish_non_exhaustive()
	}
}

impl Default for Pending {
	fn default() -> Self {
		Self {
			state: Mutex::new(State::default()),
			ready: Condvar::new(),
			on_publish: Mutex::new(None),
			senders: Mutex::new(1),
		}
	}
}

#[derive(Debug, Default)]
struct State {
	next: u64,
	request: Option<Request>,
	outcome: Option<(u64, HideResult)>,
	disconnected: bool,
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
				let name = Path::new(&display).file_name()?;
				Some(
					PathBuf::from(runtime).join(format!("umbriel-{}.sock", name.to_string_lossy())),
				)
			})?;
		if socket.as_os_str().len() >= 108 || !socket.exists() {
			return None;
		}
		let pending = Arc::new(Pending::default());
		let worker_pending = Arc::clone(&pending);
		// Local socket traffic stays off the render thread; a stalled compositor must not stall the UI.
		let spawned = std::thread::Builder::new()
			.name("umbriel-hider".into())
			.spawn(move || {
				let mut floated: HashMap<String, Option<[i64; 4]>> = HashMap::new();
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
							// Publish only while still newest: a newer request first means
							// this outcome belongs to a window state that no longer exists.
							worker_pending.publish_if_current(sequence, result);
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
			Some(Self { pending })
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

	/// Wakes the UI whenever a park outcome is published.
	pub fn set_on_publish(&self, wake: Arc<dyn Fn() + Send + Sync>) {
		self.pending.set_on_publish(wake);
	}

	/// Tiles again windows floated only to park them, for a window the user brought back
	/// without tray Show. Windows still out of sight keep their floated record.
	pub fn restore_tiling(&self) {
		self.pending.set(Request::RestoreTiling);
	}

	/// Whether a newer request superseded the park with this sequence before its outcome
	/// was published, so the outcome will never arrive.
	pub fn park_superseded(&self, sequence: u64) -> bool {
		sequence != 0 && self.pending.is_superseded(sequence)
	}

	/// The outcome of the park with this sequence, once published. A result left over from a
	/// superseded request is discarded rather than consumed.
	pub fn take_hide_result(&self, sequence: u64) -> Option<HideResult> {
		self.pending.take_outcome(sequence)
	}
}

impl Pending {
	fn set(&self, request: Request) -> u64 {
		let mut state = self.state.lock().unwrap();
		state.next += 1;
		// A pending Show already restores and retiles every parked root; a later
		// RestoreTiling must not replace (and drop) it.
		if !(request == Request::RestoreTiling && state.request == Some(Request::Show)) {
			state.request = Some(request);
		}
		let sequence = state.next;
		drop(state);
		self.ready.notify_one();
		sequence
	}

	fn set_on_publish(&self, wake: Arc<dyn Fn() + Send + Sync>) {
		*self.on_publish.lock().unwrap() = Some(wake);
	}

	fn disconnect(&self) {
		self.state.lock().unwrap().disconnected = true;
		self.ready.notify_one();
	}

	/// Publishes `result` for `sequence` iff it is still the newest queued sequence, then
	/// wakes the UI (after releasing the lock) so tray logic runs even when the park left
	/// the window unchanged and produced no window event.
	fn publish_if_current(&self, sequence: u64, result: HideResult) {
		let published = {
			let mut state = self.state.lock().unwrap();
			if state.next == sequence {
				state.outcome = Some((sequence, result));
				true
			} else {
				false
			}
		};
		if published && let Some(wake) = self.on_publish.lock().unwrap().as_ref() {
			wake();
		}
	}

	fn is_superseded(&self, sequence: u64) -> bool {
		let state = self.state.lock().unwrap();
		state.next > sequence
			&& state
				.outcome
				.is_none_or(|(published, _)| published != sequence)
	}

	fn take_outcome(&self, sequence: u64) -> Option<HideResult> {
		let mut state = self.state.lock().unwrap();
		match state.outcome {
			Some((published, result)) if published == sequence => {
				state.outcome = None;
				Some(result)
			}
			_ => None,
		}
	}

	/// Blocks until a request is queued (then takes the newest), or all public handles
	/// are dropped (`None`), so the worker thread can exit.
	fn take(&self) -> Option<(u64, Request)> {
		let mut state = self.state.lock().unwrap();
		while state.request.is_none() && !state.disconnected {
			state = self.ready.wait(state).unwrap();
		}
		state.request.take().map(|request| (state.next, request))
	}
}

#[derive(Clone, Debug)]
struct OwnWindow {
	id: String,
	floating: bool,
	minimized: bool,
	scratchpad: String,
	pinned: bool,
	visible: bool,
	/// Layout-target box (x, y, w, h) from the listing, used to tell our parking float
	/// from a float the user took over later.
	geom: [i64; 4],
}

fn park(
	socket: &Path,
	pid: u32,
	floated: &mut HashMap<String, Option<[i64; 4]>>,
) -> Result<HideResult> {
	let listed = windows(socket)?;
	let own = own_windows(&listed, pid);
	if own.is_empty() {
		return Err("umbriel reported no window for this process".into());
	}
	let own_ids: HashSet<&str> = own.iter().map(|window| window.id.as_str()).collect();
	floated.retain(|id, _| own_ids.contains(id.as_str()));
	// Repair a float stranded by an earlier park whose rollback listing failed; minimized
	// leftovers keep ownership for restore. A successful repair tiles the window, so the
	// minimize loop below must not act on the pre-repair listing.
	let before = floated.len();
	let _ = retile_floated(socket, pid, floated);
	let own = if floated.len() != before {
		own_windows(&windows(socket)?, pid)
	} else {
		own
	};
	let mut just_floated: Vec<String> = Vec::new();
	for window in &own {
		if window.minimized || !window.scratchpad.is_empty() {
			continue;
		}
		match float_then_minimize(socket, pid, window, floated) {
			Step::Minimized => {}
			Step::Tiled => {}
			Step::FloatedUnminimized => {
				if floated.contains_key(&window.id) {
					just_floated.push(window.id.clone());
				}
			}
		}
	}
	// A window floated above that did not minimize (pinned, fullscreen, moving) goes back to
	// tiling rather than staying a visible float the user never asked for. The toggle is
	// not idempotent, so only send it while a fresh listing still shows our float; an
	// already-tiled window (e.g. immediate rollback applied but its reply was lost) just
	// clears its record.
	let listed = windows(socket)?;
	let rollback_own = own_windows(&listed, pid);
	for id in &just_floated {
		let Some(current) = rollback_own.iter().find(|window| &window.id == id) else {
			continue;
		};
		// Resolve an unresolved fingerprint from this listing before any toggle decision.
		if floated.get(id).is_some_and(|recorded| recorded.is_none()) && current.floating {
			floated.insert(id.clone(), Some(current.geom));
		}
		if current.minimized {
			continue;
		}
		if current.pinned || !current.floating || !owns_float(current, floated) {
			floated.remove(id);
			continue;
		}
		if act(
			socket,
			json!({ "cmd": "action", "action": "window-toggle-floating", "window": id }),
		)
		.is_ok()
		{
			floated.remove(id);
		}
	}
	match any_visible(socket, pid)? {
		true => Ok(HideResult::StillVisible),
		false => Ok(HideResult::Hidden),
	}
}

/// Whether `window` is still the float we created to park it: same id in the floated map
/// and a geometry fingerprint matching the one recorded at float time. A window the user
/// tiled and re-floated by hand has a different box and is no longer ours to retile; its
/// record is stale and dropped by the caller.
fn owns_float(window: &OwnWindow, floated: &HashMap<String, Option<[i64; 4]>>) -> bool {
	floated
		.get(&window.id)
		.is_some_and(|recorded| recorded.is_none_or(|geom| geom == window.geom))
}

/// Whether any of this process's windows is on screen in a fresh listing. Scans the full
/// byte-bounded reply: `request` already bounds reply bytes, and a hit past any action
/// limit still counts; a short read is an error, never a false confirm.
fn any_visible(socket: &Path, pid: u32) -> Result<bool> {
	let reply = request(socket, &json!({ "cmd": "windows" }))?;
	let items = reply.as_array().ok_or("malformed umbriel windows reply")?;
	for entry in items {
		if entry["pid"].as_i64() == Some(i64::from(pid)) && entry["visible"].as_bool() == Some(true)
		{
			return Ok(true);
		}
	}
	Ok(false)
}

/// Tiles again windows floated only to park them. A window still out of sight keeps its
/// floated record for the next restore; a window the user tiled meanwhile is left alone.
fn retile_floated(
	socket: &Path,
	pid: u32,
	floated: &mut HashMap<String, Option<[i64; 4]>>,
) -> Result<()> {
	if floated.is_empty() {
		return Ok(());
	}
	// Recheck each window immediately before toggling: the record proves *we* floated it to
	// park, and the fresh listing plus matching fingerprint proves it is still that float,
	// still visible, and not one the user took over by hand in the meantime. One refusal
	// (e.g. a stacking workspace) keeps its record and must not skip the other candidates.
	let candidates: Vec<String> = floated.keys().cloned().collect();
	let mut failure: Option<String> = None;
	for id in &candidates {
		let own = match windows(socket) {
			Ok(listed) => own_windows(&listed, pid),
			Err(error) => {
				failure.get_or_insert_with(|| error.to_string());
				continue;
			}
		};
		let Some(window) = own.iter().find(|window| &window.id == id) else {
			floated.remove(id);
			continue;
		};
		// Toggling a pinned float would tile it and clear the user's pin; pinned windows
		// are never parking floats we may retile.
		if window.pinned || !owns_float(window, floated) {
			floated.remove(id);
			continue;
		}
		if !window.floating || !window.visible {
			continue;
		}
		match act(
			socket,
			json!({ "cmd": "action", "action": "window-toggle-floating", "window": window.id }),
		) {
			Ok(()) => {
				floated.remove(id);
			}
			Err(error) => {
				failure.get_or_insert_with(|| error.to_string());
			}
		}
	}
	match failure {
		Some(error) => Err(error.into()),
		None => Ok(()),
	}
}

fn restore(socket: &Path, pid: u32, floated: &mut HashMap<String, Option<[i64; 4]>>) -> Result<()> {
	let own = own_windows(&windows(socket)?, pid);
	if own.is_empty() {
		return Err("umbriel reported no window for this process".into());
	}
	let own_ids: HashSet<&str> = own.iter().map(|window| window.id.as_str()).collect();
	floated.retain(|id, _| own_ids.contains(id.as_str()));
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
		// unless the user tiled or untiled it meanwhile. Ownership requires the same
		// fingerprint as retile_floated: a float the user took over by hand is left alone,
		// and a record for an already-tiled window is stale and dropped.
		if floated.contains_key(&window.id) {
			match windows(socket) {
				Ok(listed) => {
					let current = own_windows(&listed, pid)
						.into_iter()
						.find(|candidate| candidate.id == window.id);
					let still_ours = current.as_ref().is_some_and(|candidate| {
						candidate.floating && !candidate.pinned && owns_float(candidate, floated)
					});
					if still_ours {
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
			minimized: flag("minimized"),
			scratchpad: text("scratchpad"),
			pinned: flag("pinned"),
			visible: flag("visible"),
			geom: [
				entry["x"].as_i64().unwrap_or(0),
				entry["y"].as_i64().unwrap_or(0),
				entry["w"].as_i64().unwrap_or(0),
				entry["h"].as_i64().unwrap_or(0),
			],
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

fn windows(socket: &Path) -> Result<Vec<Value>> {
	match request(socket, &json!({ "cmd": "windows" }))? {
		Value::Array(items) => Ok(items),
		_ => Err("malformed umbriel windows reply".into()),
	}
}

fn act(socket: &Path, action: Value) -> Result<()> {
	request(socket, &action).map(drop)
}

/// Whether an action error is Umbriel's explicit refusal (`{"err": ...}`) rather than a
/// transport or reply failure. Only a refusal proves the action did not happen.
fn is_refusal(error: &dyn std::error::Error) -> bool {
	error
		.to_string()
		.starts_with("umbriel refused the request:")
}

/// Outcome of a float-then-minimize step pair for one window.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
	/// Minimized.
	Minimized,
	/// Still tiled: the float was refused, or its reply was lost and a recheck confirms
	/// the window never floated.
	Tiled,
	/// Floating but not minimized; ownership is kept for rollback / later restore.
	FloatedUnminimized,
}

/// Floats (if needed) then minimizes one window by id, reconciling lost replies against a
/// fresh listing instead of toggling blindly. `window` is the tiled listing entry, used
/// for the floating branches too.
fn float_then_minimize(
	socket: &Path,
	pid: u32,
	window: &OwnWindow,
	floated: &mut HashMap<String, Option<[i64; 4]>>,
) -> Step {
	if window.floating {
		match act(
			socket,
			json!({ "cmd": "action", "action": "window-minimize", "window": window.id }),
		) {
			Ok(()) => return Step::Minimized,
			Err(error) if is_refusal(&*error) => return Step::FloatedUnminimized,
			Err(_) => {}
		}
		// Lost reply: reconcile before deciding.
		return reconcile_minimize(socket, pid, window, floated, false);
	}
	match act(
		socket,
		json!({ "cmd": "action", "action": "window-toggle-floating", "window": window.id }),
	) {
		Ok(()) => {}
		Err(error) if is_refusal(&*error) => return Step::Tiled,
		Err(_) => {
			// Lost reply: the float may have taken effect. Recheck before recording or toggling.
			match find_own(socket, pid, &window.id) {
				Ok(Some(current)) if current.floating => {
					floated.insert(window.id.clone(), Some(current.geom));
					return float_then_minimize_minimize_only(socket, pid, &current, floated);
				}
				Ok(_) => return Step::Tiled,
				Err(_) => {
					// Unresolved toggle: keep a record so the next listing settle (rollback
					// pass or restore) can confirm or clear it instead of losing the float.
					floated.entry(window.id.clone()).or_insert(None);
					return Step::FloatedUnminimized;
				}
			}
		}
	}
	// Float confirmed by reply; record its fingerprint from a fresh listing. If that
	// listing fails the fingerprint stays unresolved (None): ownership is confirmed by
	// the reply, geometry is filled in by the rollback listing below, never guessed
	// from the tile box.
	let fingerprint = find_own(socket, pid, &window.id)
		.ok()
		.flatten()
		.filter(|current| current.floating)
		.map(|current| current.geom);
	floated.insert(window.id.clone(), fingerprint);
	float_then_minimize_minimize_only(socket, pid, window, floated)
}

fn float_then_minimize_minimize_only(
	socket: &Path,
	pid: u32,
	window: &OwnWindow,
	floated: &mut HashMap<String, Option<[i64; 4]>>,
) -> Step {
	match act(
		socket,
		json!({ "cmd": "action", "action": "window-minimize", "window": window.id }),
	) {
		Ok(()) => Step::Minimized,
		Err(error) if is_refusal(&*error) => {
			// Known refusal: tile back now, before any further fallible step.
			eprintln!("umbriel minimize after float refused: {error}");
			if act(
				socket,
				json!({ "cmd": "action", "action": "window-toggle-floating", "window": window.id }),
			)
			.is_ok()
			{
				floated.remove(&window.id);
				Step::Tiled
			} else {
				Step::FloatedUnminimized
			}
		}
		Err(_) => reconcile_minimize(socket, pid, window, floated, true),
	}
}

/// After a lost minimize reply, ask the compositor what actually happened.
/// `attempted_float` is true only when Serein itself issued the float toggle for this
/// window; only then may a still-floating result become a parking record. A native
/// (user-created) float whose minimize reply was lost stays the user's float.
fn reconcile_minimize(
	socket: &Path,
	pid: u32,
	window: &OwnWindow,
	floated: &mut HashMap<String, Option<[i64; 4]>>,
	attempted_float: bool,
) -> Step {
	match find_own(socket, pid, &window.id) {
		Ok(Some(current)) if current.minimized => Step::Minimized,
		Ok(Some(current)) if current.floating => {
			if attempted_float {
				floated
					.entry(window.id.clone())
					.or_insert(Some(current.geom));
			}
			Step::FloatedUnminimized
		}
		Ok(_) => Step::Tiled,
		Err(_) => {
			if attempted_float {
				floated.entry(window.id.clone()).or_insert(None);
			}
			Step::FloatedUnminimized
		}
	}
}

fn find_own(socket: &Path, pid: u32, id: &str) -> Result<Option<OwnWindow>> {
	Ok(own_windows(&windows(socket)?, pid)
		.into_iter()
		.find(|window| window.id == id))
}

fn connect(socket: &Path) -> Result<UnixStream> {
	use std::io::ErrorKind;
	use std::time::{Duration, Instant};
	// A blocking connect can wait indefinitely on a full listen queue before any timeout is
	// armed. Retry with a deadline while the queue is full; every other outcome is final.
	let deadline = Instant::now() + TIMEOUT;
	loop {
		match UnixStream::connect(socket) {
			Ok(stream) => return Ok(stream),
			Err(error)
				if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted)
					&& Instant::now() < deadline =>
			{
				std::thread::sleep(Duration::from_millis(10));
			}
			Err(error) => return Err(error.into()),
		}
	}
}

fn request(socket: &Path, request: &Value) -> Result<Value> {
	let mut stream = connect(socket)?;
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
	fn serve(
		name: &str,
		replies: Vec<Value>,
	) -> (
		PathBuf,
		Arc<std::sync::atomic::AtomicBool>,
		std::thread::JoinHandle<Vec<Value>>,
	) {
		let path =
			std::env::temp_dir().join(format!("serein-umbriel-{}-{name}.sock", std::process::id()));
		let _ = std::fs::remove_file(&path);
		let listener = UnixListener::bind(&path).unwrap();
		listener.set_nonblocking(true).unwrap();
		let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
		let server_done = Arc::clone(&done);
		let server = std::thread::spawn(move || {
			let mut received = Vec::new();
			for reply in replies {
				loop {
					match listener.accept() {
						Ok((stream, _)) => {
							let mut line = String::new();
							BufReader::new(&stream).read_line(&mut line).unwrap();
							received.push(serde_json::from_str(&line).unwrap());
							(&stream)
								.write_all(format!("{reply}\n").as_bytes())
								.unwrap();
							break;
						}
						Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
							if server_done.load(std::sync::atomic::Ordering::Relaxed) {
								return received;
							}
							std::thread::sleep(std::time::Duration::from_millis(2));
						}
						Err(error) => panic!("fixture accept failed: {error}"),
					}
				}
			}
			received
		});
		(path, done, server)
	}

	fn finish(
		done: &Arc<std::sync::atomic::AtomicBool>,
		server: std::thread::JoinHandle<Vec<Value>>,
	) -> Vec<Value> {
		done.store(true, std::sync::atomic::Ordering::Relaxed);
		server.join().unwrap()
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
			"id": id, "pid": pid, "parent": "", "floating": floating, "output": "DP-1",
			"minimizable": minimizable, "minimized": minimized,
			"scratchpad": pad, "visible": visible,
			"x": 10, "y": 20, "w": 800, "h": 600,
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
		let floated_win = own("w1", true, true, false, "", true);
		let minimized = own("w1", true, true, true, "", false);
		let (path, done, server) = serve(
			"park-tiled",
			vec![
				json!({ "ok": [own("w1", false, false, false, "", true)] }),
				ok.clone(),
				json!({ "ok": [floated_win] }),
				ok,
				json!({ "ok": [minimized.clone()] }),
				json!({ "ok": [minimized] }),
			],
		);
		let mut floated: HashMap<String, Option<[i64; 4]>> = HashMap::new();
		assert_eq!(park(&path, 42, &mut floated).unwrap(), HideResult::Hidden);
		let received = finish(&done, server);
		std::fs::remove_file(path).unwrap();
		assert_eq!(
			received[1],
			json!({ "cmd": "action", "action": "window-toggle-floating", "window": "w1" })
		);
		assert_eq!(
			received[3],
			json!({ "cmd": "action", "action": "window-minimize", "window": "w1" })
		);
		assert!(
			floated.contains_key("w1"),
			"restore must tile this window again"
		);
	}

	#[test]
	fn floating_minimizable_window_minimizes_without_floating() {
		let ok = json!({ "ok": null });
		let minimized = own("w1", true, true, true, "", false);
		let (path, done, server) = serve(
			"park-floating",
			vec![
				json!({ "ok": [own("w1", true, true, false, "", true)] }),
				ok,
				json!({ "ok": [minimized.clone()] }),
				json!({ "ok": [minimized] }),
			],
		);
		let mut floated: HashMap<String, Option<[i64; 4]>> = HashMap::new();
		assert_eq!(park(&path, 42, &mut floated).unwrap(), HideResult::Hidden);
		let received = finish(&done, server);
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
		let (path, done, server) = serve(
			"park-refused-float",
			vec![
				json!({ "ok": [visible.clone()] }),
				json!({ "err": "window-toggle-floating needs a tiling layout" }),
				json!({ "ok": [visible.clone()] }),
				json!({ "ok": [visible] }),
			],
		);
		let mut floated: HashMap<String, Option<[i64; 4]>> = HashMap::new();
		assert_eq!(
			park(&path, 42, &mut floated).unwrap(),
			HideResult::StillVisible
		);
		let received = finish(&done, server);
		std::fs::remove_file(path).unwrap();
		assert_eq!(
			received.len(),
			4,
			"no minimize may follow the refused float: {received:?}"
		);
		assert!(floated.is_empty());
	}

	#[test]
	fn restore_focuses_then_tiles_a_window_floated_for_parking() {
		let ok = json!({ "ok": null });
		let parked = own("w1", true, true, true, "", false);
		let focused = own("w1", true, true, false, "", true);
		let (path, done, server) = serve(
			"restore",
			vec![
				json!({ "ok": [parked] }),
				ok.clone(),
				json!({ "ok": [focused] }),
				ok,
			],
		);
		let mut floated: HashMap<String, Option<[i64; 4]>> =
			HashMap::from([("w1".to_owned(), Some([10, 20, 800, 600]))]);
		restore(&path, 42, &mut floated).unwrap();
		let received = finish(&done, server);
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
		let (path, done, server) = serve(
			"restore-partial",
			vec![
				json!({ "ok": parked }),
				json!({ "err": "unknown window: w1" }),
				ok,
			],
		);
		let mut floated: HashMap<String, Option<[i64; 4]>> = HashMap::new();
		assert!(restore(&path, 42, &mut floated).is_err());
		let received = finish(&done, server);
		std::fs::remove_file(path).unwrap();
		assert_eq!(
			received[2],
			json!({ "cmd": "action", "action": "window-focus", "window": "w2" }),
			"the second window must still be focused after the first focus failed"
		);
	}
}
