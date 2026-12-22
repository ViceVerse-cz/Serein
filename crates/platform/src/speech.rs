//! Reads one message aloud with the voice the operating system already has. The text goes to a
//! local speech program over a pipe, so it neither leaves the computer nor shows up in the
//! process list.
use std::{
	io::Write,
	process::{Child, Command, Stdio},
};

/// Longest text, in bytes, handed to the speech program; it always fits the pipe's buffer.
const MAX_BYTES: usize = 16 * 1024;

/// The message being read. Only one reads at a time; dropping this stops it.
#[derive(Default)]
pub struct Speech {
	child: Option<Child>,
}

/// Whether this computer has a speech program. Windows has none that a desktop client can
/// start without a script host, so the action stays hidden there.
pub fn available() -> bool {
	static AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
	*AVAILABLE.get_or_init(|| program().is_some())
}

#[cfg(target_os = "macos")]
fn program() -> Option<std::path::PathBuf> {
	Some(std::path::PathBuf::from("/usr/bin/say")).filter(|path| path.is_file())
}

#[cfg(target_os = "linux")]
fn program() -> Option<std::path::PathBuf> {
	["/usr/bin/spd-say", "/usr/local/bin/spd-say"]
		.into_iter()
		.map(std::path::PathBuf::from)
		.find(|path| path.is_file())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn program() -> Option<std::path::PathBuf> {
	None
}

fn bounded(text: &str) -> &str {
	&text[..text.floor_char_boundary(MAX_BYTES)]
}

impl Speech {
	/// Reads `text`, replacing whatever was being read.
	pub fn speak(&mut self, text: &str) {
		self.stop();
		let text = bounded(text.trim());
		let Some(program) = program().filter(|_| !text.is_empty()) else {
			return;
		};
		self.child = Command::new(program)
			.args(if cfg!(target_os = "linux") {
				&["--wait", "--pipe-mode"][..]
			} else {
				&["-f", "-"][..]
			})
			.stdin(Stdio::piped())
			.stdout(Stdio::null())
			.stderr(Stdio::null())
			.spawn()
			.ok();
		if let Some(mut pipe) = self.child.as_mut().and_then(|child| child.stdin.take()) {
			// The program may be gone already; there is nobody to tell then.
			let _ = pipe.write_all(text.as_bytes());
		}
	}
	pub fn stop(&mut self) {
		if let Some(mut child) = self.child.take() {
			let finished = matches!(child.try_wait(), Ok(Some(_)));
			if !finished {
				// Speech Dispatcher keeps talking after its client is gone.
				#[cfg(target_os = "linux")]
				if let Some(program) = program() {
					let _ = Command::new(program).arg("--cancel").status();
				}
				let _ = child.kill();
				let _ = child.wait();
			}
		}
	}
}

impl Drop for Speech {
	fn drop(&mut self) {
		self.stop();
	}
}

#[cfg(test)]
mod tests {
	#[test]
	fn long_text_is_cut_on_a_character_boundary() {
		let text = "é".repeat(super::MAX_BYTES);
		let cut = super::bounded(&format!("a{text}")).len();
		assert_eq!(cut, super::MAX_BYTES - 1);
	}
}
