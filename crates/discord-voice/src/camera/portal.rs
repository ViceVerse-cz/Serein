//! The default Linux camera uses the desktop's restricted PipeWire remote.
use super::{FrameGate, HEIGHT, Shared, WIDTH};
use crate::screen::portal_linux::{
	CALL_TIMEOUT, DESKTOP, DESTINATION, portal_owner, proxy, request, wait,
};
use gstreamer::{self as gst, prelude::*};
use std::{
	collections::HashMap,
	os::fd::AsRawFd,
	sync::atomic::{AtomicBool, Ordering},
	time::{Duration, Instant},
};
use zbus::{
	Connection,
	zvariant::{OwnedFd, Value},
};

const CAMERA: &str = "org.freedesktop.portal.Camera";
const UNAVAILABLE: &str = "Linux camera access requires the Camera desktop portal and PipeWire";
const FAILED: &str = "Could not start the PipeWire camera";
const DENIED: &str = "Camera access was denied or cancelled";

async fn access(stop: &AtomicBool) -> Result<(Connection, OwnedFd), &'static str> {
	let builder = zbus::connection::Builder::session()
		.map_err(|_| UNAVAILABLE)?
		.max_queued(2)
		.method_timeout(CALL_TIMEOUT);
	let connection = wait(builder.build(), stop, CALL_TIMEOUT)
		.await?
		.map_err(|_| UNAVAILABLE)?;
	let initial = proxy(&connection, DESTINATION, DESKTOP, CAMERA).await?;
	let present: bool = wait(initial.get_property("IsCameraPresent"), stop, CALL_TIMEOUT)
		.await?
		.map_err(|_| UNAVAILABLE)?;
	if !present {
		return Err(UNAVAILABLE);
	}
	let owner = portal_owner(&connection, stop).await?;
	let portal = proxy(&connection, &owner, DESKTOP, CAMERA).await?;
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
	.map_err(|_| DENIED)?;
	if stop.load(Ordering::Acquire) {
		return Err(DENIED);
	}
	let options: HashMap<&str, Value<'_>> = HashMap::new();
	let remote: OwnedFd = wait(
		portal.call("OpenPipeWireRemote", &options),
		stop,
		CALL_TIMEOUT,
	)
	.await?
	.map_err(|_| DENIED)?;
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
	let (_connection, remote) =
		access.map_err(|e| if e == DENIED { DENIED } else { UNAVAILABLE })?;
	source.set_property("fd", remote.as_raw_fd());
	source.set_property("do-timestamp", true);
	capture(source, shared, emit)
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
		.build();
	let chain = [&source, &filter, &convert, sink.upcast_ref()];
	pipeline.0.add_many(chain).map_err(|_| FAILED)?;
	gst::Element::link_many(chain).map_err(|_| FAILED)?;
	let bus = pipeline.0.bus().ok_or(FAILED)?;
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
		if bus.pop_filtered(&[gst::MessageType::Error]).is_some()
			|| last.elapsed() >= Duration::from_secs(5)
		{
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
		let bytes = sample
			.buffer()
			.ok_or(FAILED)?
			.map_readable()
			.map_err(|_| FAILED)?;
		if bytes.len() != WIDTH * HEIGHT * 3 {
			return Err(FAILED);
		}
		let rgb = bytes.to_vec();
		drop(bytes);
		drop(sample);
		if !shared.stopped.load(Ordering::Acquire) {
			emit(rgb)?;
		}
	}
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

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
