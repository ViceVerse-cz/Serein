//! Linux attachment decoding through GStreamer. `appsrc` pulls bounded byte ranges from the
//! caller's anonymous stream (never a URL), `decodebin` picks the installed codecs, and two
//! unsynchronised `appsink`s hand back NV12/I420 pictures and 48 kHz stereo float PCM on demand.
//! The same distributions that ship WebKitGTK for the login page also ship these plugins.
use super::{
	Color, INVALID, Info, Layout, MAX_BYTES, MAX_SECONDS, MISSING_DECODER, MISSING_HEVC, Matrix,
	Picture, ReadSeek, Sample, TOO_LONG, UNSUPPORTED, picture::pack_plane,
};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video::{self as gst_video, VideoFrameExt};
use std::{
	io::SeekFrom,
	sync::{
		Arc, Mutex,
		atomic::{AtomicBool, AtomicU64, Ordering},
	},
	task::Poll,
};

const CHUNK: usize = 64 * 1024;
const MAX_CHUNK: usize = 1024 * 1024;
const AUDIO_RATE: u32 = 48_000;
const AUDIO_CHANNELS: usize = 2;
const WAIT: gst::ClockTime = gst::ClockTime::from_seconds(20);
const SEEK_FAILED: &str = "This video cannot seek to that position.";

/// Bytes shared with the `appsrc` callbacks, which run on GStreamer's streaming threads.
struct Shared {
	source: Mutex<Box<dyn ReadSeek>>,
	position: AtomicU64,
	length: u64,
	failed: AtomicBool,
}

pub struct Decoder {
	pipeline: gst::Pipeline,
	video: gst_app::AppSink,
	audio: Option<gst_app::AppSink>,
	shared: Arc<Shared>,
	info: Info,
	video_done: bool,
	audio_done: bool,
	/// Presentation time of the last picture handed out; decoders may repeat a frame at EOS.
	last_video_pts: f64,
	/// Plane buffers of pictures the caller is done with: see [`Decoder::recycle`].
	spare: Vec<Vec<u8>>,
}

/// Returned plane buffers kept for the next pictures; more than the caller holds at once
/// would only be memory.
const MAX_SPARE: usize = 2;

impl Drop for Decoder {
	fn drop(&mut self) {
		let _ = self.pipeline.set_state(gst::State::Null);
	}
}

/// Stops a pipeline that `open` started but could not hand to a [`Decoder`]. Its streaming
/// threads would otherwise block on full queues forever, holding every buffered frame.
struct StopOnError(Option<gst::Pipeline>);
impl Drop for StopOnError {
	fn drop(&mut self) {
		if let Some(pipeline) = self.0.take() {
			let _ = pipeline.set_state(gst::State::Null);
		}
	}
}

impl Decoder {
	pub fn open(source: Box<dyn ReadSeek>) -> Result<Self, &'static str> {
		Self::open_until(
			source,
			std::time::Instant::now() + std::time::Duration::from_secs(WAIT.seconds()),
		)
	}

	/// Bounds startup readiness by the caller's decode deadline; failure stops the pipeline.
	pub fn open_until(
		mut source: Box<dyn ReadSeek>,
		deadline: std::time::Instant,
	) -> Result<Self, &'static str> {
		let length = source.seek(SeekFrom::End(0)).map_err(|_| INVALID)?;
		source.seek(SeekFrom::Start(0)).map_err(|_| INVALID)?;
		let mut header = [0_u8; 8];
		source.read_exact(&mut header).map_err(|_| INVALID)?;
		// Admit MPEG-4/QuickTime and WebM/Matroska, matching the Windows decoder.
		let mp4 = matches!(
			&header[4..],
			b"ftyp" | b"moov" | b"mdat" | b"free" | b"skip" | b"wide"
		);
		let ebml = header[..4] == [0x1a, 0x45, 0xdf, 0xa3];
		if length < 8 || (!mp4 && !ebml) {
			return Err(UNSUPPORTED);
		}
		gst::init().map_err(|_| UNSUPPORTED)?;
		let shared = Arc::new(Shared {
			source: Mutex::new(source),
			position: AtomicU64::new(0),
			length,
			failed: AtomicBool::new(false),
		});
		let pipeline = gst::Pipeline::new();
		let mut started = StopOnError(Some(pipeline.clone()));
		let appsrc = gst_app::AppSrc::builder().build();
		appsrc.set_stream_type(gst_app::AppStreamType::RandomAccess);
		appsrc.set_format(gst::Format::Bytes);
		appsrc.set_size(i64::try_from(length).map_err(|_| INVALID)?);
		appsrc.set_max_bytes((4 * MAX_CHUNK) as u64);
		appsrc.set_callbacks(
			gst_app::AppSrcCallbacks::builder()
				.need_data({
					let shared = shared.clone();
					move |src, hint| feed(src, &shared, hint)
				})
				.seek_data({
					let shared = shared.clone();
					move |_, offset| {
						if offset > shared.length {
							return false;
						}
						shared.position.store(offset, Ordering::Release);
						true
					}
				})
				.build(),
		);
		let decodebin = make("decodebin")?;
		skip_nvidia_decoders(&decodebin);
		pipeline
			.add_many([appsrc.upcast_ref::<gst::Element>(), &decodebin])
			.map_err(|_| UNSUPPORTED)?;
		appsrc.link(&decodebin).map_err(|_| UNSUPPORTED)?;

		let video = gst_app::AppSink::builder().build();
		video.set_caps(Some(&planar_caps()));
		video.set_sync(false);
		video.set_max_buffers(2);
		video.set_drop(false);
		let audio = gst_app::AppSink::builder().build();
		audio.set_caps(Some(
			&gst::Caps::builder("audio/x-raw")
				.field("format", "F32LE")
				.field("layout", "interleaved")
				.field("channels", AUDIO_CHANNELS as i32)
				.field("rate", AUDIO_RATE as i32)
				.build(),
		));
		audio.set_sync(false);
		audio.set_max_buffers(32);
		audio.set_drop(false);

		let has_video = Arc::new(AtomicBool::new(false));
		let has_audio = Arc::new(AtomicBool::new(false));
		decodebin.connect_pad_added({
			// Weak: the pipeline owns decodebin and this handler, so a strong clone would
			// keep every element alive after the decoder is dropped.
			let pipeline = pipeline.downgrade();
			let (video, audio) = (video.clone(), audio.clone());
			let (has_video, has_audio) = (has_video.clone(), has_audio.clone());
			move |_, pad| {
				let Some(pipeline) = pipeline.upgrade() else {
					return;
				};
				let Some(caps) = pad.current_caps() else {
					return;
				};
				let Some(name) = caps.structure(0).map(|s| s.name().to_string()) else {
					return;
				};
				let result = if name.starts_with("video/x-raw") {
					if has_video.swap(true, Ordering::AcqRel) {
						return;
					}
					link_branch(
						&pipeline,
						pad,
						&["videoflip", "videoscale", "videoconvert", "queue"],
						&[("videoflip", "video-direction", "auto")],
						video.upcast_ref(),
					)
				} else if name.starts_with("audio/x-raw") {
					if has_audio.swap(true, Ordering::AcqRel) {
						return;
					}
					link_branch(
						&pipeline,
						pad,
						&["queue", "audioconvert", "audioresample"],
						&[],
						audio.upcast_ref(),
					)
				} else {
					return;
				};
				if result.is_err() {
					let _ = pipeline.post_message(gst::message::Error::new(
						gst::CoreError::Negotiation,
						"Unlinkable stream",
					));
				}
			}
		});
		pipeline
			.set_state(gst::State::Paused)
			.map_err(|_| UNSUPPORTED)?;
		wait_ready(&pipeline, &shared, deadline)?;
		if !has_video.load(Ordering::Acquire) {
			return Err(UNSUPPORTED);
		}
		let remaining = deadline.saturating_duration_since(std::time::Instant::now());
		let preroll = video
			.try_pull_preroll(gst::ClockTime::from_nseconds(
				remaining.as_nanos().min(u64::MAX as u128) as u64,
			))
			.ok_or(INVALID)?;
		let (width, height) = frame_dimensions(&preroll)?;
		let duration = pipeline
			.query_duration::<gst::ClockTime>()
			.map(|d| d.nseconds() as f64 / 1e9)
			.ok_or(INVALID)?;
		if !duration.is_finite() || duration <= 0.0 {
			return Err(INVALID);
		}
		if duration > MAX_SECONDS {
			return Err(TOO_LONG);
		}
		let has_audio = has_audio.load(Ordering::Acquire);
		pipeline
			.set_state(gst::State::Playing)
			.map_err(|_| UNSUPPORTED)?;
		// From here the decoder's own `Drop` stops the pipeline.
		started.0 = None;
		Ok(Self {
			pipeline,
			video,
			audio: has_audio.then_some(audio),
			shared,
			info: Info {
				width,
				height,
				duration,
				sample_rate: if has_audio { AUDIO_RATE } else { 0 },
				channels: if has_audio { AUDIO_CHANNELS as u16 } else { 0 },
			},
			video_done: false,
			audio_done: !has_audio,
			last_video_pts: f64::NEG_INFINITY,
			spare: Vec::new(),
		})
	}

	pub fn info(&self) -> Info {
		self.info
	}

	pub fn seek(&mut self, seconds: f64) -> Result<(), &'static str> {
		if !seconds.is_finite() || seconds < 0.0 || seconds > self.info.duration {
			return Err(INVALID);
		}
		let position = gst::ClockTime::from_nseconds((seconds * 1e9) as u64);
		// Stale end-of-stream or completion notices from the previous run must not be
		// mistaken for the outcome of this seek.
		if let Some(bus) = self.pipeline.bus() {
			while bus
				.pop_filtered(&[gst::MessageType::AsyncDone, gst::MessageType::Eos])
				.is_some()
			{}
		}
		self.pipeline
			.seek_simple(gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE, position)
			.map_err(|_| SEEK_FAILED)?;
		wait_ready(
			&self.pipeline,
			&self.shared,
			std::time::Instant::now() + std::time::Duration::from_secs(WAIT.seconds()),
		)
		.map_err(|_| SEEK_FAILED)?;
		self.video_done = false;
		self.audio_done = self.audio.is_none();
		self.last_video_pts = f64::NEG_INFINITY;
		Ok(())
	}

	pub fn poll_video(&mut self) -> Result<Poll<Option<Sample>>, &'static str> {
		if self.video_done {
			return Ok(Poll::Ready(None));
		}
		let sample = match self.pull(&self.video)? {
			Poll::Pending => return Ok(Poll::Pending),
			Poll::Ready(None) => {
				self.video_done = true;
				return Ok(Poll::Ready(None));
			}
			Poll::Ready(Some(sample)) => sample,
		};
		let pts = stream_time(&sample)?;
		if pts <= self.last_video_pts {
			return Ok(Poll::Pending);
		}
		self.last_video_pts = pts;
		Ok(Poll::Ready(Some(Sample::Video {
			pts: self.last_video_pts,
			picture: picture_into(
				&sample,
				super::check_dimensions,
				self.spare.pop().unwrap_or_default(),
			)?,
		})))
	}

	/// Takes back a picture the caller has shown, so the next one is packed into its
	/// buffer. A fresh multi-megabyte buffer per frame is paged in by the kernel every
	/// time; a reused one is not.
	pub fn recycle(&mut self, picture: Picture) {
		if self.spare.len() < MAX_SPARE {
			self.spare.push(picture.data);
		}
	}

	pub fn poll_audio(&mut self) -> Result<Poll<Option<Sample>>, &'static str> {
		let Some(audio) = &self.audio else {
			return Ok(Poll::Ready(None));
		};
		if self.audio_done {
			return Ok(Poll::Ready(None));
		}
		let sample = match self.pull(audio)? {
			Poll::Pending => return Ok(Poll::Pending),
			Poll::Ready(None) => {
				self.audio_done = true;
				return Ok(Poll::Ready(None));
			}
			Poll::Ready(Some(sample)) => sample,
		};
		let pts = stream_time(&sample)?;
		let buffer = sample.buffer().ok_or(INVALID)?;
		let map = buffer.map_readable().map_err(|_| INVALID)?;
		let bytes = map.as_slice();
		let frame_bytes = AUDIO_CHANNELS * 4;
		if bytes.len() % frame_bytes != 0 || bytes.len() / frame_bytes > AUDIO_RATE as usize {
			return Err(INVALID);
		}
		let frames = bytes
			.chunks_exact(frame_bytes)
			.map(|frame| {
				[
					f32::from_le_bytes([frame[0], frame[1], frame[2], frame[3]]),
					f32::from_le_bytes([frame[4], frame[5], frame[6], frame[7]]),
				]
				.map(|x| {
					if x.is_finite() {
						x.clamp(-1.0, 1.0)
					} else {
						0.0
					}
				})
			})
			.collect();
		Ok(Poll::Ready(Some(Sample::Audio { pts, frames })))
	}

	/// A full sibling queue can stop demuxing this track. Return control to the worker so
	/// it can drain the other track, process cancellation, and apply its stall deadline.
	fn pull(&self, sink: &gst_app::AppSink) -> Result<Poll<Option<gst::Sample>>, &'static str> {
		if self.shared.failed.load(Ordering::Acquire) {
			return Err(INVALID);
		}
		check_bus(&self.pipeline)?;
		if let Some(sample) = sink.try_pull_sample(gst::ClockTime::ZERO) {
			return Ok(Poll::Ready(Some(sample)));
		}
		if sink.is_eos() {
			return Ok(Poll::Ready(None));
		}
		Ok(Poll::Pending)
	}
}

fn make(name: &str) -> Result<gst::Element, &'static str> {
	gst::ElementFactory::make(name)
		.build()
		.map_err(|_| UNSUPPORTED)
}

fn skips_decoder(factory: &gst::ElementFactory) -> bool {
	factory.has_type(gst::ElementFactoryType::DECODER)
		&& factory
			.plugin_name()
			.is_some_and(|plugin| plugin == "nvcodec")
}

/// Whether the registry holds a decoder `decodebin` would pick for `codec`. This is the one
/// place that decides which installed decoders count, so an allowlist can tighten it.
/// Codecs the probe cannot name are left for the pipeline to accept or refuse.
pub(super) fn has_decoder(codec: super::probe::VideoCodec) -> bool {
	use super::probe::VideoCodec;
	let media = match codec {
		VideoCodec::H264 => "video/x-h264",
		VideoCodec::Hevc => "video/x-h265",
		VideoCodec::Vp9 => "video/x-vp9",
		VideoCodec::Vp8 => "video/x-vp8",
		VideoCodec::Av1 => "video/x-av1",
		_ => return true,
	};
	if gst::init().is_err() {
		return false;
	}
	let caps = gst::Caps::builder(media).build();
	// decodebin considers decoders of marginal rank and above.
	gst::ElementFactory::factories_with_type(gst::ElementFactoryType::DECODER, gst::Rank::MARGINAL)
		.iter()
		.any(|factory| !skips_decoder(factory) && factory.can_sink_any_caps(&caps))
}

fn skip_nvidia_decoders(decodebin: &gst::Element) {
	let Some(results) = gst::glib::Type::from_name("GstAutoplugSelectResult")
		.and_then(gst::glib::EnumClass::with_type)
	else {
		return;
	};
	decodebin.connect("autoplug-select", false, move |args| {
		let skip = args
			.get(3)
			.and_then(|value| value.get::<gst::ElementFactory>().ok())
			.is_some_and(|factory| skips_decoder(&factory));
		results.to_value_by_nick(if skip { "skip" } else { "try" })
	});
}

/// Create, add and link a branch behind a freshly exposed decodebin pad.
fn link_branch(
	pipeline: &gst::Pipeline,
	pad: &gst::Pad,
	factories: &[&str],
	properties: &[(&str, &str, &str)],
	sink: &gst::Element,
) -> Result<(), &'static str> {
	let mut elements = Vec::with_capacity(factories.len() + 1);
	for factory in factories {
		let element = make(factory)?;
		for (target, name, value) in properties {
			if target == factory {
				element.set_property_from_str(name, value);
			}
		}
		if *factory == "videoscale" {
			bound_playback_scale(&element, sink)?;
		}
		if *factory == "queue" && factories.contains(&"videoscale") {
			// Raw video reaches this queue only after scaling. Bound both bytes and count.
			element.set_property("max-size-buffers", 2_u32);
			element.set_property("max-size-bytes", super::MAX_FRAME_BYTES as u32);
		}
		elements.push(element);
	}
	elements.push(sink.clone());
	pipeline
		.add_many(elements.iter())
		.map_err(|_| UNSUPPORTED)?;
	gst::Element::link_many(elements.iter()).map_err(|_| UNSUPPORTED)?;
	let first = elements.first().ok_or(INVALID)?;
	let sinkpad = first.static_pad("sink").ok_or(INVALID)?;
	pad.link(&sinkpad).map_err(|_| UNSUPPORTED)?;
	for element in &elements {
		element.sync_state_with_parent().map_err(|_| UNSUPPORTED)?;
	}
	Ok(())
}

/// Negotiate the oriented source into a bounded output before any application queue.
/// The probe runs before videoscale handles CAPS, so the downstream size is available
/// for negotiation, including later resolution/rotation changes.
fn bound_playback_scale(scale: &gst::Element, sink: &gst::Element) -> Result<(), &'static str> {
	let pad = scale.static_pad("sink").ok_or(INVALID)?;
	let sink = sink.clone();
	pad.add_probe(gst::PadProbeType::EVENT_DOWNSTREAM, move |_, probe| {
		let Some(gst::PadProbeData::Event(event)) = &probe.data else {
			return gst::PadProbeReturn::Ok;
		};
		let gst::EventView::Caps(event) = event.view() else {
			return gst::PadProbeReturn::Ok;
		};
		let fitted = gst_video::VideoInfo::from_caps(event.caps())
			.ok()
			.and_then(|info| super::playback_dimensions(info.width(), info.height()).ok());
		let Some((width, height)) = fitted else {
			let _ = sink.post_message(gst::message::Error::new(gst::StreamError::Format, INVALID));
			return gst::PadProbeReturn::Drop;
		};
		let mut caps = planar_caps();
		let structure = caps
			.make_mut()
			.structure_mut(0)
			.expect("one video structure");
		structure.set("width", width as i32);
		structure.set("height", height as i32);
		if sink.property::<Option<gst::Caps>>("caps").as_ref() != Some(&caps) {
			sink.set_property("caps", &caps);
		}
		gst::PadProbeReturn::Ok
	});
	Ok(())
}

/// Serve one bounded chunk at the current offset, or end the stream at EOF or on a failure.
fn feed(src: &gst_app::AppSrc, shared: &Shared, hint: u32) {
	let position = shared.position.load(Ordering::Acquire);
	if position >= shared.length || shared.failed.load(Ordering::Acquire) {
		let _ = src.end_of_stream();
		return;
	}
	// Pull-mode demuxers reject buffers larger than their request; serve exactly that much.
	let want = if hint == u32::MAX {
		CHUNK
	} else {
		(hint as usize).clamp(1, MAX_CHUNK)
	};
	let count = want.min((shared.length - position) as usize);
	let mut bytes = vec![0; count];
	let read = shared.source.lock().map_err(|_| ()).and_then(|mut source| {
		source
			.seek(SeekFrom::Start(position))
			.and_then(|_| source.read_exact(&mut bytes))
			.map_err(|_| ())
	});
	if read.is_err() {
		shared.failed.store(true, Ordering::Release);
		let _ = src.end_of_stream();
		return;
	}
	let mut buffer = gst::Buffer::from_mut_slice(bytes);
	if let Some(buffer) = buffer.get_mut() {
		buffer.set_offset(position);
		buffer.set_offset_end(position + count as u64);
	}
	shared
		.position
		.store(position + count as u64, Ordering::Release);
	let _ = src.push_buffer(buffer);
}

/// Block until the pipeline finished its pending (pre-roll or seek) state change.
fn wait_ready(
	pipeline: &gst::Pipeline,
	shared: &Shared,
	deadline: std::time::Instant,
) -> Result<(), &'static str> {
	let bus = pipeline.bus().ok_or(INVALID)?;
	loop {
		let remaining = deadline.saturating_duration_since(std::time::Instant::now());
		if remaining.is_zero() || shared.failed.load(Ordering::Acquire) {
			return Err(INVALID);
		}
		let Some(message) = bus.timed_pop_filtered(
			gst::ClockTime::from_nseconds(remaining.as_nanos().min(250_000_000) as u64),
			&[
				gst::MessageType::AsyncDone,
				gst::MessageType::Error,
				gst::MessageType::Eos,
				gst::MessageType::Element,
			],
		) else {
			continue;
		};
		match message.view() {
			gst::MessageView::AsyncDone(_) => return Ok(()),
			gst::MessageView::Error(_) => return Err(UNSUPPORTED),
			gst::MessageView::Eos(_) => return Err(INVALID),
			gst::MessageView::Element(element) => {
				if let Some(missing) = missing_video_decoder(element.structure()) {
					return Err(missing);
				}
			}
			_ => {}
		}
	}
}

/// decodebin reports a codec it cannot decode with a `missing-plugin` message, then waits
/// for that stream indefinitely. Without a video decoder the picture can never preroll, so
/// fail at once and name the codec. A missing audio decoder still plays without sound.
fn missing_video_decoder(structure: Option<&gst::StructureRef>) -> Option<&'static str> {
	let structure = structure.filter(|structure| structure.name() == "missing-plugin")?;
	if structure.get::<String>("type").ok()? != "decoder" {
		return None;
	}
	let caps = structure.get::<gst::Caps>("detail").ok()?;
	let codec = caps.structure(0)?.name();
	if !codec.starts_with("video/") {
		return None;
	}
	Some(if codec == "video/x-h265" {
		MISSING_HEVC
	} else {
		MISSING_DECODER
	})
}

fn check_bus(pipeline: &gst::Pipeline) -> Result<(), &'static str> {
	let bus = pipeline.bus().ok_or(INVALID)?;
	while let Some(message) = bus.pop_filtered(&[gst::MessageType::Error]) {
		if let gst::MessageView::Error(_) = message.view() {
			return Err(INVALID);
		}
	}
	Ok(())
}

fn frame_dimensions(sample: &gst::Sample) -> Result<(u32, u32), &'static str> {
	let caps = sample.caps().ok_or(INVALID)?;
	let info = gst_video::VideoInfo::from_caps(caps).map_err(|_| INVALID)?;
	if !matches!(
		info.format(),
		gst_video::VideoFormat::Nv12 | gst_video::VideoFormat::I420
	) {
		return Err(INVALID);
	}
	super::check_dimensions(info.width(), info.height())?;
	Ok((info.width(), info.height()))
}

/// Decoders' own 4:2:0 layouts, so `videoconvert` passes through and the renderer converts
/// colour on the GPU.
pub(super) fn planar_caps() -> gst::Caps {
	gst::Caps::builder("video/x-raw")
		.field("format", gst::List::new(["NV12", "I420"]))
		.build()
}

/// Copies one NV12 or I420 sample into a tightly packed [`Picture`] with its colorimetry.
#[cfg(test)]
pub(super) fn picture(
	sample: &gst::Sample,
	check_dimensions: fn(u32, u32) -> Result<(), &'static str>,
) -> Result<Picture, &'static str> {
	picture_into(sample, check_dimensions, Vec::new())
}

/// Copies one NV12 or I420 sample into `data`'s allocation; whatever it held is discarded.
pub(super) fn picture_into(
	sample: &gst::Sample,
	check_dimensions: fn(u32, u32) -> Result<(), &'static str>,
	mut data: Vec<u8>,
) -> Result<Picture, &'static str> {
	let caps = sample.caps().ok_or(INVALID)?;
	let info = gst_video::VideoInfo::from_caps(caps).map_err(|_| INVALID)?;
	let (width, height) = (info.width(), info.height());
	check_dimensions(width, height)?;
	let layout = match info.format() {
		gst_video::VideoFormat::Nv12 => Layout::Nv12,
		gst_video::VideoFormat::I420 => Layout::I420,
		_ => return Err(INVALID),
	};
	let colorimetry = info.colorimetry();
	let full_range = colorimetry.range() == gst_video::VideoColorRange::Range0_255;
	let matrix = match colorimetry.matrix() {
		gst_video::VideoColorMatrix::Bt709 => Some(Matrix::Bt709),
		gst_video::VideoColorMatrix::Bt601 | gst_video::VideoColorMatrix::Fcc => {
			Some(Matrix::Bt601)
		}
		gst_video::VideoColorMatrix::Bt2020 => Some(Matrix::Bt2020),
		gst_video::VideoColorMatrix::Smpte240m => Some(Matrix::Smpte240m),
		_ => None,
	};
	let color = match matrix {
		Some(matrix) => Color { matrix, full_range },
		None => Color::untagged(height, full_range),
	};
	let len = layout.len(width, height).ok_or(INVALID)?;
	if len > MAX_BYTES {
		return Err(INVALID);
	}
	let buffer = sample.buffer().ok_or(INVALID)?;
	let frame =
		gst_video::VideoFrameRef::from_buffer_ref_readable(buffer, &info).map_err(|_| INVALID)?;
	let (w, h) = (width as usize, height as usize);
	let (chroma_w, chroma_h) = (w.div_ceil(2), h.div_ceil(2));
	let planes: &[(usize, usize)] = match layout {
		Layout::Nv12 => &[(w, h), (chroma_w * 2, chroma_h)],
		_ => &[(w, h), (chroma_w, chroma_h), (chroma_w, chroma_h)],
	};
	data.clear();
	data.reserve_exact(len);
	for (plane, &(row_bytes, rows)) in planes.iter().enumerate() {
		let stride = frame
			.plane_stride()
			.get(plane)
			.and_then(|stride| usize::try_from(*stride).ok())
			.ok_or(INVALID)?;
		let source = frame.plane_data(plane as u32).map_err(|_| INVALID)?;
		pack_plane(&mut data, source, stride, row_bytes, rows).ok_or(INVALID)?;
	}
	let picture = Picture {
		width,
		height,
		layout,
		color,
		rotation: 0,
		data,
	};
	picture.is_valid().then_some(picture).ok_or(INVALID)
}

/// Buffer timestamps are segment-relative; convert them to positions in the attachment.
fn stream_time(sample: &gst::Sample) -> Result<f64, &'static str> {
	let buffer = sample.buffer().ok_or(INVALID)?;
	let pts = buffer.pts().ok_or(INVALID)?;
	let stream = sample
		.segment()
		.and_then(|segment| segment.downcast_ref::<gst::ClockTime>())
		.and_then(|segment| segment.to_stream_time(pts))
		.unwrap_or(pts);
	let seconds = stream.nseconds() as f64 / 1e9;
	if !(0.0..=MAX_SECONDS + 1.0).contains(&seconds) {
		return Err(INVALID);
	}
	Ok(seconds)
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::io::{Read, Seek};
	const FIXTURE: &[u8] = include_bytes!("../../../../apps/desktop/tests/fixtures/video.mov");

	fn wait_for_sample(
		decoder: &mut Decoder,
		poll: fn(&mut Decoder) -> Result<Poll<Option<Sample>>, &'static str>,
	) -> Option<Sample> {
		let started = std::time::Instant::now();
		loop {
			if let Poll::Ready(sample) = poll(decoder).unwrap() {
				return sample;
			}
			assert!(started.elapsed().as_secs() < 20, "sample timed out");
			std::thread::sleep(std::time::Duration::from_millis(1));
		}
	}

	/// Reads the fixture, optionally failing after `limit` bytes, and records its release.
	struct Tracked {
		inner: std::io::Cursor<&'static [u8]>,
		limit: Option<u64>,
		dropped: Arc<AtomicBool>,
	}
	impl Read for Tracked {
		fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
			if self
				.limit
				.is_some_and(|limit| self.inner.position() >= limit)
			{
				return Err(std::io::ErrorKind::BrokenPipe.into());
			}
			self.inner.read(buf)
		}
	}
	impl Seek for Tracked {
		fn seek(&mut self, position: SeekFrom) -> std::io::Result<u64> {
			self.inner.seek(position)
		}
	}
	impl Drop for Tracked {
		fn drop(&mut self) {
			self.dropped.store(true, Ordering::Release);
		}
	}
	fn tracked(limit: Option<u64>) -> (Box<dyn ReadSeek>, Arc<AtomicBool>) {
		let dropped = Arc::new(AtomicBool::new(false));
		let source = Tracked {
			inner: std::io::Cursor::new(FIXTURE),
			limit,
			dropped: dropped.clone(),
		};
		(Box::new(source), dropped)
	}

	#[test]
	fn uhd_samples_copy_planes_and_oversized_samples_stay_bounded() {
		gst::init().unwrap();
		let info = gst_video::VideoInfo::builder(gst_video::VideoFormat::I420, 3840, 2160)
			.build()
			.unwrap();
		let mut bytes = vec![128; info.size()];
		bytes[0] = 16;
		*bytes.last_mut().unwrap() = 240;
		let sample = gst::Sample::builder()
			.caps(&info.to_caps().unwrap())
			.buffer(&gst::Buffer::from_slice(bytes))
			.build();
		// Inline playback shares the live 4K bound.
		assert!(picture(&sample, super::super::check_dimensions).is_ok());
		let decoded = picture(&sample, super::super::check_live_dimensions).unwrap();
		assert_eq!((decoded.width, decoded.height), (3840, 2160));
		assert!(decoded.is_valid());
		assert_eq!(decoded.data[0], 16);
		assert_eq!(decoded.data.last(), Some(&240));
		// No buffer is needed to reject these: check dimensions before mapping/allocating.
		for (width, height) in [(3841, 1), (3840, 2161), (3840, 3840)] {
			let caps = gst_video::VideoInfo::builder(gst_video::VideoFormat::I420, width, height)
				.build()
				.unwrap()
				.to_caps()
				.unwrap();
			let sample = gst::Sample::builder().caps(&caps).build();
			assert_eq!(
				picture(&sample, super::super::check_live_dimensions),
				Err("Live playback supports videos up to 4K (3840×2160).")
			);
			assert_eq!(
				picture(&sample, super::super::check_dimensions),
				Err(super::super::TOO_LARGE)
			);
		}
	}

	#[test]
	fn missing_video_decoders_are_named_and_audio_ones_ignored() {
		gst::init().unwrap();
		let missing = |kind: &str, caps: &str| {
			gst::Structure::builder("missing-plugin")
				.field("type", kind)
				.field("detail", gst::Caps::builder(caps).build())
				.build()
		};
		let hevc = missing("decoder", "video/x-h265");
		assert_eq!(missing_video_decoder(Some(&hevc)), Some(MISSING_HEVC));
		let vp9 = missing("decoder", "video/x-vp9");
		assert_eq!(missing_video_decoder(Some(&vp9)), Some(MISSING_DECODER));
		for ignored in [
			missing("decoder", "audio/x-opus"),
			missing("encoder", "video/x-h265"),
		] {
			assert_eq!(missing_video_decoder(Some(&ignored)), None);
		}
		let other = gst::Structure::builder("progress").build();
		assert_eq!(missing_video_decoder(Some(&other)), None);
		assert_eq!(missing_video_decoder(None), None);
	}

	#[test]
	fn failed_and_finished_pipelines_release_their_source() {
		// The source is owned by appsrc callbacks, so it is freed only once the pipeline
		// has stopped and nothing keeps its elements alive.
		let (source, dropped) = tracked(Some(FIXTURE.len() as u64 / 3));
		assert!(Decoder::open(source).is_err());
		assert!(
			dropped.load(Ordering::Acquire),
			"failed open leaked its pipeline"
		);
		let (source, dropped) = tracked(None);
		let mut decoder = Decoder::open(source).unwrap();
		assert!(wait_for_sample(&mut decoder, Decoder::poll_video).is_some());
		drop(decoder);
		assert!(
			dropped.load(Ordering::Acquire),
			"dropped decoder leaked its pipeline"
		);
	}

	#[test]
	fn attachments_decode_without_nvidia_hardware_decoders() {
		gst::init().unwrap();
		if let Some(factory) = gst::ElementFactory::find("nvh264dec") {
			assert!(skips_decoder(&factory));
		}
		let mut decoder = Decoder::open(Box::new(std::io::Cursor::new(FIXTURE))).unwrap();
		let started = std::time::Instant::now();
		while !matches!(decoder.poll_video().unwrap(), Poll::Ready(Some(_))) {
			assert!(started.elapsed().as_secs() < 20, "no H.264 picture decoded");
			std::thread::sleep(std::time::Duration::from_millis(1));
		}
		let mut decoders = Vec::new();
		let mut elements = decoder.pipeline.iterate_recurse();
		while let Ok(Some(element)) = elements.next() {
			if let Some(factory) = element.factory()
				&& factory.has_type(gst::ElementFactoryType::DECODER)
			{
				decoders.push(factory.name().to_string());
			}
		}
		assert!(!decoders.is_empty());
		assert!(
			decoders.iter().all(|name| !name.starts_with("nv")),
			"{decoders:?}"
		);
	}

	#[test]
	fn native_mov_decodes_audio_video_and_seeks() {
		let mut decoder = Decoder::open(Box::new(std::io::Cursor::new(FIXTURE))).unwrap();
		let info = decoder.info();
		assert_eq!(
			(info.width, info.height, info.sample_rate, info.channels),
			(320, 180, 48_000, 2)
		);
		assert!((2.9..3.1).contains(&info.duration));
		let (mut videos, mut audio_frames, mut last_pts) = (0, 0, -1.0);
		let started = std::time::Instant::now();
		while !decoder.video_done || !decoder.audio_done {
			assert!(started.elapsed().as_secs() < 20, "asymmetric drain stalled");
			let mut samples = Vec::new();
			// Fill audio eagerly, as the player does. Blocking here deadlocks when the
			// bounded video branch fills, or at video EOF before audio has drained.
			for _ in 0..16 {
				match decoder.poll_audio().unwrap() {
					Poll::Ready(Some(sample)) => samples.push(sample),
					Poll::Ready(None) | Poll::Pending => break,
				}
			}
			if let Poll::Ready(Some(sample)) = decoder.poll_video().unwrap() {
				samples.push(sample);
			}
			if samples.is_empty() {
				std::thread::sleep(std::time::Duration::from_millis(1));
			}
			for sample in samples {
				match sample {
					Sample::Video { pts, picture } => {
						assert_eq!((picture.width, picture.height), (320, 180));
						assert!(picture.is_valid());
						let (_, _, rgba) = picture.to_rgba().unwrap();
						assert!(rgba.windows(4).any(|pixel| pixel[0] != pixel[1]));
						assert!(pts > last_pts, "{pts} after {last_pts}");
						last_pts = pts;
						videos += 1;
					}
					Sample::Audio { frames, .. } => {
						assert!(frames.iter().flatten().all(|sample| sample.is_finite()));
						audio_frames += frames.len();
					}
				}
			}
		}
		// GStreamer trims the last B-frames of this edit-listed fixture; all output stays ordered.
		assert!((66..=72).contains(&videos), "{videos}");
		assert!(audio_frames >= 140_000, "{audio_frames}");
		assert!(wait_for_sample(&mut decoder, Decoder::poll_video).is_none());
		assert!(wait_for_sample(&mut decoder, Decoder::poll_audio).is_none());
		decoder.seek(1.0).unwrap();
		let Some(Sample::Video { pts, .. }) = wait_for_sample(&mut decoder, Decoder::poll_video)
		else {
			panic!("no frame after seek");
		};
		assert!((0.9..1.2).contains(&pts), "{pts}");
		assert!(decoder.seek(f64::NAN).is_err());
		let silent = include_bytes!("../../../../apps/desktop/tests/fixtures/video-silent.mov");
		let mut decoder = Decoder::open(Box::new(std::io::Cursor::new(silent.as_slice()))).unwrap();
		assert_eq!(decoder.info().sample_rate, 0);
		assert!(wait_for_sample(&mut decoder, Decoder::poll_audio).is_none());
		assert!(wait_for_sample(&mut decoder, Decoder::poll_video).is_some());
		assert!(Decoder::open(Box::new(std::io::Cursor::new(vec![0_u8; 64]))).is_err());
	}
	#[test]
	fn encoded_attachment_larger_than_the_texture_edge_decodes_to_a_bounded_picture() {
		let bytes = include_bytes!("../../../../apps/desktop/tests/fixtures/video-wide.mov");
		let mut decoder = Decoder::open(Box::new(std::io::Cursor::new(bytes.as_slice()))).unwrap();
		assert_eq!((decoder.info().width, decoder.info().height), (3840, 60));
		let Sample::Video { picture, .. } =
			wait_for_sample(&mut decoder, Decoder::poll_video).unwrap()
		else {
			panic!("missing video picture");
		};
		assert_eq!((picture.width, picture.height), (3840, 60));
		assert!(picture.is_valid());
	}

	#[test]
	fn oversized_rotated_sources_are_scaled_before_reaching_the_frame_queue() {
		gst::init().unwrap();
		let pipeline = gst::Pipeline::new();
		let _stop = StopOnError(Some(pipeline.clone()));
		let source = make("videotestsrc").unwrap();
		source.set_property("num-buffers", 1_i32);
		let filter = make("capsfilter").unwrap();
		let input = gst_video::VideoInfo::builder(gst_video::VideoFormat::I420, 4160, 2080)
			.build()
			.unwrap();
		filter.set_property("caps", input.to_caps().unwrap());
		pipeline.add_many([&source, &filter]).unwrap();
		source.link(&filter).unwrap();
		let sink = gst_app::AppSink::builder()
			.sync(false)
			.max_buffers(1)
			.build();
		sink.set_caps(Some(&planar_caps()));
		link_branch(
			&pipeline,
			&filter.static_pad("src").unwrap(),
			&["videoflip", "videoscale", "videoconvert", "queue"],
			&[("videoflip", "video-direction", "90r")],
			sink.upcast_ref(),
		)
		.unwrap();
		pipeline.set_state(gst::State::Playing).unwrap();
		let sample = sink
			.try_pull_sample(gst::ClockTime::from_seconds(10))
			.unwrap();
		let decoded = picture(&sample, super::super::check_dimensions).unwrap();
		assert_eq!((decoded.width, decoded.height), (1920, 3840));
		assert!(decoded.is_valid());
	}

	#[test]
	fn webm_attachment_decodes_and_seeks() {
		let bytes = include_bytes!("../../../../apps/desktop/tests/fixtures/video.webm");
		let mut decoder = Decoder::open(Box::new(std::io::Cursor::new(bytes.as_slice()))).unwrap();
		assert_eq!((decoder.info().width, decoder.info().height), (320, 180));
		let Some(Sample::Video { picture, .. }) =
			wait_for_sample(&mut decoder, Decoder::poll_video)
		else {
			panic!("no frame");
		};
		assert!(picture.is_valid());
		decoder.seek(1.0).unwrap();
		let Some(Sample::Video { pts, .. }) = wait_for_sample(&mut decoder, Decoder::poll_video)
		else {
			panic!("no frame after seek");
		};
		assert!((0.9..1.2).contains(&pts), "{pts}");
	}
}
