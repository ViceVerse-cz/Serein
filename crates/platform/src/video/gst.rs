//! Linux attachment decoding through GStreamer, the system lane. `appsrc` pulls bounded byte
//! ranges from the caller's anonymous stream (never a URL), `decodebin` plugs elements from a
//! fixed allowlist ([`allowed`]) with hardware decoders first, and two unsynchronised
//! `appsink`s hand back NV12/I420 pictures and 48 kHz stereo float PCM on demand.
//!
//! The allowlist is applied to each attachment pipeline through decodebin's `autoplug-select`
//! and `autoplug-sort` signals. The registry and its ranks are left alone, so live streams,
//! camera video and WebKit keep whatever GStreamer would pick for them.
use super::{
	Color, INVALID, Info, Layout, MAX_BYTES, MAX_SECONDS, MISSING_DECODER, MISSING_HEVC, Matrix,
	Picture, ReadSeek, Sample, TOO_LONG, UNSUPPORTED,
	picture::pack_plane,
	probe::{Container, Probe, VideoCodec},
	route::{LINUX_MATROSKA_DEMUXER, LINUX_MP4_DEMUXER},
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
/// The only installed decoder for the video track is one attachment playback does not use.
pub const REFUSED: &str = "This video's codec is only decodable by a GStreamer plugin that Serein doesn't use for inline playback. Download the video to play it in another app.";

/// An installed hardware decoder plugged and failed, and no software decoder stands under it.
pub const HARDWARE_FAILED: &str = "This system's hardware video decoder could not play this video, and GStreamer has no software decoder for its codec. Install gstreamer1.0-libav (gstreamer1-plugin-libav on Fedora, gst-libav on Arch) to play it here.";

/// The report for a software-only second attempt. "No decoder is installed" would be wrong
/// there: one is, and it failed.
fn without_hardware(error: &'static str) -> &'static str {
	match error {
		MISSING_DECODER | MISSING_HEVC => HARDWARE_FAILED,
		error => error,
	}
}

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
		log_inventory();
		let shared = Arc::new(Shared {
			source: Mutex::new(source),
			position: AtomicU64::new(0),
			length,
			failed: AtomicBool::new(false),
		});
		let plugging = Arc::new(Plugging::new(true));
		match Self::start(shared.clone(), deadline, plugging.clone()) {
			// A hardware decoder that plugs and then fails must not take the software
			// decoders ranked under it down with it: open once more without hardware.
			Err(UNSUPPORTED | INVALID)
				if plugging.tried_hardware.load(Ordering::Acquire)
					&& !shared.failed.load(Ordering::Acquire)
					&& std::time::Instant::now() < deadline =>
			{
				shared.position.store(0, Ordering::Release);
				Self::start(shared, deadline, Arc::new(Plugging::new(false)))
					.map_err(without_hardware)
			}
			result => result,
		}
	}

	fn start(
		shared: Arc<Shared>,
		deadline: std::time::Instant,
		plugging: Arc<Plugging>,
	) -> Result<Self, &'static str> {
		let length = shared.length;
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
		restrict_to_allowlist(&decodebin, &plugging);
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
					let orient = [("videoflip", "video-direction", "auto")];
					// A VA decoder leaves its pictures in VA memory: scale them there and
					// download only the bounded result. Anything else, or a system without
					// a working `vapostproc`, scales in software.
					let on_va = caps
						.features(0)
						.is_some_and(|features| features.contains(VA_MEMORY));
					if on_va
						&& link_branch(&pipeline, pad, VA_BRANCH, &orient, video.upcast_ref())
							.is_ok()
					{
						Ok(())
					} else {
						link_branch(&pipeline, pad, SOFTWARE_BRANCH, &orient, video.upcast_ref())
					}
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
		wait_ready(&pipeline, &shared, deadline, &plugging)?;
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
			&Plugging::new(false),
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

/// What attachment playback lets `decodebin` plug.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Allowed {
	/// Demuxers and parsers.
	Plumbing,
	/// A decoder running on the GPU or a codec chip; tried before software.
	Hardware,
	/// A software video or audio decoder.
	Software,
}

/// The two containers attachments are admitted in, and the parsers their tracks need.
/// decodebin's own `typefind` is created directly and never passes through the allowlist.
const PLUMBING: &[&str] = &[
	"qtdemux",
	"matroskademux",
	"h264parse",
	"h265parse",
	"av1parse",
	"vp9parse",
	"mpeg4videoparse",
	"aacparse",
	"opusparse",
	"vorbisparse",
	"flacparse",
	"mpegaudioparse",
	"ac3parse",
];

/// Software decoders: the reference VP8/VP9/AV1 decoders, OpenH264, and from libav only
/// the codecs the owned lane does not cover on Linux (H.264 beyond 8-bit 4:2:0 included).
const SOFTWARE_VIDEO: &[&str] = &[
	"vp8dec",
	"vp9dec",
	"dav1ddec",
	"av1dec",
	"openh264dec",
	"avdec_h264",
	"avdec_h265",
	"avdec_hevc",
	"avdec_vp8",
	"avdec_vp9",
	"avdec_mpeg4",
	"avdec_prores",
];

const SOFTWARE_AUDIO: &[&str] = &[
	"avdec_aac",
	"faad",
	"fdkaacdec",
	"opusdec",
	"vorbisdec",
	"flacdec",
	"mpg123audiodec",
	"avdec_mp3",
	"avdec_alac",
	"avdec_ac3",
	"avdec_eac3",
];

/// Plugins whose video decoders are hardware: VA (`va*dec`), the legacy `vaapi*dec`, and
/// V4L2 stateful (`v4l2*dec`) and stateless (`v4l2sl*dec`) decoders. Matching the plugin
/// also covers the per-device names VA registers on machines with two GPUs.
///
/// NVIDIA's `nvcodec` is deliberately absent. Its decoders outrank `avdec_h264`, and several
/// inline videos starting together hung the NVIDIA driver and froze the X11 desktop on a
/// GTX 750 Ti (driver 580).
const HARDWARE_PLUGINS: &[&str] = &["va", "vaapi", "video4linux2", "v4l2codecs"];

const HARDWARE_CODECS: &[&str] = &[
	"video/x-h264",
	"video/x-h265",
	"video/x-vp9",
	"video/x-vp8",
	"video/x-av1",
];

/// The allowlist. `None` is refused: decodebin skips the element for attachments.
fn allowed(factory: &gst::ElementFactory) -> Option<Allowed> {
	let name = factory.name();
	let name = name.as_str();
	if PLUMBING.contains(&name) {
		return Some(Allowed::Plumbing);
	}
	if SOFTWARE_VIDEO.contains(&name) || SOFTWARE_AUDIO.contains(&name) {
		return Some(Allowed::Software);
	}
	// Wrapper bins (`vaapidecodebin`, `vavp9alphadecodebin`) build their own children,
	// which decodebin never offers to the allowlist; the decoders inside are registered
	// on their own.
	let hardware = factory.has_type(gst::ElementFactoryType::DECODER)
		&& !name.ends_with("bin")
		&& factory
			.plugin_name()
			.is_some_and(|plugin| HARDWARE_PLUGINS.contains(&plugin.as_str()))
		&& HARDWARE_CODECS
			.iter()
			.any(|codec| factory.can_sink_any_caps(&gst::Caps::builder(*codec).build()));
	hardware.then_some(Allowed::Hardware)
}

/// The compressed caps a decoder must accept for the probed track; `None` when the probe
/// could not name the codec. H.264 and HEVC carry the profile where it narrows the choice:
/// OpenH264 and most GPUs decode 8-bit 4:2:0 H.264 only, and their templates say so.
fn track_caps(probe: &Probe) -> Option<gst::Caps> {
	let caps = |media: &str, profile: Option<&str>| {
		let mut caps = gst::Caps::builder(media);
		if let Some(profile) = profile {
			caps = caps.field("profile", profile);
		}
		caps.build()
	};
	Some(match probe.video {
		VideoCodec::H264 => caps(
			"video/x-h264",
			match probe.profile {
				110 => Some("high-10"),
				122 => Some("high-4:2:2"),
				244 => Some("high-4:4:4"),
				_ => None,
			},
		),
		VideoCodec::Hevc => caps(
			"video/x-h265",
			match probe.profile {
				1 => Some("main"),
				2 => Some("main-10"),
				_ => None,
			},
		),
		VideoCodec::Vp9 => caps("video/x-vp9", None),
		VideoCodec::Vp8 => caps("video/x-vp8", None),
		VideoCodec::Av1 => caps("video/x-av1", None),
		VideoCodec::ProRes => caps("video/x-prores", None),
		VideoCodec::Mpeg4Part2 => gst::Caps::builder("video/mpeg")
			.field("mpegversion", 4_i32)
			.field("systemstream", false)
			.build(),
		VideoCodec::Other => return None,
	})
}

/// decodebin considers elements of marginal rank and above.
fn decoders() -> gst::glib::List<gst::ElementFactory> {
	gst::ElementFactory::factories_with_type(gst::ElementFactoryType::DECODER, gst::Rank::MARGINAL)
}

/// Whether an attachment pipeline would find a decoder for the probed video track: an
/// allowlisted one in the registry that accepts the track's caps. Routing asks this, so it
/// never sends the system lane a file the allowlist would refuse. A track the probe could
/// not name is left for the pipeline to accept or refuse.
pub(super) fn has_decoder(probe: &Probe) -> bool {
	if probe.video == VideoCodec::Other {
		return true;
	}
	// Caps cannot be built before GStreamer is initialised.
	if gst::init().is_err() {
		return false;
	}
	track_caps(probe).is_some_and(|caps| {
		decoders().iter().any(|factory| {
			matches!(
				allowed(factory),
				Some(Allowed::Hardware | Allowed::Software)
			) && factory.can_sink_any_caps(&caps)
		})
	})
}

/// Whether a GPU or codec chip on this machine decodes the probed track.
#[cfg(test)]
pub(super) fn has_hardware_decoder(probe: &Probe) -> bool {
	gst::init().is_ok()
		&& track_caps(probe).is_some_and(|caps| {
			decoders().iter().any(|factory| {
				allowed(factory) == Some(Allowed::Hardware) && factory.can_sink_any_caps(&caps)
			})
		})
}

fn demuxer(container: Container) -> Option<&'static str> {
	match container {
		Container::Mp4 | Container::QuickTime => Some("qtdemux"),
		Container::WebM | Container::Matroska => Some("matroskademux"),
		_ => None,
	}
}

/// Whether GStreamer has the allowlisted demuxer for `container`.
pub(super) fn has_demuxer(container: Container) -> bool {
	gst::init().is_ok()
		&& demuxer(container)
			.and_then(gst::ElementFactory::find)
			.is_some_and(|factory| factory.rank() >= gst::Rank::MARGINAL)
}

/// One line per process for bug reports: what this system's GStreamer offers attachments.
fn log_inventory() {
	static ONCE: std::sync::Once = std::sync::Once::new();
	ONCE.call_once(|| {
		let (mut hardware, mut software, mut refused) = (Vec::new(), Vec::new(), 0_usize);
		for factory in decoders().iter() {
			if !factory.has_type(gst::ElementFactoryType::MEDIA_VIDEO) {
				continue;
			}
			match allowed(factory) {
				Some(Allowed::Hardware) if hardware.len() < 16 => hardware.push(factory.name()),
				Some(Allowed::Software) if software.len() < 16 => software.push(factory.name()),
				Some(_) => {}
				None => refused += 1,
			}
		}
		let list = |names: &[gst::glib::GString]| {
			if names.is_empty() {
				"none".to_owned()
			} else {
				names.join(" ")
			}
		};
		eprintln!(
			"video: GStreamer attachment playback: MP4 demuxer {}, WebM demuxer {}; hardware decoders (tried first): {}; software decoders: {}; {refused} other video decoders refused by the allowlist. H.264 and AV1 without a decoder here play on the owned lane.",
			if has_demuxer(Container::Mp4) { "yes" } else { "no" },
			if has_demuxer(Container::WebM) { "yes" } else { "no" },
			list(&hardware),
			list(&software),
		);
	});
}

/// Logs each refused element once per process, for at most [`MAX_REFUSALS_LOGGED`] elements.
fn log_refusal(factory: &gst::ElementFactory) {
	const MAX_REFUSALS_LOGGED: usize = 32;
	static LOGGED: Mutex<Vec<String>> = Mutex::new(Vec::new());
	let name = factory.name();
	let Ok(mut logged) = LOGGED.lock() else {
		return;
	};
	if logged.len() < MAX_REFUSALS_LOGGED && !logged.iter().any(|seen| seen == name.as_str()) {
		logged.push(name.to_string());
		eprintln!("video: refused GStreamer element {name}, outside the Linux playback allowlist");
	}
}

/// What one pipeline's allowlist callbacks saw, read back when the pipeline fails.
struct Plugging {
	/// Cleared for the second attempt after a hardware decoder failed.
	hardware: bool,
	tried_hardware: AtomicBool,
	/// An installed element that could have handled a video stream was refused.
	refused_video: AtomicBool,
}

impl Plugging {
	fn new(hardware: bool) -> Self {
		Self {
			hardware,
			tried_hardware: AtomicBool::new(false),
			refused_video: AtomicBool::new(false),
		}
	}
}

/// Limits what this decodebin plugs to the allowlist and puts hardware decoders first.
fn restrict_to_allowlist(decodebin: &gst::Element, plugging: &Arc<Plugging>) {
	let Some(results) = gst::glib::Type::from_name("GstAutoplugSelectResult")
		.and_then(gst::glib::EnumClass::with_type)
	else {
		return;
	};
	let state = plugging.clone();
	decodebin.connect("autoplug-select", false, move |args| {
		let factory = args
			.get(3)
			.and_then(|value| value.get::<gst::ElementFactory>().ok());
		let plug = match factory.as_ref().and_then(allowed) {
			Some(Allowed::Hardware) if state.hardware => {
				state.tried_hardware.store(true, Ordering::Release);
				true
			}
			Some(Allowed::Hardware) => false,
			Some(Allowed::Plumbing | Allowed::Software) => true,
			None => {
				let video = args
					.get(2)
					.and_then(|value| value.get::<gst::Caps>().ok())
					.is_some_and(|caps| {
						caps.structure(0).is_some_and(|structure| {
							structure.name().starts_with("video/")
								|| structure.name().starts_with("image/")
						})
					});
				if video {
					state.refused_video.store(true, Ordering::Release);
				}
				if let Some(factory) = &factory {
					log_refusal(factory);
				}
				false
			}
		};
		results.to_value_by_nick(if plug { "try" } else { "skip" })
	});
	decodebin.connect("autoplug-sort", false, |args| {
		// The signal must return an array: decodebin's own order when nothing moves.
		let factories = args
			.get(3)
			.and_then(|value| value.get::<gst::glib::ValueArray>().ok());
		let sorted = factories.as_ref().and_then(hardware_first).or(factories);
		Some(sorted.to_value())
	});
}

/// decodebin's rank-ordered candidates with the hardware decoders moved ahead of the other
/// decoders. `None` keeps decodebin's order.
fn hardware_first(factories: &gst::glib::ValueArray) -> Option<gst::glib::ValueArray> {
	let kinds: Vec<Option<bool>> = factories
		.iter()
		.map(|value| {
			let factory = value.get::<gst::ElementFactory>().ok()?;
			factory
				.has_type(gst::ElementFactoryType::DECODER)
				.then(|| allowed(&factory) == Some(Allowed::Hardware))
		})
		.collect();
	let order = hardware_first_order(&kinds)?;
	let sorted: Option<Vec<&gst::glib::Value>> = order
		.into_iter()
		.map(|index| factories.get(index))
		.collect();
	Some(gst::glib::ValueArray::new(sorted?))
}

/// The order to try candidates in, as indices: each is `Some(is_hardware)` for a decoder
/// and `None` for a demuxer or parser. Hardware decoders move into the earliest decoder
/// places, keeping their relative order; demuxers and parsers keep their places. `None`
/// when the order already holds.
fn hardware_first_order(kinds: &[Option<bool>]) -> Option<Vec<usize>> {
	let decoders = |hardware| {
		kinds
			.iter()
			.enumerate()
			.filter(move |(_, kind)| **kind == Some(hardware))
			.map(|(index, _)| index)
	};
	let mut ordered = decoders(true).chain(decoders(false));
	let order: Vec<usize> = kinds
		.iter()
		.enumerate()
		.map(|(index, kind)| match kind {
			Some(_) => ordered.next().unwrap_or(index),
			None => index,
		})
		.collect();
	(!order.is_sorted()).then_some(order)
}

const VA_MEMORY: &str = "memory:VAMemory";
/// `videoflip` applies the container's rotation before `videoscale` bounds the picture.
const SOFTWARE_BRANCH: &[&str] = &["videoflip", "videoscale", "videoconvert", "queue"];
/// `vapostproc` scales on the GPU to the size the `capsfilter` asks for and downloads the
/// result; rotation then runs on the already bounded picture.
const VA_BRANCH: &[&str] = &[
	"vapostproc",
	"capsfilter",
	"videoflip",
	"videoconvert",
	"queue",
];

/// Create, add and link a branch behind a freshly exposed decodebin pad. A branch that
/// cannot be built or linked is taken out of the pipeline again.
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
		if *factory == "queue" && factories.contains(&"videoconvert") {
			// Raw video reaches this queue only after scaling. Bound both bytes and count.
			element.set_property("max-size-buffers", 2_u32);
			element.set_property("max-size-bytes", super::MAX_FRAME_BYTES as u32);
		}
		elements.push(element);
	}
	elements.push(sink.clone());
	for (index, factory) in factories.iter().enumerate() {
		match *factory {
			// The oriented size is known here, so the sink itself asks for the bound.
			"videoscale" => bound_playback_scale(&elements[index], sink)?,
			// Rotation follows, so the filter right behind the scaler asks for it.
			"vapostproc" => bound_playback_scale(&elements[index], &elements[index + 1])?,
			_ => {}
		}
	}
	let linked = pipeline
		.add_many(elements.iter())
		.map_err(|_| UNSUPPORTED)
		.and_then(|()| gst::Element::link_many(elements.iter()).map_err(|_| UNSUPPORTED))
		.and_then(|()| {
			let sinkpad = elements[0].static_pad("sink").ok_or(INVALID)?;
			pad.link(&sinkpad).map_err(|_| UNSUPPORTED)?;
			for element in &elements {
				element.sync_state_with_parent().map_err(|_| UNSUPPORTED)?;
			}
			Ok(())
		});
	if linked.is_err() {
		if let Some(peer) = pad.peer() {
			let _ = pad.unlink(&peer);
		}
		for element in &elements[..factories.len()] {
			let _ = element.set_state(gst::State::Null);
			let _ = pipeline.remove(element);
		}
		elements[factories.len() - 1].unlink(sink);
		let _ = pipeline.remove(sink);
	}
	linked
}

/// Negotiate the source into a bounded output before any application queue: `target` (the
/// sink, or a `capsfilter`) is told the fitted size for whatever reaches `scale`. The probe
/// runs before the scaler handles CAPS, so the downstream size is available for
/// negotiation, including later resolution/rotation changes. Fitting is symmetric, so
/// bounding before rotation gives the same picture as bounding after it.
fn bound_playback_scale(scale: &gst::Element, target: &gst::Element) -> Result<(), &'static str> {
	let pad = scale.static_pad("sink").ok_or(INVALID)?;
	let sink = target.clone();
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
	plugging: &Plugging,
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
				let refused = plugging.refused_video.load(Ordering::Acquire);
				if let Some(missing) = missing_video_plugin(element.structure(), refused) {
					return Err(missing);
				}
			}
			_ => {}
		}
	}
}

/// decodebin reports a stream nothing may handle with a `missing-plugin` message, then
/// waits for that stream indefinitely. Without a demuxer or a video decoder the picture can
/// never preroll, so fail at once and name what is missing; `refused` says an installed
/// element was turned down by the allowlist. A missing audio decoder still plays without
/// sound.
fn missing_video_plugin(
	structure: Option<&gst::StructureRef>,
	refused: bool,
) -> Option<&'static str> {
	let structure = structure.filter(|structure| structure.name() == "missing-plugin")?;
	if structure.get::<String>("type").ok()? != "decoder" {
		return None;
	}
	let caps = structure.get::<gst::Caps>("detail").ok()?;
	let media = caps.structure(0)?.name();
	Some(match media.as_str() {
		"video/quicktime" => LINUX_MP4_DEMUXER,
		"video/x-matroska" | "video/webm" | "audio/x-matroska" | "audio/webm" => {
			LINUX_MATROSKA_DEMUXER
		}
		"video/x-h265" => MISSING_HEVC,
		_ if !media.starts_with("video/") && !media.starts_with("image/") => return None,
		_ if refused => REFUSED,
		_ => MISSING_DECODER,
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
	const VP9: &[u8] =
		include_bytes!("../../../../apps/desktop/tests/fixtures/video-vp9-opus.webm");

	fn probed(bytes: &'static [u8]) -> Probe {
		let mut source = std::io::Cursor::new(bytes);
		crate::video::probe::probe(&mut source, bytes.len() as u64).unwrap()
	}

	/// The H.264 fixture needs a GStreamer H.264 decoder, which the required plugin sets
	/// (Base and Good) do not include; such systems play it on the owned lane instead.
	fn decodes_h264() -> bool {
		has_decoder(&probed(FIXTURE))
	}

	/// The factory names of everything decodebin plugged into `decoder`'s pipeline.
	fn plugged(decoder: &Decoder) -> Vec<gst::ElementFactory> {
		let decodebin = decoder
			.pipeline
			.iterate_elements()
			.into_iter()
			.filter_map(Result::ok)
			.find_map(|element| element.downcast::<gst::Bin>().ok())
			.unwrap();
		decodebin
			.iterate_recurse()
			.into_iter()
			.filter_map(Result::ok)
			.filter_map(|element| element.factory())
			.filter(|factory| {
				factory.has_type(gst::ElementFactoryType::DECODABLE) && factory.name() != "typefind"
			})
			.collect()
	}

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
	fn missing_plugins_are_named_and_audio_decoders_ignored() {
		gst::init().unwrap();
		let missing = |kind: &str, caps: &str| {
			gst::Structure::builder("missing-plugin")
				.field("type", kind)
				.field("detail", gst::Caps::builder(caps).build())
				.build()
		};
		let named =
			|caps: &str, refused| missing_video_plugin(Some(&missing("decoder", caps)), refused);
		assert_eq!(named("video/x-h265", false), Some(MISSING_HEVC));
		assert_eq!(named("video/x-vp9", false), Some(MISSING_DECODER));
		// An installed decoder the allowlist turned down is not reported as missing.
		assert_eq!(named("image/jpeg", true), Some(REFUSED));
		assert_eq!(named("video/quicktime", false), Some(LINUX_MP4_DEMUXER));
		assert_eq!(
			named("video/x-matroska", true),
			Some(LINUX_MATROSKA_DEMUXER)
		);
		assert_eq!(named("audio/x-opus", true), None);
		// After a hardware decoder failed, "no decoder installed" would be untrue.
		assert_eq!(without_hardware(MISSING_HEVC), HARDWARE_FAILED);
		assert_eq!(without_hardware(TOO_LONG), TOO_LONG);
		let encoder = missing("encoder", "video/x-h265");
		assert_eq!(missing_video_plugin(Some(&encoder), false), None);
		let other = gst::Structure::builder("progress").build();
		assert_eq!(missing_video_plugin(Some(&other), false), None);
		assert_eq!(missing_video_plugin(None, false), None);
	}

	/// A Matroska file whose only video track is Motion JPEG, muxed here from a test
	/// pattern. `jpegdec` ships in the required Good plugins and is not on the allowlist.
	fn motion_jpeg_matroska() -> Vec<u8> {
		let pipeline = gst::Pipeline::new();
		let _stop = StopOnError(Some(pipeline.clone()));
		let source = make("videotestsrc").unwrap();
		source.set_property("num-buffers", 3_i32);
		let (encoder, muxer) = (make("jpegenc").unwrap(), make("matroskamux").unwrap());
		let sink = gst_app::AppSink::builder().sync(false).build();
		let elements = [&source, &encoder, &muxer, sink.upcast_ref()];
		pipeline.add_many(elements).unwrap();
		gst::Element::link_many(elements).unwrap();
		pipeline.set_state(gst::State::Playing).unwrap();
		let mut bytes = Vec::new();
		while let Ok(sample) = sink.pull_sample() {
			bytes.extend_from_slice(sample.buffer().unwrap().map_readable().unwrap().as_slice());
			assert!(bytes.len() < 1024 * 1024);
		}
		bytes
	}

	#[test]
	fn a_stream_only_a_refused_decoder_handles_fails_by_name() {
		gst::init().unwrap();
		let decoder = gst::ElementFactory::find("jpegdec").expect("jpegdec from the Good plugins");
		assert_eq!(allowed(&decoder), None);
		let bytes = motion_jpeg_matroska();
		assert!(matches!(
			Decoder::open(Box::new(std::io::Cursor::new(bytes))),
			Err(REFUSED)
		));
	}

	#[test]
	fn routing_and_the_pipeline_agree_on_what_decodes() {
		gst::init().unwrap();
		// Present on some systems only; never usable for attachments where they exist.
		for refused in [
			"nvh264dec",
			"avdec_mjpeg",
			"theoradec",
			"vulkanh264dec",
			"avdec_av1",
		] {
			if let Some(factory) = gst::ElementFactory::find(refused) {
				assert_eq!(allowed(&factory), None, "{refused}");
			}
		}
		// Whatever is installed, `has_decoder` predicts exactly whether the pipeline
		// opens, and an open pipeline holds allowlisted elements only.
		let av1 = include_bytes!("../../../../apps/desktop/tests/fixtures/video-av1-opus.webm");
		let av1_mp4 = include_bytes!("../../../../apps/desktop/tests/fixtures/video-av1-aac.mp4");
		for (name, bytes) in [
			("H.264 MOV", FIXTURE),
			("VP9 WebM", VP9),
			("AV1 WebM", av1.as_slice()),
			("AV1 MP4", av1_mp4.as_slice()),
		] {
			let expected = has_decoder(&probed(bytes));
			let opened = Decoder::open(Box::new(std::io::Cursor::new(bytes)));
			assert_eq!(
				opened.is_ok(),
				expected,
				"{name}: {:?}",
				opened.as_ref().err()
			);
			match opened {
				Ok(decoder) => {
					let plugged = plugged(&decoder);
					assert!(plugged.len() >= 2, "{name}: {plugged:?}");
					for factory in plugged {
						assert!(allowed(&factory).is_some(), "{name}: {}", factory.name());
					}
				}
				// Missing, or installed and refused (NVIDIA's decoders, for one).
				Err(error) => assert!(matches!(error, MISSING_DECODER | REFUSED), "{name}"),
			}
		}
	}

	#[test]
	fn high_profile_tracks_ask_decoders_for_their_profile() {
		gst::init().unwrap();
		// The sink template of a decoder limited to 8-bit 4:2:0, as OpenH264's is. A
		// template without a profile (libav, V4L2) accepts every track.
		let eight_bit = gst::Caps::builder("video/x-h264")
			.field("profile", gst::List::new(["baseline", "main", "high"]))
			.build();
		let any = gst::Caps::builder("video/x-h264").build();
		let plain = probed(FIXTURE);
		let mut high10 = plain;
		(high10.profile, high10.bit_depth) = (110, 10);
		let (plain, high10) = (track_caps(&plain).unwrap(), track_caps(&high10).unwrap());
		assert!(plain.can_intersect(&eight_bit) && plain.can_intersect(&any));
		assert!(!high10.can_intersect(&eight_bit) && high10.can_intersect(&any));
	}

	#[test]
	fn hardware_decoders_are_tried_before_software_and_parsers_stay_put() {
		// Parser, software, hardware, software, hardware: as ranks alone would order them.
		let ranked = [None, Some(false), Some(true), Some(false), Some(true)];
		assert_eq!(hardware_first_order(&ranked), Some(vec![0, 2, 4, 1, 3]));
		assert_eq!(hardware_first_order(&[None, Some(true), Some(false)]), None);
		assert_eq!(
			hardware_first_order(&[Some(false), None, Some(false)]),
			None
		);
	}

	#[test]
	fn vp9_webm_plays_on_the_system_lane() {
		let mut decoder = Decoder::open(Box::new(std::io::Cursor::new(VP9))).unwrap();
		assert_eq!((decoder.info().width, decoder.info().height), (320, 180));
		assert_eq!(decoder.info().sample_rate, 48_000);
		let Some(Sample::Video { picture, .. }) =
			wait_for_sample(&mut decoder, Decoder::poll_video)
		else {
			panic!("no frame");
		};
		assert!(picture.is_valid());
		assert!(wait_for_sample(&mut decoder, Decoder::poll_audio).is_some());
		assert!(
			plugged(&decoder)
				.iter()
				.any(|factory| factory.name().contains("vp9dec"))
		);
	}

	#[test]
	fn failed_and_finished_pipelines_release_their_source() {
		if !decodes_h264() {
			return;
		}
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
	fn native_mov_decodes_audio_video_and_seeks() {
		if !decodes_h264() {
			return;
		}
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
		if !decodes_h264() {
			return;
		}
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
			SOFTWARE_BRANCH,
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
