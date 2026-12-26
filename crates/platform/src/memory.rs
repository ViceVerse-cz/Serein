//! Allocator tuning and memory trimming for a long-running client that decodes media across
//! background threads. Linux GNU tunes glibc arenas/thresholds; Windows compacts the process heap
//! periodically and trims the working set when the window is minimized or hidden to the tray.

/// How often freed heap memory is compacted or returned while the client runs.
#[cfg(any(all(target_os = "linux", target_env = "gnu"), target_os = "windows"))]
const TRIM_INTERVAL: std::time::Duration = std::time::Duration::from_secs(30);

#[cfg(all(target_os = "linux", target_env = "gnu"))]
type TrimSignal = (std::sync::Mutex<bool>, std::sync::Condvar);

#[cfg(all(target_os = "linux", target_env = "gnu"))]
static TRIM_SIGNAL: std::sync::OnceLock<std::sync::Arc<TrimSignal>> = std::sync::OnceLock::new();

#[cfg(target_os = "windows")]
#[derive(Default)]
struct WinTrimRequest {
	compact: bool,
	trim_ws: bool,
}

#[cfg(target_os = "windows")]
type WinTrimSignal = (std::sync::Mutex<WinTrimRequest>, std::sync::Condvar);

#[cfg(target_os = "windows")]
static WIN_TRIM_SIGNAL: std::sync::OnceLock<std::sync::Arc<WinTrimSignal>> =
	std::sync::OnceLock::new();

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
fn win_trim(trim_working_set: bool) {
	use std::ffi::c_void;
	unsafe extern "system" {
		fn GetProcessHeap() -> *mut c_void;
		fn HeapCompact(heap: *mut c_void, flags: u32) -> usize;
		fn GetCurrentProcess() -> *mut c_void;
		fn SetProcessWorkingSetSize(process: *mut c_void, min: usize, max: usize) -> i32;
	}
	// SAFETY: GetProcessHeap returns the default process heap handle; HeapCompact with flags=0
	// is thread-safe for the default synchronized process heap.
	unsafe {
		let heap = GetProcessHeap();
		if !heap.is_null() {
			HeapCompact(heap, 0);
		}
		if trim_working_set {
			// Passing (SIZE_T)-1 for both bounds instructs Windows to trim unused resident pages.
			SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
		}
	}
}

/// Applied once at startup, before worker threads exist.
#[allow(unsafe_code)]
pub fn tune_allocator() {
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	{
		static INIT: std::sync::Once = std::sync::Once::new();
		INIT.call_once(|| {
			const M_MMAP_THRESHOLD: i32 = -3;
			const M_ARENA_MAX: i32 = -8;
			const PR_SET_THP_DISABLE: i32 = 41;
			unsafe extern "C" {
				fn mallopt(param: i32, value: i32) -> i32;
				fn prctl(option: i32, ...) -> i32;
			}
			// SAFETY: mallopt only changes allocator tuning and is called before other threads;
			// PR_SET_THP_DISABLE only sets a process flag and takes no pointers.
			unsafe {
				mallopt(M_MMAP_THRESHOLD, 256 * 1024);
				mallopt(M_ARENA_MAX, 4);
				prctl(PR_SET_THP_DISABLE, 1usize, 0usize, 0usize, 0usize);
			}
			let signal =
				std::sync::Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
			let worker_signal = std::sync::Arc::clone(&signal);
			if std::thread::Builder::new()
				.name("serein-memory".into())
				.spawn(move || {
					let (lock, condvar) = &*worker_signal;
					loop {
						let requested = lock.lock().unwrap_or_else(|e| e.into_inner());
						let (mut requested, _) = condvar
							.wait_timeout_while(requested, TRIM_INTERVAL, |r| !*r)
							.unwrap_or_else(|e| e.into_inner());
						*requested = false;
						drop(requested);
						trim_now();
					}
				})
				.is_ok()
			{
				let _ = TRIM_SIGNAL.set(signal);
			}
		});
	}
	#[cfg(target_os = "windows")]
	{
		static INIT: std::sync::Once = std::sync::Once::new();
		INIT.call_once(|| {
			let signal = std::sync::Arc::new((
				std::sync::Mutex::new(WinTrimRequest::default()),
				std::sync::Condvar::new(),
			));
			let worker_signal = std::sync::Arc::clone(&signal);
			if std::thread::Builder::new()
				.name("serein-memory".into())
				.spawn(move || {
					let (lock, condvar) = &*worker_signal;
					loop {
						let requested = lock.lock().unwrap_or_else(|e| e.into_inner());
						let (mut requested, _) = condvar
							.wait_timeout_while(requested, TRIM_INTERVAL, |r| {
								!r.compact && !r.trim_ws
							})
							.unwrap_or_else(|e| e.into_inner());
						let trim_ws = requested.trim_ws;
						requested.compact = false;
						requested.trim_ws = false;
						drop(requested);
						win_trim(trim_ws);
					}
				})
				.is_ok()
			{
				let _ = WIN_TRIM_SIGNAL.set(signal);
			}
		});
	}
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[allow(unsafe_code)]
fn trim_now() {
	unsafe extern "C" {
		fn malloc_trim(pad: usize) -> i32;
	}
	// SAFETY: glibc's malloc_trim is thread-safe and only releases free pages.
	unsafe {
		malloc_trim(0);
	}
}

/// Returns freed allocator memory to the system, such as once playback, a poster batch, or
/// idle artwork eviction ends.
pub fn release_freed_memory() {
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	{
		if let Some(signal) = TRIM_SIGNAL.get() {
			let (lock, condvar) = &**signal;
			let mut requested = lock.lock().unwrap_or_else(|e| e.into_inner());
			*requested = true;
			condvar.notify_one();
		} else {
			trim_now();
		}
	}
	#[cfg(target_os = "windows")]
	{
		if let Some(signal) = WIN_TRIM_SIGNAL.get() {
			let (lock, condvar) = &**signal;
			let mut requested = lock.lock().unwrap_or_else(|e| e.into_inner());
			requested.compact = true;
			condvar.notify_one();
		} else {
			win_trim(false);
		}
	}
}

/// Aggressively compacts freed heap memory and trims the OS working set while the window is
/// minimized or hidden to the tray.
pub fn release_hidden_memory() {
	#[cfg(target_os = "windows")]
	{
		if let Some(signal) = WIN_TRIM_SIGNAL.get() {
			let (lock, condvar) = &**signal;
			let mut requested = lock.lock().unwrap_or_else(|e| e.into_inner());
			requested.compact = true;
			requested.trim_ws = true;
			condvar.notify_one();
		} else {
			win_trim(true);
		}
	}
	#[cfg(not(target_os = "windows"))]
	{
		release_freed_memory();
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn memory_trim_helpers_run_without_panicking() {
		tune_allocator();
		release_freed_memory();
		release_hidden_memory();
	}
}
