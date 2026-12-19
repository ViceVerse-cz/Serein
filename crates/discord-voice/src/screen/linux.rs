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
	let Ok(entries) = std::fs::read_dir("/sys/class/drm") else {
		return Gpu::Other;
	};
	for entry in entries.flatten() {
		let name = entry.file_name();
		let name = name.to_string_lossy();
		// `card0` is a device; `card0-DP-1` is a connector.
		if !name.starts_with("card") || name.contains('-') {
			continue;
		}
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
	os::fd::AsRawFd,
	sync::{
		Arc, Mutex,
		atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering},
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

pub(super) struct Codes {
	pub(super) codec: Arc<AtomicU8>,
	pub(super) av1_failed: Arc<AtomicBool>,
	pub(super) requested_codec: crate::StreamCodec,
}
fn negotiated_codec(codes: &Codes) -> crate::StreamCodec {
	if codes.codec.load(Ordering::Acquire) == crate::StreamCodec::Av1.payload() {
		crate::StreamCodec::Av1
	} else {
		crate::StreamCodec::H264
	}
}

fn disable_av1(
	codes: &Codes,
	disabled: &mut bool,
	gpu: Gpu,
	copy_first: bool,
	modes: &mut [Mode; 8],
	mode_index: &mut usize,
) {
	*disabled = true;
	codes.av1_failed.store(true, Ordering::Release);
	*modes = Mode::order(gpu, copy_first, false, true);
	*mode_index = 0;
}
fn disable_av1_after_last_mode(
	mode: Mode,
	codes: &Codes,
	disabled: &mut bool,
	gpu: Gpu,
	copy_first: bool,
	modes: &mut [Mode; 8],
	mode_index: &mut usize,
) {
	if mode.codec() == crate::StreamCodec::Av1
		&& !modes
			.get(*mode_index)
			.is_some_and(|next| next.codec() == crate::StreamCodec::Av1)
	{
		disable_av1(codes, disabled, gpu, copy_first, modes, mode_index);
	}
}

#[allow(clippy::too_many_arguments)] // The existing worker's bounded media outputs.
pub(super) fn run(
	settings: Settings,
	stop: Arc<AtomicBool>,
	ready: Arc<AtomicBool>,
	keyframe: Arc<AtomicBool>,
	codes: Codes,
	bitrate: Arc<AtomicU32>,
	send: tokio::sync::mpsc::Sender<EncodedFrame>,
	audio_send: Option<tokio::sync::mpsc::Sender<AudioChunk>>,
	audio_epoch: Arc<AtomicU64>,
	preview: Arc<Mutex<Option<image::RgbaImage>>>,
	status: Arc<Mutex<&'static str>>,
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
	let av1_available =
		codes.requested_codec == crate::StreamCodec::Av1 && crate::screen::av1_encode_probe();
	let mut av1_disabled = codes.av1_failed.load(Ordering::Acquire);
	if codes.requested_codec == crate::StreamCodec::Av1 && !av1_available {
		av1_disabled = true;
		codes.av1_failed.store(true, Ordering::Release);
	}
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
			audio = audio_send
				.map(|send| {
					audio_linux::Worker::start(send, stop.clone(), ready.clone(), audio_epoch, node)
				})
				.transpose()?;
			let gpu = gpu();
			let copy_first = cosmic_session();
			let mut ordered_codec = negotiated_codec(&codes);
			let mut mode_index = 0;
			let mut modes = Mode::order(
				gpu,
				copy_first,
				ordered_codec == crate::StreamCodec::Av1 && av1_available && !av1_disabled,
				av1_disabled,
			);
			let mut noted_capture = false;
			while mode_index < modes.len() {
				if codes.av1_failed.load(Ordering::Acquire) && !av1_disabled {
					av1_disabled = true;
					modes = Mode::order(gpu, copy_first, false, true);
					mode_index = 0;
				}
				let requested_codec = negotiated_codec(&codes);
				if requested_codec != ordered_codec {
					ordered_codec = requested_codec;
					if ordered_codec == crate::StreamCodec::Av1 && av1_disabled {
						codes.av1_failed.store(true, Ordering::Release);
					}
					modes = Mode::order(
						gpu,
						copy_first,
						ordered_codec == crate::StreamCodec::Av1 && av1_available && !av1_disabled,
						av1_disabled,
					);
					mode_index = 0;
					keyframe.store(true, Ordering::Release);
				}
				let mode = modes[mode_index];
				mode_index += 1;
				if mode.codec() == crate::StreamCodec::Av1
					&& (!av1_available || av1_disabled || ordered_codec != crate::StreamCodec::Av1)
				{
					continue;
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
					source.set_property("min-buffers", 2i32);
					source.set_property("max-buffers", 4i32);
					source
				} else {
					x11_source(settings.cursor, region)?
				};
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
					disable_av1_after_last_mode(
						mode,
						&codes,
						&mut av1_disabled,
						gpu,
						copy_first,
						&mut modes,
						&mut mode_index,
					);
					continue;
				};
				note("mode", mode.label());
				if let Ok(mut label) = status.lock() {
					*label = "Starting screen capture…";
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
				let mut cached_sequence_header = Vec::new();
				let mut resized: Option<((u32, u32), Instant)> = None;
				loop {
					if stop.load(Ordering::Acquire) || send.is_closed() {
						return Ok(());
					}
					if portal.as_mut().is_some_and(Portal::is_closed) {
						return Err("The desktop stopped screen sharing");
					}
					if mode.codec() == crate::StreamCodec::Av1
						&& codes.av1_failed.load(Ordering::Acquire)
						&& !av1_disabled
					{
						disable_av1(
							&codes,
							&mut av1_disabled,
							gpu,
							copy_first,
							&mut modes,
							&mut mode_index,
						);
						break;
					}
					let requested_codec = negotiated_codec(&codes);
					if requested_codec != ordered_codec {
						ordered_codec = requested_codec;
						if ordered_codec == crate::StreamCodec::Av1 && av1_disabled {
							codes.av1_failed.store(true, Ordering::Release);
						}
						av1_disabled |= codes.av1_failed.load(Ordering::Acquire);
						modes = Mode::order(
							gpu,
							copy_first,
							ordered_codec == crate::StreamCodec::Av1
								&& av1_available
								&& !av1_disabled,
							av1_disabled,
						);
						mode_index = if mode.codec() == requested_codec {
							modes
								.iter()
								.position(|candidate| *candidate == mode)
								.map_or(0, |index| index + 1)
						} else {
							0
						};
						keyframe.store(true, Ordering::Release);
						if mode.codec() != requested_codec {
							break;
						}
					}
					// Application audio is an extra, not the share itself. If its worker stops,
					// keep sending video and say so, rather than ending the screen share.
					if audio
						.as_mut()
						.is_some_and(|worker| worker.result().is_some())
					{
						audio = None;
						audio_stopped = true;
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
								mode_index -= 1;
								break;
							}
						}
					} else {
						resized = None;
					}
					if failed {
						note("mode_failed", mode.label());
						disable_av1_after_last_mode(
							mode,
							&codes,
							&mut av1_disabled,
							gpu,
							copy_first,
							&mut modes,
							&mut mode_index,
						);
						break;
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
						disable_av1_after_last_mode(
							mode,
							&codes,
							&mut av1_disabled,
							gpu,
							copy_first,
							&mut modes,
							&mut mode_index,
						);
						break;
					}
					if !ready.load(Ordering::Acquire) {
						if let Ok(mut label) = status.lock()
							&& *label != "Screen preview · waiting for others"
						{
							*label = "Screen preview · waiting for others";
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
							} else if mode.codec() == crate::StreamCodec::Av1 {
								let Some(buffer) = sample.buffer() else {
									disable_av1(
										&codes,
										&mut av1_disabled,
										gpu,
										copy_first,
										&mut modes,
										&mut mode_index,
									);
									break;
								};
								if buffer.size() > MAX_ENCODED_BYTES {
									disable_av1(
										&codes,
										&mut av1_disabled,
										gpu,
										copy_first,
										&mut modes,
										&mut mode_index,
									);
									break;
								}
								let Ok(map) = buffer.map_readable() else {
									disable_av1(
										&codes,
										&mut av1_disabled,
										gpu,
										copy_first,
										&mut modes,
										&mut mode_index,
									);
									break;
								};
								let Some(info) = crate::video_av1::inspect(&map) else {
									disable_av1(
										&codes,
										&mut av1_disabled,
										gpu,
										copy_first,
										&mut modes,
										&mut mode_index,
									);
									break;
								};
								let Some((has_sequence, leading_sequence, header, obus)) =
									av1_sequence_header(&map)
								else {
									disable_av1(
										&codes,
										&mut av1_disabled,
										gpu,
										copy_first,
										&mut modes,
										&mut mode_index,
									);
									break;
								};
								if info.sequence != has_sequence
									|| (info.keyframe && has_sequence && !leading_sequence)
								{
									disable_av1(
										&codes,
										&mut av1_disabled,
										gpu,
										copy_first,
										&mut modes,
										&mut mode_index,
									);
									break;
								}
								if info.sequence {
									cached_sequence_header.clear();
									if let Some(header) = header {
										cached_sequence_header.extend_from_slice(header);
									}
								}
								let data = if info.keyframe && !info.sequence {
									let Some(size) = map
										.len()
										.checked_add(cached_sequence_header.len())
										.filter(|size| {
											!cached_sequence_header.is_empty()
												&& obus < 256
												&& *size <= MAX_ENCODED_BYTES
										})
									else {
										disable_av1(
											&codes,
											&mut av1_disabled,
											gpu,
											copy_first,
											&mut modes,
											&mut mode_index,
										);
										break;
									};
									let mut with_sequence = Vec::with_capacity(size);
									let insert_at = av1_obu(&map)
										.filter(|(kind, _)| *kind == 2)
										.map_or(0, |(_, end)| end);
									with_sequence.extend_from_slice(&map[..insert_at]);
									with_sequence.extend_from_slice(&cached_sequence_header);
									with_sequence.extend_from_slice(&map[insert_at..]);
									with_sequence
								} else {
									map.to_vec()
								};
								(data, info.keyframe)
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
									codec: mode.codec(),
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
									let active = if audio_stopped {
										"Screen sharing · system audio stopped"
									} else {
										mode.label()
									};
									if let Ok(mut label) = status.lock()
										&& *label != active
									{
										*label = active;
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
							disable_av1_after_last_mode(
								mode,
								&codes,
								&mut av1_disabled,
								gpu,
								copy_first,
								&mut modes,
								&mut mode_index,
							);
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
			}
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

const MAX_AV1_SEQUENCE_HEADER_BYTES: usize = 4 * 1024;

fn av1_obu(data: &[u8]) -> Option<(u8, usize)> {
	let &header = data.first()?;
	let kind = (header >> 3) & 15;
	if header & 0x81 != 0 || kind == 0 {
		return None;
	}
	let header_len = 1 + usize::from(header & 4 != 0);
	if header & 4 != 0 && data.get(1)? & 31 != 0 {
		return None;
	}
	let (len, size_len) = if header & 2 != 0 {
		crate::video_av1::leb(data.get(header_len..)?)?
	} else {
		(data.len().checked_sub(header_len)?, 0)
	};
	let end = header_len.checked_add(size_len)?.checked_add(len)?;
	data.get(..end)?;
	Some((kind, end))
}
/// Return the last complete sequence-header OBU, if it fits the cache bound, with
/// whether a header exists, whether it leads, and the unit's OBU count. Inspect has
/// already validated the temporal unit; this scan retains only the bounded original OBU.
fn av1_sequence_header(mut data: &[u8]) -> Option<(bool, bool, Option<&[u8]>, usize)> {
	let mut count = 0;
	let mut first = true;
	let mut first_kind = None;
	let mut found = false;
	let mut leading = false;
	let mut cached = None;
	while !data.is_empty() {
		count += 1;
		if count > 256 {
			return None;
		}
		let (kind, end) = av1_obu(data)?;
		if kind == 5 || (kind == 2 && !first) {
			return None;
		}
		let obu = data.get(..end)?;
		if kind == 1 {
			found = true;
			leading |= first || (count == 2 && first_kind == Some(2));
			cached = (obu.len() <= MAX_AV1_SEQUENCE_HEADER_BYTES).then_some(obu);
		}
		if first {
			first_kind = Some(kind);
		}
		data = data.get(end..)?;
		first = false;
	}
	(count > 0).then_some((found, leading, cached, count))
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
	fn first_av1_mode_failure_preserves_the_second_mode() {
		let codes = Codes {
			codec: Arc::new(AtomicU8::new(crate::StreamCodec::Av1.payload())),
			av1_failed: Arc::new(AtomicBool::new(false)),
			requested_codec: crate::StreamCodec::Av1,
		};
		let mut disabled = false;
		let mut modes = Mode::order(Gpu::Va, false, true, false);
		let mut mode_index = 1;
		disable_av1_after_last_mode(
			Mode::Av1Va,
			&codes,
			&mut disabled,
			Gpu::Va,
			false,
			&mut modes,
			&mut mode_index,
		);
		assert_eq!(modes[mode_index], Mode::Av1VaCopy);
		assert!(!disabled);
		assert!(!codes.av1_failed.load(Ordering::Acquire));

		mode_index = 2;
		disable_av1_after_last_mode(
			Mode::Av1VaCopy,
			&codes,
			&mut disabled,
			Gpu::Va,
			false,
			&mut modes,
			&mut mode_index,
		);
		assert!(disabled);
		assert!(codes.av1_failed.load(Ordering::Acquire));
		assert_eq!(mode_index, 0);
		assert_eq!(modes[0], Mode::Va);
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
