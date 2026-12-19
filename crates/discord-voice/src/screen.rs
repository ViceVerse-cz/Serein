//! Explicitly selected, memory-only screen capture and H.264/opt-in AV1 encoding.
pub use client_core::screen::{Settings, Source, SourceId};
#[cfg(target_os = "linux")]
#[path = "screen/audio_linux.rs"]
mod audio_linux;
#[cfg(all(test, not(target_os = "windows")))]
#[path = "screen/audio_windows.rs"]
mod audio_windows;
#[cfg(not(target_os = "linux"))]
#[path = "screen/capture.rs"]
mod capture;
#[cfg(all(test, not(target_os = "windows")))]
#[path = "screen/capture_windows_dxgi.rs"]
mod capture_windows_dxgi;
#[cfg(any(test, not(target_os = "linux")))]
#[path = "screen/convert.rs"]
mod convert;
#[cfg(target_os = "linux")]
#[path = "screen/gstreamer.rs"]
mod gstreamer;
#[cfg(target_os = "linux")]
#[path = "screen/linux.rs"]
mod linux;
#[cfg(target_os = "linux")]
#[path = "screen/portal_linux.rs"]
mod portal_linux;

use openh264::{
	OpenH264API,
	encoder::{
		BitRate, Complexity, Encoder, EncoderConfig, FrameRate, FrameType, IntraFramePeriod,
		RateControlMode, UsageType,
	},
	formats::{BgraSliceU8, YUVBuffer, YUVSource},
};
use std::borrow::Cow;
use std::sync::{
	Arc, Mutex,
	atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering},
	mpsc,
};

#[cfg(not(target_os = "linux"))]
use std::time::{Duration, Instant};

pub const MAX_RAW_BYTES: usize = 3840 * 2160 * 4;
pub const MAX_ENCODED_BYTES: usize = 2 * 1024 * 1024;

pub struct RawFrame {
	pub width: u32,
	pub height: u32,
	pub stride: usize,
	pub data: Vec<u8>,
}

pub struct EncodedFrame {
	pub codec: crate::StreamCodec,
	pub data: Vec<u8>,
	pub timestamp: u32,
	pub keyframe: bool,
	/// Settings of this picture when capture supports changing quality in place.
	pub settings: Option<Settings>,
}

#[cfg(any(test, not(target_os = "linux")))]
#[cfg(test)]
fn encoded_screen_frame(
	data: Vec<u8>,
	codec: crate::StreamCodec,
	timestamp: u32,
	keyframe: bool,
) -> EncodedFrame {
	EncodedFrame {
		data,
		codec,
		timestamp,
		keyframe,
		settings: None,
	}
}

/// Longest system-audio chunk accepted from the OS: 100 ms of 48 kHz stereo.
pub const MAX_AUDIO_SAMPLES: usize = 4800 * 2;

#[derive(Debug)]
pub struct AudioChunk {
	pub samples: Vec<f32>,
	/// Capture generation; old buffers must not cross an encryption transition.
	pub epoch: u64,
}

/// Tells whether a PulseAudio client name carries this process's ID.
///
/// CPAL names its PulseAudio client `cpal-pulseaudio-<pid>`. PipeWire's PulseAudio server keeps
/// that name while reporting the daemon as the stream's process, so such a proxied stream cannot
/// be recognised by its process ID or binary alone.
///
/// Visible to the crate because `examples/linux_screen.rs` includes `screen/audio_linux.rs` at the
/// crate root, where `super` is not this module.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn own_cpal_client(name: Option<&str>, pid: u32) -> bool {
	name.and_then(|name| name.strip_prefix("cpal-pulseaudio-"))
		.is_some_and(|rest| {
			rest.split(|c: char| !c.is_ascii_digit())
				.next()
				.and_then(|digits| digits.parse::<u32>().ok())
				== Some(pid)
		})
}

pub struct Video {
	pub settings: Settings,
	/// Maximum encoder target, in bits per second, shared by the encoder and transport.
	pub(crate) max_bitrate: u32,
	pub frames: tokio::sync::mpsc::Receiver<EncodedFrame>,
	pub ready: Arc<AtomicBool>,
	pub keyframe: Arc<AtomicBool>,
	/// Payload type of the codec currently negotiated for this outgoing stream.
	pub codec: Arc<AtomicU8>,
	/// Set when the active AV1 encoder fails and transport should withdraw AV1.
	pub av1_failed: Arc<AtomicBool>,
	/// Codec preference captured once when this share starts.
	pub(crate) requested_codec: crate::StreamCodec,
	/// Transport feedback target in bits per second, bounded by the selected quality.
	pub bitrate: Arc<AtomicU32>,
	/// Interleaved 48 kHz stereo system audio, present only when the share requested it.
	pub audio: Option<tokio::sync::mpsc::Receiver<AudioChunk>>,
	pub audio_epoch: Arc<AtomicU64>,
}

#[cfg(target_os = "windows")]
#[derive(Clone)]
struct WindowsCodecState {
	codec: Arc<AtomicU8>,
	av1_failed: Arc<AtomicBool>,
	requested_codec: crate::StreamCodec,
}

#[cfg(target_os = "windows")]
impl WindowsCodecState {
	fn negotiated_codec(&self) -> crate::StreamCodec {
		if self.codec.load(Ordering::Acquire) == crate::StreamCodec::Av1.payload() {
			crate::StreamCodec::Av1
		} else {
			crate::StreamCodec::H264
		}
	}
}

#[cfg(any(test, target_os = "windows"))]
fn av1_encoder_allowed(
	requested: crate::StreamCodec,
	negotiated: crate::StreamCodec,
	probe_succeeded: bool,
	failed: bool,
) -> bool {
	requested == crate::StreamCodec::Av1
		&& negotiated == crate::StreamCodec::Av1
		&& probe_succeeded
		&& !failed
}

/// Whether this platform can capture system audio with the screen.
pub fn audio_supported() -> bool {
	supported()
}

pub fn supported() -> bool {
	cfg!(any(
		target_os = "macos",
		target_os = "windows",
		target_os = "linux"
	))
}

/// Whether this platform can encode AV1. Each platform's probe runs under its own deadline.
pub(crate) fn av1_encode_probe() -> bool {
	#[cfg(target_os = "linux")]
	{
		gstreamer::probe_av1()
	}
	#[cfg(target_os = "windows")]
	{
		crate::video_encode::windows::probe_av1_cached()
	}
	#[cfg(not(any(target_os = "linux", target_os = "windows")))]
	{
		false
	}
}

pub fn sources() -> Result<Vec<Source>, &'static str> {
	#[cfg(target_os = "linux")]
	{
		let mut sources = vec![Source {
			id: SourceId::Portal,
			name: "Choose in the system picker".into(),
			width: 0,
			height: 0,
			refresh_hz: 0,
		}];
		if linux::x11_session() {
			sources.extend(linux::x11_sources(linux::x11_monitors()));
		}
		Ok(sources)
	}
	#[cfg(not(target_os = "linux"))]
	capture::sources()
}

pub struct Worker {
	stop: Arc<AtomicBool>,
	ready: Arc<AtomicBool>,
	preview: Arc<Mutex<Option<image::RgbaImage>>>,
	done: Option<mpsc::Receiver<Result<(), Cow<'static, str>>>>,
	#[cfg(target_os = "linux")]
	status: Arc<Mutex<&'static str>>,
	preview_visible: Arc<AtomicBool>,
	captured: Arc<AtomicBool>,
	#[cfg(target_os = "windows")]
	updates: mpsc::SyncSender<Change>,
}

pub type ChangeResult = Result<(), Cow<'static, str>>;

/// Commit capture or quality settings only after the replacement encoder is available.
#[cfg(any(target_os = "windows", test))]
fn install_live_encoder<T>(
	current: &mut Option<T>,
	replacement: Result<T, &'static str>,
	apply: impl FnOnce(),
) -> ChangeResult {
	let replacement = replacement?;
	apply();
	*current = Some(replacement);
	Ok(())
}

#[cfg(target_os = "windows")]
struct Change {
	settings: Settings,
	reply: mpsc::SyncSender<ChangeResult>,
}

#[cfg(target_os = "windows")]
struct PreparedSource {
	session: capture::Session,
	first_frame: RawFrame,
}

#[cfg(target_os = "windows")]
struct SourceChange {
	request: Change,
	cancel: Arc<AtomicBool>,
	deadline: Instant,
	task: Option<std::thread::JoinHandle<Result<PreparedSource, Cow<'static, str>>>>,
}

#[cfg(target_os = "windows")]
impl SourceChange {
	fn start(
		request: Change,
		audio: Option<tokio::sync::mpsc::Sender<AudioChunk>>,
		ready: Arc<AtomicBool>,
		audio_epoch: Arc<AtomicU64>,
	) -> Option<Self> {
		let cancel = Arc::new(AtomicBool::new(false));
		let worker_cancel = cancel.clone();
		let settings = request.settings;
		let deadline = Instant::now() + Duration::from_secs(15);
		let task = std::thread::Builder::new()
			.name("screen-source".into())
			.spawn(move || {
				let session = capture::Session::start(
					settings,
					audio,
					ready,
					audio_epoch,
					worker_cancel.clone(),
					false,
				)?;
				while !worker_cancel.load(Ordering::Acquire) && Instant::now() < deadline {
					if let Some(error) = session.failure() {
						return Err(error);
					}
					match session.frame(Duration::from_millis(100)) {
						Ok(first_frame) => {
							validate_frame(&first_frame)?;
							return Ok(PreparedSource {
								session,
								first_frame,
							});
						}
						Err(mpsc::RecvTimeoutError::Timeout) => {}
						Err(mpsc::RecvTimeoutError::Disconnected) => break,
					}
				}
				Err("No frames arrived from the selected source".into())
			});
		match task {
			Ok(task) => Some(Self {
				request,
				cancel,
				deadline,
				task: Some(task),
			}),
			Err(_) => {
				let _ = request
					.reply
					.try_send(Err("Could not start the selected source".into()));
				None
			}
		}
	}
}

#[cfg(target_os = "windows")]
impl Drop for SourceChange {
	fn drop(&mut self) {
		self.cancel.store(true, Ordering::Release);
		if let Some(task) = self.task.take() {
			let _ = task.join();
		}
	}
}

#[cfg(any(test, feature = "test-support"))]
impl Worker {
	/// Deterministic worker handle for lifecycle tests; no capture thread starts.
	#[doc(hidden)]
	pub fn synthetic(done: mpsc::Receiver<Result<(), Cow<'static, str>>>) -> Self {
		Self {
			stop: Arc::new(AtomicBool::new(false)),
			ready: Arc::new(AtomicBool::new(false)),
			preview: Arc::new(Mutex::new(None)),
			done: Some(done),
			#[cfg(target_os = "linux")]
			status: Arc::new(Mutex::new("")),
			preview_visible: Arc::new(AtomicBool::new(true)),
			captured: Arc::new(AtomicBool::new(false)),
			#[cfg(target_os = "windows")]
			updates: mpsc::sync_channel(1).0,
		}
	}
}

impl Worker {
	pub fn start(
		settings: Settings,
		wake: impl Fn() + Send + 'static,
	) -> Result<(Self, Video), &'static str> {
		if !settings.valid() || !supported() {
			return Err("Screen sharing is unavailable for these settings or this platform");
		}
		let requested_codec =
			crate::StreamCodec::requested(std::env::var("SEREIN_STREAM_CODEC").ok().as_deref());
		let stop = Arc::new(AtomicBool::new(false));
		let ready = Arc::new(AtomicBool::new(false));
		let audio_epoch = Arc::new(AtomicU64::new(0));
		let worker_audio_epoch = audio_epoch.clone();
		let keyframe = Arc::new(AtomicBool::new(true));
		let max_bitrate = maximum_bitrate(settings);
		let bitrate = Arc::new(AtomicU32::new(max_bitrate));
		let worker_bitrate = bitrate.clone();
		let preview = Arc::new(Mutex::new(None));
		let worker_preview = preview.clone();
		#[cfg(target_os = "linux")]
		let status = Arc::new(Mutex::new("Choose a screen or window in the system picker"));
		#[cfg(target_os = "linux")]
		let worker_status = status.clone();
		let preview_visible = Arc::new(AtomicBool::new(true));
		let worker_preview_visible = preview_visible.clone();
		let captured = Arc::new(AtomicBool::new(false));
		let worker_captured = captured.clone();
		// A few frames of slack absorbs send jitter without forcing keyframes on every hiccup.
		let (send, frames) = tokio::sync::mpsc::channel(3);
		let (complete, done) = mpsc::sync_channel(1);
		let (audio_send, audio) = if settings.audio && audio_supported() {
			let (send, receive) = tokio::sync::mpsc::channel(4);
			(Some(send), Some(receive))
		} else {
			(None, None)
		};
		let (worker_stop, worker_ready, worker_keyframe) =
			(stop.clone(), ready.clone(), keyframe.clone());
		let codec = Arc::new(AtomicU8::new(crate::StreamCodec::H264.payload()));
		let av1_failed = Arc::new(AtomicBool::new(false));
		#[cfg(target_os = "windows")]
		let worker_codec_state = WindowsCodecState {
			codec: codec.clone(),
			av1_failed: av1_failed.clone(),
			requested_codec,
		};
		#[cfg(target_os = "linux")]
		let worker_codes = linux::Codes {
			codec: codec.clone(),
			av1_failed: av1_failed.clone(),
			requested_codec,
		};
		#[cfg(target_os = "windows")]
		let (updates, worker_updates) = mpsc::sync_channel(1);
		let teardown = crate::teardown::Thread::start();
		std::thread::Builder::new()
			.name("screen-encoder".into())
			.spawn(move || {
				// Declared first so it is released last, after the pipeline and encoder.
				let _teardown = teardown;
				// The MFT event poll and capture pacing sleep 1 ms at a time.
				let _resolution = crate::timer::Resolution::acquire();
				let finished_ready = worker_ready.clone();
				#[cfg(target_os = "linux")]
				let result = linux::run(
					settings,
					worker_stop,
					worker_ready,
					worker_keyframe,
					worker_codes,
					worker_bitrate,
					send,
					audio_send,
					worker_audio_epoch,
					worker_preview,
					worker_status,
					worker_preview_visible,
					worker_captured,
					&wake,
				)
				.map_err(Cow::Borrowed);
				#[cfg(not(target_os = "linux"))]
				let result = encode_loop(
					settings,
					#[cfg(target_os = "windows")]
					worker_updates,
					worker_stop,
					worker_ready,
					worker_keyframe,
					#[cfg(target_os = "windows")]
					worker_codec_state,
					worker_bitrate,
					send,
					audio_send,
					worker_audio_epoch,
					worker_preview,
					worker_preview_visible,
					worker_captured,
					&wake,
				);
				finished_ready.store(false, Ordering::Release);
				// The desktop only shows the latest status, which a later stop overwrites.
				// Name the cause once so a share that ends by itself is never a mystery.
				if std::env::var_os("SEREIN_VOICE_DIAGNOSTICS").is_some_and(|value| value == "1") {
					match &result {
						Ok(()) => eprintln!("[Serein voice Screen] capture_stopped=ok"),
						Err(reason) => eprintln!("[Serein voice Screen] capture_stopped={reason}"),
					}
				}
				let _ = complete.try_send(result);
				wake();
			})
			.map_err(|_| "Could not start screen capture worker")?;
		Ok((
			Self {
				stop,
				ready: ready.clone(),
				preview,
				done: Some(done),
				#[cfg(target_os = "linux")]
				status,
				preview_visible,
				captured,
				#[cfg(target_os = "windows")]
				updates,
			},
			Video {
				settings,
				max_bitrate,
				frames,
				ready,
				keyframe,
				codec,
				requested_codec,
				av1_failed,
				bitrate,
				audio,
				audio_epoch,
			},
		))
	}

	pub fn reconfigure(
		&self,
		settings: Settings,
	) -> Result<mpsc::Receiver<ChangeResult>, &'static str> {
		#[cfg(target_os = "windows")]
		{
			if !settings.valid()
				|| !matches!(settings.source, SourceId::Display(_) | SourceId::Window(_))
			{
				return Err("Invalid screen share settings");
			}
			let (reply, result) = mpsc::sync_channel(1);
			self.updates
				.try_send(Change { settings, reply })
				.map_err(|_| "Could not update the current screen share")?;
			Ok(result)
		}
		#[cfg(not(target_os = "windows"))]
		{
			let _ = settings;
			Err("Changing a live share is unavailable on this platform")
		}
	}

	pub fn set_preview_visible(&self, visible: bool) {
		self.preview_visible.store(visible, Ordering::Release);
	}

	/// True after capture has produced one frame. Linux can be waiting on the system picker before that.
	pub fn captured(&self) -> bool {
		self.captured.load(Ordering::Acquire)
	}

	pub fn capture_status(&self) -> Option<&'static str> {
		#[cfg(target_os = "linux")]
		return self.status.try_lock().ok().map(|status| *status);
		#[cfg(not(target_os = "linux"))]
		None
	}

	/// How the share ended, once it has. The reason is owned because it can carry a Windows
	/// error code that is only known at run time.
	pub fn result(&self) -> Option<Result<(), Cow<'static, str>>> {
		self.done.as_ref()?.try_recv().ok()
	}

	/// One local RGBA image at the captured size, replaced at the chosen frame rate while visible.
	pub fn take_preview(&self) -> Option<image::RgbaImage> {
		self.preview.try_lock().ok()?.take()
	}

	/// Stops the worker and hands over the channel that reports how it ended.
	pub fn shutdown(mut self) -> mpsc::Receiver<Result<(), Cow<'static, str>>> {
		self.done.take().expect("screen worker completion")
	}
}

pub(crate) fn maximum_bitrate(settings: Settings) -> u32 {
	#[cfg(target_os = "windows")]
	return capped_bitrate(
		settings.bit_rate(),
		std::env::var("SEREIN_SCREEN_MAX_BITRATE_KBPS")
			.ok()
			.as_deref(),
	);
	#[cfg(not(target_os = "windows"))]
	settings.bit_rate()
}

impl Drop for Worker {
	fn drop(&mut self) {
		self.ready.store(false, Ordering::Release);
		self.stop.store(true, Ordering::Release);
	}
}

#[cfg(any(test, target_os = "windows"))]
fn capped_bitrate(preset: u32, kbps: Option<&str>) -> u32 {
	kbps.and_then(|value| value.parse::<u32>().ok())
		.filter(|&value| (250..=16_000).contains(&value))
		.map_or(preset, |value| preset.min(value * 1000))
}

/// Captures, encodes and sends frames until the share stops or capture fails. A failure's
/// reason is owned so it can carry the Windows error code of a failed audio capture.
#[cfg(not(target_os = "linux"))]
#[allow(clippy::too_many_arguments)] // Media outputs of one explicitly started capture.
fn encode_loop(
	settings: Settings,
	#[cfg(target_os = "windows")] updates: mpsc::Receiver<Change>,
	stop: Arc<AtomicBool>,
	ready: Arc<AtomicBool>,
	keyframe: Arc<AtomicBool>,
	#[cfg(target_os = "windows")] codec_state: WindowsCodecState,
	bitrate: Arc<AtomicU32>,
	send: tokio::sync::mpsc::Sender<EncodedFrame>,
	audio: Option<tokio::sync::mpsc::Sender<AudioChunk>>,
	audio_epoch: Arc<AtomicU64>,
	preview: Arc<Mutex<Option<image::RgbaImage>>>,
	preview_visible: Arc<AtomicBool>,
	captured: Arc<AtomicBool>,
	wake: &impl Fn(),
) -> Result<(), Cow<'static, str>> {
	if stop.load(Ordering::Acquire) || send.is_closed() {
		return Ok(());
	}
	let origin = Instant::now();
	#[cfg(not(target_os = "windows"))]
	let (raw_send, raw) = mpsc::sync_channel(1);
	#[cfg(not(target_os = "windows"))]
	let capture_stop = Arc::new(AtomicBool::new(false));
	#[cfg(target_os = "windows")]
	let mut native = capture::Session::start(
		settings,
		audio.clone(),
		ready.clone(),
		audio_epoch.clone(),
		stop.clone(),
		true,
	)?;
	// The worker's stop also reaches a pending macOS picker, so call teardown closes it now.
	#[cfg(not(target_os = "windows"))]
	let _native = capture::Capture::start(
		settings,
		raw_send,
		audio,
		capture_stop.clone(),
		ready.clone(),
		audio_epoch,
		stop.clone(),
	)?;
	let mut encoding = None;
	#[cfg(target_os = "windows")]
	let mut settings = settings;
	#[cfg(target_os = "windows")]
	let mut source_change: Option<SourceChange> = None;
	#[cfg(target_os = "windows")]
	let mut encoding_for = None;
	let mut first_frame_deadline = Some(Instant::now() + Duration::from_secs(15));
	#[cfg(not(target_os = "windows"))]
	let mut next_frame = Instant::now();
	#[cfg(not(target_os = "windows"))]
	let interval = Duration::from_secs_f64(1.0 / f64::from(settings.fps));
	let mut latest_frame = None;
	let mut preview_shown = preview_visible.load(Ordering::Acquire);

	while !stop.load(Ordering::Acquire) && !send.is_closed() {
		#[cfg(target_os = "windows")]
		let incoming = {
			let mut first_frame = None;
			if let Some(change) = &source_change
				&& Instant::now() >= change.deadline
				&& change.task.as_ref().is_some_and(|task| !task.is_finished())
			{
				change.cancel.store(true, Ordering::Release);
			}
			if source_change
				.as_ref()
				.and_then(|change| change.task.as_ref())
				.is_some_and(std::thread::JoinHandle::is_finished)
			{
				let mut change = source_change.take().expect("completed source change");
				let result = change
					.task
					.take()
					.expect("source change task")
					.join()
					.unwrap_or_else(|_| Err("The screen source worker stopped".into()))
					.and_then(|prepared| match prepared.session.failure() {
						Some(error) => Err(error),
						None => Ok(prepared),
					});
				let result = if change.cancel.load(Ordering::Acquire) {
					Err("The new screen source did not start in time".into())
				} else {
					result
				};
				if stop.load(Ordering::Acquire) || send.is_closed() {
					break;
				}
				let result = result.and_then(|prepared| {
					let chosen = change.request.settings;
					let replacement = ScreenEncoder::prepare_live_change(
						chosen,
						encoder_bitrate(&bitrate, chosen),
						Some(&prepared.first_frame),
						&codec_state,
						codec_state.negotiated_codec(),
					);
					install_live_encoder(
						&mut encoding,
						replacement.map(ScreenEncoder::installed),
						|| {
							// Once the old capture stops, discard any audio already queued by it.
							drop(std::mem::replace(&mut native, prepared.session));
							audio_epoch.fetch_add(1, Ordering::AcqRel);
							native.start_audio();
							settings = chosen;
							latest_frame = None;
							keyframe.store(true, Ordering::Release);
							first_frame = Some(prepared.first_frame);
						},
					)
				});
				let _ = change.request.reply.try_send(result);
				wake();
			}
			if source_change.is_none()
				&& let Ok(request) = updates.try_recv()
			{
				if request.settings.audio != settings.audio
					|| request.settings.cursor != settings.cursor
				{
					let _ = request.reply.try_send(Err(
						"The live share's audio and cursor settings are fixed".into(),
					));
					wake();
				} else if request.settings.source == settings.source {
					let chosen = request.settings;
					let result = if chosen == settings {
						Ok(())
					} else {
						let replacement = ScreenEncoder::prepare_live_change(
							chosen,
							encoder_bitrate(&bitrate, chosen),
							latest_frame.as_ref(),
							&codec_state,
							codec_state.negotiated_codec(),
						);
						install_live_encoder(
							&mut encoding,
							replacement.map(ScreenEncoder::installed),
							|| {
								settings = chosen;
								native.set_quality(chosen);
								keyframe.store(true, Ordering::Release);
							},
						)
					};
					let _ = request.reply.try_send(result);
					wake();
				} else {
					source_change = SourceChange::start(
						request,
						audio.clone(),
						ready.clone(),
						audio_epoch.clone(),
					);
					wake();
				}
			}
			if let Some(frame) = first_frame {
				Ok(frame)
			} else if let Some(error) = native.failure() {
				if source_change.is_none() {
					return Err(error);
				}
				std::thread::sleep(Duration::from_millis(20));
				Err(mpsc::RecvTimeoutError::Timeout)
			} else {
				native.frame(Duration::from_millis(100))
			}
		};
		#[cfg(not(target_os = "windows"))]
		let incoming = {
			if capture_stop.load(Ordering::Acquire) {
				return Err("The selected screen or window stopped sharing".into());
			}
			raw.recv_timeout(Duration::from_millis(100))
		};
		let frame = match incoming {
			Ok(frame) => Some(frame),
			Err(_) if stop.load(Ordering::Acquire) || send.is_closed() => break,
			Err(mpsc::RecvTimeoutError::Timeout)
				if first_frame_deadline.is_none_or(|deadline| Instant::now() < deadline) =>
			{
				None
			}
			Err(_) => {
				return Err(
					"No screen frames received; check screen recording permission and the selected source"
						.into(),
				);
			}
		};
		if stop.load(Ordering::Acquire) || send.is_closed() {
			break;
		}
		let now = Instant::now();
		let visible = preview_visible.load(Ordering::Acquire);
		let resumed = visible && !preview_shown;
		preview_shown = visible;
		if let Some(frame) = &frame {
			if first_frame_deadline.take().is_some() {
				captured.store(true, Ordering::Release);
			}
			if !visible {
				if let Ok(mut slot) = preview.try_lock() {
					slot.take();
				}
			} else {
				let image = preview_frame(frame)?;
				if let Ok(mut slot) = preview.try_lock() {
					*slot = Some(image);
				}
				wake();
			}
		} else if resumed && let Some(frame) = &latest_frame {
			// A change-driven capture does not emit again while the picture is still.
			// The encode path already kept that frame.
			let image = preview_frame(frame)?;
			if let Ok(mut slot) = preview.try_lock() {
				*slot = Some(image);
			}
			wake();
		}
		let encode = retain_screen_frame(
			&mut latest_frame,
			frame,
			ready.load(Ordering::Acquire),
			keyframe.load(Ordering::Acquire),
		)?;
		// Local capture remains available while alone; only secure media is encoded or queued.
		if !ready.load(Ordering::Acquire) {
			encoding = None;
			#[cfg(target_os = "windows")]
			{
				encoding_for = None;
			}
			keyframe.store(true, Ordering::Release);
			continue;
		}
		if !encode {
			continue;
		}
		// Windows already paces at the capture callback. A second clock here would discard
		// admitted pictures when GPU readback or worker wakeup varies from one frame to the next.
		#[cfg(not(target_os = "windows"))]
		{
			if now + Duration::from_millis(2) < next_frame {
				continue;
			}
			next_frame = (next_frame + interval).max(now + interval / 2);
		}
		// Drop before encoding while the transport is behind, so the encoder never references
		// a picture the receiver did not get.
		if send.capacity() == 0 {
			continue;
		}
		let target = encoder_bitrate(&bitrate, settings);
		#[cfg(target_os = "windows")]
		let encoder_codec = codec_state.negotiated_codec();
		#[cfg(target_os = "windows")]
		if encoding_for != Some(encoder_codec) {
			encoding = None;
			encoding_for = Some(encoder_codec);
			keyframe.store(true, Ordering::Release);
		}
		if encoding.is_none() {
			#[cfg(target_os = "windows")]
			{
				encoding = Some(ScreenEncoder::new(
					settings,
					target,
					&codec_state,
					encoder_codec,
				)?);
			}
			#[cfg(target_os = "macos")]
			{
				encoding = Some(ScreenEncoder::new(settings, target)?);
			}
		}
		if encoding
			.as_mut()
			.expect("secure screen encoder")
			.set_bitrate(target)?
		{
			keyframe.store(true, Ordering::Release);
		}
		// Retain one current source snapshot, never encoded media, for a viewer's keyframe
		// request on an unchanged desktop. VideoToolbox takes packed BGRA at the stream size
		// (ScreenCaptureKit already scales); other encoders convert the source in one pass.
		#[cfg(target_os = "macos")]
		{
			let pixels = fit_frame(
				latest_frame.take().expect("latest screen frame"),
				settings.width,
				settings.height,
			)?;
			latest_frame = Some(RawFrame {
				width: settings.width,
				height: settings.height,
				stride: settings.width as usize * 4,
				data: pixels,
			});
		}
		let force_keyframe = keyframe.swap(false, Ordering::AcqRel);
		let (data, is_keyframe, codec) = encoding.as_mut().expect("secure screen encoder").encode(
			latest_frame.as_ref().expect("latest screen frame"),
			force_keyframe,
		)?;
		if force_keyframe && (data.is_empty() || !is_keyframe) {
			keyframe.store(true, Ordering::Release);
		}
		if data.is_empty() {
			continue;
		}
		if !ready.load(Ordering::Acquire) || stop.load(Ordering::Acquire) {
			continue;
		}
		let frame = EncodedFrame {
			data,
			codec,
			// A slow encode delays delivery without changing the picture's media timestamp.
			timestamp: (now.duration_since(origin).as_micros() * 90 / 1000) as u32,
			keyframe: is_keyframe,
			settings: cfg!(target_os = "windows").then_some(settings),
		};
		if send.try_send(frame).is_err() {
			keyframe.store(true, Ordering::Release);
		}
	}
	#[cfg(not(target_os = "windows"))]
	capture_stop.store(true, Ordering::Release);
	Ok(())
}

#[cfg(not(target_os = "linux"))]
fn encoder_bitrate(bitrate: &AtomicU32, settings: Settings) -> u32 {
	bitrate
		.load(Ordering::Acquire)
		.clamp(250_000, settings.bit_rate())
}

#[cfg(any(test, not(target_os = "linux")))]
fn retain_screen_frame(
	latest: &mut Option<RawFrame>,
	frame: Option<RawFrame>,
	ready: bool,
	keyframe: bool,
) -> Result<bool, &'static str> {
	let fresh = frame.is_some();
	if let Some(frame) = frame {
		validate_frame(&frame)?;
		*latest = Some(frame);
	}
	Ok(ready && latest.is_some() && (fresh || keyframe))
}

/// Screen encoder preferring hardware Media Foundation H.264/AV1 on Windows and VideoToolbox
/// H.264 on macOS, with OpenH264 as the H.264 fallback.
#[cfg(not(target_os = "linux"))]
struct ScreenEncoder {
	diagnostics: crate::diagnostics::EncoderRegistration,
	color_workers: convert::Workers,
	software: Option<Encoder>,
	/// Reused I420 picture for openh264.
	i420: Vec<u8>,
	hardware: Option<crate::video_encode::hardware::Encoder>,
	output_codec: crate::StreamCodec,
	#[cfg(target_os = "windows")]
	codec_state: WindowsCodecState,
	#[cfg(target_os = "windows")]
	negotiated_codec: crate::StreamCodec,
	settings: Settings,
	bitrate: u32,
	/// Built for a live change, not yet installed: it must not withdraw the running share's
	/// AV1 before it replaces the encoder, and it keeps a deferred AV1 failure private so a
	/// rejected replacement never withdraws the running share's AV1. Only Windows has a live
	/// codec withdrawal.
	#[cfg(target_os = "windows")]
	provisional: bool,
}

#[cfg(not(target_os = "linux"))]
impl ScreenEncoder {
	#[cfg(target_os = "windows")]
	fn prepare_live_change(
		settings: Settings,
		bitrate: u32,
		frame: Option<&RawFrame>,
		codec_state: &WindowsCodecState,
		negotiated_codec: crate::StreamCodec,
	) -> Result<Self, &'static str> {
		let mut encoder = Self::new(settings, bitrate, codec_state, negotiated_codec)?;
		encoder.provisional = true;
		if let Some(frame) = frame {
			// OpenH264 initializes at the first picture size. Try it before retiring the
			// current encoder, then request a fresh keyframe for the transport.
			encoder.encode(frame, true)?;
		}
		Ok(encoder)
	}

	/// Reports a failed live change once it is installed: the running encoder is gone, so
	/// the transport must withdraw AV1. A provisional encoder reports nothing until then.
	#[cfg(target_os = "windows")]
	fn installed(mut self) -> Self {
		if self.provisional
			&& self.negotiated_codec == crate::StreamCodec::Av1
			&& self.output_codec != crate::StreamCodec::Av1
		{
			self.codec_state.av1_failed.store(true, Ordering::Release);
		}
		self.provisional = false;
		self
	}

	fn new(
		settings: Settings,
		bitrate: u32,
		#[cfg(target_os = "windows")] codec_state: &WindowsCodecState,
		#[cfg(target_os = "windows")] negotiated_codec: crate::StreamCodec,
	) -> Result<Self, &'static str> {
		let config = crate::video_encode::Config {
			width: settings.width,
			height: settings.height,
			fps: settings.fps,
			bit_rate: bitrate,
			max_bytes: MAX_ENCODED_BYTES,
			profile: crate::video_encode::Profile::Main,
		};
		#[cfg(target_os = "macos")]
		let hardware = crate::video_encode::hardware::Encoder::new(
			config,
			crate::video_encode::SourceFormat::Bgra,
		)
		.ok();
		#[cfg(target_os = "macos")]
		let output_codec = crate::StreamCodec::H264;
		#[cfg(target_os = "windows")]
		let (hardware, output_codec) = {
			let failed = codec_state.av1_failed.load(Ordering::Acquire);
			let probe_succeeded = if codec_state.requested_codec == crate::StreamCodec::Av1
				&& negotiated_codec == crate::StreamCodec::Av1
				&& !failed
			{
				crate::video_encode::windows::probe_av1_cached()
			} else {
				false
			};
			let use_av1 = av1_encoder_allowed(
				codec_state.requested_codec,
				negotiated_codec,
				probe_succeeded,
				failed,
			);
			if negotiated_codec == crate::StreamCodec::Av1 && !use_av1 {
				codec_state.av1_failed.store(true, Ordering::Release);
			}
			if use_av1 {
				match crate::video_encode::hardware::Encoder::new_av1(config) {
					Ok(encoder) => (Some(encoder), crate::StreamCodec::Av1),
					Err(_) => {
						codec_state.av1_failed.store(true, Ordering::Release);
						(
							crate::video_encode::hardware::Encoder::new(config).ok(),
							crate::StreamCodec::H264,
						)
					}
				}
			} else {
				(
					crate::video_encode::hardware::Encoder::new(config).ok(),
					crate::StreamCodec::H264,
				)
			}
		};
		let software = if hardware.is_none() {
			Some(encoder(settings, bitrate)?)
		} else {
			None
		};
		Ok(Self {
			diagnostics: crate::diagnostics::EncoderRegistration::new(true, hardware.is_some()),
			color_workers: convert::Workers::new(),
			software,
			i420: Vec::new(),
			hardware,
			output_codec,
			#[cfg(target_os = "windows")]
			codec_state: codec_state.clone(),
			#[cfg(target_os = "windows")]
			negotiated_codec,
			settings,
			bitrate,
			#[cfg(target_os = "windows")]
			provisional: false,
		})
	}
}

#[cfg(not(target_os = "linux"))]
impl ScreenEncoder {
	fn set_bitrate(&mut self, bitrate: u32) -> Result<bool, &'static str> {
		if self.bitrate == bitrate {
			return Ok(false);
		}
		if self
			.hardware
			.as_mut()
			.is_some_and(|encoder| encoder.set_bitrate(bitrate).is_ok())
		{
			self.bitrate = bitrate;
			return Ok(false);
		}
		if self.hardware.is_none() {
			// OpenH264 exposes no safe runtime bitrate setter, and a restart costs an IDR:
			// follow only large moves so gradual recovery cannot cause a keyframe per second.
			if !software_rate_change(self.bitrate, bitrate) {
				return Ok(false);
			}
			self.software = Some(encoder(self.settings, bitrate)?);
			self.bitrate = bitrate;
		} else {
			// Reopen native encoders that refuse a live rate change at the target rate.
			// Release scarce hardware sessions before requesting their replacement.
			self.hardware = None;
			let settings = self.settings;
			#[cfg(target_os = "windows")]
			let replacement =
				Self::new(settings, bitrate, &self.codec_state, self.negotiated_codec)?;
			#[cfg(target_os = "macos")]
			let replacement = Self::new(settings, bitrate)?;
			*self = replacement;
		}
		Ok(true)
	}

	fn encode(
		&mut self,
		frame: &RawFrame,
		force_keyframe: bool,
	) -> Result<(Vec<u8>, bool, crate::StreamCodec), &'static str> {
		let (width, height) = (self.settings.width as usize, self.settings.height as usize);
		let mut software_force = force_keyframe;
		#[cfg(target_os = "macos")]
		if let Some(hardware) = self.hardware.as_mut() {
			#[cfg(target_os = "macos")]
			let encoded = hardware.encode(&frame.data, (width, height), force_keyframe);
			#[cfg(target_os = "windows")]
			let encoded = hardware.encode_with(width * height * 3 / 2, force_keyframe, |picture| {
				convert::bgra_to_yuv420(
					&self.color_workers,
					frame,
					width,
					height,
					convert::Chroma::Interleaved,
					picture,
				)
			});
			if let Ok((data, keyframe)) = encoded {
				return Ok((data, keyframe, self.output_codec));
			}
			self.hardware = None;
			self.diagnostics.set(None);
			self.software = Some(encoder(self.settings, self.bitrate)?);
			self.diagnostics.set(Some(false));
			software_force = true;
		}
		#[cfg(target_os = "windows")]
		if self.hardware.is_some() {
			let encode_hardware = |hardware: &mut crate::video_encode::hardware::Encoder,
			                       force_keyframe| {
				hardware.encode_with(width * height * 3 / 2, force_keyframe, |picture| {
					convert::bgra_to_yuv420(
						frame,
						width,
						height,
						convert::Chroma::Interleaved,
						picture,
					)
				})
			};
			let encoded = encode_hardware(
				self.hardware.as_mut().expect("hardware encoder"),
				force_keyframe,
			);
			if let Ok((data, keyframe)) = encoded {
				return Ok((data, keyframe, self.output_codec));
			}
			self.hardware = None;
			self.diagnostics.set(None);
			if self.output_codec == crate::StreamCodec::Av1 {
				if !self.provisional {
					self.codec_state.av1_failed.store(true, Ordering::Release);
				}
				self.output_codec = crate::StreamCodec::H264;
				let config = crate::video_encode::Config {
					width: self.settings.width,
					height: self.settings.height,
					fps: self.settings.fps,
					bit_rate: self.bitrate,
					max_bytes: MAX_ENCODED_BYTES,
					profile: crate::video_encode::Profile::Main,
				};
				self.hardware = crate::video_encode::hardware::Encoder::new(config).ok();
				if let Some(hardware) = self.hardware.as_mut()
					&& let Ok((data, keyframe)) = encode_hardware(hardware, true)
				{
					self.diagnostics.set(Some(true));
					return Ok((data, keyframe, crate::StreamCodec::H264));
				}
				self.hardware = None;
			}
			// The viewer must restart from a keyframe once OpenH264 takes over.
			self.software = Some(encoder(self.settings, self.bitrate)?);
			self.diagnostics.set(Some(false));
			software_force = true;
		}
		self.i420.resize(width * height * 3 / 2, 0);
		convert::bgra_to_yuv420(
			&self.color_workers,
			frame,
			width,
			height,
			convert::Chroma::Planar,
			&mut self.i420,
		)?;
		let (y, chroma) = self.i420.split_at(width * height);
		let (u, v) = chroma.split_at(width * height / 4);
		let (data, keyframe) = encode_yuv(
			self.software.as_mut().expect("software screen encoder"),
			&openh264::formats::YUVSlices::new(
				(y, u, v),
				(width, height),
				(width, width / 2, width / 2),
			),
			software_force,
		)?;
		Ok((data, keyframe, self.output_codec))
	}
}

/// Whether a software encoder should restart for a new transport target.
#[cfg_attr(target_os = "linux", allow(dead_code))]
pub(crate) fn software_rate_change(current: u32, target: u32) -> bool {
	// Always honor congestion cuts of at least 15%; grow in 25% steps.
	u64::from(target) * 100 <= u64::from(current) * 85
		|| u64::from(target) * 100 >= u64::from(current) * 125
}

#[cfg(any(target_os = "windows", test))]
pub(crate) fn i420_to_nv12(
	y: &[u8],
	u: &[u8],
	v: &[u8],
	output: &mut [u8],
) -> Result<(), &'static str> {
	if u.len() != v.len() || y.len() != u.len() * 4 || output.len() != y.len() + u.len() + v.len() {
		return Err("Invalid screen encoder color planes");
	}
	output[..y.len()].copy_from_slice(y);
	for (pair, (&u, &v)) in output[y.len()..]
		.as_chunks_mut::<2>()
		.0
		.iter_mut()
		.zip(u.iter().zip(v))
	{
		pair.copy_from_slice(&[u, v]);
	}
	Ok(())
}

pub(super) fn encoder(settings: Settings, bitrate: u32) -> Result<Encoder, &'static str> {
	let config = EncoderConfig::new()
		.bitrate(BitRate::from_bps(
			bitrate.clamp(250_000, settings.bit_rate()),
		))
		.max_frame_rate(FrameRate::from_hz(settings.fps as f32))
		.usage_type(UsageType::ScreenContentRealTime)
		.rate_control_mode(RateControlMode::Bitrate)
		.complexity(if cfg!(target_os = "windows") {
			Complexity::Low
		} else {
			Complexity::Medium
		})
		.num_threads(encoder_threads())
		.intra_frame_period(IntraFramePeriod::from_num_frames(settings.fps * 2));
	Encoder::with_api_config(OpenH264API::from_source(), config)
		.map_err(|_| "Screen video encoder is unavailable")
}

fn encoder_threads() -> u16 {
	std::thread::available_parallelism().map_or(2, |count| count.get().clamp(2, 8) as u16)
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(super) fn encode_pixels(
	encoder: &mut Encoder,
	yuv: &mut YUVBuffer,
	pixels: &[u8],
	dimensions: (usize, usize),
	force_keyframe: bool,
) -> Result<(Vec<u8>, bool), &'static str> {
	yuv.read_bgra8(BgraSliceU8::new(pixels, dimensions));
	encode_yuv(encoder, yuv, force_keyframe)
}

fn encode_yuv(
	encoder: &mut Encoder,
	yuv: &impl YUVSource,
	force_keyframe: bool,
) -> Result<(Vec<u8>, bool), &'static str> {
	if force_keyframe {
		encoder.force_intra_frame();
	}
	let encoded = encoder
		.encode(yuv)
		.map_err(|_| "Screen video encoding failed")?;
	let is_keyframe = matches!(encoded.frame_type(), FrameType::IDR);
	let mut encoded_len = 0usize;
	for layer_index in 0..encoded.num_layers() {
		let layer = encoded
			.layer(layer_index)
			.ok_or("Screen video encoder returned an invalid layer")?;
		for nal_index in 0..layer.nal_count() {
			encoded_len = encoded_len
				.checked_add(
					layer
						.nal_unit(nal_index)
						.ok_or("Screen video encoder returned an invalid NAL")?
						.len(),
				)
				.filter(|length| *length <= MAX_ENCODED_BYTES)
				.ok_or("Encoded screen frame exceeds the sharing limit; choose a lower quality")?;
		}
	}
	let mut data = Vec::with_capacity(encoded_len);
	encoded.write_vec(&mut data);
	Ok((data, is_keyframe))
}

fn validate_frame(frame: &RawFrame) -> Result<(usize, usize), &'static str> {
	let row_bytes = (frame.width as usize)
		.checked_mul(4)
		.ok_or("Screen capture returned an unsupported frame size")?;
	let required = frame
		.stride
		.checked_mul(frame.height as usize)
		.ok_or("Screen capture returned an unsupported frame size")?;
	if frame.width == 0
		|| frame.height == 0
		|| frame.width > 3840
		|| frame.height > 2160
		|| frame.data.len() > MAX_RAW_BYTES
		|| frame.stride < row_bytes
		|| required > frame.data.len()
	{
		return Err("Screen capture returned an unsupported frame size");
	}

	Ok((row_bytes, required))
}

pub(super) fn preview_frame(frame: &RawFrame) -> Result<image::RgbaImage, &'static str> {
	let (row_bytes, _) = validate_frame(frame)?;
	let mut image = image::RgbaImage::new(frame.width, frame.height);
	for (y, row) in image.chunks_mut(frame.width as usize * 4).enumerate() {
		let start = y * frame.stride;
		let (dst_pixels, _) = row.as_chunks_mut::<4>();
		let (src_pixels, _) = frame.data[start..start + row_bytes].as_chunks::<4>();
		for (dst, src) in dst_pixels.iter_mut().zip(src_pixels) {
			*dst = [src[2], src[1], src[0], 255];
		}
	}
	Ok(image)
}

#[cfg(any(test, target_os = "macos"))]
fn fit_frame(frame: RawFrame, width: u32, height: u32) -> Result<Vec<u8>, &'static str> {
	let (row_bytes, required) = validate_frame(&frame)?;

	let mut packed = if frame.stride == row_bytes {
		frame.data
	} else {
		let mut packed = Vec::with_capacity(row_bytes * frame.height as usize);
		for row in frame.data[..required].chunks_exact(frame.stride) {
			packed.extend_from_slice(&row[..row_bytes]);
		}
		packed
	};
	packed.truncate(row_bytes * frame.height as usize);
	if frame.width == width && frame.height == height {
		return Ok(packed);
	}
	let image = image::RgbaImage::from_raw(frame.width, frame.height, packed)
		.ok_or("Invalid screen frame")?;
	let scale = (f64::from(width) / f64::from(frame.width))
		.min(f64::from(height) / f64::from(frame.height));
	let (scaled_width, scaled_height) = (
		(f64::from(frame.width) * scale).round().max(1.0) as u32,
		(f64::from(frame.height) * scale).round().max(1.0) as u32,
	);
	let scaled = image::imageops::resize(
		&image,
		scaled_width,
		scaled_height,
		image::imageops::FilterType::Triangle,
	);
	let mut output = image::RgbaImage::new(width, height);
	image::imageops::replace(
		&mut output,
		&scaled,
		i64::from((width - scaled_width) / 2),
		i64::from((height - scaled_height) / 2),
	);
	Ok(output.into_raw())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn failed_live_encoder_keeps_the_current_capture_and_allows_retry() {
		let mut source = SourceId::Display(1);
		let mut active = Some("display encoder");
		let switch_to_window = || source = SourceId::Window(2);
		let result =
			install_live_encoder(&mut active, Err("Encoder unavailable"), switch_to_window);

		assert_eq!(result.unwrap_err(), "Encoder unavailable");
		assert_eq!(source, SourceId::Display(1));
		assert_eq!(active, Some("display encoder"));

		install_live_encoder(&mut active, Ok("window encoder"), || {
			source = SourceId::Window(2)
		})
		.unwrap();
		assert_eq!(source, SourceId::Window(2));
		assert_eq!(active, Some("window encoder"));
	}

	#[test]
	fn own_cpal_client_name_carries_the_owning_process_id() {
		assert!(own_cpal_client(Some("cpal-pulseaudio-27190"), 27190));
		// PipeWire may append a stream suffix after the process ID.
		assert!(own_cpal_client(Some("cpal-pulseaudio-27190-call"), 27190));
		assert!(!own_cpal_client(Some("cpal-pulseaudio-271901"), 27190));
		assert!(!own_cpal_client(Some("cpal-pulseaudio-1995"), 27190));
		assert!(!own_cpal_client(Some("cpal-pulseaudio-"), 27190));
		assert!(!own_cpal_client(Some("cpal-pulseaudio-game"), 27190));
		assert!(!own_cpal_client(Some("serein"), 27190));
		assert!(!own_cpal_client(None, 27190));
	}

	#[test]
	fn bitrate_override_can_lower_but_not_raise_the_screen_preset() {
		assert_eq!(capped_bitrate(8_000_000, Some("4000")), 4_000_000);
		assert_eq!(capped_bitrate(2_000_000, Some("4000")), 2_000_000);
		assert_eq!(capped_bitrate(8_000_000, Some("10")), 8_000_000);
	}

	#[test]
	fn idle_screen_keyframe_uses_latest_snapshot_only_when_ready() {
		let frame = |value| RawFrame {
			width: 2,
			height: 2,
			stride: 8,
			data: vec![value; 16],
		};
		let mut latest = None;
		assert!(!retain_screen_frame(&mut latest, None, true, true).unwrap());
		assert!(retain_screen_frame(&mut latest, Some(frame(1)), true, false).unwrap());
		assert!(!retain_screen_frame(&mut latest, None, true, false).unwrap());
		assert!(retain_screen_frame(&mut latest, None, true, true).unwrap());
		// A security pause keeps tracking the source without encoding. Its newest snapshot
		// can be freshly encoded after readiness, even if no further capture event arrives.
		assert!(!retain_screen_frame(&mut latest, Some(frame(2)), false, true).unwrap());
		assert!(!retain_screen_frame(&mut latest, None, false, true).unwrap());
		assert!(retain_screen_frame(&mut latest, None, true, true).unwrap());
		assert_eq!(latest.as_ref().unwrap().data, vec![2; 16]);
		let mut oversized = frame(3);
		oversized.width = 3841;
		assert!(retain_screen_frame(&mut latest, Some(oversized), true, true).is_err());
		assert_eq!(latest.unwrap().data, vec![2; 16]);
	}

	#[test]
	fn local_preview_is_bounded_and_converts_padded_bgra_without_media_readiness() {
		let preview = preview_frame(&RawFrame {
			width: 1,
			height: 2,
			stride: 8,
			data: vec![1, 2, 3, 0, 9, 9, 9, 9, 4, 5, 6, 0, 9, 9, 9, 9],
		})
		.unwrap();
		assert_eq!(preview.as_raw(), &[3, 2, 1, 255, 6, 5, 4, 255]);
		let worker = Worker {
			stop: Arc::new(AtomicBool::new(false)),
			ready: Arc::new(AtomicBool::new(false)),
			preview: Arc::new(Mutex::new(Some(preview))),
			done: None,
			#[cfg(target_os = "linux")]
			status: Arc::new(Mutex::new("")),
			preview_visible: Arc::new(AtomicBool::new(true)),
			captured: Arc::new(AtomicBool::new(false)),
			#[cfg(target_os = "windows")]
			updates: mpsc::sync_channel(1).0,
		};
		assert!(worker.take_preview().is_some());
		assert!(worker.take_preview().is_none());
		assert!(!worker.ready.load(Ordering::Acquire));
		for (width, height) in [(3840, 2160), (2, 2160), (3840, 2)] {
			let frame = RawFrame {
				width,
				height,
				stride: width as usize * 4,
				data: vec![0; width as usize * height as usize * 4],
			};
			let preview = preview_frame(&frame).unwrap();
			assert_eq!((preview.width(), preview.height()), (width, height));
			assert_eq!(preview.as_raw().len(), width as usize * height as usize * 4);
		}
		assert!(
			preview_frame(&RawFrame {
				width: 2,
				height: 2,
				stride: 4,
				data: vec![0; 8],
			})
			.is_err()
		);
	}

	#[test]
	fn synthetic_frame_is_bounded_and_encodes_a_keyframe() {
		let frame = RawFrame {
			width: 2,
			height: 2,
			stride: 12,
			data: vec![255; 24],
		};
		let pixels = fit_frame(frame, 1280, 720).unwrap();
		assert_eq!(pixels.len(), 1280 * 720 * 4);

		let settings = Settings {
			source: SourceId::Display(1),
			width: 1280,
			height: 720,
			fps: 30,
			cursor: true,
			audio: false,
		};
		let mut encoder = encoder(settings, settings.bit_rate()).unwrap();
		let mut yuv = YUVBuffer::new(1280, 720);
		let (encoded, keyframe) =
			encode_pixels(&mut encoder, &mut yuv, &pixels, (1280, 720), true).unwrap();
		assert!(keyframe);
		assert!(!encoded.is_empty() && encoded.len() <= MAX_ENCODED_BYTES);
		assert!(encoded.windows(5).any(|nal| nal == [0, 0, 0, 1, 0x65]));

		assert!(
			fit_frame(
				RawFrame {
					width: 2,
					height: 2,
					stride: 4,
					data: vec![0; 8],
				},
				1280,
				720,
			)
			.is_err()
		);
	}

	#[test]
	fn interleaves_i420_chroma_for_windows_nv12() {
		let mut nv12 = [0; 12];
		i420_to_nv12(&[1, 2, 3, 4, 5, 6, 7, 8], &[9, 10], &[11, 12], &mut nv12).unwrap();
		assert_eq!(nv12, [1, 2, 3, 4, 5, 6, 7, 8, 9, 11, 10, 12]);
		assert!(i420_to_nv12(&[0; 4], &[0; 2], &[0; 2], &mut [0; 8]).is_err());
	}
	#[test]
	fn av1_screen_encoder_requires_request_probe_and_no_prior_failure() {
		use crate::StreamCodec::{Av1, H264};

		assert!(av1_encoder_allowed(Av1, Av1, true, false));
		assert!(!av1_encoder_allowed(H264, Av1, true, false));
		assert!(!av1_encoder_allowed(Av1, H264, true, false));
		assert!(!av1_encoder_allowed(Av1, Av1, false, false));
		assert!(!av1_encoder_allowed(Av1, Av1, true, true));
	}

	#[test]
	fn screen_frames_keep_the_codec_of_the_encoder_output() {
		let av1 = encoded_screen_frame(vec![1], crate::StreamCodec::Av1, 90, true);
		assert_eq!(av1.codec, crate::StreamCodec::Av1);
		assert_eq!(av1.data.as_slice(), &[1]);
		assert!(av1.keyframe);

		let fallback = encoded_screen_frame(vec![2], crate::StreamCodec::H264, 180, true);
		assert_eq!(fallback.codec, crate::StreamCodec::H264);
		assert_eq!(fallback.data.as_slice(), &[2]);
		assert!(fallback.keyframe);
	}
}
