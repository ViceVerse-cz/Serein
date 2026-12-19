//! Bounded capture/scale/encode pipeline; also exercised with an offline video source.
use super::{MAX_ENCODED_BYTES, MAX_RAW_BYTES, RawFrame, Settings};
use ::gstreamer as gst;
use gst::prelude::*;
use gstreamer_app as app;
use gstreamer_video::{self as video, VideoFrameExt};
use std::sync::{
	Arc, Condvar, LazyLock, Mutex,
	atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::time::{Duration, Instant};

const INVALID: &str = "Screen capture returned an unsupported frame";
const UNAVAILABLE: &str = "Screen capture or encoder is unavailable";
const MAX_SOURCE_BYTES: usize = 7680 * 4320 * 4;

/// The hardware encoder family the installed GPU can drive. It decides which mode is tried
/// first: xdg-desktop-portal-cosmic offers only DMA-BUF, and a stream whose first attempt
/// cannot negotiate stops delivering pictures to every later attempt on the same session.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Gpu {
	Nvidia,
	Va,
	Other,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Mode {
	Va,
	VaCopy,
	VaLegacy,
	Nvidia,
	NvidiaCopy,
	GlSoftware,
	Software,
	Av1Va,
	Av1VaCopy,
}
impl Mode {
	#[cfg(test)]
	pub(super) const ALL: [Self; 8] = [
		Self::Va,
		Self::VaCopy,
		Self::VaLegacy,
		Self::Nvidia,
		Self::NvidiaCopy,
		Self::GlSoftware,
		Self::Software,
		Self::Av1Va,
		Self::Av1VaCopy,
	];
	pub(super) fn applies_crop(self) -> bool {
		match self {
			Self::Va | Self::Av1Va => true,
			Self::Nvidia => false,
			Self::VaCopy
			| Self::VaLegacy
			| Self::NvidiaCopy
			| Self::GlSoftware
			| Self::Software
			| Self::Av1VaCopy => gst::version() >= (1, 29, 3, 0),
		}
	}
	/// Attempt order for the installed GPU. A codec change starts its modes from the
	/// beginning. The vendor's own mode goes first everywhere: a failed first negotiation
	/// can leave the portal stream unable to renegotiate (seen on COSMIC and on DMA-BUF-only
	/// producers such as Niri 26.04), so warming up with another vendor's importer must not
	/// poison the attempt that could work. When `copy_first` is set (COSMIC), the vendor's
	/// copy-based mode additionally goes first: importing the portal's DMA-BUF straight into
	/// vapostproc or EGL fails on portals that only offer tiled/compressed formats, while a
	/// CPU copy into the same encoder works.
	pub(super) fn order(
		gpu: Gpu,
		copy_first: bool,
		av1_wanted: bool,
		av1_failed: bool,
	) -> [Self; 8] {
		let h264: [Self; 6] = match (gpu, copy_first) {
			// The compositor usually renders on the integrated GPU, so VA-API goes first even
			// when a discrete NVIDIA card is present.
			(Gpu::Va, true) => [
				Self::VaCopy,
				Self::Va,
				Self::VaLegacy,
				Self::Nvidia,
				Self::NvidiaCopy,
				Self::GlSoftware,
			],
			(Gpu::Nvidia, true) => [
				Self::NvidiaCopy,
				Self::Nvidia,
				Self::VaCopy,
				Self::Va,
				Self::VaLegacy,
				Self::GlSoftware,
			],
			(Gpu::Other, true) => [
				Self::VaCopy,
				Self::NvidiaCopy,
				Self::Va,
				Self::Nvidia,
				Self::VaLegacy,
				Self::GlSoftware,
			],
			(Gpu::Nvidia, false) => [
				Self::Nvidia,
				Self::NvidiaCopy,
				Self::Va,
				Self::VaCopy,
				Self::VaLegacy,
				Self::GlSoftware,
			],
			_ => [
				Self::Va,
				Self::VaCopy,
				Self::VaLegacy,
				Self::Nvidia,
				Self::NvidiaCopy,
				Self::GlSoftware,
			],
		};
		let av1 = if copy_first {
			[Self::Av1VaCopy, Self::Av1Va]
		} else {
			[Self::Av1Va, Self::Av1VaCopy]
		};
		let mut ordered = [Self::Software; 8];
		if av1_wanted && !av1_failed {
			ordered[..2].copy_from_slice(&av1);
			ordered[2..8].copy_from_slice(&h264);
		} else {
			ordered[..6].copy_from_slice(&h264);
			ordered[6..].copy_from_slice(&av1);
		}
		ordered
	}
	pub(super) fn label(self) -> &'static str {
		match self {
			Self::Va => "H.264 · VA-API hardware encoding",
			Self::VaCopy => "H.264 · VA-API hardware encoding · CPU scaling",
			Self::VaLegacy => "H.264 · VA-API hardware encoding · legacy plugin",
			Self::Nvidia => "H.264 · NVENC hardware encoding",
			Self::NvidiaCopy => "H.264 · NVENC hardware encoding · CPU scaling",
			Self::GlSoftware => "H.264 · software encoding (higher CPU use) · OpenGL import",
			Self::Software => "H.264 · software encoding (higher CPU use)",
			Self::Av1Va => "AV1 · VA-API hardware encoding",
			Self::Av1VaCopy => "AV1 · VA-API hardware encoding · CPU scaling",
		}
	}
	pub(super) fn codec(self) -> crate::StreamCodec {
		match self {
			Self::Av1Va | Self::Av1VaCopy => crate::StreamCodec::Av1,
			_ => crate::StreamCodec::H264,
		}
	}
	pub(super) fn shares_gl_frames(self) -> bool {
		self == Self::Nvidia
	}
	/// Modes whose pictures arrive as raw frames for the bundled software encoder.
	pub(super) fn software_encoder(self) -> bool {
		matches!(self, Self::Software | Self::GlSoftware)
	}
	/// Whether the scaler applies PipeWire's crop rectangle: vapostproc always does,
	/// videoconvertscale only after GStreamer 1.29.2, and the GL mixer never does.
	pub(super) fn applies_crop(self) -> bool {
		match self {
			Self::Va | Self::Av1Va => true,
			Self::Nvidia => false,
			Self::VaCopy
			| Self::VaLegacy
			| Self::NvidiaCopy
			| Self::GlSoftware
			| Self::Software
			| Self::Av1VaCopy => gst::version() >= (1, 29, 3, 0),
		}
	}
}

/// Build the scaler chains for a capture mode.
fn scale(mode: Mode, settings: &Settings) -> (String, String) {
	let size = format!(
		"width={},height={},pixel-aspect-ratio=1/1,framerate={}/1",
		settings.width, settings.height, settings.fps
	);
	let preview_size = format!("width={},height={}", settings.width, settings.height);
	let (scale, preview_scale) = match mode {
		Mode::Va | Mode::Av1Va => (
			format!(
				"vapostproc add-borders=true ! video/x-raw(memory:VAMemory),format=NV12,{size}"
			),
			format!("vapostproc add-borders=true ! video/x-raw,format=BGRA,{preview_size}"),
		),
		Mode::Nvidia => (
			format!(
				"glupload ! glcolorconvert ! glvideomixer name=fit background=black sink_0::sizing-policy=keep-aspect-ratio sink_0::width={width} sink_0::height={height} ! video/x-raw(memory:GLMemory),format=RGBA,{size}",
				width = settings.width,
				height = settings.height
			),
			format!(
				"glcolorscale ! video/x-raw(memory:GLMemory),format=RGBA,{preview_size} ! gldownload ! videoconvert ! video/x-raw,format=BGRA"
			),
		),
		// ponytail: CPU scaling avoids mixing VAMemory and legacy VASurface buffers;
		// add legacy GPU postprocessing only if measured scaling cost warrants it.
		Mode::VaCopy | Mode::VaLegacy | Mode::Av1VaCopy => (
			format!("videoconvertscale add-borders=true ! video/x-raw,format=NV12,{size}"),
			format!("videoconvertscale add-borders=true ! video/x-raw,format=BGRA,{preview_size}"),
		),
		Mode::NvidiaCopy | Mode::Software => (
			format!("videoconvertscale add-borders=true ! video/x-raw,format=BGRA,{size}"),
			format!("videoconvertscale add-borders=true ! video/x-raw,format=BGRA,{preview_size}"),
		),
		Mode::GlSoftware => (
			format!(
				"glupload ! glcolorconvert ! gldownload ! videoconvertscale add-borders=true ! video/x-raw,format=BGRA,{size}"
			),
			format!("videoconvertscale add-borders=true ! video/x-raw,format=BGRA,{preview_size}"),
		),
	};
	(scale, preview_scale)
}

pub(super) struct Capture {
	pipeline: gst::Pipeline,
	pub frames: app::AppSink,
	pub preview: app::AppSink,
	failed: Arc<AtomicBool>,
	changed: Arc<tokio::sync::Notify>,
	preview_gate: gst::Element,
	visible: Arc<AtomicU64>,
}
impl Drop for Capture {
	fn drop(&mut self) {
		// Downward transitions never complete asynchronously: this joins the streaming threads
		// and closes the encoder session before returning, which the exit wait relies on.
		let _ = self.pipeline.set_state(gst::State::Null);
	}
}
impl Capture {
	/// `source` is either the approved PipeWire node or the offline example's test source.
	#[allow(clippy::too_many_arguments)] // One pipeline and its existing media gates.
	pub(super) fn new(
		settings: Settings,
		mode: Mode,
		bitrate: u32,
		source: gst::Element,
		stop: Arc<AtomicBool>,
		ready: Arc<AtomicBool>,
		keyframe: Arc<AtomicBool>,
		has_capacity: impl Fn() -> bool + Send + Sync + 'static,
	) -> Result<Self, &'static str> {
		if !settings.valid() {
			return Err(INVALID);
		}
		let bitrate = bitrate.clamp(250_000, settings.bit_rate());
		let encoder = match mode {
			Mode::Va | Mode::VaCopy => format!(
				"vah264enc name=encoder rate-control=cbr bitrate={} key-int-max={} b-frames=0",
				bitrate / 1000,
				settings.fps * 2
			),
			Mode::VaLegacy => format!(
				"vaapih264enc name=encoder rate-control=cbr bitrate={} keyframe-period={} max-bframes=0 cabac=false dct8x8=false",
				bitrate / 1000,
				settings.fps * 2
			),
			Mode::Av1Va | Mode::Av1VaCopy => format!(
				"vaav1enc name=encoder rate-control=cbr bitrate={} key-int-max={} hierarchical-level=1",
				bitrate / 1000,
				settings.fps * 2
			),
			Mode::Nvidia | Mode::NvidiaCopy => format!(
				"nvh264enc name=encoder rc-mode=cbr bitrate={} gop-size={} bframes=0 rc-lookahead=0 zerolatency=true",
				bitrate / 1000,
				settings.fps * 2
			),
			Mode::Software | Mode::GlSoftware => String::new(),
		};
		let encode = match mode {
			Mode::Software | Mode::GlSoftware => String::new(),
			Mode::Av1Va | Mode::Av1VaCopy => format!(
				"{encoder} ! av1parse ! video/x-av1,stream-format=obu-stream,alignment=tu,parsed=true !"
			),
			_ => format!(
				"{encoder} ! h264parse config-interval=-1 ! video/x-h264,stream-format=byte-stream,alignment=au,profile=constrained-baseline !"
			),
		};
		// Raw queues discard stale pictures. The encoded sink blocks upstream instead of
		// discarding reference pictures; pressure then reaches the raw queue.
		// Some portals (xdph 1.4.1) send no pixel aspect; listing 1/1 first stops pipewiresrc
		// fixating 1/2147483647 while still accepting match_crop_aspect's ratio.
		let description = format!(
			"capsfilter caps=\"video/x-raw(ANY),width=[1,7680],height=[1,4320],pixel-aspect-ratio={{1/1,[1/2147483647,2147483647/1]}}\" ! \
			queue max-size-buffers=1 max-size-bytes={MAX_SOURCE_BYTES} max-size-time=0 leaky=downstream ! \
			videorate name=source-rate drop-only=true max-rate={} ! {scale} ! tee name=split \
			split. ! queue max-size-buffers=1 max-size-bytes={MAX_RAW_BYTES} max-size-time=0 leaky=downstream ! \
			identity name=gate ! {encode} appsink name=frames sync=false async=false max-buffers=1 enable-last-sample=false wait-on-eos=false \
			split. ! queue max-size-buffers=1 max-size-bytes={MAX_RAW_BYTES} max-size-time=0 leaky=downstream ! \
			valve name=preview-gate drop-mode=forward-sticky-events ! videorate name=preview-rate drop-only=true max-rate={} ! {preview_scale} ! \
			appsink name=preview sync=false async=false max-buffers=1 drop=true enable-last-sample=false wait-on-eos=false",
			settings.fps, settings.fps
		);
		let bin = gst::parse::bin_from_description(&description, true).map_err(|_| UNAVAILABLE)?;
		let pipeline = gst::Pipeline::new();
		// pipewiresrc's clock never advances on some portals (xdg-desktop-portal-hyprland),
		// so GstBaseSrc would hold every live picture after the first.
		pipeline.use_clock(Some(&gst::SystemClock::obtain()));
		let failed = Arc::new(AtomicBool::new(false));
		let changed = Arc::new(tokio::sync::Notify::new());
		let bus = pipeline.bus().ok_or(UNAVAILABLE)?;
		bus.set_sync_handler({
			let failed = failed.clone();
			let changed = changed.clone();
			move |_, message| {
				if matches!(
					message.view(),
					gst::MessageView::Error(_) | gst::MessageView::Eos(_)
				) {
					failed.store(true, Ordering::Release);
					changed.notify_one();
				}
				// Do not retain bus messages or expose native error text/source names.
				gst::BusSyncReply::Drop
			}
		});
		pipeline
			.add_many([&source, bin.upcast_ref()])
			.map_err(|_| UNAVAILABLE)?;
		source.link(&bin).map_err(|_| UNAVAILABLE)?;
		let visible = Arc::new(AtomicU64::new(0));
		if mode.applies_crop() {
			match_crop_aspect(
				&source.static_pad("src").ok_or(UNAVAILABLE)?,
				visible.clone(),
			);
		}
		let frames = sink(&bin, "frames")?;
		let preview = sink(&bin, "preview")?;
		let preview_gate = bin.by_name("preview-gate").ok_or(UNAVAILABLE)?;
		fill_missing_duration(&bin, "source-rate", settings.fps)?;
		fill_missing_duration(&bin, "preview-rate", settings.fps)?;
		fix_variable_rate(&bin, mode, settings.fps)?;
		bound(
			&source.static_pad("src").ok_or(UNAVAILABLE)?,
			MAX_SOURCE_BYTES,
			failed.clone(),
		);
		bound(
			&frames.static_pad("sink").ok_or(UNAVAILABLE)?,
			if mode.software_encoder() {
				MAX_RAW_BYTES
			} else {
				MAX_ENCODED_BYTES
			},
			failed.clone(),
		);
		bound(
			&preview.static_pad("sink").ok_or(UNAVAILABLE)?,
			MAX_RAW_BYTES,
			failed.clone(),
		);
		rate_bound(
			&preview.static_pad("sink").ok_or(UNAVAILABLE)?,
			settings.fps,
		);
		for sink in [&frames, &preview] {
			let changed = changed.clone();
			sink.set_callbacks(
				app::AppSinkCallbacks::builder()
					.new_sample(move |_| {
						changed.notify_one();
						Ok(gst::FlowSuccess::Ok)
					})
					.build(),
			);
		}
		// Presentation-time rate gate (see within_rate): drops pictures closer than
		// the selected frame interval before the encoder, on every mode.
		let gate_rate = Arc::new(Mutex::new(None));
		let frame_interval =
			gst::ClockTime::from_nseconds(1_000_000_000 / u64::from(settings.fps.max(1)));
		bin.by_name("gate")
			.and_then(|gate| gate.static_pad("src"))
			.ok_or(UNAVAILABLE)?
			.add_probe(gst::PadProbeType::BUFFER, move |pad, info| {
				if stop.load(Ordering::Acquire) || !ready.load(Ordering::Acquire) {
					keyframe.store(true, Ordering::Release);
					return gst::PadProbeReturn::Drop;
				}
				if !has_capacity() {
					return gst::PadProbeReturn::Drop;
				}
				if !within_rate(
					&gate_rate,
					info.buffer().and_then(|buffer| buffer.pts()),
					frame_interval,
				) {
					return gst::PadProbeReturn::Drop;
				}
				if !mode.software_encoder()
					&& keyframe.swap(false, Ordering::AcqRel)
					&& !pad.push_event(
						video::DownstreamForceKeyUnitEvent::builder()
							.all_headers(true)
							.build(),
					) {
					keyframe.store(true, Ordering::Release);
				}
				gst::PadProbeReturn::Ok
			});
		let capture = Self {
			pipeline,
			frames,
			preview,
			failed,
			changed,
			preview_gate,
			visible,
		};
		capture
			.pipeline
			.set_state(gst::State::Playing)
			.map_err(|_| UNAVAILABLE)?;
		Ok(capture)
	}
	pub(super) fn set_bitrate(&self, bitrate: u32) -> bool {
		let Some(encoder) = self.pipeline.by_name("encoder") else {
			return false;
		};
		if !encoder
			.find_property("bitrate")
			.is_some_and(|property| property.flags().contains(gst::PARAM_FLAG_MUTABLE_PLAYING))
		{
			return false;
		}
		encoder.set_property("bitrate", bitrate / 1000);
		true
	}

	pub(super) fn set_preview_visible(&self, visible: bool) {
		self.preview_gate.set_property("drop", !visible);
	}
	pub(super) async fn changed(&self) {
		let _ = tokio::time::timeout(
			std::time::Duration::from_millis(100),
			self.changed.notified(),
		)
		.await;
	}
	pub(super) fn failed(&self) -> bool {
		self.failed.load(Ordering::Acquire)
	}
	/// The shown size of this pipeline's latest source buffer, in modes that apply crops.
	/// `None` until a buffer arrives, so raw caps never resize a cropped window cast.
	pub(super) fn visible_size(&self) -> Option<(u32, u32)> {
		let packed = self.visible.load(Ordering::Acquire);
		let (width, height) = (
			u32::try_from(packed >> 32).ok()?,
			u32::try_from(packed & u64::from(u32::MAX)).ok()?,
		);
		(width > 0 && height > 0).then_some((width, height))
	}
}
struct ProbePipeline(gst::Pipeline);
impl Drop for ProbePipeline {
	fn drop(&mut self) {
		let _ = self.0.set_state(gst::State::Null);
	}
}

#[derive(Default)]
struct ProbeState {
	started: bool,
	result: Option<bool>,
}

struct ProbeCoordinator {
	state: Mutex<ProbeState>,
	completed: Condvar,
}

static AV1_PROBE: LazyLock<ProbeCoordinator> = LazyLock::new(|| ProbeCoordinator {
	state: Mutex::new(ProbeState::default()),
	completed: Condvar::new(),
});

/// Test whether the installed VA-API AV1 encoder produces a sequence header without
/// waiting on a live source or an unbounded state transition.
pub(super) fn probe_av1() -> bool {
	std::panic::catch_unwind(std::panic::AssertUnwindSafe(probe_av1_inner)).unwrap_or(false)
}

fn probe_av1_inner() -> bool {
	let deadline = Instant::now() + Duration::from_secs(2);
	let coordinator = &*AV1_PROBE;
	let mut state = coordinator
		.state
		.lock()
		.unwrap_or_else(|poisoned| poisoned.into_inner());
	if let Some(result) = state.result {
		return result;
	}
	if !state.started {
		if Instant::now() >= deadline {
			// Cache the failure like the waiting loop does: a later caller must not start the
			// probe after this one already reported AV1 unavailable.
			state.result = Some(false);
			coordinator.completed.notify_all();
			return false;
		}
		state.started = true;
		let worker_coordinator = coordinator;
		let spawned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
			std::thread::Builder::new()
				.name("av1-probe".to_owned())
				.spawn(move || {
					let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
						probe_av1_worker(deadline)
					}))
					.unwrap_or(false);
					let mut state = worker_coordinator
						.state
						.lock()
						.unwrap_or_else(|poisoned| poisoned.into_inner());
					if state.result.is_none() {
						state.result = Some(result && Instant::now() < deadline);
						worker_coordinator.completed.notify_all();
					}
				})
		}));
		match spawned {
			Ok(Ok(_)) => {}
			Ok(Err(_)) | Err(_) => {
				state.result = Some(false);
				coordinator.completed.notify_all();
			}
		}
	}
	loop {
		if let Some(result) = state.result {
			return result;
		}
		let remaining = deadline.saturating_duration_since(Instant::now());
		let timed_out = if remaining.is_zero() {
			true
		} else {
			let (next_state, timeout) = coordinator
				.completed
				.wait_timeout(state, remaining)
				.unwrap_or_else(|poisoned| poisoned.into_inner());
			state = next_state;
			timeout.timed_out() && state.result.is_none()
		};
		if timed_out {
			// One cached failure for every caller: later shares must not wait again,
			// and a late success must not replace it.
			state.result = Some(false);
			coordinator.completed.notify_all();
			return false;
		}
	}
}

fn probe_av1_worker(deadline: Instant) -> bool {
	// The factory lookup initializes GStreamer, so it runs here under the deadline too.
	if Instant::now() >= deadline
		|| gst::init().is_err()
		|| gst::ElementFactory::find("vaav1enc").is_none()
		|| gst::ElementFactory::find("av1parse").is_none()
	{
		return false;
	}
	let description = "videotestsrc num-buffers=3 ! \
		video/x-raw,format=NV12,width=1280,height=720,framerate=30/1 ! \
		vaav1enc rate-control=cbr bitrate=2000 key-int-max=2 hierarchical-level=1 ! av1parse ! \
		video/x-av1,stream-format=obu-stream,alignment=tu ! \
		appsink name=av1-probe max-buffers=2 sync=false";
	let Ok(bin) = gst::parse::bin_from_description(description, true) else {
		return false;
	};
	let Some(sink) = bin
		.by_name("av1-probe")
		.and_then(|element| element.downcast::<app::AppSink>().ok())
	else {
		return false;
	};
	let pipeline = gst::Pipeline::new();
	if pipeline.add(&bin).is_err() {
		return false;
	}
	let pipeline = ProbePipeline(pipeline);
	if pipeline.0.set_state(gst::State::Playing).is_err() {
		return false;
	}
	let mut accepted = false;
	for _ in 0..3 {
		let remaining = deadline.saturating_duration_since(Instant::now());
		if remaining.is_zero() {
			break;
		}
		let timeout = gst::ClockTime::from_nseconds(remaining.as_nanos() as u64);
		let Some(sample) = sink.try_pull_sample(timeout) else {
			break;
		};
		let Some(buffer) = sample.buffer() else {
			continue;
		};
		let Ok(data) = buffer.map_readable() else {
			continue;
		};
		if starts_with_sequence_header(&data)
			&& crate::video_av1::inspect(&data).is_some_and(|info| info.sequence)
		{
			accepted = true;
			break;
		}
	}
	drop(pipeline);
	accepted
}

fn starts_with_sequence_header(mut data: &[u8]) -> bool {
	let Some((kind, end)) = first_obu(data) else {
		return false;
	};
	if kind == 1 {
		return true;
	}
	if kind != 2 {
		return false;
	}
	data = &data[end..];
	first_obu(data).is_some_and(|(kind, _)| kind == 1)
}

fn first_obu(data: &[u8]) -> Option<(u8, usize)> {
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

fn sink(bin: &gst::Bin, name: &str) -> Result<app::AppSink, &'static str> {
	bin.by_name(name)
		.and_then(|element| element.downcast().ok())
		.ok_or(UNAVAILABLE)
}
/// Window casts may keep the stream size and mark the window with a crop rectangle. Scalers
/// that apply it still place borders by the caps' aspect ratio, stretching the window, so
/// declare the (square) source pixels in a shape that gives the caps the crop's aspect ratio.
/// `visible` receives the latest buffer's shown size (the crop, else the whole stream).
fn match_crop_aspect(pad: &gst::Pad, visible: Arc<AtomicU64>) {
	pad.add_probe(gst::PadProbeType::BUFFER, move |pad, info| {
		let (Some(buffer), Some(caps)) = (info.buffer(), pad.current_caps()) else {
			return gst::PadProbeReturn::Ok;
		};
		let Some((width, height)) = caps.structure(0).and_then(|structure| {
			Some((
				structure.get::<i32>("width").ok()?,
				structure.get::<i32>("height").ok()?,
			))
		}) else {
			return gst::PadProbeReturn::Ok;
		};
		let crop = buffer.meta::<video::VideoCropMeta>().and_then(|crop| {
			let (x, y, crop_width, crop_height) = crop.rect();
			let (crop_width, crop_height) = (
				i32::try_from(crop_width).ok()?,
				i32::try_from(crop_height).ok()?,
			);
			(crop_width > 0
				&& crop_height > 0
				&& i64::from(x) + i64::from(crop_width) <= i64::from(width)
				&& i64::from(y) + i64::from(crop_height) <= i64::from(height))
			.then_some((crop_width, crop_height))
		});
		let (shown_width, shown_height) = crop.unwrap_or((width, height));
		visible.store(
			pack_size(
				u32::try_from(shown_width).unwrap_or(0),
				u32::try_from(shown_height).unwrap_or(0),
			),
			Ordering::Release,
		);
		let aspect = crop
			.and_then(|(crop_width, crop_height)| {
				Some(gst::Fraction::new(
					i32::try_from(i64::from(crop_width) * i64::from(height)).ok()?,
					i32::try_from(i64::from(crop_height) * i64::from(width)).ok()?,
				))
			})
			.unwrap_or(gst::Fraction::new(1, 1));
		let current = caps
			.structure(0)
			.and_then(|structure| structure.get::<gst::Fraction>("pixel-aspect-ratio").ok())
			.unwrap_or(gst::Fraction::new(1, 1));
		if current != aspect {
			let mut caps = caps.copy();
			caps.make_mut().set("pixel-aspect-ratio", aspect);
			pad.push_event(gst::event::Caps::new(&caps));
		}
		gst::PadProbeReturn::Ok
	});
}
fn rate_bound(pad: &gst::Pad, fps: u32) {
	let interval = gst::ClockTime::from_nseconds(1_000_000_000 / u64::from(fps.max(1)));
	let last = Arc::new(Mutex::new(None));
	pad.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
		if within_rate(
			&last,
			info.buffer().and_then(|buffer| buffer.pts()),
			interval,
		) {
			gst::PadProbeReturn::Ok
		} else {
			gst::PadProbeReturn::Drop
		}
	});
}

/// GStreamer 1.24's drop-only videorate asserts that an output buffer has a
/// valid, nonzero duration when the negotiated rate stays variable (0/1).
/// PipeWire leaves duration unset for such streams, so give each missing
/// duration the selected frame interval before the rate filter sees it. This
/// changes buffer metadata only, never caps negotiation.
fn fill_missing_duration(bin: &gst::Bin, name: &str, fps: u32) -> Result<(), &'static str> {
	let pad = bin
		.by_name(name)
		.and_then(|element| element.static_pad("sink"))
		.ok_or(UNAVAILABLE)?;
	let interval = gst::ClockTime::from_nseconds(1_000_000_000 / u64::from(fps.max(1)));
	pad.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
		if let Some(gst::PadProbeData::Buffer(buffer)) = &mut info.data {
			let buffer = buffer.make_mut();
			if buffer
				.duration()
				.is_none_or(|duration| duration.nseconds() == 0)
			{
				buffer.set_duration(interval);
			}
		}
		gst::PadProbeReturn::Ok
	});
	Ok(())
}

/// glvideomixer fixates a variable input rate (0/1) to 25/1; rewrite that
/// caps downstream of the source rate filter to the selected rate so the
/// mixer output matches the selection. Fixed-rate sources keep their rate.
fn fix_variable_rate(bin: &gst::Bin, mode: Mode, fps: u32) -> Result<(), &'static str> {
	if mode != Mode::Nvidia {
		return Ok(());
	}
	let pad = bin
		.by_name("source-rate")
		.and_then(|rate| rate.static_pad("src"))
		.ok_or(UNAVAILABLE)?;
	let target = gst::Fraction::new(i32::try_from(fps.max(1)).unwrap_or(i32::MAX), 1);
	pad.add_probe(gst::PadProbeType::EVENT_DOWNSTREAM, move |_, info| {
		let Some(gst::EventView::Caps(caps)) = info.event().map(|event| event.view()) else {
			return gst::PadProbeReturn::Ok;
		};
		let caps = caps.caps_owned();
		let Some(structure) = caps.structure(0) else {
			return gst::PadProbeReturn::Ok;
		};
		if structure.get::<gst::Fraction>("framerate").ok() != Some(gst::Fraction::new(0, 1)) {
			return gst::PadProbeReturn::Ok;
		}
		let mut caps = caps.copy();
		caps.make_mut().set("framerate", target);
		if let Some(event) = info.event_mut() {
			*event = gst::event::Caps::new(&caps);
		}
		gst::PadProbeReturn::Ok
	});
	Ok(())
}

/// Whether a picture at the given PTS is at least the selected frame interval
/// after the last accepted one. videorate's max-rate bounds negotiated caps,
/// but when the negotiated output remains variable-rate (framerate 0/1) it
/// does not by itself guarantee the selected rate: with missing durations its
/// drop-only path may not advance its output threshold, so timestamped
/// pictures above the selected rate can pass. This gate on actually accepted
/// pictures (before the encoder, and on the preview sink) enforces the
/// selected rate by presentation time regardless of how caps settled.
/// Untimestamped pictures cannot be judged and pass, as before; a backwards
/// timestamp resets the gate.
fn within_rate(
	last: &Mutex<Option<gst::ClockTime>>,
	pts: Option<gst::ClockTime>,
	interval: gst::ClockTime,
) -> bool {
	let Some(pts) = pts else {
		return true;
	};
	let Ok(mut last) = last.lock() else {
		return true;
	};
	if let Some(previous) = *last
		&& pts >= previous
		&& pts.nseconds() - previous.nseconds() < interval.nseconds()
	{
		return false;
	}
	*last = Some(pts);
	true
}

fn pack_size(width: u32, height: u32) -> u64 {
	(u64::from(width) << 32) | u64::from(height)
}
fn bound(pad: &gst::Pad, bytes: usize, failed: Arc<AtomicBool>) {
	pad.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
		if info.buffer().is_none_or(|buffer| buffer.size() > bytes) {
			failed.store(true, Ordering::Release);
			gst::PadProbeReturn::Drop
		} else {
			gst::PadProbeReturn::Ok
		}
	});
}

pub(super) fn raw(sample: &gst::Sample) -> Result<RawFrame, &'static str> {
	let info = video::VideoInfo::from_caps(sample.caps().ok_or(INVALID)?).map_err(|_| INVALID)?;
	if info.format() != video::VideoFormat::Bgra
		|| info.width() == 0
		|| info.height() == 0
		|| info.width() > 3840
		|| info.height() > 2160
	{
		return Err(INVALID);
	}
	let buffer = sample.buffer().ok_or(INVALID)?;
	if buffer.size() > MAX_RAW_BYTES {
		return Err(INVALID);
	}
	let frame =
		video::VideoFrameRef::from_buffer_ref_readable(buffer, &info).map_err(|_| INVALID)?;
	let stride = usize::try_from(frame.plane_stride()[0]).map_err(|_| INVALID)?;
	let row = info.width() as usize * 4;
	let data = frame.plane_data(0).map_err(|_| INVALID)?;
	let required = stride
		.checked_mul(info.height() as usize - 1)
		.and_then(|bytes| bytes.checked_add(row))
		.ok_or(INVALID)?;
	if stride < row || data.len() < required {
		return Err(INVALID);
	}
	let mut pixels = vec![0; row * info.height() as usize];
	for (source, target) in data.chunks(stride).zip(pixels.chunks_exact_mut(row)) {
		target.copy_from_slice(&source[..row]);
	}
	Ok(RawFrame {
		width: info.width(),
		height: info.height(),
		stride: row,
		data: pixels,
	})
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::screen::{Settings, SourceId};
	use gst::{glib, subclass::prelude::*};
	use std::{
		str::FromStr,
		sync::OnceLock,
		time::{Duration, Instant},
	};

	/// Like the logged PipeWire clock (ticks=0), this measures only the time since the
	/// producer's last cycle, so it never advances past one frame interval.
	mod cycle_clock {
		use super::*;
		#[derive(Default)]
		pub struct CycleClock;
		#[glib::object_subclass]
		impl ObjectSubclass for CycleClock {
			const NAME: &'static str = "SereinTestCycleClock";
			type Type = super::CycleClock;
			type ParentType = gst::SystemClock;
		}
		impl ObjectImpl for CycleClock {}
		impl GstObjectImpl for CycleClock {}
		impl ClockImpl for CycleClock {
			fn internal_time(&self) -> gst::ClockTime {
				static ORIGIN: OnceLock<Instant> = OnceLock::new();
				let elapsed = ORIGIN.get_or_init(Instant::now).elapsed().as_nanos();
				gst::ClockTime::from_nseconds((elapsed % 33_000_000) as u64)
			}
		}
		impl SystemClockImpl for CycleClock {}

		/// A live source that offers that clock to the pipeline, as pipewiresrc does.
		#[derive(Default)]
		pub struct ClockSource;
		#[glib::object_subclass]
		impl ObjectSubclass for ClockSource {
			const NAME: &'static str = "SereinTestClockSource";
			type Type = super::ClockSource;
			type ParentType = gst::Bin;
		}
		impl ObjectImpl for ClockSource {
			fn constructed(&self) {
				self.parent_constructed();
				let source = gst::ElementFactory::make("videotestsrc")
					.property("is-live", true)
					.build()
					.unwrap();
				let bin = self.obj();
				bin.add(&source).unwrap();
				let pad = gst::GhostPad::with_target(&source.static_pad("src").unwrap()).unwrap();
				bin.add_pad(&pad).unwrap();
				bin.set_element_flags(gst::ElementFlags::PROVIDE_CLOCK);
			}
		}
		impl GstObjectImpl for ClockSource {}
		impl ElementImpl for ClockSource {
			fn provide_clock(&self) -> Option<gst::Clock> {
				Some(glib::Object::new::<super::CycleClock>().upcast())
			}
		}
		impl BinImpl for ClockSource {}
	}
	glib::wrapper! {
		pub struct CycleClock(ObjectSubclass<cycle_clock::CycleClock>)
			@extends gst::SystemClock, gst::Clock, gst::Object;
	}
	glib::wrapper! {
		pub struct ClockSource(ObjectSubclass<cycle_clock::ClockSource>)
			@extends gst::Bin, gst::Element, gst::Object;
	}

	fn capture(source: gst::Element, ready: bool) -> Capture {
		capture_with(source, ready, Mode::Software, 30).unwrap()
	}

	fn capture_with(
		source: gst::Element,
		ready: bool,
		mode: Mode,
		fps: u32,
	) -> Result<Capture, &'static str> {
		let settings = Settings {
			source: SourceId::Display(1),
			width: 1280,
			height: 720,
			fps,
			cursor: true,
			audio: false,
		};
		Capture::new(
			settings,
			mode,
			settings.bit_rate(),
			source,
			Arc::new(AtomicBool::new(false)),
			Arc::new(AtomicBool::new(ready)),
			Arc::new(AtomicBool::new(true)),
			|| true,
		)
	}

	#[test]
	fn stalled_source_clock_does_not_hold_frames() {
		gst::init().unwrap();
		let capture = capture(glib::Object::new::<ClockSource>().upcast(), true);
		let deadline = Instant::now() + Duration::from_secs(5);
		let (mut previews, mut frames) = (0, 0);
		while (previews < 4 || frames < 4) && Instant::now() < deadline {
			assert!(!capture.failed());
			let wait = gst::ClockTime::from_mseconds(50);
			previews += usize::from(capture.preview.try_pull_sample(wait).is_some());
			frames += usize::from(capture.frames.try_pull_sample(wait).is_some());
		}
		assert!(previews >= 4, "only {previews} preview pictures arrived");
		assert!(
			frames >= 4,
			"only {frames} pictures reached the encoder sink"
		);
	}

	/// Whether the OpenGL stack can start at all in this environment: the
	/// required factories exist and a minimal upload/convert/download pipeline
	/// reaches EOS. Used to skip only unavailable GL environments, never a
	/// failure in the capture pipeline under test.
	fn gl_stack_available() -> bool {
		for factory in ["glupload", "glcolorconvert", "gldownload"] {
			if gst::ElementFactory::find(factory).is_none() {
				return false;
			}
		}
		let Ok(pipeline) = gst::parse::launch(
			"videotestsrc num-buffers=1 ! video/x-raw,format=BGRA,width=64,height=64 ! glupload ! glcolorconvert ! gldownload ! fakesink sync=false",
		) else {
			return false;
		};
		let Ok(pipeline) = pipeline.downcast::<gst::Pipeline>() else {
			return false;
		};
		if pipeline.set_state(gst::State::Playing).is_err() {
			let _ = pipeline.set_state(gst::State::Null);
			return false;
		}
		let message = pipeline.bus().and_then(|bus| {
			bus.timed_pop_filtered(
				gst::ClockTime::from_seconds(5),
				&[gst::MessageType::Eos, gst::MessageType::Error],
			)
		});
		let _ = pipeline.set_state(gst::State::Null);
		matches!(
			message.as_ref().map(|msg| msg.view()),
			Some(gst::MessageView::Eos(_))
		)
	}

	/// The GL-import fallback must deliver system pictures to both sinks and a
	/// frame the bundled software encoder accepts. Skipped only when the GL
	/// stack cannot start at all in this environment; once it is available, a
	/// capture failure or missing picture fails the test.
	#[test]
	fn gl_software_importer_delivers_and_encodes_frames() {
		gst::init().unwrap();
		if !gl_stack_available() {
			return;
		}
		let source = gst::ElementFactory::make("videotestsrc")
			.property("is-live", true)
			.build()
			.unwrap();
		let capture = capture_with(source, true, Mode::GlSoftware, 30)
			.expect("GL-import capture failed to start");
		let settings = Settings {
			source: SourceId::Display(1),
			width: 1280,
			height: 720,
			fps: 30,
			cursor: false,
			audio: false,
		};
		let deadline = Instant::now() + Duration::from_secs(10);
		let mut preview = None;
		let mut frame = None;
		while (preview.is_none() || frame.is_none()) && Instant::now() < deadline {
			assert!(
				!capture.failed(),
				"GL-import capture failed before delivering pictures"
			);
			let wait = gst::ClockTime::from_mseconds(50);
			if preview.is_none() {
				preview = capture.preview.try_pull_sample(wait);
			}
			if frame.is_none() {
				frame = capture.frames.try_pull_sample(wait);
			}
		}
		let preview = preview.expect("preview picture from GL import mode");
		let raw_preview = raw(&preview).unwrap();
		assert_eq!((raw_preview.width, raw_preview.height), (1280, 720));
		let frame = frame.expect("encode picture from GL import mode");
		let raw_frame = raw(&frame).unwrap();
		assert_eq!((raw_frame.width, raw_frame.height), (1280, 720));
		let mut encoder = crate::screen::encoder(settings, settings.bit_rate()).unwrap();
		let mut yuv = openh264::formats::YUVBuffer::new(1280, 720);
		let (data, keyframe) = crate::screen::encode_pixels(
			&mut encoder,
			&mut yuv,
			&raw_frame.data,
			(1280, 720),
			true,
		)
		.unwrap();
		assert!(
			keyframe,
			"first GL-imported frame did not encode as keyframe"
		);
		assert!(!data.is_empty());
	}

	/// Variable-rate (0/1) input at 60 pictures per presentation second and a
	/// 15fps selection: videorate max-rate alone cannot enforce the limit
	/// when negotiated output stays variable, so the presentation-time
	/// probes must bound accepted pictures. Feed one picture at a time and
	/// wait for the source rate filter to take it, so the single-picture
	/// leaky queues cannot drop inputs before the probes under test. Cover both
	/// duration-bearing and durationless production input and assert accepted
	/// PTS spacing on both sinks.
	#[test]
	fn accepted_pictures_are_bounded_by_the_selected_rate() {
		for with_duration in [true, false] {
			let (frames, previews) = rate_bound_samples(with_duration);
			let mode = if with_duration {
				"duration"
			} else {
				"durationless"
			};
			let interval = 1_000_000_000 / 15; // selected 15fps, in nanoseconds
			for (accepted, label) in [(&frames, "frames"), (&previews, "previews")] {
				assert!(
					(5..=20).contains(&accepted.len()),
					"accepted {} {mode} {label} pictures",
					accepted.len()
				);
				for pair in accepted.windows(2) {
					let gap = pair[1].nseconds().saturating_sub(pair[0].nseconds());
					assert!(
						gap + 1_000_000 >= interval,
						"{mode} {label} accepted pictures {gap}ns apart at 15fps"
					);
				}
			}
		}
	}

	fn rate_bound_samples(with_duration: bool) -> (Vec<gst::ClockTime>, Vec<gst::ClockTime>) {
		gst::init().unwrap();
		let appsrc = gst::ElementFactory::make("appsrc")
			.build()
			.unwrap()
			.downcast::<app::AppSrc>()
			.unwrap();
		appsrc.set_property(
			"caps",
			gst::Caps::from_str("video/x-raw,format=BGRA,width=1280,height=720,framerate=0/1")
				.unwrap(),
		);
		appsrc.set_property("stream-type", app::AppStreamType::Stream);
		// Timestamped buffers need a TIME segment; appsrc defaults to BYTES,
		// which videorate rejects and forwards nothing of this test's input.
		appsrc.set_format(gst::Format::Time);
		let capture = capture_with(appsrc.clone().upcast(), true, Mode::Software, 15).unwrap();
		let arrived = Arc::new(AtomicU64::new(0));
		let wake = Arc::new((Mutex::new(()), std::sync::Condvar::new()));
		let source_rate = capture.pipeline.by_name("source-rate").unwrap();
		source_rate
			.static_pad("sink")
			.unwrap()
			.add_probe(gst::PadProbeType::BUFFER, {
				let arrived = arrived.clone();
				let wake = wake.clone();
				move |_, _| {
					arrived.fetch_add(1, Ordering::Release);
					wake.1.notify_all();
					gst::PadProbeReturn::Ok
				}
			});
		let drain = |frames: &mut Vec<gst::ClockTime>,
		             previews: &mut Vec<gst::ClockTime>,
		             wait: gst::ClockTime| {
			let frame = capture.frames.try_pull_sample(wait);
			let preview = capture.preview.try_pull_sample(gst::ClockTime::ZERO);
			let before = frames.len() + previews.len();
			if let Some(pts) = frame.and_then(|sample| sample.buffer().and_then(|b| b.pts())) {
				frames.push(pts);
			}
			if let Some(pts) = preview.and_then(|sample| sample.buffer().and_then(|b| b.pts())) {
				previews.push(pts);
			}
			frames.len() + previews.len() > before
		};
		let deadline = Instant::now() + Duration::from_secs(10);
		let mut frames: Vec<gst::ClockTime> = Vec::new();
		let mut previews: Vec<gst::ClockTime> = Vec::new();
		let step = gst::ClockTime::from_nseconds(1_000_000_000 / 60);
		for index in 0..60u64 {
			let mut buffer = gst::Buffer::from_slice(vec![0u8; 1280 * 720 * 4]);
			buffer
				.make_mut()
				.set_pts(gst::ClockTime::from_nseconds(index * 1_000_000_000 / 60));
			if with_duration {
				buffer.make_mut().set_duration(step);
			}
			appsrc.push_buffer(buffer).unwrap();
			let target = index + 1;
			let mut delivered = false;
			while Instant::now() < deadline {
				drain(&mut frames, &mut previews, gst::ClockTime::ZERO);
				assert!(!capture.failed(), "rate-bound pipeline failed");
				if arrived.load(Ordering::Acquire) >= target {
					delivered = true;
					break;
				}
				let guard = wake.0.lock().unwrap();
				let _ = wake
					.1
					.wait_timeout(guard, Duration::from_millis(5))
					.unwrap();
			}
			assert!(
				delivered,
				"input picture {index} did not reach the source rate filter"
			);
		}
		let mut quiet_since = Instant::now();
		while Instant::now() < deadline && !capture.failed() {
			if drain(&mut frames, &mut previews, gst::ClockTime::from_mseconds(5)) {
				quiet_since = Instant::now();
			} else if quiet_since.elapsed() > Duration::from_secs(1) {
				break;
			}
		}
		assert!(!capture.failed(), "rate-bound pipeline failed");
		(frames, previews)
	}

	/// glvideomixer fixates a variable (0/1) input rate to 25/1. The NVIDIA rate
	/// rewrite must make its output follow the selected rate while leaving a
	/// fixed-rate source at its own rate.
	#[test]
	fn nvidia_mixer_rate_follows_variable_input_and_keeps_fixed_rate() {
		gst::init().unwrap();
		if !gl_stack_available() {
			return;
		}
		let variable = nvidia_mixer_rate(gst::Fraction::new(0, 1), 60)
			.expect("NVIDIA mixer did not negotiate a variable-rate input");
		assert_eq!(variable, gst::Fraction::new(60, 1));
		let fixed = nvidia_mixer_rate(gst::Fraction::new(30, 1), 60)
			.expect("NVIDIA mixer did not negotiate a fixed-rate input");
		assert_eq!(fixed, gst::Fraction::new(30, 1));
	}

	fn nvidia_mixer_rate(input: gst::Fraction, selected: u32) -> Option<gst::Fraction> {
		use gstreamer_app as app;
		let settings = Settings {
			source: SourceId::Display(1),
			width: 64,
			height: 64,
			fps: selected,
			cursor: false,
			audio: false,
		};
		let (scale, _) = scale(Mode::Nvidia, &settings);
		let description = format!(
			"appsrc name=src format=time caps=video/x-raw,format=BGRA,width=64,height=64,framerate={}/{} ! \
			videorate name=source-rate drop-only=true max-rate={selected} ! {scale} ! fakesink sync=false",
			input.numer(),
			input.denom()
		);
		let pipeline = gst::parse::launch(&description)
			.ok()?
			.downcast::<gst::Pipeline>()
			.ok()?;
		fix_variable_rate(pipeline.upcast_ref(), Mode::Nvidia, selected).ok()?;
		let appsrc = pipeline.by_name("src")?.downcast::<app::AppSrc>().ok()?;
		appsrc.set_property("stream-type", app::AppStreamType::Stream);
		pipeline.set_state(gst::State::Playing).ok()?;
		let rate = if input.numer() == 0 {
			selected
		} else {
			u32::try_from(input.numer() / input.denom().max(1)).ok()?
		};
		let step = gst::ClockTime::from_nseconds(1_000_000_000 / u64::from(rate));
		for index in 0..8u64 {
			let mut buffer = gst::Buffer::from_slice(vec![0u8; 64 * 64 * 4]);
			buffer.make_mut().set_pts(gst::ClockTime::from_nseconds(
				index * 1_000_000_000 / u64::from(rate),
			));
			buffer.make_mut().set_duration(step);
			appsrc.push_buffer(buffer).ok()?;
		}
		appsrc.end_of_stream().ok()?;
		let message = pipeline.bus()?.timed_pop_filtered(
			gst::ClockTime::from_seconds(5),
			&[gst::MessageType::Eos, gst::MessageType::Error],
		)?;
		let caps = pipeline
			.by_name("fit")?
			.static_pad("src")
			.and_then(|pad| pad.current_caps());
		let _ = pipeline.set_state(gst::State::Null);
		if !matches!(message.view(), gst::MessageView::Eos(_)) {
			return None;
		}
		caps?.structure(0)?.get::<gst::Fraction>("framerate").ok()
	}

	/// The gate behind the rate bound: pictures closer than one frame
	/// interval after the last accepted one drop, untimestamped pictures
	/// pass, and a backwards timestamp resets instead of wedging.
	#[test]
	fn within_rate_bounds_accepted_pictures() {
		let last = Mutex::new(None);
		let interval = gst::ClockTime::from_nseconds(1_000_000_000 / 15);
		let at = |ns: u64| Some(gst::ClockTime::from_nseconds(ns));
		assert!(within_rate(&last, at(0), interval));
		assert!(!within_rate(&last, at(16_666_666), interval));
		assert!(!within_rate(&last, at(50_000_000), interval));
		assert!(within_rate(&last, at(66_666_666), interval));
		assert!(within_rate(&last, None, interval));
		assert!(within_rate(&last, at(1_000), interval));
	}

	/// A portal that only offers DMA-BUF stops its stream when the first attempt cannot
	/// negotiate, so COSMIC has to start with the vendor's copy-based encoder; other
	/// desktops keep the zero-copy order that costs less CPU. The same poisoning is why
	/// the vendor mode goes first on every desktop, not just COSMIC.
	#[test]
	fn the_first_attempt_matches_the_gpu() {
		assert_eq!(Mode::order(Gpu::Va, true, false, false)[0], Mode::VaCopy);
		assert_eq!(
			Mode::order(Gpu::Nvidia, true, false, false)[0],
			Mode::NvidiaCopy
		);
		assert_eq!(Mode::order(Gpu::Other, true, false, false)[0], Mode::VaCopy);
		assert_eq!(Mode::order(Gpu::Va, false, false, false)[0], Mode::Va);
		assert_eq!(
			Mode::order(Gpu::Nvidia, false, false, false)[0],
			Mode::Nvidia
		);
		assert_eq!(Mode::order(Gpu::Other, false, false, false)[0], Mode::Va);
		for copy_first in [true, false] {
			for gpu in [Gpu::Va, Gpu::Nvidia, Gpu::Other] {
				let order = Mode::order(gpu, copy_first, false, false);
				assert_eq!(order[5], Mode::Software, "{gpu:?}");
				for mode in Mode::ALL {
					assert!(order.contains(&mode), "{mode:?} missing for {gpu:?}");
				}
			}
		}
	}

	#[test]
	fn av1_order_leads_when_wanted_and_h264_leads_after_failure() {
		let av1 = Mode::order(Gpu::Va, false, true, false);
		assert_eq!(&av1[..2], &[Mode::Av1Va, Mode::Av1VaCopy]);
		assert_eq!(&av1[2..], &Mode::order(Gpu::Va, false, false, false)[..6]);
		let av1_copy_first = Mode::order(Gpu::Va, true, true, false);
		assert_eq!(&av1_copy_first[..2], &[Mode::Av1VaCopy, Mode::Av1Va]);

		let failed = Mode::order(Gpu::Va, true, true, true);
		assert_eq!(&failed[..6], &Mode::order(Gpu::Va, true, false, false)[..6]);
	}

	/// The logged Hyprland format had no pixel aspect, and pipewiresrc's fixation of the
	/// downstream range produced 1/2147483647.
	#[test]
	fn portal_format_without_pixel_aspect_fixates_square_pixels() {
		gst::init().unwrap();
		let source = gst::ElementFactory::make("videotestsrc")
			.property("is-live", true)
			.build()
			.unwrap();
		let _capture = capture(source.clone(), false);
		let pad = source.static_pad("src").unwrap();
		let format =
			"video/x-raw,format=BGRA,width=2560,height=1440,framerate=0/1,max-framerate=120/1";
		let mut caps = gst::Caps::from_str(format)
			.unwrap()
			.intersect_with_mode(&pad.peer_query_caps(None), gst::CapsIntersectMode::First);
		caps.fixate();
		assert_eq!(
			caps.structure(0)
				.unwrap()
				.get::<gst::Fraction>("pixel-aspect-ratio")
				.unwrap(),
			gst::Fraction::new(1, 1)
		);
		let cropped = gst::Caps::from_str(&format!("{format},pixel-aspect-ratio=4/3")).unwrap();
		assert!(pad.peer_query_accept_caps(&cropped));
	}

	/// The software encoder reads every picture through `raw`, so a sending preset that
	/// `Settings::valid` accepts must also fit its frame bound.
	#[test]
	fn raw_accepts_every_sending_preset() {
		gst::init().unwrap();
		let sizes = [
			(854, 480),
			(1280, 720),
			(1920, 1080),
			(2560, 1440),
			(3840, 2160),
		];
		let mut checked = 0;
		for (width, height) in sizes {
			let settings = Settings {
				source: SourceId::Display(1),
				width,
				height,
				fps: 30,
				cursor: false,
				audio: false,
			};
			if !settings.valid() {
				continue;
			}
			let info = video::VideoInfo::builder(video::VideoFormat::Bgra, width, height)
				.build()
				.unwrap();
			let sample = gst::Sample::builder()
				.buffer(&gst::Buffer::with_size(info.size()).unwrap())
				.caps(&info.to_caps().unwrap())
				.build();
			let frame = raw(&sample).unwrap_or_else(|error| panic!("{width}x{height}: {error}"));
			assert_eq!((frame.width, frame.height), (width, height));
			checked += 1;
		}
		assert!(
			checked >= 4,
			"the preset list no longer matches Settings::valid"
		);
	}
}
