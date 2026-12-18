//! Umbriel hiding through its IPC socket. Umbriel minimizes only floating windows that are not
//! pinned or in a scratchpad, so a tiled Serein window cannot leave the screen that way.
//! `window-toggle-floating` accepts a window id, so a tiled window is floated by id and then
//! minimized by id; showing it focuses it (which unminimizes) and tiles it again. A Serein window
//! already visible in a scratchpad is hidden with that pad, provided no other application's
//! window is showing there.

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
		if socket.as_os_str().len() >= 108 || !socket.exists() {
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
				let mut floated: HashMap<String, [i64; 4]> = HashMap::new();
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
							// Publish only while still newest, atomically with respect to
							// queuing: a newer request first means this outcome belongs to a
							// window state that no longer exists.
							worker_pending.publish_if_current(sequence, &worker_outcome, result);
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

	/// Publishes `result` for `sequence` iff it is still the newest queued sequence. The
	/// check and the write happen under the slot lock, so a concurrent `set` cannot slip
	/// between them and make `park_superseded` disagree with the published outcome.
	fn publish_if_current(
		&self,
		sequence: u64,
		outcome: &Mutex<Option<(u64, HideResult)>>,
		result: HideResult,
	) {
		let slot = self.request.lock().unwrap();
		if slot.0 == sequence {
			*outcome.lock().unwrap() = Some((sequence, result));
		}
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
	/// Layout-target box (x, y, w, h) from the listing, used to tell our parking float
	/// from a float the user took over later.
	geom: [i64; 4],
}

fn park(socket: &Path, pid: u32, floated: &mut HashMap<String, [i64; 4]>) -> Result<HideResult> {
	let listed = windows(socket)?;
	let own = own_windows(&listed, pid);
	if own.is_empty() {
		return Err("umbriel reported no window for this process".into());
	}
	let own_ids: HashSet<&str> = own.iter().map(|window| window.id.as_str()).collect();
	floated.retain(|id, _| own_ids.contains(id.as_str()));
	// Repair a float stranded by an earlier park whose rollback listing failed: a later
	// Close must not leave it floating just because minimized-then-visible changed shape.
	// Only unminimized, still-our floats are retiled here; minimized ones keep ownership
	// for restore, exactly as before.
	let mut repaired = false;
	for id in floated.keys().cloned().collect::<Vec<_>>() {
		let Some(current) = own.iter().find(|window| window.id == id) else {
			floated.remove(&id);
			continue;
		};
		if current.floating
			&& !current.minimized
			&& current.scratchpad.is_empty()
			&& owns_float(current, &floated)
			&& act(
				socket,
				json!({ "cmd": "action", "action": "window-toggle-floating", "window": id }),
			)
			.is_ok()
		{
			floated.remove(&id);
			repaired = true;
		}
	}
	// A successful repair tiles the window, so the minimize loop below must not act on the
	// pre-repair listing (it would send only window-minimize at a now-tiled window).
	let own = if repaired {
		own_windows(&windows(socket)?, pid)
	} else {
		own
	};
	let mut just_floated: Vec<String> = Vec::new();
	for window in &own {
		if window.minimized || !window.scratchpad.is_empty() {
			continue;
		}
		match float_then_minimize(socket, window, floated) {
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
	// hides it too, but only when no other application's window is showing in that pad, the
	// listing is known complete, and the pad is showing on the output the toggle acts on
	// (the pointer output; `outputs` reports it as the focused one). On another output the
	// toggle would summon the pad there instead of hiding it.
	let complete = listed.len() < LISTING_LIMIT;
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
	// Only ask which output the toggle would act on when a pad actually needs checking.
	let pad_output: Option<String> = if pads.is_empty() {
		None
	} else {
		listed
			.iter()
			.find(|entry| {
				entry["pid"].as_i64() == Some(i64::from(pid))
					&& entry["visible"].as_bool() == Some(true)
			})
			.and_then(|entry| entry["output"].as_str().map(str::to_owned))
	};
	let focused_output = if pads.is_empty() {
		None
	} else {
		focused_output(socket).ok().flatten()
	};
	for pad in &pads {
		let foreign_visible = listed.iter().any(|entry| {
			entry["pid"].as_i64() != Some(i64::from(pid))
				&& entry["scratchpad"].as_str() == Some(pad.as_str())
				&& entry["visible"].as_bool() == Some(true)
		});
		let on_focused_output = match (&pad_output, &focused_output) {
			(Some(pad_out), Some(focused)) => pad_out == focused,
			_ => false,
		};
		if !foreign_visible && complete && on_focused_output {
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

/// Whether `window` is still the float we created to park it: same id in the floated map
/// and a geometry fingerprint matching the one recorded at float time. A window the user
/// tiled and re-floated by hand has a different box and is no longer ours to retile; its
/// record is stale and dropped by the caller.
fn owns_float(window: &OwnWindow, floated: &HashMap<String, [i64; 4]>) -> bool {
	floated
		.get(&window.id)
		.is_some_and(|recorded| *recorded == window.geom)
}

/// The output `scratchpad-toggle` would act on: Umbriel's preferred output, reported as
/// the focused output in its `outputs` listing.
fn focused_output(socket: &Path) -> Result<Option<String>> {
	let outputs = request(socket, &json!({ "cmd": "outputs" }))?;
	let items = outputs
		.as_array()
		.ok_or("malformed umbriel outputs reply")?;
	for entry in items {
		if entry["focused"].as_bool() == Some(true) {
			return Ok(entry["name"].as_str().map(str::to_owned));
		}
	}
	Ok(None)
}

/// Whether any of this process's windows is on screen in a fresh listing. Scans the full
/// byte-bounded reply (not the action-limited subset): a listing cut at the byte cap
/// cannot confirm hidden, so it reports `Unknown` instead of a false `Hidden`.
fn any_visible(socket: &Path, pid: u32) -> Result<bool> {
	let reply = request(socket, &json!({ "cmd": "windows" }))?;
	let items = reply.as_array().ok_or("malformed umbriel windows reply")?;
	let truncated = items.len() >= LISTING_LIMIT;
	for entry in items {
		if entry["pid"].as_i64() == Some(i64::from(pid)) && entry["visible"].as_bool() == Some(true)
		{
			return Ok(true);
		}
	}
	if truncated {
		return Err("umbriel windows reply truncated; visibility unconfirmed".into());
	}
	Ok(false)
}

/// Tiles again windows floated only to park them. A window still out of sight keeps its
/// floated record for the next restore; a window the user tiled meanwhile is left alone.
fn retile_floated(socket: &Path, pid: u32, floated: &mut HashMap<String, [i64; 4]>) -> Result<()> {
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
		let own = own_windows(&windows(socket)?, pid);
		let Some(window) = own.iter().find(|window| &window.id == id) else {
			floated.remove(id);
			continue;
		};
		if !owns_float(window, floated) {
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

fn restore(socket: &Path, pid: u32, floated: &mut HashMap<String, [i64; 4]>) -> Result<()> {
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
						candidate.floating && owns_float(candidate, &floated)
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
			minimizable: flag("minimizable"),
			minimized: flag("minimized"),
			scratchpad: text("scratchpad"),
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
	window: &OwnWindow,
	floated: &mut HashMap<String, [i64; 4]>,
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
		return reconcile_minimize(socket, window, floated, false);
	}
	match act(
		socket,
		json!({ "cmd": "action", "action": "window-toggle-floating", "window": window.id }),
	) {
		Ok(()) => {}
		Err(error) if is_refusal(&*error) => return Step::Tiled,
		Err(_) => {
			// Lost reply: the float may have taken effect. Recheck before recording or toggling.
			match find_own(socket, &window.id) {
				Ok(Some(current)) if current.floating => {
					floated.insert(window.id.clone(), current.geom);
					return float_then_minimize_minimize_only(socket, &current, floated);
				}
				Ok(_) => return Step::Tiled,
				Err(_) => return Step::FloatedUnminimized,
			}
		}
	}
	// Float confirmed by reply; record the fingerprint from a fresh listing if possible.
	let fingerprint = find_own(socket, &window.id)
		.ok()
		.flatten()
		.map(|current| current.geom)
		.unwrap_or(window.geom);
	floated.insert(window.id.clone(), fingerprint);
	float_then_minimize_minimize_only(socket, window, floated)
}

fn float_then_minimize_minimize_only(
	socket: &Path,
	window: &OwnWindow,
	floated: &mut HashMap<String, [i64; 4]>,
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
		Err(_) => reconcile_minimize(socket, window, floated, true),
	}
}

/// After a lost minimize reply, ask the compositor what actually happened.
/// `attempted_float` is true only when Serein itself issued the float toggle for this
/// window; only then may a still-floating result become a parking record. A native
/// (user-created) float whose minimize reply was lost stays the user's float.
fn reconcile_minimize(
	socket: &Path,
	window: &OwnWindow,
	floated: &mut HashMap<String, [i64; 4]>,
	attempted_float: bool,
) -> Step {
	match find_own(socket, &window.id) {
		Ok(Some(current)) if current.minimized => Step::Minimized,
		Ok(Some(current)) if current.floating => {
			if attempted_float {
				floated.entry(window.id.clone()).or_insert(current.geom);
			}
			Step::FloatedUnminimized
		}
		Ok(_) => Step::Tiled,
		Err(_) => Step::FloatedUnminimized,
	}
}

fn find_own(socket: &Path, id: &str) -> Result<Option<OwnWindow>> {
	let listed = windows(socket)?;
	let Some(entry) = listed.iter().find(|entry| entry["id"].as_str() == Some(id)) else {
		return Ok(None);
	};
	let pid = entry["pid"].as_i64().unwrap_or(0);
	Ok(own_windows(std::slice::from_ref(entry), pid as u32)
		.into_iter()
		.next()
		.or_else(|| {
			// Dialog roots are filtered by parent in own_windows; fall back to parsing the
			// entry directly so a lost-reply reconcile still sees the window.
			let text = |key: &str| entry[key].as_str().unwrap_or_default().to_owned();
			let flag = |key: &str| entry[key].as_bool() == Some(true);
			Some(OwnWindow {
				id: text("id"),
				floating: flag("floating"),
				minimizable: flag("minimizable"),
				minimized: flag("minimized"),
				scratchpad: text("scratchpad"),
				visible: flag("visible"),
				geom: [
					entry["x"].as_i64().unwrap_or(0),
					entry["y"].as_i64().unwrap_or(0),
					entry["w"].as_i64().unwrap_or(0),
					entry["h"].as_i64().unwrap_or(0),
				],
			})
		}))
}

fn connect(socket: &Path) -> Result<UnixStream> {
	use std::io::ErrorKind;
	use std::time::{Duration, Instant};
	// A blocking connect can wait indefinitely on a full listen queue before any timeout is
	// armed. Connect nonblocking with a deadline, retrying while the queue is full.
	let stream = UnixStream::connect(socket);
	match stream {
		Ok(stream) => Ok(stream),
		Err(error)
			if error.kind() == ErrorKind::WouldBlock || error.kind() == ErrorKind::Interrupted =>
		{
			let deadline = Instant::now() + TIMEOUT;
			let mut last = error;
			while Instant::now() < deadline {
				std::thread::sleep(Duration::from_millis(10));
				match UnixStream::connect(socket) {
					Ok(stream) => return Ok(stream),
					Err(error)
						if error.kind() == ErrorKind::WouldBlock
							|| error.kind() == ErrorKind::Interrupted =>
					{
						last = error;
					}
					Err(error) => return Err(error.into()),
				}
			}
			Err(Box::new(last))
		}
		Err(error) => Err(error.into()),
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
		let (path, server) = serve(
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
		let mut floated: HashMap<String, [i64; 4]> = HashMap::new();
		assert_eq!(park(&path, 42, &mut floated).unwrap(), HideResult::Hidden);
		let received = server.join().unwrap();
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
		let (path, server) = serve(
			"park-floating",
			vec![
				json!({ "ok": [own("w1", true, true, false, "", true)] }),
				ok,
				json!({ "ok": [minimized.clone()] }),
				json!({ "ok": [minimized] }),
			],
		);
		let mut floated: HashMap<String, [i64; 4]> = HashMap::new();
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
		let mut floated: HashMap<String, [i64; 4]> = HashMap::new();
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
				json!({ "ok": [{ "name": "DP-1", "focused": true }] }),
				ok,
				json!({ "ok": [hidden] }),
			],
		);
		let mut floated: HashMap<String, [i64; 4]> = HashMap::new();
		assert_eq!(park(&path, 42, &mut floated).unwrap(), HideResult::Hidden);
		let received = server.join().unwrap();
		std::fs::remove_file(path).unwrap();
		assert_eq!(
			received[3],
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
				json!({ "ok": [{ "name": "DP-1", "focused": true }] }),
				json!({ "ok": [shown, foreign] }),
			],
		);
		let mut floated: HashMap<String, [i64; 4]> = HashMap::new();
		assert_eq!(
			park(&path, 42, &mut floated).unwrap(),
			HideResult::StillVisible
		);
		let received = server.join().unwrap();
		std::fs::remove_file(path).unwrap();
		assert_eq!(
			received.len(),
			4,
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
		let mut floated: HashMap<String, [i64; 4]> =
			HashMap::from([("w1".to_owned(), [10, 20, 800, 600])]);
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
		let mut floated: HashMap<String, [i64; 4]> = HashMap::new();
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
