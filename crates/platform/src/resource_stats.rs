//! Read-only sampling of this process's own resource use for the Settings resource
//! monitor. Only this process and its own descendants are measured; helper readings carry
//! the executable file name only, never a full path or a process id. Unavailable instead
//! of panicking when the OS refuses.
use diagnostics::resource::RawReading;
#[cfg(any(target_os = "windows", target_os = "linux"))]
use diagnostics::resource::{HelperReading, MAX_HELPERS};

/// Upper bound on process-table rows scanned per sample when looking for this
/// process's descendants; [`MAX_HELPERS`] caps how many are then measured.
#[cfg(any(target_os = "windows", target_os = "linux"))]
const MAX_SCAN: usize = 8192;

pub fn sample() -> RawReading {
	native::sample()
}

/// `/proc/<pid>/stat` fields after the parenthesised comm, which may contain spaces
/// and parentheses; the last `)` ends it.
#[cfg(any(target_os = "linux", test))]
fn stat_after_comm(text: &str) -> Option<Vec<String>> {
	let close = text.rfind(')')?;
	text.get(close + 2..)
		.map(|rest| rest.split_whitespace().map(str::to_owned).collect())
}

/// The comm between the first `(` and the last `)` of a `/proc/<pid>/stat` line.
#[cfg(any(target_os = "linux", test))]
fn comm_of(text: &str) -> String {
	let open = text.find('(');
	let close = text.rfind(')');
	match (open, close) {
		(Some(open), Some(close)) if close > open + 1 => {
			text.get(open + 1..close).unwrap_or_default().to_owned()
		}
		_ => String::new(),
	}
}

/// A `Key: value kB` field from `/proc/<pid>/status` or `smaps_rollup`, in KiB.
#[cfg(any(target_os = "linux", test))]
fn status_kib(text: &str, key: &str) -> Option<u64> {
	text.lines().find_map(|line| {
		line.strip_prefix(key)
			.and_then(|rest| rest.trim().strip_suffix("kB"))
			.and_then(|n| n.trim().parse().ok())
	})
}

/// A bare-count `Key: value` field (no unit suffix), such as `Threads:`.
#[cfg(any(target_os = "linux", test))]
fn status_count(text: &str, key: &str) -> Option<u64> {
	text.lines().find_map(|line| {
		line.strip_prefix(key)
			.and_then(|rest| rest.split_whitespace().next())
			.and_then(|n| n.parse().ok())
	})
}

#[cfg(target_os = "windows")]
mod native {
	use super::*;
	use std::time::Duration;
	use windows::{
		Win32::{
			Foundation::{CloseHandle, FILETIME, HANDLE},
			System::{
				Diagnostics::ToolHelp::{
					CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
					TH32CS_SNAPPROCESS, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First,
					Thread32Next,
				},
				ProcessStatus::{
					K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
				},
				Threading::{
					GetCurrentProcess, GetProcessTimes, OpenProcess, PROCESS_NAME_WIN32,
					PROCESS_QUERY_INFORMATION, PROCESS_VM_READ, QueryFullProcessImageNameW,
				},
			},
		},
		core::PWSTR,
	};

	#[allow(unsafe_code)]
	fn memory(handle: HANDLE) -> Option<(u64, u64)> {
		let mut counters = PROCESS_MEMORY_COUNTERS_EX {
			cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
			..Default::default()
		};
		// SAFETY: counters is writable for its size; the EX layout extends the base
		// layout the API writes through the first fields, and `cb` advertises it.
		let ok = unsafe {
			K32GetProcessMemoryInfo(
				handle,
				(&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX)
					.cast::<PROCESS_MEMORY_COUNTERS>(),
				counters.cb,
			)
		};
		ok.as_bool()
			.then_some((counters.WorkingSetSize as u64, counters.PrivateUsage as u64))
	}

	#[allow(unsafe_code)]
	fn times(handle: HANDLE) -> Option<(Duration, Duration)> {
		let (mut created, mut exit, mut kernel, mut user) = (
			FILETIME::default(),
			FILETIME::default(),
			FILETIME::default(),
			FILETIME::default(),
		);
		// SAFETY: all four out-pointers are writable FILETIMEs owned by this call.
		unsafe { GetProcessTimes(handle, &mut created, &mut exit, &mut kernel, &mut user) }.ok()?;
		Some((filetime(created), filetime(kernel) + filetime(user)))
	}

	fn filetime(value: FILETIME) -> Duration {
		// 100-nanosecond intervals since 1601; only differences are ever shown.
		Duration::from_nanos(
			(((value.dwHighDateTime as u64) << 32) | value.dwLowDateTime as u64) * 100,
		)
	}

	/// Thread counts per owning process from one snapshot, so a sample costs one
	/// system-wide thread enumeration however many helpers it lists.
	fn thread_counts() -> std::collections::BTreeMap<u32, u32> {
		let mut counts = std::collections::BTreeMap::new();
		#[allow(unsafe_code)]
		// SAFETY: snapshot handle is closed below; entry is fully initialized per call.
		let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) }) else {
			return counts;
		};
		let mut entry = THREADENTRY32 {
			dwSize: size_of::<THREADENTRY32>() as u32,
			..Default::default()
		};
		#[allow(unsafe_code)]
		unsafe {
			// SAFETY: see snapshot ownership above.
			let mut ok = Thread32First(snapshot, &mut entry).is_ok();
			let mut steps = 0u32;
			while ok && steps < 65_536 {
				*counts.entry(entry.th32OwnerProcessID).or_insert(0) += 1;
				steps += 1;
				ok = Thread32Next(snapshot, &mut entry).is_ok();
			}
			let _ = CloseHandle(snapshot);
		}
		counts
	}

	#[allow(unsafe_code)]
	fn image_name(handle: HANDLE) -> String {
		let mut buffer = [0u16; 512];
		let mut length = buffer.len() as u32;
		// SAFETY: buffer is writable for `length` UTF-16 units and outlives the call.
		let read = unsafe {
			QueryFullProcessImageNameW(
				handle,
				PROCESS_NAME_WIN32,
				PWSTR(buffer.as_mut_ptr()),
				&mut length,
			)
		};
		let full = read
			.ok()
			.and_then(|()| String::from_utf16(buffer.get(..length as usize)?).ok())
			.unwrap_or_default();
		// Only the file name leaves this function; a full path would carry the
		// owner's home directory into the reading.
		full.rsplit(['\\', '/'])
			.next()
			.unwrap_or_default()
			.to_owned()
	}

	fn descendants(root: u32) -> Vec<u32> {
		#[allow(unsafe_code)]
		let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
		let Ok(snapshot) = snapshot else {
			return Vec::new();
		};
		let mut all: Vec<(u32, u32)> = Vec::new();
		let mut entry = PROCESSENTRY32W {
			dwSize: size_of::<PROCESSENTRY32W>() as u32,
			..Default::default()
		};
		#[allow(unsafe_code)]
		unsafe {
			// SAFETY: snapshot handle owned here and closed below; entry is sized per call.
			let mut ok = Process32FirstW(snapshot, &mut entry).is_ok();
			let mut steps = 0usize;
			while ok && steps < MAX_SCAN {
				all.push((entry.th32ProcessID, entry.th32ParentProcessID));
				steps += 1;
				ok = steps < MAX_SCAN && Process32NextW(snapshot, &mut entry).is_ok();
			}
			let _ = CloseHandle(snapshot);
		}
		let mut found = Vec::new();
		let mut frontier = vec![root];
		while let Some(parent) = frontier.pop() {
			for &(pid, ppid) in &all {
				if ppid == parent && pid != root && !found.contains(&pid) {
					found.push(pid);
					frontier.push(pid);
					if found.len() >= MAX_HELPERS {
						return found;
					}
				}
			}
		}
		found
	}

	#[allow(unsafe_code)]
	fn helper(pid: u32, thread_count: Option<u32>) -> Option<HelperReading> {
		// SAFETY: no pointers are passed; a failed open returns an error, not a handle.
		let handle =
			unsafe { OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, false, pid) }.ok()?;
		// SAFETY: this function owns the successful OpenProcess result.
		let (mem, cpu, name) = unsafe {
			let mem = memory(handle);
			let cpu = times(handle).map(|(_, cpu)| cpu);
			let name = image_name(handle);
			let _ = CloseHandle(handle);
			(mem, cpu, name)
		};
		Some(HelperReading {
			label: name,
			working_set_bytes: mem.map(|(ws, _)| ws),
			cpu_time: cpu,
			thread_count,
		})
	}

	pub fn sample() -> RawReading {
		#[allow(unsafe_code)]
		// SAFETY: the pseudo-handle needs no closing and grants this process its own times.
		let current = unsafe { GetCurrentProcess() };
		let pid = std::process::id();
		let (uptime, cpu) = times(current).map_or((None, Duration::ZERO), |(c, cpu)| {
			(Some(creation_age(c)), cpu)
		});
		let mem = memory(current);
		let threads = thread_counts();
		let mut helpers: Vec<HelperReading> = descendants(pid)
			.iter()
			.filter_map(|&helper_pid| helper(helper_pid, threads.get(&helper_pid).copied()))
			.collect();
		helpers.truncate(MAX_HELPERS);
		RawReading {
			available: mem.is_some() || cpu > Duration::ZERO,
			working_set_bytes: mem.map(|(ws, _)| ws),
			private_bytes: mem.map(|(_, private)| private),
			cpu_time: cpu,
			thread_count: threads.get(&pid).copied(),
			uptime,
			helpers,
		}
	}

	#[allow(unsafe_code)]
	fn creation_age(created: Duration) -> Duration {
		// `filetime(created)` counts 100 ns units since 1601, so compare like-for-like
		// by re-reading the current system FILETIME through the same conversion.
		let now_ticks = {
			// SAFETY: no arguments; the returned FILETIME is owned by this call.
			let now =
				unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
			(((now.dwHighDateTime as u64) << 32) | now.dwLowDateTime as u64) * 100
		};
		Duration::from_nanos(now_ticks.saturating_sub(created.as_nanos() as u64))
	}
}

#[cfg(target_os = "linux")]
mod native {
	use super::*;
	use std::time::Duration;

	fn read(path: &str) -> Option<String> {
		std::fs::read_to_string(path).ok()
	}

	#[allow(unsafe_code)]
	fn ticks_per_second() -> f64 {
		unsafe extern "C" {
			safe fn sysconf(name: i32) -> i64;
		}
		// Declared safe above: _SC_CLK_TCK is a plain query with no pointers.
		let value = sysconf(2);
		if value > 0 { value as f64 } else { 100.0 }
	}

	#[allow(unsafe_code)]
	fn page_size() -> u64 {
		unsafe extern "C" {
			safe fn sysconf(name: i32) -> i64;
		}
		// Declared safe above: _SC_PAGESIZE is a plain query with no pointers.
		let value = sysconf(30);
		if value > 0 { value as u64 } else { 4096 }
	}

	fn statm_rss_kib(text: &str) -> Option<u64> {
		// statm columns: total, resident, shared, ... in pages.
		let resident_pages: u64 = text.split_whitespace().nth(1)?.parse().ok()?;
		Some(resident_pages * page_size() / 1024)
	}

	fn ppid_and_times(text: &str) -> Option<(u32, Duration, Duration)> {
		// After comm: state ppid pgrp ... utime(12th overall) stime starttime.
		let fields = stat_after_comm(text)?;
		let ppid: u32 = fields.get(1)?.parse().ok()?;
		let hz = ticks_per_second();
		let ticks = |index: usize| -> Option<Duration> {
			let raw: f64 = fields.get(index)?.parse().ok()?;
			Some(Duration::from_secs_f64(raw / hz))
		};
		Some((ppid, ticks(11)? + ticks(12)?, ticks(19)?))
	}

	fn reader(pid: u32, name: &str) -> Option<String> {
		read(&format!("/proc/{pid}/{name}"))
	}

	fn descendants(root: u32) -> Vec<u32> {
		let Ok(entries) = std::fs::read_dir("/proc") else {
			return Vec::new();
		};
		let mut all: Vec<(u32, u32)> = Vec::new();
		for entry in entries.flatten() {
			let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
				continue;
			};
			if let Some(stat) = reader(pid, "stat")
				&& let Some((ppid, _, _)) = ppid_and_times(&stat)
			{
				all.push((pid, ppid));
			}
			if all.len() >= MAX_SCAN {
				break;
			}
		}
		let mut found = Vec::new();
		let mut frontier = vec![root];
		while let Some(parent) = frontier.pop() {
			for &(pid, ppid) in &all {
				if ppid == parent && pid != root && !found.contains(&pid) {
					found.push(pid);
					frontier.push(pid);
					if found.len() >= MAX_HELPERS {
						return found;
					}
				}
			}
		}
		found
	}

	pub fn sample() -> RawReading {
		let pid = std::process::id();
		let Some(stat) = reader(pid, "stat") else {
			return RawReading::default();
		};
		let Some((_, cpu, start_ticks)) = ppid_and_times(&stat) else {
			return RawReading::default();
		};
		let status = reader(pid, "status").unwrap_or_default();
		let rss_kib = reader(pid, "statm")
			.and_then(|text| statm_rss_kib(&text))
			.or_else(|| status_kib(&status, "VmRSS:"));
		// Private memory is Private_Clean + Private_Dirty from smaps_rollup (the
		// pages only this process maps); without it, anonymous RSS is the closest
		// honest figure, and failing that the metric stays unknown.
		let private_kib = reader(pid, "smaps_rollup")
			.and_then(|rollup| {
				let clean = status_kib(&rollup, "Private_Clean:");
				let dirty = status_kib(&rollup, "Private_Dirty:");
				match (clean, dirty) {
					(Some(clean), Some(dirty)) => Some(clean + dirty),
					_ => None,
				}
			})
			.or_else(|| status_kib(&status, "RssAnon:"));
		let uptime = uptime(start_ticks);
		let mut helpers = Vec::new();
		for helper_pid in descendants(pid) {
			let Some(helper_stat) = reader(helper_pid, "stat") else {
				continue;
			};
			let helper_status = reader(helper_pid, "status").unwrap_or_default();
			let helper_rss = reader(helper_pid, "statm")
				.and_then(|text| statm_rss_kib(&text))
				.or_else(|| status_kib(&helper_status, "VmRSS:"));
			helpers.push(HelperReading {
				label: comm_of(&helper_stat),
				working_set_bytes: helper_rss.map(|kib| kib * 1024),
				cpu_time: ppid_and_times(&helper_stat).map(|(_, cpu, _)| cpu),
				thread_count: status_count(&helper_status, "Threads:")
					.map(|n| n.min(u32::MAX as u64) as u32),
			});
			if helpers.len() >= MAX_HELPERS {
				break;
			}
		}
		RawReading {
			available: true,
			working_set_bytes: rss_kib.map(|kib| kib * 1024),
			private_bytes: private_kib.map(|kib| kib * 1024),
			cpu_time: cpu,
			thread_count: status_count(&status, "Threads:").map(|n| n.min(u32::MAX as u64) as u32),
			uptime,
			helpers,
		}
	}

	fn uptime(start_ticks: Duration) -> Option<Duration> {
		// starttime is ticks since boot; /proc/uptime is seconds since boot.
		// Unreadable /proc/uptime means unknown uptime, never a fabricated zero.
		let text = read("/proc/uptime")?;
		let boot_secs: f64 = text.split_whitespace().next()?.parse().ok()?;
		Some(Duration::from_secs_f64(boot_secs).saturating_sub(start_ticks))
	}
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
mod native {
	use super::RawReading;

	pub fn sample() -> RawReading {
		RawReading::default()
	}
}

#[cfg(test)]
mod tests {
	use super::{comm_of, stat_after_comm, status_count, status_kib};

	/// A comm with spaces and a parenthesis must not shift the stat fields, and
	/// `Threads:` is a bare count while the memory fields carry a `kB` suffix.
	#[test]
	fn linux_stat_and_status_fixtures_parse() {
		let stat = "4242 (weird ) helper name) S 99 4242 4242 0 -1 4194304 100 0 0 0 50 25 0 0 20 3 0 1234567";
		assert_eq!(comm_of(stat), "weird ) helper name");
		let fields = stat_after_comm(stat).unwrap();
		assert_eq!(fields[0], "S");
		assert_eq!(fields[1], "99", "ppid follows the whole comm");
		assert_eq!(fields[11], "50", "utime position survives a spaced comm");

		let status = "Name:\thelper\nVmRSS:\t   2048 kB\nThreads:\t35\n";
		assert_eq!(status_kib(status, "VmRSS:"), Some(2048));
		assert_eq!(status_count(status, "Threads:"), Some(35));
		assert_eq!(
			status_kib(status, "Threads:"),
			None,
			"bare counts have no kB suffix"
		);
	}
}
