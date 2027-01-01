//! Linux live H.264/H.265/AV1 decoding through GStreamer. `decodebin` auto-plugs the highest-ranked
//! decoder, which is the VA-API or NVDEC plugin when one is installed and `avdec_h264`
//! otherwise. Callers supply complete decrypted Annex-B or AV1 OBU temporal units.
use super::{BUSY, INVALID, Picture, UNSUPPORTED};
pub use super::{LiveFrame as Frame, LiveSink as Sink, MAX_ACCESS_UNIT};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use std::sync::{
	Arc, Mutex,
	atomic::{AtomicBool, AtomicU64, Ordering},
};

/// Probe decoder capabilities before advertising HEVC or AV1. Never advertise a codec just
/// because its parser exists; decodebin also needs an installed ranked decoder.
pub fn supports_h265() -> bool {
	static SUPPORTED: AtomicBool = AtomicBool::new(false);
	supports_codec(&SUPPORTED, || probe_codec("h265parse", "video/x-h265"))
}
fn supports_av1() -> bool {
	static SUPPORTED: AtomicBool = AtomicBool::new(false);
	supports_codec(&SUPPORTED, || probe_codec("av1parse", "video/x-av1"))
}
/// Opening a hardware decoder can outlast a live frame's decode deadline, so a success is
/// remembered until restart. A failure is probed again and may recover.
fn supports_codec(supported: &AtomicBool, probe: impl FnOnce() -> bool) -> bool {
	if supported.load(Ordering::Relaxed) {
		return true;
	}
	let available = probe();
	if available {
		supported.store(true, Ordering::Relaxed);
	}
	available
}
fn probe_codec(parser: &str, media: &str) -> bool {
	if gst::init().is_err() || gst::ElementFactory::find(parser).is_none() {
		return false;
	}
	let caps = gst::Caps::builder(media).build();
	gst::ElementFactory::factories_with_type(
		gst::ElementFactoryType::DECODER | gst::ElementFactoryType::MEDIA_VIDEO,
		gst::Rank::MARGINAL,
	)
	.iter()
	.any(|factory| {
		if !factory.can_sink_any_caps(&caps) {
			return false;
		}
		let Ok(decoder) = factory.create().build() else {
			return false;
		};
		let available = decoder.set_state(gst::State::Ready).is_ok();
		let _ = decoder.set_state(gst::State::Null);
		available
	})
}

const MAX_QUEUED_UNITS: u64 = 4;
const MAX_QUEUED_BYTES: u64 = MAX_QUEUED_UNITS * MAX_ACCESS_UNIT as u64;

/// Decoder for one sender; pictures arrive through the sink from GStreamer's thread.
pub struct H264Decoder {
	pipeline: gst::Pipeline,
	appsrc: gst_app::AppSrc,
	failed: Arc<AtomicBool>,
	delivered: Arc<AtomicU64>,
	pictures: u64,
}

impl Drop for H264Decoder {
	fn drop(&mut self) {
		let _ = self.pipeline.set_state(gst::State::Null);
	}
}

impl H264Decoder {
	pub fn new(sink: Sink) -> Result<Self, &'static str> {
		Self::new_timed(Box::new(move |frame, _| sink(frame)))
	}
	pub fn new_timed(sink: super::TimedLiveSink) -> Result<Self, &'static str> {
		Self::new_codec(sink, "video/x-h264", "h264parse", "byte-stream", "au")
	}
	/// Receive-only HEVC uses the same bounded queues, picture layout and timing tags.
	pub fn new_h265_timed(sink: super::TimedLiveSink) -> Result<Self, &'static str> {
		if !supports_h265() {
			return Err(UNSUPPORTED);
		}
		Self::new_codec(sink, "video/x-h265", "h265parse", "byte-stream", "au")
	}
	pub fn new_av1_timed(sink: super::TimedLiveSink) -> Result<Self, &'static str> {
		if !supports_av1() {
			return Err(UNSUPPORTED);
		}
		Self::new_codec(sink, "video/x-av1", "av1parse", "obu-stream", "tu")
	}
	fn new_codec(
		sink: super::TimedLiveSink,
		media: &str,
		parser: &str,
		format: &str,
		alignment: &str,
	) -> Result<Self, &'static str> {
		gst::init().map_err(|_| UNSUPPORTED)?;
		let pipeline = gst::Pipeline::new();
		let appsrc = gst_app::AppSrc::builder()
			.caps(
				&gst::Caps::builder(media)
					.field("stream-format", format)
					.field("alignment", alignment)
					.build(),
			)
			.build();
		appsrc.set_stream_type(gst_app::AppStreamType::Stream);
		appsrc.set_format(gst::Format::Time);
		appsrc.set_is_live(true);
		appsrc.set_do_timestamp(false);
		// Item accounting needs GStreamer 1.20; older installations use the caller's
		// bounded software fallback rather than accepting an unbounded native queue.
		if appsrc.find_property("current-level-buffers").is_none() {
			return Err(UNSUPPORTED);
		}
		appsrc.set_max_bytes(MAX_QUEUED_BYTES);
		appsrc.set_block(false);
		let parse = make(parser)?;
		let decodebin = make("decodebin")?;
		super::gst::enable_av1_loop_filters(&decodebin);
		pipeline
			.add_many([appsrc.upcast_ref::<gst::Element>(), &parse, &decodebin])
			.map_err(|_| UNSUPPORTED)?;
		gst::Element::link_many([appsrc.upcast_ref::<gst::Element>(), &parse, &decodebin])
			.map_err(|_| UNSUPPORTED)?;

		let failed = Arc::new(AtomicBool::new(false));
		let delivered = Arc::new(AtomicU64::new(0));
		let appsink = gst_app::AppSink::builder()
			.caps(&super::gst::planar_caps())
			.build();
		appsink.set_sync(false);
		appsink.set_max_buffers(2);
		appsink.set_drop(true);
		appsink.set_callbacks(
			gst_app::AppSinkCallbacks::builder()
				.new_sample({
					let failed = failed.clone();
					let delivered = delivered.clone();
					let scratch = Mutex::new(Vec::new());
					move |appsink| {
						let Ok(sample) = appsink.pull_sample() else {
							return Err(gst::FlowError::Eos);
						};
						let data =
							std::mem::take(&mut *scratch.lock().unwrap_or_else(|e| e.into_inner()));
						match picture(&sample, data) {
							Ok(frame) => {
								sink(
									frame.borrow(),
									sample
										.buffer()
										.and_then(|buffer| buffer.pts())
										.map_or(0, |pts| pts.mseconds()),
								);
								let len = frame.data.len();
								if frame.data.capacity() <= 1024 * 1024
									|| frame.data.capacity() <= len.saturating_mul(4)
								{
									*scratch.lock().unwrap_or_else(|e| e.into_inner()) = frame.data;
								}
								delivered.fetch_add(1, Ordering::Release);
								Ok(gst::FlowSuccess::Ok)
							}
							Err(_) => {
								failed.store(true, Ordering::Release);
								Err(gst::FlowError::Error)
							}
						}
					}
				})
				.build(),
		);
		decodebin.connect_pad_added({
			let pipeline = pipeline.downgrade();
			let appsink = appsink.clone();
			let failed = failed.clone();
			move |_, pad| {
				let Some(pipeline) = pipeline.upgrade() else {
					return;
				};
				let is_video = pad
					.current_caps()
					.and_then(|caps| caps.structure(0).map(|s| s.name().starts_with("video/")))
					.unwrap_or(false);
				if !is_video {
					return;
				}
				let Ok(convert) = make("videoconvert") else {
					failed.store(true, Ordering::Release);
					return;
				};
				let sink = appsink.upcast_ref::<gst::Element>().clone();
				if pipeline.add_many([&convert, &sink]).is_err()
					|| convert.link(&sink).is_err()
					|| convert
						.static_pad("sink")
						.is_none_or(|target| pad.link(&target).is_err())
					|| convert.sync_state_with_parent().is_err()
					|| sink.sync_state_with_parent().is_err()
				{
					failed.store(true, Ordering::Release);
				}
			}
		});
		pipeline
			.set_state(gst::State::Playing)
			.map_err(|_| UNSUPPORTED)?;
		Ok(Self {
			pipeline,
			appsrc,
			failed,
			delivered,
			pictures: 0,
		})
	}

	/// Queue one complete access unit. Errors surface on the next pipeline call.
	pub fn decode(&mut self, access_unit: &[u8]) -> Result<(), &'static str> {
		self.decode_timed(access_unit, (self.pictures + 1) * 33)
	}
	pub fn decode_timed(&mut self, access_unit: &[u8], tag: u64) -> Result<(), &'static str> {
		if tag > i64::MAX as u64 / 1_000_000 {
			return Err(INVALID);
		}
		if access_unit.len() > MAX_ACCESS_UNIT {
			return Err(INVALID);
		}
		// max-bytes only emits enough-data when block=false; it does not reject pushes.
		// This decoder has one producer and native consumption can only lower these levels.
		if self.appsrc.property::<u64>("current-level-buffers") >= MAX_QUEUED_UNITS
			|| self
				.appsrc
				.current_level_bytes()
				.saturating_add(access_unit.len() as u64)
				> MAX_QUEUED_BYTES
		{
			return Err(BUSY);
		}
		if self.failed.load(Ordering::Acquire) {
			return Err(INVALID);
		}
		let bus = self.pipeline.bus().ok_or(INVALID)?;
		while let Some(message) = bus.pop_filtered(&[gst::MessageType::Error]) {
			if let gst::MessageView::Error(_) = message.view() {
				return Err(UNSUPPORTED);
			}
		}
		self.pictures += 1;
		let mut buffer = gst::Buffer::from_slice(access_unit.to_vec());
		let metadata = buffer.get_mut().ok_or(INVALID)?;
		metadata.set_offset(self.pictures);
		metadata.set_pts(gst::ClockTime::from_mseconds(tag));
		// Rejections invalidate the reference chain; the caller requests a keyframe.
		match self.appsrc.push_buffer(buffer) {
			Ok(_) => Ok(()),
			Err(gst::FlowError::Flushing) => Err(INVALID),
			Err(_) => Err(UNSUPPORTED),
		}
	}

	/// Wait, bounded, until at least one queued picture has reached the sink (tests only;
	/// live use never waits). Decoders may legitimately hold the final pictures back.
	pub fn flush(&self) {
		let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
		while self.delivered.load(Ordering::Acquire) == 0
			&& self.pictures > 0
			&& !self.failed.load(Ordering::Acquire)
			&& std::time::Instant::now() < deadline
		{
			std::thread::sleep(std::time::Duration::from_millis(10));
		}
	}
}

fn make(name: &str) -> Result<gst::Element, &'static str> {
	gst::ElementFactory::make(name)
		.build()
		.map_err(|_| UNSUPPORTED)
}

fn picture(sample: &gst::Sample, data: Vec<u8>) -> Result<Picture, &'static str> {
	super::gst::picture_into(sample, super::check_live_dimensions, data)
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn stalled_native_queue_rejects_pressure_at_item_and_byte_limits() {
		gst::init().expect("GStreamer runtime");
		for length in [16, MAX_ACCESS_UNIT] {
			let pipeline = gst::Pipeline::new();
			let appsrc = gst_app::AppSrc::builder().is_live(true).build();
			if appsrc.find_property("current-level-buffers").is_none() {
				assert_eq!(H264Decoder::new(Box::new(|_| {})).err(), Some(UNSUPPORTED));
				return;
			}
			appsrc.set_max_bytes(MAX_QUEUED_BYTES);
			pipeline.add(&appsrc).unwrap();
			let mut decoder = H264Decoder {
				pipeline,
				appsrc,
				failed: Arc::default(),
				delivered: Arc::default(),
				pictures: 0,
			};
			// A live appsrc consumes only while Playing. Null would flush it and reject
			// pushes for a lifecycle reason instead of exercising the actual queue limit.
			decoder.pipeline.set_state(gst::State::Paused).unwrap();
			// A bounded Annex-B filler NAL; no capture or hardware input is opened.
			let mut unit = vec![0xff; length];
			unit[..5].copy_from_slice(&[0, 0, 0, 1, 0x0c]);
			unit[length - 1] = 0x80;
			for _ in 0..MAX_QUEUED_UNITS {
				decoder.decode(&unit).unwrap();
			}
			for _ in 0..32 {
				assert_eq!(decoder.decode(&unit), Err(BUSY));
			}
			assert_eq!(decoder.pictures, MAX_QUEUED_UNITS);
			assert_eq!(
				decoder.appsrc.property::<u64>("current-level-buffers"),
				MAX_QUEUED_UNITS
			);
			assert_eq!(
				decoder.appsrc.current_level_bytes(),
				MAX_QUEUED_UNITS * length as u64
			);
		}
	}

	#[test]
	fn only_a_successful_codec_probe_is_remembered() {
		let supported = AtomicBool::new(false);
		let mut calls = 0;
		let mut check = |result| {
			supports_codec(&supported, || {
				calls += 1;
				result
			})
		};
		assert!(!check(false));
		assert!(!check(false));
		assert!(check(true));
		assert!(check(false));
		assert_eq!(calls, 3);
	}

	#[test]
	fn av1_pictures_match_the_reference_decoder() {
		if !supports_av1() {
			return; // No GStreamer AV1 plugins on this machine.
		}
		let luma = Arc::new(Mutex::new(Vec::new()));
		let output = luma.clone();
		let mut decoder = H264Decoder::new_av1_timed(Box::new(move |frame, _| {
			*output.lock().unwrap() = frame.data[..128 * 72].to_vec();
		}))
		.unwrap();
		decoder
			.decode(include_bytes!(
				"../../../../apps/desktop/tests/fixtures/av1-keyframe.obu"
			))
			.unwrap();
		decoder.flush();
		// AV1 decoding is exact, loop filters included. FNV-1a of libaom's luma plane.
		let hash = luma
			.lock()
			.unwrap()
			.iter()
			.fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
				(hash ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3)
			});
		assert_eq!(hash, 0x3195_12a6_7a83_dd24);
	}

	#[test]
	fn rejects_oversized_access_units() {
		let mut decoder = match H264Decoder::new(Box::new(|_| {})) {
			Ok(decoder) => decoder,
			Err(_) => return, // No GStreamer H.264 plugins on this machine.
		};
		assert!(decoder.decode(&vec![0; MAX_ACCESS_UNIT + 1]).is_err());
	}

	#[test]
	fn live_receiver_releases_pipeline_and_callback_on_drop() {
		let owner = Arc::new(());
		let lifetime = Arc::downgrade(&owner);
		let Ok(decoder) = H264Decoder::new(Box::new(move |_| {
			let _ = Arc::strong_count(&owner);
		})) else {
			assert!(lifetime.upgrade().is_none());
			return; // Required native GStreamer plugins are unavailable.
		};
		let pipeline = decoder.pipeline.downgrade();
		drop(decoder);
		assert!(
			pipeline.upgrade().is_none(),
			"native pipeline leaked after close"
		);
		assert!(
			lifetime.upgrade().is_none(),
			"output callback leaked after close"
		);
	}
}
