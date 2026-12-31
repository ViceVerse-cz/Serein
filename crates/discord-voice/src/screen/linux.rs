//! Linux ownership: one portal session and one bounded media pipeline, no recorder.
use super::{
	AudioChunk, EncodedFrame, MAX_ENCODED_BYTES, Settings, Source, SourceId, audio_linux,
	encode_pixels, encoder,
	gstreamer::{self as capture, Capture, Gpu, Mode},
	portal_linux::Portal,
	preview_frame,
};
use ::gstreamer as gst;
/// A capture source that has nothing new to send still emits a keepalive picture once a
/// second, so a frozen share is not a gap between pictures but a run of seconds carrying
/// only that keepalive. Report such a run once it ends, with whatever was withheld during
/// it, which separates a desktop that stopped drawing from a pipeline we held back.
const SLOW_PICTURES: u32 = 2;
/// Niri's default PipeWire pool is 8 buffers. The previous 4 was exhausted by short
/// encoder/UI stalls and produced ENOSPC, dropping an otherwise healthy share.
const PIPEWIRE_MIN_BUFFERS: i32 = 2;
const PIPEWIRE_MAX_BUFFERS: i32 = 8;
/// A stream that stops producing pictures is retried in the same mode with a fresh
/// remote/pipeline before falling through to the next encoder. Failures before the
/// first picture are negotiation failures and intentionally do not retry.
const MAX_STREAM_RETRIES: u32 = 3;
const STALL_TIMEOUT: Duration = Duration::from_secs(10);
const STALL_HEALTHY: Duration = Duration::from_secs(15);

pub(super) fn x11_session() -> bool {
	std::env::var_os("XDG_SESSION_TYPE").is_some_and(|value| value == "x11")
		&& std::env::var_os("WAYLAND_DISPLAY").is_none()
		&& std::env::var_os("DISPLAY").is_some_and(|value| !value.is_empty())
}

fn niri_desktop(desktop: &str) -> bool {
	desktop
		.split(':')
		.any(|name| name.eq_ignore_ascii_case("niri"))
}

fn drm_cards() -> impl Iterator<Item = std::fs::DirEntry> {
	std::fs::read_dir("/sys/class/drm")
		.into_iter()
		.flatten()
		.flatten()
		.filter(|entry| {
			let name = entry.file_name();
			let name = name.to_string_lossy();
			// `card0` is a device; `card0-DP-1` is a connector.
			name.starts_with("card") && !name.contains('-')
		})
}

/// Other DRM cards may affect encoder preference, but not this scaler's padding.
pub(super) fn va_vendor(scaler: &gst::Element) -> Option<String> {
	if !scaler.has_property("device-path") {
		return None;
	}
	let path = scaler.property::<Option<String>>("device-path")?;
	let node = std::path::Path::new(&path).file_name()?;
	std::fs::read_to_string(
		std::path::Path::new("/sys/class/drm")
			.join(node)
			.join("device/vendor"),
	)
	.ok()
}

/// Count picture arrivals at the source using a monotonic clock so wall-clock
/// changes cannot delay or fake a stall. pipewiresrc's keepalive is a copy of
/// the last buffer with a refreshed PTS and no marker, so it also refreshes
/// this tick; that keeps a genuinely idle desktop alive. The retry budget below
/// requires successful encoder output, and stream errors take the failure path.
fn watch_source_frames(source: &gst::Element, origin: Instant) -> Arc<AtomicU64> {
	let last = Arc::new(AtomicU64::new(0));
	let Some(pad) = source.static_pad("src") else {
		return last;
	};
	let probe_last = last.clone();
	pad.add_probe(gst::PadProbeType::BUFFER, move |_pad, info| {
		if info.buffer().is_some() {
			probe_last.store(origin.elapsed().as_millis() as u64, Ordering::Release);
		}
		gst::PadProbeReturn::Ok
	});
	last
}

fn source_age_ms(origin: Instant, last_tick: u64) -> u64 {
	if last_tick == 0 {
		u64::MAX
	} else {
		(origin.elapsed().as_millis() as u64).saturating_sub(last_tick)
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StreamRecovery {
	RetrySameMode,
	NextMode,
}

fn stream_recovery(had_output: bool, portal_open: bool, retries: u32) -> StreamRecovery {
	if had_output && portal_open && retries < MAX_STREAM_RETRIES {
		StreamRecovery::RetrySameMode
	} else {
		StreamRecovery::NextMode
	}
}

fn retry_backoff(attempts: u32) -> Duration {
	const BASE_MS: u64 = 250;
	Duration::from_millis(BASE_MS << attempts.min(4))
}

/// Restart the healthy window on the first sent frame and reset the retry budget
/// only after a continuous 15s of successful sends. Same-mode reopens clear the
/// window but keep the budget, so repeated reopens cannot postpone fallback.
fn note_healthy_send(
	retries: &mut u32,
	healthy_since: &mut Option<Instant>,
	last_send: &mut Option<Instant>,
	now: Instant,
	mode: Mode,
) {
	let gapped = healthy_since
		.zip(*last_send)
		.is_none_or(|(_, last)| now.duration_since(last) >= STALL_TIMEOUT);
	if gapped {
		// A pause in sends restarts the healthy window without resetting the
		// retry budget; only continuous healthy streaming earns a reset.
		*healthy_since = Some(now);
		*last_send = Some(now);
		return;
	}
	*last_send = Some(now);
	match healthy_since {
		Some(since) if since.elapsed() >= STALL_HEALTHY => {
			let attempts = *retries;
			if attempts > 0 {
				note(
					"capture_recovered",
					&format!("{} attempts={attempts}", mode.label()),
				);
			}
			*retries = 0;
			*healthy_since = Some(now);
		}
		Some(_) => {}
		None => *healthy_since = Some(now),
	}
}

/// Niri 26.04 leaves SPA header PTS at zero, which GstBaseSrc preserves (plus
/// its startup offset) even with do-timestamp=true. Both videorate branches then
/// discard subsequent pictures. Timestamp at arrival, before either branch.
/// Only buffer metadata is made writable; pixel memory remains shared.
pub(super) fn timestamp_niri_frames(source: &gst::Element) -> Result<(), &'static str> {
	let weak = source.downgrade();
	source
		.static_pad("src")
		.ok_or("Screen capture source has no output")?
		.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
			if let Some(time) = weak
				.upgrade()
				.and_then(|source| source.current_running_time())
				&& let Some(gst::PadProbeData::Buffer(buffer)) = &mut info.data
			{
				let buffer = buffer.make_mut();
				buffer.set_pts(time);
				buffer.set_dts(time);
			}
			gst::PadProbeReturn::Ok
		});
	Ok(())
}

fn note(event: &str, value: &str) {
	if std::env::var_os("SEREIN_VOICE_DIAGNOSTICS").is_some_and(|set| set == "1") {
		eprintln!("[Serein voice Screen] {event}={value}");
	}
}

/// Pick the encoder family before the first portal stream is opened. A mode that cannot
/// negotiate the portal's DMA-BUF formats leaves that stream without pictures, so every
/// later mode on the same session is silent: the attempt order has to suit the GPU.
fn gpu() -> Gpu {
	let mut va = false;
	let mut nvidia = false;
	for entry in drm_cards() {
		let Ok(vendor) = std::fs::read_to_string(entry.path().join("device/vendor")) else {
			continue;
		};
		match vendor.trim() {
			// Intel and AMD expose VA-API through the compositor's render device.
			"0x8086" | "0x1002" => va = true,
			"0x10de" => nvidia = true,
			_ => {}
		}
	}
	if va {
		Gpu::Va
	} else if nvidia {
		Gpu::Nvidia
	} else {
		Gpu::Other
	}
}

/// xdg-desktop-portal-cosmic offers only DMA-BUF and stops a stream whose first attempt
/// cannot negotiate it, so a COSMIC session has to start with a copy-based mode.
fn cosmic_session() -> bool {
	std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|desktop| {
		desktop
			.split(':')
			.any(|name| name.eq_ignore_ascii_case("COSMIC"))
	})
}

use gst::prelude::*;
use openh264::formats::YUVBuffer;
use std::{
	borrow::Cow,
	os::fd::AsRawFd,
	sync::{
		Arc, Mutex,
		atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
	},
	time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct X11Region {
	pub x: u16,
	pub y: u16,
	pub width: u16,
	pub height: u16,
}

impl X11Region {
	pub fn pack(self) -> u64 {
		(u64::from(self.x) << 48)
			| (u64::from(self.y) << 32)
			| (u64::from(self.width) << 16)
			| u64::from(self.height)
	}

	pub fn unpack(packed: u64) -> Option<Self> {
		let region = Self {
			x: (packed >> 48) as u16,
			y: (packed >> 32) as u16,
			width: (packed >> 16) as u16,
			height: packed as u16,
		};
		(region.width > 0 && region.height > 0).then_some(region)
	}
}

pub(super) struct X11Monitor {
	pub name: String,
	pub primary: bool,
	pub region: X11Region,
}

#[allow(unsafe_code)] // Narrow Xlib/XRandR query on a private, short-lived display connection.
pub(super) fn x11_monitors() -> Vec<X11Monitor> {
	use x11_dl::{xlib::Xlib, xrandr::Xrandr};
	let (Ok(xlib), Ok(xrandr)) = (Xlib::open(), Xrandr::open()) else {
		return Vec::new();
	};
	let mut monitors = Vec::new();
	// SAFETY: a private display connection, opened and closed here; every pointer XRandR
	// returns is checked for null and freed with its matching function before closing.
	unsafe {
		let display = (xlib.XOpenDisplay)(std::ptr::null());
		if display.is_null() {
			return monitors;
		}
		let root = (xlib.XDefaultRootWindow)(display);
		let mut count = 0;
		let info = (xrandr.XRRGetMonitors)(display, root, 1, &mut count);
		if !info.is_null() {
			for monitor in std::slice::from_raw_parts(info, count.max(0) as usize) {
				let (Ok(x), Ok(y), Ok(width), Ok(height)) = (
					u16::try_from(monitor.x),
					u16::try_from(monitor.y),
					u16::try_from(monitor.width),
					u16::try_from(monitor.height),
				) else {
					continue;
				};
				if width == 0 || height == 0 {
					continue;
				}
				let atom = (xlib.XGetAtomName)(display, monitor.name);
				let name = if atom.is_null() {
					String::new()
				} else {
					let name = std::ffi::CStr::from_ptr(atom)
						.to_string_lossy()
						.into_owned();
					(xlib.XFree)(atom.cast());
					name
				};
				monitors.push(X11Monitor {
					name,
					primary: monitor.primary != 0,
					region: X11Region {
						x,
						y,
						width,
						height,
					},
				});
			}
			(xrandr.XRRFreeMonitors)(info);
		}
		(xlib.XCloseDisplay)(display);
	}
	order_monitors(&mut monitors);
	monitors
}

fn order_monitors(monitors: &mut Vec<X11Monitor>) {
	monitors.sort_by(|a, b| {
		let key = |m: &X11Monitor| (m.region.x, m.region.y, m.region.width, m.region.height);
		(key(a), &a.name).cmp(&(key(b), &b.name))
	});
	monitors.dedup_by_key(|monitor| monitor.region);
}

pub(super) fn x11_sources(monitors: Vec<X11Monitor>) -> Vec<Source> {
	let mut sources = Vec::new();
	let (mut width, mut height) = (0, 0);
	for (index, monitor) in monitors.iter().enumerate() {
		let region = monitor.region;
		width = width.max(u32::from(region.x) + u32::from(region.width));
		height = height.max(u32::from(region.y) + u32::from(region.height));
		let mut name = format!("Monitor {}", index + 1);
		if !monitor.name.is_empty() {
			name.push_str(&format!(" · {}", monitor.name));
		}
		name.push_str(&format!(" · {}×{}", region.width, region.height));
		if monitor.primary {
			name.push_str(" · primary");
		}
		name.push_str(" · X11");
		sources.push(Source {
			id: SourceId::Display(region.pack()),
			name,
			width: region.width.into(),
			height: region.height.into(),
			refresh_hz: 0,
		});
	}
	let name = match monitors.len() {
		0 => "Entire X11 desktop · all monitors · no portal".to_owned(),
		1 => return sources,
		2 => format!("Both monitors · {width}×{height} · X11"),
		count => format!("All {count} monitors · {width}×{height} · X11"),
	};
	sources.push(Source {
		id: SourceId::X11Desktop,
		name,
		width,
		height,
		refresh_hz: 0,
	});
	sources
}

pub(super) fn x11_source(
	cursor: bool,
	region: Option<X11Region>,
) -> Result<gst::Element, &'static str> {
	// winit initializes Xlib threading when opening the desktop's X11 connection,
	// before this source is started by the capture worker.
	let source = gst::ElementFactory::make("ximagesrc")
		.property("show-pointer", cursor)
		.property("use-damage", false)
		.build()
		.map_err(|_| "X11 capture requires the GStreamer Good plugins (gst-plugins-good)")?;
	if let Some(region) = region {
		let (x, y) = (u32::from(region.x), u32::from(region.y));
		source.set_property("startx", x);
		source.set_property("starty", y);
		source.set_property("endx", x + u32::from(region.width) - 1);
		source.set_property("endy", y + u32::from(region.height) - 1);
	}
	Ok(source)
}

#[derive(Default)]
pub(super) struct CaptureStatus {
	pub label: &'static str,
	pub amd_border_safe: bool,
}

#[allow(clippy::too_many_arguments)] // The existing worker's bounded media outputs.
pub(super) fn run(
	settings: Settings,
	stop: Arc<AtomicBool>,
	ready: Arc<AtomicBool>,
	keyframe: Arc<AtomicBool>,
	bitrate: Arc<AtomicU32>,
	send: tokio::sync::mpsc::Sender<EncodedFrame>,
	audio_send: Option<tokio::sync::mpsc::Sender<AudioChunk>>,
	audio_epoch: Arc<AtomicU64>,
	audio_failure: super::PendingAudioFailure,
	#[allow(unused_variables)] // Tag-only on Linux; generation never advances there.
	audio_generation: Arc<AtomicU64>,
	preview: Arc<Mutex<Option<image::RgbaImage>>>,
	status: Arc<Mutex<CaptureStatus>>,
	preview_visible: Arc<AtomicBool>,
	captured: Arc<AtomicBool>,
	wake: &impl Fn(),
) -> Result<(), &'static str> {
	let region = match settings.source {
		SourceId::Display(packed) if x11_session() => X11Region::unpack(packed),
		_ => None,
	};
	let direct = (settings.source == SourceId::X11Desktop || region.is_some()) && x11_session();
	if (!direct && settings.source != SourceId::Portal) || !settings.valid() {
		return Err("Choose a source with the Linux screen picker");
	}
	if region.is_some_and(|region| {
		!x11_monitors()
			.iter()
			.any(|monitor| monitor.region == region)
	}) {
		return Err("That monitor moved or was disconnected. Pick it again.");
	}
	gst::init().map_err(|_| "GStreamer is unavailable")?;
	// This runtime belongs to the existing media worker, never the render thread.
	let runtime = tokio::runtime::Builder::new_current_thread()
		.enable_all()
		.build()
		.map_err(|_| "Could not start the screen picker")?;
	runtime.block_on(async {
		let mut portal = if direct {
			None
		} else {
			Some(Portal::open(settings.cursor, &stop).await?)
		};
		// The quality row chose a bound before the pick; size the picture to the picked
		// stream, never upscaling it. The portal's optional `size` is in compositor
		// (logical) coordinates and xdg-desktop-portal-hyprland omits it, so it is only a
		// first guess: the source's negotiated caps, in pixels, decide below.
		let bound = settings;
		let mut source_size = portal
			.as_ref()
			.and_then(|portal| portal.size)
			.or_else(|| region.map(|region| (u32::from(region.width), u32::from(region.height))));
		let mut settings =
			source_size.map_or(bound, |(width, height)| bound.fitted_to(width, height));
		// Whether `source_size` came from the caps, so later changes are window resizes.
		let mut measured = false;
		let origin = Instant::now();
		let mut metrics = crate::diagnostics::Metrics::new(crate::diagnostics::Scope::ScreenVideo);
		let mut audio = None;
		// Sticky: the label must keep saying so after the worker is gone.
		let mut audio_stopped = false;
		let result = async {
			if stop.load(Ordering::Acquire) || send.is_closed() {
				return Ok(());
			}
			// A portal-confirmed monitor needs no niri window lookup, and keeps its audio
			// on niri versions too old for cast queries. Windows and unreported types
			// stay scoped by that lookup, failing closed until it answers.
			let node = portal
				.as_ref()
				.and_then(|portal| (portal.source_type != Some(1)).then_some(portal.node_id));
			let audio_stop = Arc::new(AtomicBool::new(false));
			let started = audio_send.map(|send| {
				audio_linux::Worker::start(
					send,
					audio_stop.clone(),
					ready.clone(),
					audio_epoch,
					node,
					settings.audio_filter,
				)
			});
			audio = match started {
				Some(Ok(worker)) => Some(worker),
				Some(Err(reason)) => {
					// Sharing without audio still gives the viewer the picture.
					audio_stopped = true;
					let generation = audio_generation.load(Ordering::Relaxed);
					super::record_audio_failure(&audio_failure, generation, Cow::Borrowed(reason));
					wake();
					None
				}
				None => None,
			};
			let mut mode_index = 0;
			let modes = Mode::order(gpu(), cosmic_session());
			if !direct {
				note(
					"pipewire_buffer_pool",
					&format!(
						"min={PIPEWIRE_MIN_BUFFERS} max={PIPEWIRE_MAX_BUFFERS} keepalive_ms=1000"
					),
				);
			}
			let mut noted_capture = false;
			let mut current_mode: Option<Mode> = None;
			let mut stream_retries = 0;
			let mut healthy_since: Option<Instant> = None;
			let mut last_send: Option<Instant> = None;
			while let Some(&mode) = modes.get(mode_index) {
				mode_index += 1;
				if current_mode != Some(mode) {
					current_mode = Some(mode);
					stream_retries = 0;
					healthy_since = None;
					last_send = None;
				}
				if direct && mode.shares_gl_frames() {
					continue;
				}
				if stop.load(Ordering::Acquire) || send.is_closed() {
					return Ok(());
				}
				if portal.as_mut().is_some_and(Portal::is_closed) {
					return Err("The desktop stopped screen sharing");
				}
				let mut remote = None;
				let source = if let Some(portal) = &mut portal {
					let source = gst::ElementFactory::make("pipewiresrc").build().map_err(
						|_| "Install the GStreamer PipeWire plugin to share your screen",
					)?;
					remote = Some(portal.open_remote(&stop).await?);
					source.set_property(
						"fd",
						remote.as_ref().expect("portal remote opened").as_raw_fd(),
					);
					if let Some(serial) = portal
						.pipewire_serial
						.filter(|_| source.find_property("target-object").is_some())
					{
						source.set_property("target-object", serial.to_string());
					} else {
						source.set_property("path", portal.node_id.to_string());
					}
					source.set_property("do-timestamp", true);
					if std::env::var("XDG_CURRENT_DESKTOP")
						.is_ok_and(|desktop| niri_desktop(&desktop))
					{
						timestamp_niri_frames(&source)?;
					}
					// Damage-driven desktops still need a fresh IDR when a viewer joins an idle screen.
					source.set_property("keepalive-time", 1000i32);
					source.set_property("min-buffers", PIPEWIRE_MIN_BUFFERS);
					source.set_property("max-buffers", PIPEWIRE_MAX_BUFFERS);
					source
				} else {
					x11_source(settings.cursor, region)?
				};
				let source_origin = Instant::now();
				let source_frames = watch_source_frames(&source, source_origin);
				let probe = source.clone();
				let capacity = send.clone();
				keyframe.store(true, Ordering::Release);
				let mut active_bitrate = bitrate
					.load(Ordering::Acquire)
					.clamp(250_000, settings.bit_rate());
				let Ok(pipeline) = Capture::new(
					settings,
					mode,
					active_bitrate,
					source,
					stop.clone(),
					ready.clone(),
					keyframe.clone(),
					move || capacity.capacity() > 0,
				) else {
					note("mode_unavailable", mode.label());
					continue;
				};
				note(
					"capture_start",
					&format!(
						"mode={} size={}x{} fps={} bitrate={}k",
						mode.label(),
						settings.width,
						settings.height,
						settings.fps,
						active_bitrate / 1000
					),
				);
				if let Ok(mut status) = status.lock() {
					status.label = "Starting screen capture…";
				}
				wake();
				let mut software = None;
				let mut encoder_diagnostics = None;
				let mut second = Instant::now();
				let mut pictures_second = 0u32;
				let mut withheld_second = 0u64;
				let mut slow: Option<(Instant, u64)> = None;
				let mut waiting_keyframe = true;
				let mut first_frame = None;
				let mut visible = true;
				let mut first_preview = Some(Instant::now());
				let mut resized: Option<((u32, u32), Instant)> = None;
				let mut attempt_output = false;
				let mut retry: Option<Duration> = None;
				loop {
					if stop.load(Ordering::Acquire) || send.is_closed() {
						return Ok(());
					}
					if portal.as_mut().is_some_and(Portal::is_closed) {
						return Err("The desktop stopped screen sharing");
					}
					// Application audio is an extra, not the share itself. If its worker stops,
					// keep sending video and say so, rather than ending the screen share.
					if let Some(finished) = audio.as_mut().and_then(|worker| worker.result()) {
						audio = None;
						audio_stopped = true;
						if let Err(reason) = finished {
							let generation = audio_generation.load(Ordering::Relaxed);
							super::record_audio_failure(
								&audio_failure,
								generation,
								Cow::Borrowed(reason),
							);
							wake();
						}
					}
					// Checked before failure: an encoder that rejected the provisional bound
					// (e.g. 2160p over a 2048-pixel hardware limit) is retried at the picked
					// stream's size instead of being skipped for the next mode. Modes that apply
					// crops fit the shown window, known once a buffer arrives; a failure during
					// negotiation never delivers one, so it falls back to the stream's caps.
					// One failure snapshot decides both the retry size and the exit below.
					let failed = pipeline.failed();
					let negotiated = if direct {
						None
					} else if mode.applies_crop() {
						pipeline
							.visible_size()
							.or_else(|| negotiated_size(&probe).filter(|_| failed))
					} else {
						negotiated_size(&probe)
					};
					if negotiated.is_some() && negotiated == source_size {
						measured = true;
					}
					if let Some(size) = negotiated.filter(|&size| Some(size) != source_size) {
						if resized.is_none_or(|(pending, _)| pending != size) {
							resized = Some((size, Instant::now()));
						}
						// The first measurement, or one from a failed pipeline, applies at once;
						// a resized window must settle so a drag does not restart the encoder on
						// every step.
						if !measured
							|| failed
							|| resized.is_some_and(|(_, at)| at.elapsed() >= RESIZE_SETTLE)
						{
							measured = true;
							source_size = Some(size);
							let fitted = bound.fitted_to(size.0, size.1);
							if (fitted.width, fitted.height) != (settings.width, settings.height) {
								// Reopen the same mode at the stream's size, with a fresh
								// PipeWire remote and the approved portal.
								settings = fitted;
								// Preserve the retry budget; the healthy window restarts
								// with the new pipeline.
								healthy_since = None;
								mode_index -= 1;
								break;
							}
						}
					} else {
						resized = None;
					}
					let source_last = source_frames.load(Ordering::Acquire);
					let source_age = source_age_ms(source_origin, source_last);
					let source_alive =
						source_last > 0 && source_age < STALL_TIMEOUT.as_millis() as u64;
					if failed {
						let portal_open = !portal.as_mut().is_some_and(Portal::is_closed);
						// The retry budget survives this failure; only the healthy
						// window restarts once the new attempt sends frames.
						healthy_since = None;
						match stream_recovery(attempt_output, portal_open, stream_retries) {
							StreamRecovery::RetrySameMode => {
								stream_retries += 1;
								note(
									"capture_error_retry",
									&format!(
										"{} reason=error age_ms={source_age} retries={stream_retries}",
										mode.label()
									),
								);
								retry = Some(retry_backoff(stream_retries));
								break;
							}
							StreamRecovery::NextMode => {
								if attempt_output {
									note(
										"mode_failed",
										&format!(
											"{} age_ms={source_age} retries={stream_retries}",
											mode.label()
										),
									);
								} else {
									note(
										"capture_start_failed",
										&format!("{} encoder_output=0", mode.label()),
									);
								}
								break;
							}
						}
					}
					// A silent source stall (no error, just no pictures for STALL_TIMEOUT)
					// is recoverable by reopening the same mode; ordinary transport
					// backpressure still delivers source pictures and is not a stall.
					if source_last > 0 && !source_alive {
						let portal_open = !portal.as_mut().is_some_and(Portal::is_closed);
						healthy_since = None;
						match stream_recovery(attempt_output, portal_open, stream_retries) {
							StreamRecovery::RetrySameMode => {
								stream_retries += 1;
								note(
									"capture_stall_retry",
									&format!(
										"{} age_ms={source_age} retries={stream_retries}",
										mode.label()
									),
								);
								retry = Some(retry_backoff(stream_retries));
								break;
							}
							StreamRecovery::NextMode => {
								note(
									"capture_stall",
									&format!(
										"{} age_ms={source_age} retries={stream_retries}",
										mode.label()
									),
								);
								break;
							}
						}
					}
					let target = bitrate
						.load(Ordering::Acquire)
						.clamp(250_000, settings.bit_rate());
					// Let startup/recovery reach its existing deadline: changing targets must
					// not repeatedly restart a failing encoder before fallback can run.
					if target != active_bitrate && !waiting_keyframe {
						if !mode.software_encoder() && pipeline.set_bitrate(target) {
							active_bitrate = target;
						} else if crate::screen::software_rate_change(active_bitrate, target) {
							// Restarts cost an IDR, so only large moves apply. Older plugins
							// cannot change rate while playing: reopen the same mode with a
							// fresh PipeWire remote, keeping the approved portal.
							if !mode.software_encoder() {
								// Preserve the retry budget across the reopen.
								healthy_since = None;
								mode_index -= 1;
								break;
							}
							software = None;
							waiting_keyframe = true;
							keyframe.store(true, Ordering::Release);
							active_bitrate = target;
						}
					}
					// Counted per pass: whether a picture was taken, and whether one was left
					// in the pipeline because the transport had not drained the last.
					let mut pulled = false;
					let mut withheld = 0;
					let requested_visible = preview_visible.load(Ordering::Acquire);
					if visible != requested_visible {
						visible = requested_visible;
						pipeline.set_preview_visible(visible);
						if !visible {
							first_preview = None;
						}
					}
					if let Some(sample) = pipeline.preview.try_pull_sample(gst::ClockTime::ZERO) {
						let image = preview_frame(&capture::raw(&sample)?)?;
						if !noted_capture {
							noted_capture = true;
							captured.store(true, Ordering::Release);
						}
						if let Ok(mut slot) = preview.try_lock() {
							*slot = Some(image);
						}
						first_preview = None;
						wake();
					}
					if first_preview
						.is_some_and(|start: Instant| start.elapsed() > Duration::from_secs(15))
					{
						break;
					}
					if !ready.load(Ordering::Acquire) {
						if let Ok(mut status) = status.lock()
							&& status.label != "Screen preview · waiting for others"
						{
							status.label = "Screen preview · waiting for others";
							wake();
						}
						software = None;
						encoder_diagnostics = None;
						slow = None;
						waiting_keyframe = true;
						first_frame = None;
						keyframe.store(true, Ordering::Release);
						let _ = pipeline.frames.try_pull_sample(gst::ClockTime::ZERO);
					} else {
						let started = first_frame.get_or_insert_with(Instant::now);
						// While the transport is behind, leave the picture in the appsink rather
						// than pulling and discarding it. The sink then blocks upstream, so
						// pressure reaches the encoder instead of breaking its reference chain,
						// and this iteration still reaches the await below. Skipping the await
						// here would spin the worker and starve the portal on this runtime.
						let room = send.capacity() > 0;
						withheld = u64::from(!room);
						if room
							&& let Some(sample) =
								pipeline.frames.try_pull_sample(gst::ClockTime::ZERO)
						{
							pulled = true;
							if !noted_capture {
								noted_capture = true;
								captured.store(true, Ordering::Release);
							}
							let pull = metrics.start();
							metrics.finish(crate::diagnostics::Stage::Receive, pull);
							let (data, is_keyframe) = if mode.software_encoder() {
								let raw = capture::raw(&sample)?;
								if raw.width != settings.width || raw.height != settings.height {
									return Err("Screen frame dimensions changed unexpectedly");
								}
								if software.is_none() {
									software = Some((
										encoder(settings, active_bitrate)?,
										YUVBuffer::new(
											settings.width as usize,
											settings.height as usize,
										),
									));
								}
								let (encoder, yuv) =
									software.as_mut().expect("software encoder initialized");
								let start = metrics.start();
								let encoded = encode_pixels(
									encoder,
									yuv,
									&raw.data,
									(settings.width as usize, settings.height as usize),
									keyframe.swap(false, Ordering::AcqRel) || waiting_keyframe,
								)?;
								metrics.finish(crate::diagnostics::Stage::Encode, start);
								encoded
							} else {
								let buffer =
									sample.buffer().ok_or("Screen encoder returned no buffer")?;
								if buffer.size() > MAX_ENCODED_BYTES {
									return Err("Encoded screen frame exceeds the sharing limit");
								}
								let map = buffer
									.map_readable()
									.map_err(|_| "Screen video could not be read")?;
								crate::video::validate_source(&map)?;
								(
									map.to_vec(),
									!buffer.flags().contains(gst::BufferFlags::DELTA_UNIT),
								)
							};
							encoder_diagnostics.get_or_insert_with(|| {
								crate::diagnostics::EncoderRegistration::new(
									true,
									!mode.software_encoder(),
								)
							});
							if !data.is_empty() && (!waiting_keyframe || is_keyframe) {
								let frame = EncodedFrame {
									settings: None,
									data,
									keyframe: is_keyframe,
									timestamp: (origin.elapsed().as_micros() * 90 / 1000) as u32,
								};
								if ready.load(Ordering::Acquire)
									&& !stop.load(Ordering::Acquire)
									&& send.try_send(frame).is_ok()
								{
									waiting_keyframe = false;
									*started = Instant::now();
									attempt_output = true;
									note_healthy_send(
										&mut stream_retries,
										&mut healthy_since,
										&mut last_send,
										Instant::now(),
										mode,
									);
									let active = if audio_stopped {
										"Screen sharing · system audio stopped"
									} else {
										mode.label()
									};
									if let Ok(mut status) = status.lock()
										&& status.label != active
									{
										status.label = active;
										status.amd_border_safe |= pipeline.amd_border_safe;
										wake();
									}
								} else {
									waiting_keyframe = true;
									keyframe.store(true, Ordering::Release);
								}
							}
						}
						// Only startup has a frame deadline: an unchanged desktop can stop producing frames.
						if waiting_keyframe && started.elapsed() > Duration::from_secs(15) {
							break;
						}
					}
					metrics.poll(false, withheld, !pulled, 0);
					pictures_second += u32::from(pulled);
					withheld_second += withheld;
					if second.elapsed() >= Duration::from_secs(1) {
						if ready.load(Ordering::Acquire) && pictures_second <= SLOW_PICTURES {
							let entry = slow.get_or_insert((second, 0));
							entry.1 += withheld_second;
						} else if let Some((since, withheld_total)) = slow.take() {
							note(
								"capture_slow_ms",
								&format!(
									"{} withheld={withheld_total}",
									since.elapsed().as_millis()
								),
							);
						}
						second = Instant::now();
						pictures_second = 0;
						withheld_second = 0;
					}
					if withheld > 0 {
						// Draining the transport does not notify the appsink. Wake on capacity,
						// retaining changed()'s 100 ms bound for cancellation and portal checks.
						tokio::select! {
							_ = send.reserve() => {},
							_ = pipeline.changed() => {},
						}
					} else {
						pipeline.changed().await;
					}
				}
				// Failed encoders advance through the bounded alternatives; rate changes retry
				// the current encoder. Always destroy the old pipeline before opening another.
				drop(pipeline);
				drop(remote);
				if let Some(delay) = retry {
					let mut remaining = delay;
					while remaining > Duration::ZERO {
						if stop.load(Ordering::Acquire)
							|| send.is_closed()
							|| portal.as_mut().is_some_and(Portal::is_closed)
						{
							break;
						}
						let slice = remaining.min(Duration::from_millis(100));
						tokio::time::sleep(slice).await;
						remaining -= slice;
					}
					if stop.load(Ordering::Acquire) || send.is_closed() {
						return Ok(());
					}
					if portal.as_mut().is_some_and(Portal::is_closed) {
						return Err("The desktop stopped screen sharing");
					}
					mode_index -= 1;
				}
			}
			note(
				"capture_failed",
				&format!(
					"last_mode={} retries={stream_retries}",
					current_mode.map_or_else(|| "none".to_owned(), |mode| mode.label().to_string())
				),
			);
			Err("No screen encoder could start; check PipeWire, portal and GStreamer plugins")
		}
		.await;
		ready.store(false, Ordering::Release);
		stop.store(true, Ordering::Release);
		// Close the frame channel first so a healthy transport can retire this share
		// even if native audio cleanup below stalls. The desktop waits briefly for the
		// worker's own outcome before falling back to the generic end-of-share message.
		drop(send);
		if let Some(portal) = portal {
			portal.close().await;
		}
		// Revoke the portal before waiting for a possibly blocked native audio driver.
		drop(audio);
		result
	})
}

/// How long a portal stream's new size must hold before the capture is re-fitted to it.
const RESIZE_SETTLE: Duration = Duration::from_millis(500);

/// The pixel size a capture source negotiated, once its caps are set.
fn negotiated_size(source: &gst::Element) -> Option<(u32, u32)> {
	let caps = source.static_pad("src")?.current_caps()?;
	let structure = caps.structure(0)?;
	let width = u32::try_from(structure.get::<i32>("width").ok()?).ok()?;
	let height = u32::try_from(structure.get::<i32>("height").ok()?).ok()?;
	(width > 0 && height > 0).then_some((width, height))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn mid_stream_failures_retry_same_mode_bounded() {
		assert_eq!(
			stream_recovery(true, true, 0),
			StreamRecovery::RetrySameMode
		);
		assert_eq!(
			stream_recovery(true, true, MAX_STREAM_RETRIES - 1),
			StreamRecovery::RetrySameMode
		);
		assert_eq!(
			stream_recovery(true, true, MAX_STREAM_RETRIES),
			StreamRecovery::NextMode
		);
		// Startup failures (no encoder output yet) and closed portals fall
		// through instead of repeatedly rebuilding a mode that cannot negotiate.
		assert_eq!(stream_recovery(false, true, 0), StreamRecovery::NextMode);
		assert_eq!(stream_recovery(true, false, 0), StreamRecovery::NextMode);
	}

	#[test]
	fn mirrored_monitors_are_listed_once() {
		let monitor = |name: &str, width, height| X11Monitor {
			name: name.into(),
			primary: false,
			region: X11Region {
				x: 0,
				y: 0,
				width,
				height,
			},
		};
		let mut monitors = vec![
			monitor("DP-1", 1920, 1080),
			monitor("DP-2", 1280, 720),
			monitor("HDMI-1", 1920, 1080),
		];
		order_monitors(&mut monitors);
		let names: Vec<_> = monitors.iter().map(|m| m.name.as_str()).collect();
		assert_eq!(names, ["DP-2", "DP-1"]);
	}

	#[test]
	fn x11_offers_each_monitor_and_both_together_at_their_real_size() {
		let monitor = |x, primary| X11Monitor {
			name: format!("OUT-{x}"),
			primary,
			region: X11Region {
				x,
				y: 0,
				width: 1280,
				height: 1024,
			},
		};
		let sources = x11_sources(vec![monitor(0, true), monitor(1280, false)]);
		assert_eq!(sources.len(), 3);
		assert_eq!(
			sources[1].id,
			SourceId::Display(monitor(1280, false).region.pack())
		);
		let both = &sources[2];
		assert_eq!(both.id, SourceId::X11Desktop);
		assert_eq!((both.width, both.height), (2560, 1024));
		assert!(both.name.starts_with("Both monitors"));
		assert_eq!(x11_sources(vec![monitor(0, true)]).len(), 1);
		assert_eq!(x11_sources(Vec::new())[0].id, SourceId::X11Desktop);
		for region in [monitor(0, true).region, monitor(1280, false).region] {
			assert_eq!(X11Region::unpack(region.pack()), Some(region));
		}
	}

	#[test]
	fn negotiated_size_reads_the_source_caps() {
		gst::init().unwrap();
		let pipeline = gst::parse::launch(
			"videotestsrc name=source num-buffers=2 ! video/x-raw,width=1366,height=768 ! fakesink",
		)
		.unwrap()
		.downcast::<gst::Pipeline>()
		.unwrap();
		let source = pipeline.by_name("source").unwrap();
		assert_eq!(negotiated_size(&source), None);
		pipeline.set_state(gst::State::Playing).unwrap();
		let bus = pipeline.bus().unwrap();
		let _ = bus.timed_pop_filtered(
			gst::ClockTime::from_seconds(5),
			&[gst::MessageType::Eos, gst::MessageType::Error],
		);
		assert_eq!(negotiated_size(&source), Some((1366, 768)));
		pipeline.set_state(gst::State::Null).unwrap();
	}
}
