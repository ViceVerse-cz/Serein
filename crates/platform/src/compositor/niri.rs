//! niri hiding through its IPC socket. niri has no minimize and no hidden workspace, so a
//! hidden window is parked on the empty workspace niri keeps at the bottom of each output.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const TIMEOUT: std::time::Duration = std::time::Duration::from_millis(500);
/// niri replies with one JSON line; window and workspace lists stay far below this.
const REPLY_LIMIT: u64 = 4 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct Niri(PathBuf);

impl Niri {
	pub fn detect() -> Option<Self> {
		let socket = PathBuf::from(std::env::var_os("NIRI_SOCKET")?);
		socket.exists().then_some(Self(socket))
	}

	/// Moves this process's windows to the bottom workspace of their output without focusing it.
	pub fn hide(&self) {
		self.run(|socket| park(socket, std::process::id()));
	}

	/// Brings this process's windows to the focused workspace and focuses them.
	pub fn show(&self) {
		self.run(|socket| restore(socket, std::process::id()));
	}

	fn run(&self, command: impl FnOnce(&Path) -> Result<()> + Send + 'static) {
		let socket = self.0.clone();
		// Local socket traffic stays off the render thread; a stalled compositor must not stall the UI.
		std::thread::spawn(move || {
			if let Err(error) = command(&socket) {
				eprintln!("niri window hiding failed: {error}");
			}
		});
	}
}

fn park(socket: &Path, pid: u32) -> Result<()> {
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
			.and_then(|ws| ws["id"].as_u64());
		if let Some(bottom) = bottom
			&& bottom != workspace
		{
			move_window(socket, window, bottom, false)?;
		}
	}
	Ok(())
}

fn restore(socket: &Path, pid: u32) -> Result<()> {
	let focused = list(socket, "Workspaces")?
		.iter()
		.find(|ws| ws["is_focused"].as_bool() == Some(true))
		.and_then(|ws| ws["id"].as_u64())
		.ok_or("niri reported no focused workspace")?;
	for (window, workspace) in windows_of(socket, pid)? {
		if workspace != focused {
			move_window(socket, window, focused, true)?;
		}
		action(socket, json!({ "FocusWindow": { "id": window } }))?;
	}
	Ok(())
}

fn windows_of(socket: &Path, pid: u32) -> Result<Vec<(u64, u64)>> {
	Ok(list(socket, "Windows")?
		.iter()
		.filter(|window| window["pid"].as_u64() == Some(u64::from(pid)))
		.filter_map(|window| Some((window["id"].as_u64()?, window["workspace_id"].as_u64()?)))
		.collect())
}

fn move_window(socket: &Path, window: u64, workspace: u64, focus: bool) -> Result<()> {
	action(
		socket,
		json!({ "MoveWindowToWorkspace": {
			"window_id": window,
			"reference": { "Id": workspace },
			"focus": focus,
		} }),
	)
}

fn action(socket: &Path, action: Value) -> Result<()> {
	request(socket, &json!({ "Action": action })).map(drop)
}

fn list(socket: &Path, kind: &str) -> Result<Vec<Value>> {
	match request(socket, &json!(kind))?
		.get_mut(kind)
		.map(Value::take)
	{
		Some(Value::Array(items)) => Ok(items),
		_ => Err(format!("niri sent no {kind}").into()),
	}
}

fn request(socket: &Path, request: &Value) -> Result<Value> {
	let mut stream = UnixStream::connect(socket)?;
	stream.set_read_timeout(Some(TIMEOUT))?;
	stream.set_write_timeout(Some(TIMEOUT))?;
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
			{ "id": 1, "idx": 1, "output": "eDP-1", "is_focused": true },
			{ "id": 2, "idx": 2, "output": "eDP-1", "is_focused": false },
			{ "id": 3, "idx": 1, "output": "HDMI-A-1", "is_focused": false },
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
	fn restore_moves_window_back_and_focuses_it() {
		let handled = json!({ "Ok": "Handled" });
		let (path, server) = serve(
			"restore",
			vec![workspaces(), windows(2), handled.clone(), handled],
		);
		restore(&path, 42).unwrap();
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

	#[test]
	fn refused_request_is_an_error() {
		let (path, server) = serve("refused", vec![json!({ "Err": "no such window" })]);
		assert!(restore(&path, 42).is_err());
		server.join().unwrap();
		std::fs::remove_file(path).unwrap();
	}
}
