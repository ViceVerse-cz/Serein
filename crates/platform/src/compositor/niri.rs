//! niri hiding through its IPC socket. niri has no minimize and no hidden workspace, so a
//! hidden window is parked on the empty workspace niri keeps at the bottom of each output.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Sender;

use super::{Restored, Valid};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const TIMEOUT: std::time::Duration = std::time::Duration::from_millis(500);
/// niri replies with one JSON line; window and workspace lists stay far below this.
const REPLY_LIMIT: u64 = 4 * 1024 * 1024;

/// Hide and show requests go to one worker in order, so a Show can never be overtaken by an
/// earlier Hide. Clones share the worker.
#[derive(Clone, Debug)]
pub struct Niri(Sender<Request>);

enum Request {
	Hide,
	Show { valid: Valid, unconditional: bool },
}

impl Niri {
	pub fn detect() -> Option<Self> {
		let socket = PathBuf::from(std::env::var_os("NIRI_SOCKET")?);
		if !socket.exists() {
			return None;
		}
		let (send, receive) = std::sync::mpsc::channel();
		// Local socket traffic stays off the render thread; a stalled compositor must not stall the UI.
		std::thread::Builder::new()
			.name("niri-hider".into())
			.spawn(move || {
				while let Ok(first) = receive.recv() {
					let mut batch = super::request_batch(
						std::iter::once(first).chain(receive.try_iter()),
						Request::valid,
						Request::unconditional,
					);
					while let Some(request) = super::take_newest_valid(&mut batch, Request::valid) {
						match request {
							Request::Hide => {
								if let Err(error) = park(&socket, std::process::id()) {
									eprintln!("niri window hiding failed: {error}");
								}
								break;
							}
							Request::Show {
								valid,
								unconditional,
							} => match restore(&socket, std::process::id(), &valid) {
								Ok(Restored::Done) => break,
								Ok(Restored::Cancelled) => continue,
								Ok(Restored::Failed(error)) => {
									eprintln!("niri window hiding failed: {error}");
									if unconditional {
										break;
									}
									continue;
								}
								Err(error) => {
									eprintln!("niri window hiding failed: {error}");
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

	/// Moves this process's windows to the bottom workspace of their output without focusing it.
	pub fn hide(&self) {
		let _ = self.0.send(Request::Hide);
	}

	/// Brings this process's windows to the focused workspace and focuses them. A direct tray
	/// action stays queued even when a batch is full.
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

fn park(socket: &Path, pid: u32) -> Result<()> {
	let mut sent = false;
	for (window, workspace) in windows_of(socket, pid)? {
		let workspaces = list(socket, "Workspaces")?;
		let Some(output) = workspaces
			.iter()
			.find(|ws| ws["id"].as_u64() == Some(workspace))
			.map(|ws| &ws["output"])
		else {
			continue;
		};
		let bottom = workspaces
			.iter()
			.filter(|ws| &ws["output"] == output)
			.max_by_key(|ws| ws["idx"].as_u64())
			.filter(|ws| ws["is_active"].as_bool() != Some(true))
			.and_then(|ws| ws["id"].as_u64());
		// An output showing its bottom workspace is not showing this window's, so the window
		// is already out of sight there; moving it in would put it on screen.
		if let Some(bottom) = bottom
			&& bottom != workspace
		{
			move_window(socket, window, bottom, false, &mut sent, None)?;
		}
	}
	Ok(())
}

fn restore(socket: &Path, pid: u32, valid: &Valid) -> Result<Restored> {
	let mut changed = false;
	let result = (|| -> Result<Restored> {
		let focused = list(socket, "Workspaces")?
			.iter()
			.find(|ws| ws["is_focused"].as_bool() == Some(true))
			.and_then(|ws| ws["id"].as_u64())
			.ok_or("niri reported no focused workspace")?;
		for (window, workspace) in windows_of(socket, pid)? {
			// A dismissal can land during the queries above; recheck before every window change.
			if !valid() {
				return Ok(if changed {
					Restored::Done
				} else {
					Restored::Cancelled
				});
			}
			if workspace != focused {
				move_window(socket, window, focused, true, &mut changed, Some(valid))?;
			}
			if !valid() {
				return Ok(if changed {
					Restored::Done
				} else {
					Restored::Cancelled
				});
			}
			action(
				socket,
				json!({ "FocusWindow": { "id": window } }),
				&mut changed,
				Some(valid),
			)?;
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

fn windows_of(socket: &Path, pid: u32) -> Result<Vec<(u64, u64)>> {
	Ok(list(socket, "Windows")?
		.iter()
		.filter(|window| window["pid"].as_u64() == Some(u64::from(pid)))
		.filter_map(|window| Some((window["id"].as_u64()?, window["workspace_id"].as_u64()?)))
		.collect())
}

fn move_window(
	socket: &Path,
	window: u64,
	workspace: u64,
	focus: bool,
	sent: &mut bool,
	valid: Option<&Valid>,
) -> Result<()> {
	action(
		socket,
		json!({ "MoveWindowToWorkspace": {
			"window_id": window,
			"reference": { "Id": workspace },
			"focus": focus,
		} }),
		sent,
		valid,
	)
}

fn action(socket: &Path, action: Value, sent: &mut bool, valid: Option<&Valid>) -> Result<()> {
	request(socket, &json!({ "Action": action }), sent, valid).map(drop)
}

fn list(socket: &Path, kind: &str) -> Result<Vec<Value>> {
	let mut sent = false;
	match request(socket, &json!(kind), &mut sent, None)?
		.get_mut(kind)
		.map(Value::take)
	{
		Some(Value::Array(items)) => Ok(items),
		_ => Err(format!("niri sent no {kind}").into()),
	}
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
	let mut reply: Value = serde_json::from_str(&line)?;
	if let Some(error) = reply.get("Err") {
		return Err(format!("niri refused the request: {error}").into());
	}
	reply
		.get_mut("Ok")
		.map(Value::take)
		.ok_or_else(|| "malformed niri reply".into())
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::os::unix::net::UnixListener;

	fn always() -> Valid {
		std::sync::Arc::new(|| true)
	}

	/// Serves one reply per connection and returns the requests niri would have received.
	fn serve(name: &str, replies: Vec<Value>) -> (PathBuf, std::thread::JoinHandle<Vec<Value>>) {
		let path =
			std::env::temp_dir().join(format!("serein-niri-{}-{name}.sock", std::process::id()));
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

	fn workspaces() -> Value {
		json!({ "Ok": { "Workspaces": [
			{ "id": 1, "idx": 1, "output": "eDP-1", "is_focused": true, "is_active": true },
			{ "id": 2, "idx": 2, "output": "eDP-1", "is_focused": false, "is_active": false },
			{ "id": 3, "idx": 1, "output": "HDMI-A-1", "is_focused": false, "is_active": true },
		] } })
	}

	fn windows(workspace: u64) -> Value {
		json!({ "Ok": { "Windows": [
			{ "id": 7, "pid": 42, "workspace_id": workspace },
			{ "id": 8, "pid": 43, "workspace_id": 1 },
		] } })
	}

	#[test]
	fn park_moves_own_window_to_bottom_workspace_of_its_output() {
		let handled = json!({ "Ok": "Handled" });
		let (path, server) = serve("park", vec![windows(1), workspaces(), handled]);
		park(&path, 42).unwrap();
		let received = server.join().unwrap();
		std::fs::remove_file(path).unwrap();
		assert_eq!(received[0], json!("Windows"));
		assert_eq!(
			received[2],
			json!({ "Action": { "MoveWindowToWorkspace": {
				"window_id": 7, "reference": { "Id": 2 }, "focus": false,
			} } })
		);
	}

	#[test]
	fn park_leaves_a_window_whose_output_shows_its_bottom_workspace() {
		// The window sits on workspace 1 while eDP-1 shows its empty bottom workspace 2.
		let shown_bottom = json!({ "Ok": { "Workspaces": [
			{ "id": 1, "idx": 1, "output": "eDP-1", "is_focused": false, "is_active": false },
			{ "id": 2, "idx": 2, "output": "eDP-1", "is_focused": true, "is_active": true },
		] } });
		let (path, server) = serve("shown-bottom", vec![windows(1), shown_bottom]);
		park(&path, 42).unwrap();
		let received = server.join().unwrap();
		std::fs::remove_file(path).unwrap();
		assert_eq!(received.len(), 2, "no move is sent: {received:?}");
	}

	#[test]
	fn restore_moves_window_back_and_focuses_it() {
		let handled = json!({ "Ok": "Handled" });
		let (path, server) = serve(
			"restore",
			vec![workspaces(), windows(2), handled.clone(), handled],
		);
		restore(&path, 42, &always()).unwrap();
		let received = server.join().unwrap();
		std::fs::remove_file(path).unwrap();
		assert_eq!(
			received[2],
			json!({ "Action": { "MoveWindowToWorkspace": {
				"window_id": 7, "reference": { "Id": 1 }, "focus": true,
			} } })
		);
		assert_eq!(
			received[3],
			json!({ "Action": { "FocusWindow": { "id": 7 } } })
		);
	}

	/// A dismissal during the window queries must stop the restore before any move or focus.
	#[test]
	fn restore_sends_no_window_change_when_invalidated() {
		let (path, server) = serve("invalid-restore", vec![workspaces(), windows(2)]);
		let invalid: Valid = std::sync::Arc::new(|| false);
		assert_eq!(
			restore(&path, 42, &invalid).unwrap(),
			Restored::Cancelled,
			"nothing changed, so an earlier Hide may still run"
		);
		let received = server.join().unwrap();
		std::fs::remove_file(path).unwrap();
		assert_eq!(received, vec![json!("Workspaces"), json!("Windows")]);
	}

	#[test]
	fn refused_request_fails_before_changing_the_window() {
		let (path, server) = serve("refused", vec![json!({ "Err": "no such window" })]);
		assert!(matches!(
			restore(&path, 42, &always()),
			Ok(Restored::Failed(_))
		));
		server.join().unwrap();
		std::fs::remove_file(path).unwrap();
	}

	/// A socket that cannot be reached proves no request was sent, so a tray Hide may still run.
	#[test]
	fn a_connect_failure_is_known_unsent() {
		let path =
			std::env::temp_dir().join(format!("serein-niri-missing-{}.sock", std::process::id()));
		let _ = std::fs::remove_file(&path);
		let mut sent = false;
		assert!(request(&path, &json!("Windows"), &mut sent, None).is_err());
		assert!(!sent, "connect failed before any write");
	}

	/// A dismissal during socket setup must not write the stale action.
	#[test]
	fn an_invalidated_request_is_not_written_after_connecting() {
		let path =
			std::env::temp_dir().join(format!("serein-niri-connected-{}.sock", std::process::id()));
		let _ = std::fs::remove_file(&path);
		let listener = UnixListener::bind(&path).unwrap();
		let invalid: Valid = std::sync::Arc::new(|| false);
		let mut sent = false;
		assert!(request(&path, &json!("Action"), &mut sent, Some(&invalid)).is_err());
		assert!(!sent, "the invalidated action was not written");
		drop(listener);
		std::fs::remove_file(path).unwrap();
	}

	/// A move that may already have applied must stop the batch, not fall back to an older Hide.
	#[test]
	fn a_move_error_after_sending_is_not_treated_as_no_change() {
		let (path, server) = serve(
			"ambiguous-move",
			vec![workspaces(), windows(2), json!({ "Err": "no such window" })],
		);
		assert!(restore(&path, 42, &always()).is_err());
		server.join().unwrap();
		std::fs::remove_file(path).unwrap();
	}
}
