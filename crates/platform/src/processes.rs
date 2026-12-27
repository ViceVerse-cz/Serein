//! Read-only enumeration of running executable paths for local game detection.
//! Never reads another process's memory, arguments, environment or open files.

/// Bounds both the syscall/parse work and the memory a hostile process table can force.
pub const MAX_PROCESSES: usize = 4096;
const MAX_PATH: usize = 512;

/// Executable paths of the processes visible to this user, in no particular order.
/// A partial list is normal: processes exit while the table is read.
pub fn running() -> std::io::Result<Vec<String>> {
	native::running()
}

fn accept(path: &str, into: &mut Vec<String>) {
	let path = path.trim();
	if path.is_empty()
		|| path.len() > MAX_PATH
		|| path.chars().any(char::is_control)
		|| into.len() >= MAX_PROCESSES
	{
		return;
	}
	into.push(path.to_owned());
}

#[cfg(any(target_os = "linux", test))]
fn accept_cmdline(reader: impl std::io::Read, into: &mut Vec<String>) -> std::io::Result<()> {
	use std::io::Read;

	// One extra byte distinguishes an overlong argv[0] from an exactly bounded path.
	let mut bytes = Vec::with_capacity(MAX_PATH + 1);
	reader.take((MAX_PATH + 1) as u64).read_to_end(&mut bytes)?;
	if let Some(first) = bytes.split(|byte| *byte == 0).next()
		&& first.len() <= MAX_PATH
		&& let Ok(first) = std::str::from_utf8(first)
	{
		accept(first, into);
	}
	Ok(())
}

/// The queried path when it is usable, otherwise the listed image name. The process id may
/// have been reused since enumeration ran, so the path must still name the listed image; a
/// path too long to be a saved executable would be dropped by matching and the picker,
/// where the short image name is not.
#[cfg(any(target_os = "windows", test))]
fn path_or_image(name: &str, path: Option<String>) -> String {
	path.filter(|path| {
		path.rsplit('\\')
			.next()
			.is_some_and(|file| file.eq_ignore_ascii_case(name))
			&& model::registered_games::normalize(path).is_some()
	})
	.unwrap_or_else(|| name.to_owned())
}

#[cfg(target_os = "linux")]
mod native {
	use super::{MAX_PROCESSES, accept, accept_cmdline};
	use std::fs;

	/// `/proc/<pid>/exe` is the real image; `cmdline`'s first word covers interpreted
	/// launches (and Wine/Proton, where the Windows executable only appears there).
	pub fn running() -> std::io::Result<Vec<String>> {
		let mut paths = Vec::new();
		for entry in fs::read_dir("/proc")? {
			if paths.len() >= MAX_PROCESSES {
				break;
			}
			let Ok(entry) = entry else { continue };
			let name = entry.file_name();
			let Some(name) = name.to_str() else { continue };
			if name.parse::<u32>().is_err() {
				continue;
			}
			let directory = entry.path();
			if let Ok(target) = fs::read_link(directory.join("exe"))
				&& let Some(target) = target.to_str()
			{
				accept(target, &mut paths);
			}
			// Bounded read: a command line may be megabytes, but only argv[0] is used.
			if let Ok(cmdline) = fs::File::open(directory.join("cmdline")) {
				let _ = accept_cmdline(cmdline, &mut paths);
			}
		}
		Ok(paths)
	}
}

#[cfg(target_os = "macos")]
mod native {
	use super::{MAX_PROCESSES, accept};
	use std::process::Command;

	/// `ps` reports the executable path of every process this user may see, without
	/// arguments and without the private-API entitlements a direct sysctl walk needs.
	pub fn running() -> std::io::Result<Vec<String>> {
		let output = Command::new("/bin/ps").args(["-Axo", "comm="]).output()?;
		if !output.status.success() {
			return Err(std::io::Error::other("process list is unavailable"));
		}
		let mut paths = Vec::new();
		for line in String::from_utf8_lossy(&output.stdout).lines() {
			if paths.len() >= MAX_PROCESSES {
				break;
			}
			accept(line, &mut paths);
		}
		Ok(paths)
	}
}

#[cfg(target_os = "windows")]
mod native {
	use super::{MAX_PATH, MAX_PROCESSES, accept, path_or_image};
	use windows::Win32::System::RemoteDesktop::{WTS_PROCESS_INFOW, WTSFreeMemory};

	/// The `WTSEnumerateProcessesW` result, freed exactly once, on drop.
	struct ProcessList(*mut WTS_PROCESS_INFOW);

	#[allow(unsafe_code)]
	impl Drop for ProcessList {
		fn drop(&mut self) {
			if !self.0.is_null() {
				// SAFETY: `self.0` came from a successful `WTSEnumerateProcessesW`
				// call in this module and is freed here, exactly once.
				unsafe { WTSFreeMemory(self.0.cast()) };
			}
		}
	}

	/// A process image name from WTS's NUL-terminated UTF-16 string. The scan
	/// stops at the terminator, or at the path bound if none appears first.
	#[allow(unsafe_code)]
	fn image_name(name: *mut u16) -> Option<String> {
		if name.is_null() {
			return None;
		}
		let mut length = 0;
		while length < MAX_PATH {
			// SAFETY: WTS guarantees a NUL-terminated string; the bound keeps
			// this read inside any plausible image name even if it did not.
			if unsafe { *name.add(length) } == 0 {
				break;
			}
			length += 1;
		}
		// SAFETY: the same guarantee; `length` UTF-16 units lead the string.
		String::from_utf16(unsafe { std::slice::from_raw_parts(name, length) }).ok()
	}

	/// The full image path, read through a handle that grants nothing but limited queries.
	/// `None` for a process this user may not query, such as one guarded by anti-cheat.
	#[allow(unsafe_code)]
	fn image_path(pid: u32) -> Option<String> {
		use windows::{
			Win32::{
				Foundation::CloseHandle,
				System::Threading::{
					OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
					QueryFullProcessImageNameW,
				},
			},
			core::PWSTR,
		};
		// SAFETY: no pointers are passed; a failed open returns an error, not a handle.
		let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
		let mut buffer = [0u16; MAX_PATH + 1];
		let mut length = buffer.len() as u32;
		// SAFETY: the buffer is writable for `length` UTF-16 units and outlives the call.
		let read = unsafe {
			QueryFullProcessImageNameW(
				process,
				PROCESS_NAME_WIN32,
				PWSTR(buffer.as_mut_ptr()),
				&mut length,
			)
		};
		// SAFETY: this function owns the successful OpenProcess result.
		let _ = unsafe { CloseHandle(process) };
		read.ok()?;
		String::from_utf16(buffer.get(..length as usize)?).ok()
	}

	/// `WTSEnumerateProcessesW` lists image names and ids in-process, so no
	/// helper process is spawned for a scan; the path is then read per process,
	/// because a bare name such as `gh.exe` or `cl.exe` is shared by unrelated
	/// programs and games. A process that cannot be queried keeps its bare
	/// image name. Session 0 holds only services, never a game the user is
	/// playing; Intel's `LMS.exe` service there otherwise matches "Last Man
	/// Standing".
	#[allow(unsafe_code)]
	pub fn running() -> std::io::Result<Vec<String>> {
		use windows::Win32::System::RemoteDesktop::WTSEnumerateProcessesW;

		let mut info: *mut WTS_PROCESS_INFOW = std::ptr::null_mut();
		let mut count: u32 = 0;
		// SAFETY: both out-pointers are writable for the call and outlive it.
		unsafe { WTSEnumerateProcessesW(None, 0, 1, &mut info, &mut count) }
			.map_err(std::io::Error::other)?;
		let processes = ProcessList(info);
		if info.is_null() {
			return Ok(Vec::new());
		}
		// SAFETY: on success `info` points to `count` entries owned by
		// `processes`, which frees them only after this slice is done.
		let entries = unsafe { std::slice::from_raw_parts(processes.0, count as usize) };
		let mut paths = Vec::new();
		for entry in entries {
			if paths.len() >= MAX_PROCESSES {
				break;
			}
			if entry.SessionId == 0 {
				continue;
			}
			if let Some(name) = image_name(entry.pProcessName.0) {
				accept(
					&path_or_image(&name, image_path(entry.ProcessId)),
					&mut paths,
				);
			}
		}
		Ok(paths)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// Detection tells `GitHub CLI\gh.exe` from `green hell\gh.exe` only by the directory.
	#[cfg(target_os = "windows")]
	#[test]
	fn windows_processes_are_listed_by_full_path() {
		let own = std::env::current_exe().unwrap();
		let own = own.to_str().unwrap();
		assert!(
			running()
				.unwrap()
				.iter()
				.any(|path| path.eq_ignore_ascii_case(own))
		);
	}

	/// Regression for #1130: enumeration must not spawn `tasklist.exe`. A poisoned
	/// `tasklist.exe` (a copy of cmd.exe) beside a copy of this test binary makes
	/// the old spawn-based enumeration pick it up and fail; native enumeration
	/// ignores it. The child run is this same test in a marked process.
	#[cfg(target_os = "windows")]
	#[test]
	fn windows_detection_ignores_a_poisoned_tasklist() {
		const CHILD: &str = "SEREIN_WINDOWS_TASKLIST_POISON_CHILD";
		if std::env::var_os(CHILD).is_some() {
			let own = std::env::current_exe().unwrap();
			let own = own.to_str().unwrap();
			assert!(
				running()
					.unwrap()
					.iter()
					.any(|path| path.eq_ignore_ascii_case(own))
			);
			return;
		}
		let root = tempfile::tempdir().unwrap();
		let system_root = std::env::var_os("SystemRoot").unwrap();
		std::fs::copy(
			std::path::PathBuf::from(&system_root).join(r"System32\cmd.exe"),
			root.path().join("tasklist.exe"),
		)
		.unwrap();
		// A copy of this test binary beside the poison: `Command` does not search the
		// working directory, but process creation searches the calling executable's
		// directory before `System32`, so the spawn-based enumeration finds the
		// poison while the native enumeration never looks for `tasklist.exe`.
		let child_exe = root.path().join("serein-windows-process-test.exe");
		std::fs::copy(std::env::current_exe().unwrap(), &child_exe).unwrap();
		// `module_path!` starts with the crate name, which the test harness omits.
		let full = format!(
			"{}::windows_detection_ignores_a_poisoned_tasklist",
			module_path!()
		);
		let test = full
			.split_once("::")
			.map_or(full.as_str(), |(_, rest)| rest);
		let output = std::process::Command::new(&child_exe)
			.args(["--exact", test, "--nocapture", "--test-threads=1"])
			.current_dir(root.path())
			.env(CHILD, "1")
			.env(
				"PATH",
				format!(
					"{};{}",
					root.path().display(),
					std::env::var_os("PATH")
						.unwrap_or_default()
						.to_string_lossy()
				),
			)
			.stdin(std::process::Stdio::null())
			.output()
			.unwrap();
		let stdout = String::from_utf8_lossy(&output.stdout);
		let stderr = String::from_utf8_lossy(&output.stderr);
		assert!(
			output.status.success() && stdout.contains("1 passed"),
			"child enumeration failed: status={} stdout={stdout} stderr={stderr}",
			output.status
		);
	}

	#[test]
	fn unusable_windows_paths_fall_back_to_the_image_name() {
		let path = |path: &str| path_or_image("game.exe", Some(path.to_owned()));
		assert_eq!(path(r"D:\Games\Game.EXE"), r"D:\Games\Game.EXE");
		// A reused process id names some other image.
		assert_eq!(path(r"C:\Windows\notepad.exe"), "game.exe");
		// 256 bytes is the longest executable a saved game may hold; non-ASCII directories
		// reach it well inside the Windows path limit.
		let at_limit = format!(r"C:\{}\game.exe", "x".repeat(244));
		assert_eq!(at_limit.len(), model::registered_games::MAX_EXECUTABLE);
		assert_eq!(path(&at_limit), at_limit);
		assert_eq!(
			path(&format!(r"C:\{}\game.exe", "x".repeat(245))),
			"game.exe"
		);
		assert_eq!(
			path(&format!(r"C:\{}\game.exe", "界".repeat(90))),
			"game.exe"
		);
		assert_eq!(path_or_image("game.exe", None), "game.exe");
	}

	#[test]
	fn cmdline_reads_are_bounded_and_only_accept_complete_first_paths() {
		let mut command = b"/usr/bin/game\0".to_vec();
		command.extend(vec![b'x'; 1024 * 1024]);
		let mut reader = std::io::Cursor::new(command);
		let mut paths = Vec::new();
		accept_cmdline(&mut reader, &mut paths).unwrap();
		assert_eq!(reader.position(), (MAX_PATH + 1) as u64);
		assert_eq!(paths, ["/usr/bin/game"]);

		let exact = vec![b'x'; MAX_PATH];
		accept_cmdline(exact.as_slice(), &mut paths).unwrap();
		let mut terminated = exact.clone();
		terminated.push(0);
		accept_cmdline(terminated.as_slice(), &mut paths).unwrap();
		assert_eq!(paths.len(), 3);
		assert_eq!(paths[1].len(), MAX_PATH);
		assert_eq!(paths[1], paths[2]);

		let overlong = vec![b'x'; MAX_PATH + 1];
		for invalid in [overlong.as_slice(), b"\xff\0", b"\0", b""] {
			accept_cmdline(invalid, &mut paths).unwrap();
		}
		assert_eq!(paths.len(), 3);

		{
			let mut paths = Vec::new();
			accept("", &mut paths);
			accept("  ", &mut paths);
			accept("/usr/bin/game\u{7}", &mut paths);
			accept(&"x".repeat(MAX_PATH + 1), &mut paths);
			assert!(paths.is_empty());
			accept("  /usr/bin/game  ", &mut paths);
			assert_eq!(paths, ["/usr/bin/game"]);
			let mut full = vec![String::new(); MAX_PROCESSES];
			accept("/usr/bin/game", &mut full);
			assert_eq!(full.len(), MAX_PROCESSES);
		}
	}
}
