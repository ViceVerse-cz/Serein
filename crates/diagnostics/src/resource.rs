//! Live self-resource readings: pure maths over injected OS readings, a bounded history
//! ring, and a plain-text snapshot that is safe to paste into a bug report.
//!
//! Nothing here knows how the operating system was asked. The platform crate supplies
//! [`RawReading`] values; this module turns consecutive readings into CPU percentages,
//! keeps at most [`MAX_SAMPLES`] of them, and formats numbers. A reading never carries a
//! process id, a full path, an account or channel identifier, so a snapshot cannot leak
//! one by construction.

use std::{
	collections::VecDeque,
	fmt::Write as _,
	time::{Duration, Instant},
};

/// How often the monitor may be sampled. Sampling happens only on frames; nothing runs
/// in the background between frames.
pub const SAMPLE_INTERVAL: Duration = Duration::from_secs(1);
/// Samples kept for the sparkline: about two minutes at the sampling interval.
pub const MAX_SAMPLES: usize = 120;
/// Helper processes listed per sample, so a process table cannot force allocations.
pub const MAX_HELPERS: usize = 32;
/// Characters kept from a helper's executable name.
const MAX_HELPER_LABEL: usize = 32;

/// One helper (child or descendant) process reading, as the platform measured it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HelperReading {
	/// Executable file name only (never a path), sanitized by [`helper_label`].
	pub label: String,
	pub working_set_bytes: Option<u64>,
	pub cpu_time: Option<Duration>,
	pub thread_count: Option<u32>,
}

/// One instant of OS readings for this process, before any CPU maths.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RawReading {
	/// `false` when the platform cannot measure this process at all.
	pub available: bool,
	pub working_set_bytes: Option<u64>,
	pub private_bytes: Option<u64>,
	/// Cumulative processor time (user + kernel/system) since process start.
	pub cpu_time: Duration,
	pub thread_count: Option<u32>,
	pub uptime: Option<Duration>,
	pub helpers: Vec<HelperReading>,
}

/// Bounded in-app counters Serein already tracks, read at the same instant.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AppCounters {
	/// Active plus dormant timeline rows.
	pub resident_rows: u64,
	/// Estimated bytes held by those rows.
	pub resident_bytes: u64,
	/// Decoded image working sets held in memory.
	pub image_working_set_bytes: u64,
	/// GPU textures allocated by the UI.
	pub texture_bytes: u64,
	pub texture_count: u64,
	/// Bytes of the on-disk image caches, when the host has measured them.
	pub disk_cache_bytes: Option<u64>,
	pub gateway_connected: bool,
}

/// One helper process in a stored sample, with its CPU share computed.
#[derive(Clone, Debug, PartialEq)]
pub struct HelperSample {
	pub label: String,
	pub working_set_bytes: Option<u64>,
	pub cpu_percent: Option<f64>,
	pub thread_count: Option<u32>,
}

/// One stored sample: OS readings, computed CPU shares and the app counters of its instant.
#[derive(Clone, Debug, PartialEq)]
pub struct Sample {
	pub available: bool,
	pub working_set_bytes: Option<u64>,
	pub private_bytes: Option<u64>,
	/// Percentage of one logical core since the previous sample; `None` for the first
	/// sample, a zero-length interval, or a counter that went backwards.
	pub cpu_percent: Option<f64>,
	pub thread_count: Option<u32>,
	pub uptime: Option<Duration>,
	pub helpers: Vec<HelperSample>,
	pub counters: AppCounters,
}

/// Percentage of one core between two cumulative CPU times over an elapsed interval.
/// A backwards counter (reset, wrapped, or a reused reading) yields `None`.
pub fn cpu_percent(previous_cpu: Duration, cpu: Duration, elapsed: Duration) -> Option<f64> {
	let elapsed = elapsed.as_secs_f64();
	if elapsed <= 0.0 {
		return None;
	}
	let delta = cpu.checked_sub(previous_cpu)?.as_secs_f64();
	Some((delta / elapsed * 100.0).clamp(0.0, f64::MAX))
}

/// The safe label for a helper: its file name with directories, control characters and
/// overlong tails removed. An empty result becomes `helper`.
pub fn helper_label(raw: &str) -> String {
	let name = raw
		.rsplit(['/', '\\'])
		.next()
		.unwrap_or_default()
		.trim()
		.chars()
		.filter(|c| !c.is_control())
		.take(MAX_HELPER_LABEL)
		.collect::<String>();
	if name.is_empty() {
		"helper".to_owned()
	} else {
		name
	}
}

/// `123 B`, `1.5 KiB`, `2.0 GiB`: one decimal place above the byte range.
pub fn format_bytes(bytes: u64) -> String {
	const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
	let mut value = bytes as f64;
	let mut unit = 0;
	while value >= 1024.0 && unit < UNITS.len() - 1 {
		value /= 1024.0;
		unit += 1;
	}
	if unit == 0 {
		format!("{bytes} B")
	} else {
		format!("{value:.1} {}", UNITS[unit])
	}
}

/// `45 s`, `3 m 05 s`, `1 h 02 m`: the largest two units, enough for a report line.
pub fn format_duration(duration: Duration) -> String {
	let secs = duration.as_secs();
	let (hours, minutes, seconds) = (secs / 3600, secs % 3600 / 60, secs % 60);
	if hours > 0 {
		format!("{hours} h {minutes:02} m")
	} else if minutes > 0 {
		format!("{minutes} m {seconds:02} s")
	} else {
		format!("{seconds} s")
	}
}

fn opt_bytes(value: Option<u64>) -> String {
	value.map_or_else(|| "unknown".to_owned(), format_bytes)
}

fn opt_percent(value: Option<f64>) -> String {
	value.map_or_else(|| "unknown".to_owned(), |p| format!("{p:.1}%"))
}

/// The bounded sample history and the previous reading CPU shares are computed against.
#[derive(Default)]
pub struct Monitor {
	samples: VecDeque<Sample>,
	previous: Option<RawReading>,
	previous_at: Option<Instant>,
}

impl Monitor {
	pub fn new() -> Self {
		Self::default()
	}

	pub fn latest(&self) -> Option<&Sample> {
		self.samples.back()
	}

	pub fn samples(&self) -> impl Iterator<Item = &Sample> {
		self.samples.iter()
	}

	pub fn len(&self) -> usize {
		self.samples.len()
	}

	pub fn is_empty(&self) -> bool {
		self.samples.is_empty()
	}

	/// Whether `now` is at least one interval past the last ingested reading (or none was
	/// ingested yet). The caller still only samples on frames it is already drawing.
	pub fn due(&self, now: Instant) -> bool {
		self.previous_at
			.is_none_or(|at| now.duration_since(at) >= SAMPLE_INTERVAL)
	}

	/// Folds one raw reading into a stored sample, computing CPU shares against the
	/// previous reading. The ring keeps the newest [`MAX_SAMPLES`]; helper lists are
	/// matched to their previous CPU times by label, first unused match first.
	pub fn ingest(&mut self, raw: RawReading, counters: AppCounters, now: Instant) -> &Sample {
		let elapsed = self
			.previous_at
			.map_or(Duration::ZERO, |at| now.duration_since(at));
		// An interval far longer than the sampling cadence (the page was closed, or a
		// reading waited unconsumed) would average CPU over the whole absence; treat
		// such a reading like a first sample instead.
		let fresh_interval = elapsed <= SAMPLE_INTERVAL * 2;
		let own_cpu = match &self.previous {
			Some(previous) if raw.available && previous.available && fresh_interval => {
				cpu_percent(previous.cpu_time, raw.cpu_time, elapsed)
			}
			_ => None,
		};
		let mut previous_helpers: Vec<Option<Duration>> = self
			.previous
			.as_ref()
			.map_or_else(Vec::new, |p| p.helpers.iter().map(|h| h.cpu_time).collect());
		let mut helpers = Vec::with_capacity(raw.helpers.len().min(MAX_HELPERS));
		for helper in raw.helpers.iter().take(MAX_HELPERS) {
			let label = helper_label(&helper.label);
			let previous_cpu = self.previous.as_ref().and_then(|previous| {
				previous
					.helpers
					.iter()
					.zip(previous_helpers.iter_mut())
					.find_map(|(prev, slot)| {
						// Skip slots an earlier same-label helper already took, so
						// every duplicate-named helper gets its own previous time.
						if slot.is_some() && helper_label(&prev.label) == label {
							slot.take()
						} else {
							None
						}
					})
			});
			let percent = match (previous_cpu, helper.cpu_time) {
				(Some(prev), Some(cpu)) if raw.available && fresh_interval => {
					cpu_percent(prev, cpu, elapsed)
				}
				_ => None,
			};
			helpers.push(HelperSample {
				label,
				working_set_bytes: helper.working_set_bytes,
				cpu_percent: percent,
				thread_count: helper.thread_count,
			});
		}
		let sample = Sample {
			available: raw.available,
			working_set_bytes: raw.working_set_bytes,
			private_bytes: raw.private_bytes,
			cpu_percent: own_cpu,
			thread_count: raw.thread_count,
			uptime: raw.uptime,
			helpers,
			counters,
		};
		self.previous_at = Some(now);
		self.previous = Some(raw);
		if self.samples.len() >= MAX_SAMPLES {
			self.samples.pop_front();
		}
		self.samples.push_back(sample);
		self.samples.back().expect("just pushed")
	}

	/// A plain-text snapshot of the newest sample, for a bug report. Fixed English labels
	/// (like the diagnostic log), numbers only: no ids, paths, names or timestamps.
	pub fn snapshot_text(&self, platform: &str) -> Option<String> {
		let sample = self.latest()?;
		let counters = sample.counters;
		let mut text = String::from("Serein resource use\n");
		let _ = writeln!(text, "Platform: {platform}");
		if !sample.available {
			text.push_str("Process readings: unavailable on this platform\n");
		} else {
			let _ = writeln!(
				text,
				"Working set: {}  Private: {}",
				opt_bytes(sample.working_set_bytes),
				opt_bytes(sample.private_bytes)
			);
			let _ = writeln!(
				text,
				"CPU: {} of one core  Threads: {}  Uptime: {}",
				opt_percent(sample.cpu_percent),
				sample
					.thread_count
					.map_or_else(|| "unknown".to_owned(), |n| n.to_string()),
				sample
					.uptime
					.map_or_else(|| "unknown".to_owned(), format_duration)
			);
			if sample.helpers.is_empty() {
				text.push_str("Helper processes: none\n");
			} else {
				let _ = writeln!(text, "Helper processes: {}", sample.helpers.len());
				for helper in &sample.helpers {
					let _ = writeln!(
						text,
						"  {}: {} working set, {} CPU, {} threads",
						helper.label,
						opt_bytes(helper.working_set_bytes),
						opt_percent(helper.cpu_percent),
						helper
							.thread_count
							.map_or_else(|| "unknown".to_owned(), |n| n.to_string())
					);
				}
			}
		}
		let _ = writeln!(
			text,
			"Resident timeline: {} rows, {}",
			counters.resident_rows,
			format_bytes(counters.resident_bytes)
		);
		let _ = writeln!(
			text,
			"Image working sets: {}  Textures: {} ({} items)",
			format_bytes(counters.image_working_set_bytes),
			format_bytes(counters.texture_bytes),
			counters.texture_count
		);
		match counters.disk_cache_bytes {
			Some(bytes) => {
				let _ = writeln!(text, "Disk image caches: {}", format_bytes(bytes));
			}
			None => text.push_str("Disk image caches: unknown\n"),
		}
		let _ = writeln!(
			text,
			"Gateway: {}",
			if counters.gateway_connected {
				"connected"
			} else {
				"not connected"
			}
		);
		let _ = writeln!(text, "Samples kept: {}", self.len());
		Some(text)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn raw(cpu_secs: f64, working_set: u64) -> RawReading {
		RawReading {
			available: true,
			working_set_bytes: Some(working_set),
			private_bytes: Some(working_set + 1024),
			cpu_time: Duration::from_secs_f64(cpu_secs),
			thread_count: Some(4),
			uptime: Some(Duration::from_secs(61)),
			helpers: vec![],
		}
	}

	fn counters() -> AppCounters {
		AppCounters {
			resident_rows: 100,
			resident_bytes: 2048,
			image_working_set_bytes: 1024,
			texture_bytes: 4096,
			texture_count: 3,
			disk_cache_bytes: Some(8192),
			gateway_connected: true,
		}
	}

	#[test]
	fn cpu_percent_is_over_one_core_and_rejects_bad_intervals() {
		let one = Duration::from_secs(1);
		// Half a second of CPU over a one-second interval is 50% of one core.
		assert_eq!(
			cpu_percent(Duration::ZERO, Duration::from_millis(500), one),
			Some(50.0)
		);
		// Saturating all cores can exceed 100%; the value is not clamped to one core.
		assert_eq!(
			cpu_percent(Duration::ZERO, Duration::from_secs(3), one),
			Some(300.0)
		);
		assert_eq!(
			cpu_percent(Duration::from_secs(2), Duration::from_secs(1), one),
			None
		);
		assert_eq!(cpu_percent(Duration::ZERO, one, Duration::ZERO), None);
	}

	#[test]
	fn ingest_computes_shares_drops_oldest_and_bounds_helpers() {
		let start = Instant::now();
		let mut monitor = Monitor::new();
		assert!(monitor.due(start));
		let mut first = raw(0.0, 1024);
		first.helpers = (0..MAX_HELPERS + 5)
			.map(|n| HelperReading {
				label: format!(r"C:\Users\someone\helper-{n}.exe"),
				working_set_bytes: Some(512),
				cpu_time: Some(Duration::ZERO),
				thread_count: Some(1),
			})
			.collect();
		let sample = monitor.ingest(first, counters(), start);
		assert_eq!(sample.cpu_percent, None, "first sample has no interval");
		assert_eq!(sample.helpers.len(), MAX_HELPERS);
		assert_eq!(
			sample.helpers[0].label, "helper-0.exe",
			"directories are stripped"
		);
		assert!(!monitor.due(start), "due again only after the interval");

		let mut second = raw(0.25, 2048);
		second.helpers = vec![HelperReading {
			label: "helper-0.exe".into(),
			working_set_bytes: Some(768),
			cpu_time: Some(Duration::from_millis(100)),
			thread_count: Some(2),
		}];
		let sample = monitor.ingest(second, counters(), start + Duration::from_millis(500));
		assert_eq!(sample.cpu_percent, Some(50.0));
		assert_eq!(sample.helpers[0].cpu_percent, Some(20.0));
		assert_eq!(sample.working_set_bytes, Some(2048));

		for n in 0..200 {
			monitor.ingest(
				raw(n as f64 / 10.0, 1024 + n),
				counters(),
				start + Duration::from_secs(2 + n),
			);
		}
		assert_eq!(monitor.len(), MAX_SAMPLES);
	}

	#[test]
	fn duplicate_helper_labels_each_get_their_own_cpu_share() {
		let start = Instant::now();
		let helper = |cpu_ms: u64| HelperReading {
			label: "msedgewebview2.exe".into(),
			working_set_bytes: Some(1024),
			cpu_time: Some(Duration::from_millis(cpu_ms)),
			thread_count: Some(1),
		};
		let mut monitor = Monitor::new();
		let mut first = raw(0.0, 1024);
		first.helpers = vec![helper(0), helper(100)];
		monitor.ingest(first, counters(), start);
		let mut second = raw(0.0, 1024);
		second.helpers = vec![helper(100), helper(300)];
		let sample = monitor.ingest(second, counters(), start + Duration::from_millis(500));
		assert_eq!(sample.helpers[0].cpu_percent, Some(20.0));
		assert_eq!(sample.helpers[1].cpu_percent, Some(40.0));
	}

	#[test]
	fn unavailable_readings_still_record_counters_without_cpu() {
		let now = Instant::now();
		let mut monitor = Monitor::new();
		monitor.ingest(raw(1.0, 1024), counters(), now);
		let mut gone = raw(2.0, 1024);
		gone.available = false;
		gone.working_set_bytes = None;
		let sample = monitor.ingest(gone, counters(), now + SAMPLE_INTERVAL);
		assert!(!sample.available);
		assert_eq!(sample.cpu_percent, None);
		assert_eq!(sample.counters.resident_rows, 100);
		// A reading after a long absence is a first sample again, not an average
		// over the whole interval.
		let mut monitor = Monitor::new();
		monitor.ingest(raw(1.0, 1024), counters(), now);
		let back = monitor.ingest(raw(3.0, 1024), counters(), now + Duration::from_secs(3600));
		assert_eq!(back.cpu_percent, None);
	}

	#[test]
	fn formatting_rounds_bytes_and_durations() {
		assert_eq!(format_bytes(1023), "1023 B");
		assert_eq!(format_bytes(1536), "1.5 KiB");
		assert_eq!(format_bytes(3 * 1024 * 1024 + 512 * 1024), "3.5 MiB");
		assert_eq!(format_bytes(2 * 1024 * 1024 * 1024), "2.0 GiB");
		assert_eq!(format_duration(Duration::from_secs(45)), "45 s");
		assert_eq!(format_duration(Duration::from_secs(185)), "3 m 05 s");
		assert_eq!(format_duration(Duration::from_secs(3725)), "1 h 02 m");
	}

	#[test]
	fn helper_labels_never_keep_directories_or_controls() {
		assert_eq!(
			helper_label(r"C:\Users\james\app\WebView.exe"),
			"WebView.exe"
		);
		assert_eq!(helper_label("/home/james/helper"), "helper");
		assert_eq!(helper_label(""), "helper");
		assert_eq!(helper_label("bad\u{7}name"), "badname");
		assert_eq!(
			helper_label(&"x".repeat(100)).chars().count(),
			MAX_HELPER_LABEL
		);
	}

	#[test]
	fn snapshot_carries_numbers_but_no_paths_or_ids() {
		let now = Instant::now();
		let mut monitor = Monitor::new();
		let mut reading = raw(0.0, 1024 * 1024);
		reading.helpers = vec![HelperReading {
			label: r"C:\Users\james\private\msedgewebview2.exe".into(),
			working_set_bytes: Some(2048 * 1024),
			cpu_time: Some(Duration::ZERO),
			thread_count: Some(3),
		}];
		monitor.ingest(reading, counters(), now);
		let mut second = raw(0.5, 2 * 1024 * 1024);
		second.helpers = vec![HelperReading {
			label: r"C:\Users\james\private\msedgewebview2.exe".into(),
			working_set_bytes: Some(2048 * 1024),
			cpu_time: Some(Duration::from_millis(200)),
			thread_count: Some(3),
		}];
		monitor.ingest(second, counters(), now + SAMPLE_INTERVAL);
		let text = monitor.snapshot_text("windows (x86_64)").unwrap();
		assert!(text.contains("Working set: 2.0 MiB"), "{text}");
		assert!(text.contains("msedgewebview2.exe"), "{text}");
		assert!(!text.contains("james"), "{text}");
		assert!(!text.contains(r"C:\"), "{text}");
		assert!(!text.contains('/'), "{text}");
		assert!(
			text.contains("Resident timeline: 100 rows, 2.0 KiB"),
			"{text}"
		);
		assert!(text.contains("Gateway: connected"), "{text}");
		assert_eq!(Monitor::new().snapshot_text("windows"), None);
	}
}
