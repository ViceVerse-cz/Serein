//! Inline attachment decoding on every desktop platform. The caller owns validated, bounded
//! network I/O and hands over an anonymous read-only stream: decoders never see a URL or an
//! account token. Every backend yields bounded [`Picture`]s in the decoder's native layout
//! (planar YUV where available, so colour conversion can run on the GPU) and stereo PCM.
//!
//! [`open`] probes the header (`probe`), picks a lane (`route`) and opens it:
//!
//! * the system lane is the operating system's own: Media Foundation on Windows
//!   (`media_foundation`), GStreamer's `decodebin` restricted to an element allowlist on
//!   Linux (`gst`), and on macOS the system player (`avplayer`), which is not a pull
//!   decoder: the player loop drives it directly after asking [`plan`] for the route;
//! * the owned lane (`owned`) is this crate's MP4 and WebM demuxers feeding VideoToolbox,
//!   rav1d, OpenH264, Symphonia and libopus, for what the system lane cannot play. On
//!   macOS [`open`] always answers with it, so posters and anything else that pulls
//!   pictures use it for system-routed attachments too.
#[cfg(not(target_os = "macos"))]
use std::sync::{Arc, Mutex};
use std::{
	io::{Read, Seek, SeekFrom},
	task::Poll,
};

mod picture;
pub use picture::{Color, Layout, Matrix, Picture, pack_plane};

mod mp4;
mod owned;
pub mod probe;
pub mod route;
mod webm;
pub use probe::Probe;
pub use route::Route;

#[cfg(target_os = "windows")]
mod media_foundation;
#[cfg(target_os = "windows")]
use media_foundation::Decoder as SystemDecoder;

#[cfg(target_os = "macos")]
mod apple;
#[cfg(target_os = "macos")]
pub use apple::Surface;
/// The macOS system player (`AVPlayer`), which owns the clock and the audio output.
#[cfg(target_os = "macos")]
pub mod avplayer;

/// Hardware-backed decoding of one live H.264 elementary stream (camera or Go Live).
/// Windows uses the Media Foundation decoder with a DXGI device manager when available,
/// macOS uses VideoToolbox, Linux lets GStreamer's `decodebin` pick the installed decoder.
#[cfg(target_os = "macos")]
#[path = "live_apple.rs"]
pub mod live;
#[cfg(target_os = "windows")]
#[path = "live_windows.rs"]
pub mod live;
#[cfg(target_os = "linux")]
#[path = "live_gst.rs"]
pub mod live;

/// Largest live access unit any backend accepts.
pub const MAX_ACCESS_UNIT: usize = 2 * 1024 * 1024 + 64 * 1024;

/// Live reception accepts UHD or portrait/ultrawide pictures within the same pixel budget.
pub const MAX_LIVE_DIMENSION: u32 = 3840;
pub const MAX_LIVE_PIXELS: u64 = 3840 * 2160;

pub fn check_live_dimensions(width: u32, height: u32) -> Result<(), &'static str> {
	if width == 0 || height == 0 {
		return Err(INVALID);
	}
	if width > MAX_LIVE_DIMENSION
		|| height > MAX_LIVE_DIMENSION
		|| u64::from(width) * u64::from(height) > MAX_LIVE_PIXELS
	{
		return Err("Live playback supports videos up to 4K (3840×2160).");
	}
	Ok(())
}

/// One decoded live picture.
pub type LiveFrame<'a> = Picture<&'a [u8]>;

/// Receives live pictures from the decoder's own thread, in decode order.
pub type LiveSink = Box<dyn Fn(LiveFrame<'_>) + Send + Sync>;
/// Preserves the caller's opaque millisecond tag through asynchronous decoding.
pub type TimedLiveSink = Box<dyn Fn(LiveFrame<'_>, u64) + Send + Sync>;

#[cfg(target_os = "linux")]
mod gst;
#[cfg(target_os = "linux")]
use gst::Decoder as SystemDecoder;

/// Longest attachment any backend plays inline.
pub const MAX_SECONDS: f64 = 2.0 * 60.0 * 60.0;
/// Largest compressed sample, or decoded YUV frame, any backend accepts.
pub const MAX_BYTES: usize = 16 * 1024 * 1024;
/// Largest decoded RGB frame: 4K at four bytes per pixel, plus a decoder's aligned surface
/// padding.
pub const MAX_FRAME_BYTES: usize = 40 * 1024 * 1024;
pub const UNSUPPORTED: &str = "This video format or codec is not supported on this system.";
pub const INVALID: &str = "The video could not be decoded safely.";
/// A live decoder queue is full; the access unit was not accepted but the decoder is healthy.
pub const BUSY: &str = "The video decoder is falling behind.";
pub const TOO_LARGE: &str = "This video could not be scaled for inline playback.";
pub const TOO_LONG: &str = "Videos longer than two hours are not supported.";
/// The system has no decoder for the video track; installing one fixes playback.
pub const MISSING_HEVC: &str = "This video uses H.265 (HEVC), and GStreamer has no H.265 decoder. Install your GPU's VA-API driver with the GStreamer Bad plugins, or gstreamer1.0-libav (gst-libav) built on a full FFmpeg, to play it here.";
pub const MISSING_DECODER: &str = "No decoder for this video's codec is installed. Install the matching GStreamer plugin to play it here.";

pub trait ReadSeek: Read + Seek + Send {}
impl<T: Read + Seek + Send> ReadSeek for T {}

#[derive(Clone, Copy, Debug)]
pub struct Info {
	pub width: u32,
	pub height: u32,
	pub duration: f64,
	/// Zero when the attachment has no audio track.
	pub sample_rate: u32,
	pub channels: u16,
}

pub enum Sample {
	Video {
		pts: f64,
		picture: Picture,
	},
	/// A picture left on the decoder's surface; only after [`Decoder::surfaces`] asked.
	#[cfg(target_os = "macos")]
	Surface {
		pts: f64,
		surface: Surface,
	},
	Audio {
		pts: f64,
		frames: Vec<[f32; 2]>,
	},
}

/// Which lane a [`Decoder`] runs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lane {
	System,
	Owned,
}

/// An open attachment on either lane. Tracks are polled independently: the Linux system
/// lane must yield when a sibling pipeline queue needs draining, so the player uses the
/// same polling interface everywhere.
pub enum Decoder {
	/// Not on macOS, whose system lane is [`avplayer::Player`].
	#[cfg(not(target_os = "macos"))]
	System(Box<SystemDecoder>),
	Owned(Box<owned::Decoder>),
}

impl Decoder {
	/// See [`open`].
	pub fn open(source: Box<dyn ReadSeek>) -> Result<Self, &'static str> {
		open(source)
	}

	/// [`open`] with the system lane's startup bounded by the caller's decode deadline.
	#[cfg(target_os = "linux")]
	pub fn open_until(
		source: Box<dyn ReadSeek>,
		deadline: std::time::Instant,
	) -> Result<Self, &'static str> {
		open_with(source, |source| SystemDecoder::open_until(source, deadline))
	}

	pub fn lane(&self) -> Lane {
		match self {
			#[cfg(not(target_os = "macos"))]
			Self::System(_) => Lane::System,
			Self::Owned(_) => Lane::Owned,
		}
	}

	pub fn info(&self) -> Info {
		match self {
			#[cfg(not(target_os = "macos"))]
			Self::System(decoder) => decoder.info(),
			Self::Owned(decoder) => decoder.info(),
		}
	}

	pub fn seek(&mut self, seconds: f64) -> Result<(), &'static str> {
		match self {
			#[cfg(not(target_os = "macos"))]
			Self::System(decoder) => decoder.seek(seconds),
			Self::Owned(decoder) => decoder.seek(seconds),
		}
	}

	pub fn poll_video(&mut self) -> Result<Poll<Option<Sample>>, &'static str> {
		match self {
			#[cfg(target_os = "linux")]
			Self::System(decoder) => decoder.poll_video(),
			#[cfg(target_os = "windows")]
			Self::System(decoder) => decoder.read_video().map(Poll::Ready),
			Self::Owned(decoder) => decoder.read_video().map(Poll::Ready),
		}
	}

	pub fn poll_audio(&mut self) -> Result<Poll<Option<Sample>>, &'static str> {
		match self {
			#[cfg(target_os = "linux")]
			Self::System(decoder) => decoder.poll_audio(),
			#[cfg(target_os = "windows")]
			Self::System(decoder) => decoder.read_audio().map(Poll::Ready),
			Self::Owned(decoder) => decoder.read_audio().map(Poll::Ready),
		}
	}

	/// Blocking reads for the backends that never report `Pending`.
	#[cfg(not(target_os = "linux"))]
	pub fn read_video(&mut self) -> Result<Option<Sample>, &'static str> {
		match self {
			#[cfg(target_os = "windows")]
			Self::System(decoder) => decoder.read_video(),
			Self::Owned(decoder) => decoder.read_video(),
		}
	}

	#[cfg(not(target_os = "linux"))]
	pub fn read_audio(&mut self) -> Result<Option<Sample>, &'static str> {
		match self {
			#[cfg(target_os = "windows")]
			Self::System(decoder) => decoder.read_audio(),
			Self::Owned(decoder) => decoder.read_audio(),
		}
	}

	/// Asks for pictures as [`Sample::Surface`] instead of packed [`Sample::Video`] planes,
	/// where VideoToolbox decodes them. A picture the decoder cannot leave on a surface
	/// still arrives packed.
	#[cfg(target_os = "macos")]
	pub fn surfaces(&mut self, enabled: bool) {
		match self {
			Self::Owned(decoder) => decoder.surfaces(enabled),
		}
	}

	/// Takes back a picture the caller has shown so the system lane packs the next one
	/// into its buffer; the owned lane's decoders allocate their own.
	#[cfg(target_os = "linux")]
	pub fn recycle(&mut self, picture: Picture) {
		if let Self::System(decoder) = self {
			decoder.recycle(picture);
		}
	}
}

/// The caller's stream, shared so the owned lane can take it over when the system lane
/// turns the attachment down after reading from it. Every handle keeps its own position
/// and each read seeks and reads under one lock, so a refused decoder's thread that is
/// still reading cannot move the stream under the lane that took over.
#[cfg(not(target_os = "macos"))]
#[derive(Clone)]
struct Shared {
	source: Arc<Mutex<Box<dyn ReadSeek>>>,
	length: u64,
	position: u64,
}
#[cfg(not(target_os = "macos"))]
impl Read for Shared {
	fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
		let mut source = self
			.source
			.lock()
			.map_err(|_| std::io::ErrorKind::BrokenPipe)?;
		source.seek(SeekFrom::Start(self.position))?;
		let count = source.read(buffer)?;
		self.position += count as u64;
		Ok(count)
	}
}
#[cfg(not(target_os = "macos"))]
impl Seek for Shared {
	fn seek(&mut self, position: SeekFrom) -> std::io::Result<u64> {
		let target = match position {
			SeekFrom::Start(offset) => Some(offset),
			SeekFrom::End(offset) => self.length.checked_add_signed(offset),
			SeekFrom::Current(offset) => self.position.checked_add_signed(offset),
		};
		self.position = target.ok_or(std::io::ErrorKind::InvalidInput)?;
		Ok(self.position)
	}
}

/// A system-lane failure the owned lane may be able to play instead: the format, codec or
/// stream was refused, as opposed to being too long or failing to download.
pub fn recoverable(error: &str) -> bool {
	#[cfg(target_os = "windows")]
	if error == media_foundation::UNSUPPORTED {
		return true;
	}
	#[cfg(target_os = "linux")]
	if error == gst::REFUSED || error == gst::HARDWARE_FAILED {
		return true;
	}
	matches!(
		error,
		UNSUPPORTED | INVALID | MISSING_DECODER | MISSING_HEVC
	)
}

/// Whether this system has a decoder for the probed video track; on macOS, whether AV1
/// decodes in hardware.
fn system_decodes(probe: &Probe) -> bool {
	#[cfg(target_os = "macos")]
	return probe.video != probe::VideoCodec::Av1 || apple::hardware_av1();
	#[cfg(target_os = "linux")]
	return gst::has_decoder(probe);
	#[cfg(target_os = "windows")]
	return media_foundation::has_decoder(probe.video);
}

/// Whether the system lane can open the probed container. Only GStreamer can lack the
/// demuxer for a container this crate admits.
fn system_demuxes(probe: &Probe) -> bool {
	#[cfg(target_os = "linux")]
	return gst::has_demuxer(probe.container);
	#[cfg(not(target_os = "linux"))]
	{
		let _ = probe;
		true
	}
}

/// Probes the attachment and chooses its lane without opening one; the stream is left
/// wherever the probe stopped reading.
pub fn plan(source: &mut dyn ReadSeek) -> Result<(Probe, Route), &'static str> {
	let length = source.seek(SeekFrom::End(0)).map_err(|_| INVALID)?;
	let probe = probe::probe(source, length)?;
	let route = route::route(
		route::Os::CURRENT,
		&probe,
		system_demuxes(&probe),
		system_decodes,
	);
	Ok((probe, route))
}

/// Probes the attachment, routes it and opens a pull decoder for it. The macOS system lane
/// is a player, not a decoder, so there a system-routed attachment opens on the owned
/// lane, which decodes MP4 H.264 and HEVC through VideoToolbox as well.
#[cfg(target_os = "macos")]
pub fn open(mut source: Box<dyn ReadSeek>) -> Result<Decoder, &'static str> {
	match plan(source.as_mut())?.1 {
		Route::Unsupported(reason) => Err(reason),
		Route::System | Route::Owned => open_owned(source),
	}
}

/// Probes the attachment, routes it and opens the chosen lane. A system lane that refuses
/// the attachment at open hands it to the owned lane when that lane decodes the codec.
#[cfg(not(target_os = "macos"))]
pub fn open(source: Box<dyn ReadSeek>) -> Result<Decoder, &'static str> {
	open_with(source, SystemDecoder::open)
}

#[cfg(not(target_os = "macos"))]
fn open_with(
	mut source: Box<dyn ReadSeek>,
	system: impl FnOnce(Box<dyn ReadSeek>) -> Result<SystemDecoder, &'static str>,
) -> Result<Decoder, &'static str> {
	let length = source.seek(SeekFrom::End(0)).map_err(|_| INVALID)?;
	let probe = probe::probe(source.as_mut(), length)?;
	match route::route(
		route::Os::CURRENT,
		&probe,
		system_demuxes(&probe),
		system_decodes,
	) {
		Route::Unsupported(reason) => Err(reason),
		Route::Owned => {
			owned::Decoder::open(source).map(|decoder| Decoder::Owned(Box::new(decoder)))
		}
		Route::System => {
			let shared = Shared {
				source: Arc::new(Mutex::new(source)),
				length,
				position: 0,
			};
			match system(Box::new(shared.clone())) {
				Ok(decoder) => Ok(Decoder::System(Box::new(decoder))),
				Err(error)
					if recoverable(error) && route::owned_decodes(route::Os::CURRENT, &probe) =>
				{
					// The system's own reason is the better report when both lanes refuse.
					owned::Decoder::open(Box::new(shared))
						.map(|decoder| Decoder::Owned(Box::new(decoder)))
						.map_err(|_| error)
				}
				Err(error) => Err(error),
			}
		}
	}
}

/// Opens the attachment on the owned lane regardless of the route: the player's way out
/// when the system lane fails after it has started playing.
pub fn open_owned(source: Box<dyn ReadSeek>) -> Result<Decoder, &'static str> {
	owned::Decoder::open(source).map(|decoder| Decoder::Owned(Box::new(decoder)))
}

/// The shared inline-player texture bound, the same as live reception: 4K worth of pixels
/// within a 3840 px square, so portrait and ultrawide videos fit too.
pub fn check_dimensions(width: u32, height: u32) -> Result<(), &'static str> {
	if width == 0 || height == 0 {
		return Err(INVALID);
	}
	if width > MAX_LIVE_DIMENSION
		|| height > MAX_LIVE_DIMENSION
		|| u64::from(width) * u64::from(height) > MAX_LIVE_PIXELS
	{
		return Err(TOO_LARGE);
	}
	Ok(())
}

/// Fit a source of any nonzero dimensions into the bounded inline playback surface.
/// Native decoders scale before frames enter application queues; source resolution is
/// limited by the installed codec/device rather than the texture budget.
pub fn playback_dimensions(width: u32, height: u32) -> Result<(u32, u32), &'static str> {
	if width == 0 || height == 0 {
		return Err(INVALID);
	}
	let (w, h) = (f64::from(width), f64::from(height));
	let scale = (f64::from(MAX_LIVE_DIMENSION) / w.max(h))
		.min((MAX_LIVE_PIXELS as f64 / (w * h)).sqrt())
		.min(1.0);
	let fitted = (
		(w * scale).floor().max(1.0) as u32,
		(h * scale).floor().max(1.0) as u32,
	);
	check_dimensions(fitted.0, fitted.1)?;
	Ok(fitted)
}

/// Rotate a packed RGBA frame clockwise by a quarter-turn multiple; returns the new dimensions.
pub(crate) fn rotate_rgba(
	rgba: &[u8],
	width: u32,
	height: u32,
	rotation: u32,
) -> (u32, u32, Vec<u8>) {
	let (w, h) = (width as usize, height as usize);
	if rotation == 0 || rgba.len() != w * h * 4 {
		return (width, height, rgba.to_vec());
	}
	let (out_w, out_h) = if rotation == 90 || rotation == 270 {
		(h, w)
	} else {
		(w, h)
	};
	let mut out = vec![0; rgba.len()];
	for y in 0..h {
		for x in 0..w {
			let (dx, dy) = match rotation {
				90 => (h - 1 - y, x),
				180 => (w - 1 - x, h - 1 - y),
				270 => (y, w - 1 - x),
				_ => (x, y),
			};
			let source = (y * w + x) * 4;
			let target = (dy * out_w + dx) * 4;
			out[target..target + 4].copy_from_slice(&rgba[source..source + 4]);
		}
	}
	(out_w as u32, out_h as u32, out)
}

#[cfg(all(test, not(target_os = "windows")))]
mod tests {
	use super::*;
	#[test]
	fn source_resolution_is_fitted_without_expanding_the_frame_budget() {
		assert_eq!(playback_dimensions(1920, 1080), Ok((1920, 1080)));
		assert_eq!(playback_dimensions(7680, 4320), Ok((3840, 2160)));
		assert_eq!(playback_dimensions(4320, 7680), Ok((2160, 3840)));
		assert_eq!(playback_dimensions(4096, 4096), Ok((2880, 2880)));
		// Extremely wide metadata must neither overflow nor round the short side to zero.
		assert_eq!(playback_dimensions(u32::MAX, 1), Ok((3840, 1)));
		assert_eq!(playback_dimensions(0, 1080), Err(INVALID));
	}

	#[cfg(target_os = "macos")]
	#[test]
	fn attachment_larger_than_the_texture_edge_decodes_to_a_bounded_picture() {
		let bytes = include_bytes!("../../../../apps/desktop/tests/fixtures/video-wide.mov");
		let mut decoder = Decoder::open(Box::new(std::io::Cursor::new(bytes.as_slice()))).unwrap();
		assert_eq!(decoder.lane(), Lane::Owned);
		assert_eq!((decoder.info().width, decoder.info().height), (3840, 60));
		let Sample::Video { picture, .. } = decoder.read_video().unwrap().unwrap() else {
			panic!("missing video picture");
		};
		assert_eq!((picture.width, picture.height), (3840, 60));
		assert!(picture.is_valid());
	}

	/// Each handle on a shared stream reads from its own position, whatever another handle
	/// (a refused decoder's reader thread) does in between.
	#[cfg(not(target_os = "macos"))]
	#[test]
	fn shared_stream_handles_keep_their_own_positions() {
		let bytes: Vec<u8> = (0..=255).collect();
		let mut first = Shared {
			source: Arc::new(Mutex::new(Box::new(std::io::Cursor::new(bytes)))),
			length: 256,
			position: 0,
		};
		let mut second = first.clone();
		let mut byte = [0_u8; 2];
		first.seek(SeekFrom::Start(10)).unwrap();
		second.seek(SeekFrom::End(-2)).unwrap();
		first.read_exact(&mut byte).unwrap();
		assert_eq!(byte, [10, 11]);
		second.read_exact(&mut byte).unwrap();
		assert_eq!(byte, [254, 255]);
		first.read_exact(&mut byte).unwrap();
		assert_eq!(byte, [12, 13]);
		assert_eq!(second.read(&mut byte).unwrap(), 0);
		assert!(first.seek(SeekFrom::Current(-100)).is_err());
	}

	/// Issue #876: a Linux install with only the required Base and Good plugins has no
	/// H.264 or AV1 decoder. Each fixture must open on the lane the installed plugins
	/// call for and show a picture either way; without `gst-libav` that is the owned lane.
	#[cfg(target_os = "linux")]
	#[test]
	fn every_fixture_plays_on_the_lane_the_installed_plugins_call_for() {
		let fixtures: [(&str, &[u8]); 4] = [
			(
				"H.264 MOV",
				include_bytes!("../../../../apps/desktop/tests/fixtures/video.mov"),
			),
			(
				"AV1 MP4",
				include_bytes!("../../../../apps/desktop/tests/fixtures/video-av1-aac.mp4"),
			),
			(
				"AV1 WebM",
				include_bytes!("../../../../apps/desktop/tests/fixtures/video-av1-opus.webm"),
			),
			(
				"VP9 WebM",
				include_bytes!("../../../../apps/desktop/tests/fixtures/video-vp9-opus.webm"),
			),
		];
		let installed = |name| ::gstreamer::ElementFactory::find(name).is_some();
		::gstreamer::init().unwrap();
		for (name, bytes) in fixtures {
			let probe = probe::probe(&mut std::io::Cursor::new(bytes), bytes.len() as u64).unwrap();
			let system = gst::has_demuxer(probe.container) && gst::has_decoder(&probe);
			// The decoders named in the allowlist decide the lane, nothing else installed.
			let by_name = match probe.video {
				probe::VideoCodec::H264 => installed("avdec_h264") || installed("openh264dec"),
				probe::VideoCodec::Av1 => installed("av1dec") || installed("dav1ddec"),
				_ => installed("vp9dec") || installed("avdec_vp9"),
			};
			assert_eq!(
				system,
				by_name || gst::has_hardware_decoder(&probe),
				"{name}"
			);
			let mut decoder = Decoder::open(Box::new(std::io::Cursor::new(bytes))).unwrap();
			// A registered hardware decoder may still fail to start on this machine, and
			// the owned lane then takes the file over; software decoders do not fail so.
			let expected = if system { Lane::System } else { Lane::Owned };
			if !gst::has_hardware_decoder(&probe) {
				assert_eq!(decoder.lane(), expected, "{name}");
			}
			assert_eq!((decoder.info().width, decoder.info().height), (320, 180));
			let started = std::time::Instant::now();
			loop {
				match decoder.poll_video().unwrap() {
					Poll::Ready(Some(Sample::Video { picture, .. })) => {
						assert!(picture.is_valid(), "{name}");
						break;
					}
					Poll::Ready(_) => panic!("{name}: no picture"),
					Poll::Pending => {
						assert!(started.elapsed().as_secs() < 20, "{name}: timed out");
						std::thread::yield_now();
					}
				}
			}
		}
	}

	#[test]
	fn rotation_and_bounds() {
		assert!(check_dimensions(3840, 2160).is_ok());
		assert!(check_dimensions(2160, 3840).is_ok());
		assert!(check_dimensions(3841, 1).is_err());
		assert!(check_dimensions(3840, 3840).is_err());
		assert!(check_dimensions(0, 1).is_err());
		// A 2x1 frame with distinct pixels rotates into a 1x2 column.
		let frame = [1, 1, 1, 255, 2, 2, 2, 255];
		assert_eq!(
			rotate_rgba(&frame, 2, 1, 90),
			(1, 2, vec![1, 1, 1, 255, 2, 2, 2, 255])
		);
		assert_eq!(
			rotate_rgba(&frame, 2, 1, 180),
			(2, 1, vec![2, 2, 2, 255, 1, 1, 1, 255])
		);
		assert_eq!(
			rotate_rgba(&frame, 2, 1, 270),
			(1, 2, vec![2, 2, 2, 255, 1, 1, 1, 255])
		);
	}
}
