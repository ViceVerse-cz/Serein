//! Umbriel hiding through its IPC socket. Umbriel minimizes only floating windows that are not
//! pinned or in a scratchpad, so a tiled Serein window cannot leave the screen that way.
//! `window-toggle-floating` accepts a window id, so a tiled window is floated by id and then
//! minimized by id; showing it focuses it (which unminimizes) and tiles it again.

use serde_json::{Value, json};
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Sender;

use super::{Restored, Valid};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const TIMEOUT: std::time::Duration = std::time::Duration::from_millis(500);
/// Umbriel replies with one JSON line; window listings stay far below this.
const REPLY_LIMIT: u64 = 4 * 1024 * 1024;

/// Hide and show requests go to one worker in order, so a Show can never be overtaken by an
/// earlier Hide. Clones share the worker.
#[derive(Clone, Debug)]
pub struct Umbriel(Sender<Request>);

enum Request {
	Hide,
	Show { valid: Valid, unconditional: bool },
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
		let (send, receive) = std::sync::mpsc::channel();
		// Local socket traffic stays off the render thread; a stalled compositor must not stall the UI.
		std::thread::Builder::new()
			.name("umbriel-hider".into())
			.spawn(move || {
				let mut floated: HashSet<String> = HashSet::new();
				while let Ok(first) = receive.recv() {
					let mut batch = super::request_batch(
						std::iter::once(first).chain(receive.try_iter()),
						Request::valid,
						Request::unconditional,
					);
					while let Some(request) = super::take_newest_valid(&mut batch, Request::valid) {
						match request {
							Request::Hide => {
								if let Err(error) = park(&socket, std::process::id(), &mut floated)
								{
									eprintln!("umbriel window hiding failed: {error}");
								}
								break;
							}
							Request::Show {
								valid,
								unconditional,
							} => match restore(&socket, std::process::id(), &mut floated, &valid) {
								Ok(Restored::Done) => break,
								Ok(Restored::Cancelled) => continue,
								Ok(Restored::Failed(error)) => {
									eprintln!("umbriel window hiding failed: {error}");
									if unconditional {
										break;
									}
									continue;
								}
								Err(error) => {
									eprintln!("umbriel window hiding failed: {error}");
									break;
								}
							},
						}
					}
				}
			})
			.ok()?;
		Some(Self(send))
	}

	/// Parks this process's windows: floats minimize natively, tiled windows are floated first.
	pub fn hide(&self) {
		let _ = self.0.send(Request::Hide);
	}

	/// Brings this process's windows back, tiling again any window floated only to park it.
	/// A direct tray action stays queued even when a batch is full.
	pub fn show(&self) {
		let _ = self.0.send(Request::Show {
			valid: Arc::new(|| true),
			unconditional: true,
		});
	}

	/// Like [`Self::show`], dropping the request when `valid` no longer holds at execution time.
	pub fn show_when(&self, valid: Valid) {
		let _ = self.0.send(Request::Show {
			valid,
			unconditional: false,
		});
	}
}

/// Requests that queued up while the worker was busy collapse to the newest one: only the
/// final hidden or shown state matters.
impl Request {
	/// Hide is unconditional; a show is only wanted while its generation check holds.
	fn valid(&self) -> bool {
		match self {
			Self::Hide => true,
			Self::Show { valid, .. } => valid(),
		}
	}

	/// Hide and a direct tray Show are unconditional; a notification restore is conditional.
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

fn park(socket: &Path, pid: u32, floated: &mut HashSet<String>) -> Result<()> {
	let own = own_windows(&windows(socket)?, pid);
	if own.is_empty() {
		return Err("umbriel reported no window for this process".into());
	}
	let own_ids: HashSet<&str> = own.iter().map(|window| window.id.as_str()).collect();
	floated.retain(|id| own_ids.contains(id.as_str()));
	let mut sent = false;
	for window in &own {
		if !window.scratchpad.is_empty() || window.minimized {
			continue;
		}
		if window.floating {
			let _ = act(
				socket,
				json!({ "cmd": "action", "action": "window-minimize", "window": window.id }),
				&mut sent,
				None,
			);
			continue;
		}
		// Tiled: float by id so it can minimize. On a stacking workspace this is rejected, but
		// those windows already float and took the branch above.
		if act(
			socket,
			json!({ "cmd": "action", "action": "window-toggle-floating", "window": window.id }),
			&mut sent,
			None,
		)
		.is_ok()
		{
			floated.insert(window.id.clone());
			let _ = act(
				socket,
				json!({ "cmd": "action", "action": "window-minimize", "window": window.id }),
				&mut sent,
				None,
			);
		}
	}
	Ok(())
}

fn restore(
	socket: &Path,
	pid: u32,
	floated: &mut HashSet<String>,
	valid: &Valid,
) -> Result<Restored> {
	let mut changed = false;
	let result = (|| -> Result<Restored> {
		let own = own_windows(&windows(socket)?, pid);
		if own.is_empty() {
			return Err("umbriel reported no window for this process".into());
		}
		let own_ids: HashSet<&str> = own.iter().map(|window| window.id.as_str()).collect();
		floated.retain(|id| own_ids.contains(id.as_str()));
		for window in &own {
			// A dismissal can land during the queries above; recheck before every window change.
			if !valid() {
				return Ok(if changed {
					Restored::Done
				} else {
					Restored::Cancelled
				});
			}
			act(
				socket,
				json!({ "cmd": "action", "action": "window-focus", "window": window.id }),
				&mut changed,
				Some(valid),
			)?;
			// Focusing unminimizes; a window floated only to park tiles again if still floating.
			if floated.contains(&window.id) {
				let floating = windows(socket)?.iter().any(|entry| {
					entry["id"].as_str() == Some(window.id.as_str())
						&& entry["floating"].as_bool() == Some(true)
				});
				if !floating {
					// An earlier retile took effect; the marker has done its job.
					floated.remove(&window.id);
					continue;
				}
				if !valid() {
					return Ok(Restored::Done);
				}
				// Keep the window marked floating unless the retile request actually went out,
				// so a later restore can try again instead of leaving it floating for good.
				if act(
					socket,
					json!({ "cmd": "action", "action": "window-toggle-floating", "window": window.id }),
					&mut changed,
					Some(valid),
				)
				.is_ok()
				{
					floated.remove(&window.id);
				}
			}
		}
		Ok(Restored::Done)
	})();
	match result {
		Ok(restored) => Ok(restored),
		Err(error) if changed => Err(error),
		Err(_) if !valid() => Ok(Restored::Cancelled),
		Err(error) => Ok(Restored::Failed(error.to_string())),
	}
}

#[derive(Clone, Debug)]
struct OwnWindow {
	id: String,
	floating: bool,
	minimized: bool,
	scratchpad: String,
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
		.take(16)
		.collect();
	if !roots.is_empty() {
		return roots;
	}
	parsed
		.into_iter()
		.map(|(_, window)| window)
		.take(16)
		.collect()
}

fn windows(socket: &Path) -> Result<Vec<Value>> {
	let mut sent = false;
	match request(socket, &json!({ "cmd": "windows" }), &mut sent, None)? {
		Value::Array(items) => Ok(items),
		_ => Err("malformed umbriel windows reply".into()),
	}
}

fn act(socket: &Path, action: Value, sent: &mut bool, valid: Option<&Valid>) -> Result<()> {
	request(socket, &action, sent, valid).map(drop)
}

fn request(
	socket: &Path,
	request: &Value,
	sent: &mut bool,
	valid: Option<&Valid>,
) -> Result<Value> {
	let mut stream = UnixStream::connect(socket)?;
	stream.set_read_timeout(Some(TIMEOUT))?;
	stream.set_write_timeout(Some(TIMEOUT))?;
	// Last locally cancellable point: a dismissal during socket setup must not write.
	if valid.is_some_and(|valid| !valid()) {
		return Err("restore invalidated before sending".into());
	}
	// From here the request may reach the compositor, so an error is no longer known-unsent.
	*sent = true;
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
	use std::io::ErrorKind;
	use std::os::unix::net::UnixListener;
	use std::sync::Arc;
	use std::sync::atomic::{AtomicBool, Ordering};

	/// Serves one reply per connection. Stoppable, so a short request sequence fails
	/// assertions instead of hanging on join.
	fn serve(
		name: &str,
		replies: Vec<Value>,
	) -> (
		PathBuf,
		Arc<AtomicBool>,
		std::thread::JoinHandle<Vec<Value>>,
	) {
		let path =
			std::env::temp_dir().join(format!("serein-umbriel-{}-{name}.sock", std::process::id()));
		let _ = std::fs::remove_file(&path);
		let listener = UnixListener::bind(&path).unwrap();
		listener.set_nonblocking(true).unwrap();
		let done = Arc::new(AtomicBool::new(false));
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
						Err(error) if error.kind() == ErrorKind::WouldBlock => {
							if server_done.load(Ordering::Relaxed) {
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

	fn finish(done: &Arc<AtomicBool>, server: std::thread::JoinHandle<Vec<Value>>) -> Vec<Value> {
		done.store(true, Ordering::Relaxed);
		server.join().unwrap()
	}

	fn always() -> Valid {
		std::sync::Arc::new(|| true)
	}

	fn own(id: &str, floating: bool, minimized: bool, pad: &str, visible: bool) -> Value {
		json!({
			"id": id, "pid": 42, "parent": "", "floating": floating,
			"minimized": minimized, "scratchpad": pad, "visible": visible,
		})
	}

	#[test]
	fn tiled_park_floats_then_minimizes_by_id() {
		let ok = json!({ "ok": null });
		let (path, done, server) = serve(
			"park-tiled",
			vec![
				json!({ "ok": [own("w1", false, false, "", true)] }),
				ok.clone(),
				ok,
			],
		);
		let mut floated = HashSet::new();
		park(&path, 42, &mut floated).unwrap();
		let received = finish(&done, server);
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
	fn floating_window_minimizes_without_floating() {
		let ok = json!({ "ok": null });
		let (path, done, server) = serve(
			"park-floating",
			vec![json!({ "ok": [own("w1", true, false, "", true)] }), ok],
		);
		let mut floated = HashSet::new();
		park(&path, 42, &mut floated).unwrap();
		let received = finish(&done, server);
		std::fs::remove_file(path).unwrap();
		assert_eq!(
			received[1],
			json!({ "cmd": "action", "action": "window-minimize", "window": "w1" })
		);
		assert!(floated.is_empty());
	}

	#[test]
	fn restore_focuses_then_tiles_a_window_floated_for_parking() {
		let ok = json!({ "ok": null });
		let (path, done, server) = serve(
			"restore",
			vec![
				json!({ "ok": [own("w1", true, true, "", false)] }),
				ok.clone(),
				json!({ "ok": [own("w1", true, false, "", true)] }),
				ok,
			],
		);
		let mut floated = HashSet::from(["w1".to_owned()]);
		restore(&path, 42, &mut floated, &always()).unwrap();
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

	/// A dismissal during the window query must stop the restore before it focuses anything.
	#[test]
	fn restore_sends_no_action_when_invalidated() {
		let (path, done, server) = serve(
			"invalid-restore",
			vec![json!({ "ok": [own("w1", true, true, "", false)] })],
		);
		let mut floated = HashSet::from(["w1".to_owned()]);
		let invalid: Valid = std::sync::Arc::new(|| false);
		assert_eq!(
			restore(&path, 42, &mut floated, &invalid).unwrap(),
			Restored::Cancelled,
			"nothing changed, so an earlier Hide may still run"
		);
		let received = finish(&done, server);
		std::fs::remove_file(path).unwrap();
		assert_eq!(
			received.len(),
			1,
			"only the window list is read: {received:?}"
		);
	}

	/// A socket that cannot be reached proves no request was sent, so a tray Hide may still run.
	#[test]
	fn a_connect_failure_is_known_unsent() {
		let path = std::env::temp_dir().join(format!(
			"serein-umbriel-missing-{}.sock",
			std::process::id()
		));
		let _ = std::fs::remove_file(&path);
		let mut sent = false;
		assert!(request(&path, &json!({ "cmd": "windows" }), &mut sent, None).is_err());
		assert!(!sent, "connect failed before any write");
	}

	/// A dismissal during socket setup must not write the stale action.
	#[test]
	fn an_invalidated_request_is_not_written_after_connecting() {
		let path = std::env::temp_dir().join(format!(
			"serein-umbriel-connected-{}.sock",
			std::process::id()
		));
		let _ = std::fs::remove_file(&path);
		let listener = UnixListener::bind(&path).unwrap();
		let invalid: Valid = std::sync::Arc::new(|| false);
		let mut sent = false;
		assert!(
			request(
				&path,
				&json!({ "cmd": "action" }),
				&mut sent,
				Some(&invalid)
			)
			.is_err()
		);
		assert!(!sent, "the invalidated action was not written");
		drop(listener);
		std::fs::remove_file(path).unwrap();
	}

	/// A retile that did not go out must leave the window marked floating for a later restore.
	#[test]
	fn a_failed_retile_keeps_the_window_marked_floating() {
		let (path, done, server) = serve(
			"failed-retile",
			vec![
				json!({ "ok": [own("w1", true, true, "", false)] }),
				json!({ "ok": null }),
				json!({ "ok": [own("w1", true, false, "", true)] }),
				json!({ "err": "boom" }),
			],
		);
		let mut floated = HashSet::from(["w1".to_owned()]);
		restore(&path, 42, &mut floated, &always()).unwrap();
		let received = finish(&done, server);
		std::fs::remove_file(path).unwrap();
		assert_eq!(received.len(), 4);
		assert!(
			floated.contains("w1"),
			"a retile that did not apply stays queued"
		);
	}

	/// A marker left by a lost reply clears once the window is observed tiled.
	#[test]
	fn an_already_tiled_window_clears_the_floating_mark() {
		let ok = json!({ "ok": null });
		let (path, done, server) = serve(
			"tiled-marker",
			vec![
				json!({ "ok": [own("w1", false, false, "", true)] }),
				ok,
				json!({ "ok": [own("w1", false, false, "", true)] }),
			],
		);
		let mut floated = HashSet::from(["w1".to_owned()]);
		restore(&path, 42, &mut floated, &always()).unwrap();
		let received = finish(&done, server);
		std::fs::remove_file(path).unwrap();
		assert!(floated.is_empty(), "an already-tiled window is released");
		assert_eq!(received.len(), 3);
	}

	/// A focus that may already have applied must stop the batch, not fall back to an older Hide.
	#[test]
	fn a_focus_error_after_sending_is_not_treated_as_no_change() {
		let (path, done, server) = serve(
			"ambiguous-focus",
			vec![
				json!({ "ok": [own("w1", true, true, "", false)] }),
				json!({ "err": "boom" }),
			],
		);
		let mut floated = HashSet::new();
		assert!(restore(&path, 42, &mut floated, &always()).is_err());
		let received = finish(&done, server);
		std::fs::remove_file(path).unwrap();
		assert_eq!(received.len(), 2);
	}
}
