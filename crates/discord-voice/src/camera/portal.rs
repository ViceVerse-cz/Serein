//! The default Linux camera uses the desktop's restricted PipeWire remote.
use super::{FrameGate, HEIGHT, Shared, WIDTH};
use crate::screen::portal_linux::{
	CALL_TIMEOUT, CANCELLED, DESKTOP, DESTINATION, access_denied, portal_owner, proxy, request,
	wait,
};
use gstreamer::{self as gst, prelude::*};
use gstreamer_video::{self as video, VideoFrameExt};
use std::{
	collections::HashMap,
	os::fd::AsRawFd,
	sync::{
		Arc,
		atomic::{AtomicBool, Ordering},
	},
	time::{Duration, Instant},
};
use zbus::{
	Connection,
	zvariant::{OwnedFd, Value},
};

const CAMERA: &str = "org.freedesktop.portal.Camera";
const UNAVAILABLE: &str = "voice-camera-portal-unavailable";
const FAILED: &str = "voice-camera-pipewire-failed";
const DENIED: &str = "voice-camera-portal-denied";
const RGB_ROW_BYTES: usize = WIDTH * 3;
// Leave room for native padding and plane offsets, with a fixed cap on the mapped sample.
const MAX_RGB_SAMPLE_BYTES: usize = 2 * RGB_ROW_BYTES * HEIGHT;

async fn access(stop: &AtomicBool) -> Result<(Connection, OwnedFd), &'static str> {
	let builder = zbus::connection::Builder::session()
		.max_queued(std::num::NonZeroUsize::new(2).unwrap())
		.method_timeout(CALL_TIMEOUT);
	let connection = wait(builder.build(), stop, CALL_TIMEOUT)
		.await
		.map_err(|_| UNAVAILABLE)?
		.map_err(|_| UNAVAILABLE)?;
	let initial = proxy(&connection, DESTINATION, DESKTOP, CAMERA)
		.await
		.map_err(|_| UNAVAILABLE)?;
	let present: bool = wait(initial.get_property("IsCameraPresent"), stop, CALL_TIMEOUT)
		.await
		.map_err(|_| UNAVAILABLE)?
		.map_err(|_| UNAVAILABLE)?;
	if !present {
		return Err("voice-camera-not-found");
	}
	let owner = portal_owner(&connection, stop)
		.await
		.map_err(|_| UNAVAILABLE)?;
	let portal = proxy(&connection, &owner, DESKTOP, CAMERA)
		.await
		.map_err(|_| UNAVAILABLE)?;
	let sender = connection.unique_name().ok_or(UNAVAILABLE)?.as_str()[1..].replace('.', "_");
	let options = HashMap::from([("handle_token", Value::from("serein_camera"))]);
	request(
		&connection,
		&owner,
		&sender,
		"serein_camera",
		stop,
		portal.call_method("AccessCamera", &options),
	)
	.await
	.map_err(|error| {
		if error == CANCELLED {
			DENIED
		} else {
			UNAVAILABLE
		}
	})?;
	if stop.load(Ordering::Acquire) {
		return Err(DENIED);
	}
	let options: HashMap<&str, Value<'_>> = HashMap::new();
	let remote: OwnedFd = wait(
		portal.call("OpenPipeWireRemote", &options),
		stop,
		CALL_TIMEOUT,
	)
	.await
	.map_err(|_| FAILED)?
	.map_err(|error| {
		if access_denied(&error) {
			DENIED
		} else {
			FAILED
		}
	})?;
	Ok((connection, remote))
}

struct Pipeline(gst::Pipeline);
impl Drop for Pipeline {
	fn drop(&mut self) {
		let _ = self.0.set_state(gst::State::Null);
	}
}

pub(super) fn run(
	shared: &Shared,
	emit: &mut dyn FnMut(Vec<u8>) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
	gst::init().map_err(|_| FAILED)?;
	let source = gst::ElementFactory::make("pipewiresrc")
		.build()
		.map_err(|_| UNAVAILABLE)?;
	let runtime = tokio::runtime::Builder::new_current_thread()
		.enable_all()
		.build()
		.map_err(|_| FAILED)?;
	let access = runtime.block_on(access(&shared.stopped));
	if shared.stopped.load(Ordering::Acquire) {
		return Ok(());
	}
	// Keep both owners alive until the pipeline has returned to NULL.
	let (_connection, remote) = access?;
	source.set_property("fd", remote.as_raw_fd());
	source.set_property("do-timestamp", true);
	capture(source, shared, emit)
}

fn watch_bus(bus: &gst::Bus) -> Arc<AtomicBool> {
	let failed = Arc::new(AtomicBool::new(false));
	let failed_on_bus = failed.clone();
	bus.set_sync_handler(move |_, message| {
		if matches!(
			message.view(),
			gst::MessageView::Error(_) | gst::MessageView::Eos(_)
		) {
			failed_on_bus.store(true, Ordering::Release);
		}
		// The capture worker can be busy encoding. Retain only the failure bit.
		gst::BusSyncReply::Drop
	});
	failed
}

fn capture(
	source: gst::Element,
	shared: &Shared,
	emit: &mut dyn FnMut(Vec<u8>) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
	let pipeline = Pipeline(gst::Pipeline::new());
	let filter = gst::ElementFactory::make("capsfilter")
		.property(
			"caps",
			gst::Caps::builder("video/x-raw")
				.field("width", gst::IntRange::new(1, WIDTH as i32))
				.field("height", gst::IntRange::new(1, HEIGHT as i32))
				.build(),
		)
		.build()
		.map_err(|_| FAILED)?;
	let convert = gst::ElementFactory::make("videoconvertscale")
		.build()
		.map_err(|_| FAILED)?;
	let caps = gst::Caps::builder("video/x-raw")
		.field("format", "RGB")
		.field("width", WIDTH as i32)
		.field("height", HEIGHT as i32)
		.field("pixel-aspect-ratio", gst::Fraction::new(1, 1))
		.build();
	let sink = gstreamer_app::AppSink::builder()
		.caps(&caps)
		.max_buffers(1)
		.drop(true)
		.sync(false)
		.enable_last_sample(false)
		.wait_on_eos(false)
		.build();
	let chain = [&source, &filter, &convert, sink.upcast_ref()];
	let failed = watch_bus(&pipeline.0.bus().ok_or(FAILED)?);
	pipeline.0.add_many(chain).map_err(|_| FAILED)?;
	gst::Element::link_many(chain).map_err(|_| FAILED)?;
	if shared.stopped.load(Ordering::Acquire) {
		return Ok(());
	}
	pipeline
		.0
		.set_state(gst::State::Playing)
		.map_err(|_| FAILED)?;
	let mut gate = FrameGate::new(shared.rate);
	let mut last = Instant::now();
	while !shared.stopped.load(Ordering::Acquire) {
		if failed.load(Ordering::Acquire) || last.elapsed() >= Duration::from_secs(5) {
			return Err(FAILED);
		}
		let Some(sample) = sink.try_pull_sample(gst::ClockTime::from_mseconds(50)) else {
			if sink.is_eos() {
				return Err(FAILED);
			}
			continue;
		};
		last = Instant::now();
		if !gate.admit(last) {
			continue;
		}
		let rgb = packed_rgb(&sample)?;
		drop(sample);
		if !shared.stopped.load(Ordering::Acquire) {
			emit(rgb)?;
		}
	}
	Ok(())
}

fn packed_rgb(sample: &gst::Sample) -> Result<Vec<u8>, &'static str> {
	let info = video::VideoInfo::from_caps(sample.caps().ok_or(FAILED)?).map_err(|_| FAILED)?;
	if info.format() != video::VideoFormat::Rgb
		|| info.width() as usize != WIDTH
		|| info.height() as usize != HEIGHT
	{
		return Err(FAILED);
	}
	let buffer = sample.buffer().ok_or(FAILED)?;
	if buffer.size() > MAX_RGB_SAMPLE_BYTES {
		return Err(FAILED);
	}
	let frame =
		video::VideoFrameRef::from_buffer_ref_readable(buffer, &info).map_err(|_| FAILED)?;
	let stride = usize::try_from(frame.plane_stride()[0]).map_err(|_| FAILED)?;
	// plane_data exposes the whole plane including trailing row padding.
	if frame.width() as usize != WIDTH
		|| frame.height() as usize != HEIGHT
		|| stride < RGB_ROW_BYTES
		|| stride
			.checked_mul(HEIGHT)
			.and_then(|size| frame.plane_offset()[0].checked_add(size))
			.is_none_or(|end| end > buffer.size())
	{
		return Err(FAILED);
	}
	let data = frame.plane_data(0).map_err(|_| FAILED)?;
	let mut rgb = Vec::with_capacity(RGB_ROW_BYTES * HEIGHT);
	for row in data.chunks_exact(stride).take(HEIGHT) {
		rgb.extend_from_slice(&row[..RGB_ROW_BYTES]);
	}
	if rgb.len() != RGB_ROW_BYTES * HEIGHT {
		return Err(FAILED);
	}
	Ok(rgb)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn camera_bus_reports_failure_without_queueing_messages() {
		gst::init().unwrap();
		let bus = gst::Bus::new();
		let failed = watch_bus(&bus);
		// Simulate messages arriving while no camera worker reads the bus.
		for _ in 0..100 {
			bus.post(gst::message::Application::new(gst::Structure::new_empty(
				"camera-event",
			)))
			.unwrap();
		}
		assert!(!failed.load(Ordering::Acquire));
		bus.post(gst::message::Error::new(
			gst::CoreError::Failed,
			"Synthetic camera failure",
		))
		.unwrap();
		assert!(failed.load(Ordering::Acquire));
		assert!(!bus.have_pending());
	}

	#[test]
	fn portal_rgb_copies_visible_rows_from_a_padded_plane() {
		gst::init().unwrap();
		let info = video::VideoInfo::builder(video::VideoFormat::Rgb, WIDTH as u32, HEIGHT as u32)
			.build()
			.unwrap();
		let caps = info.to_caps().unwrap();
		let offset = 32;
		let stride = RGB_ROW_BYTES + 64;
		let mut bytes = vec![0xcc; offset + stride * HEIGHT];
		for (index, row) in bytes[offset..].chunks_exact_mut(stride).enumerate() {
			row[..RGB_ROW_BYTES].fill((index % 131) as u8);
		}
		let mut buffer = gst::Buffer::from_mut_slice(bytes);
		video::VideoMeta::add_full(
			buffer.get_mut().unwrap(),
			video::VideoFrameFlags::empty(),
			video::VideoFormat::Rgb,
			WIDTH as u32,
			HEIGHT as u32,
			&[offset],
			&[stride as i32],
		)
		.unwrap();
		let sample = gst::Sample::builder().buffer(&buffer).caps(&caps).build();
		let rgb = packed_rgb(&sample).unwrap();
		assert_eq!(rgb.len(), RGB_ROW_BYTES * HEIGHT);
		for (index, row) in rgb.as_chunks::<RGB_ROW_BYTES>().0.iter().enumerate() {
			assert!(row.iter().all(|&value| value == (index % 131) as u8));
		}
	}

	#[test]
	fn synthetic_camera_delivers_one_bounded_frame_then_stops() {
		gst::init().unwrap();
		let source = gst::ElementFactory::make("videotestsrc").build().unwrap();
		let shared = Shared::default();
		let mut frames = 0;
		capture(source, &shared, &mut |rgb| {
			assert_eq!(rgb.len(), WIDTH * HEIGHT * 3);
			frames += 1;
			shared.stopped.store(true, Ordering::Release);
			Ok(())
		})
		.unwrap();
		assert_eq!(frames, 1);
	}
}
