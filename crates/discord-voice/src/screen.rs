//! Explicitly selected, memory-only screen capture and H.264 encoding.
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
pub(crate) mod portal_linux;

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
	atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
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
	pub data: Vec<u8>,
	pub timestamp: u32,
	pub keyframe: bool,
	/// Settings of this picture when capture supports changing quality in place.
	pub settings: Option<Settings>,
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

/// A capture can retire independently of the stream transport. Only one
/// confirmed replacement may wait for admission at a time.
#[derive(Default)]
pub(crate) struct CaptureState {
	pub(crate) paused: AtomicBool,
	pub(crate) pending: AtomicBool,
}

pub(crate) type Replacement = (Video, Option<opus2::Encoder>);

pub(crate) fn audio_encoder() -> Result<opus2::Encoder, &'static str> {
	let mut encoder =
		opus2::Encoder::new(48_000, opus2::Channels::Stereo, opus2::Application::Audio)
			.map_err(|_| "Stream audio encoder initialization failed")?;
	encoder
		.set_bitrate(opus2::Bitrate::Bits(128_000))
		.map_err(|_| "Stream audio bitrate configuration failed")?;
	Ok(encoder)
}

pub struct Video {
	pub(crate) prepared_audio: Option<tokio::sync::oneshot::Receiver<opus2::Encoder>>,
	pub(crate) state: Arc<CaptureState>,
	pub(crate) replacement: tokio::sync::mpsc::Receiver<Replacement>,
	pub settings: Settings,
	/// Maximum encoder target, in bits per second, shared by the encoder and transport.
	pub(crate) max_bitrate: u32,
	pub frames: tokio::sync::mpsc::Receiver<EncodedFrame>,
	pub ready: Arc<AtomicBool>,
	pub keyframe: Arc<AtomicBool>,
	/// Transport feedback target in bits per second, bounded by the selected quality.
	pub bitrate: Arc<AtomicU32>,
	/// Interleaved 48 kHz stereo system audio, present only when the share requested it.
	pub audio: Option<tokio::sync::mpsc::Receiver<AudioChunk>>,
	pub audio_epoch: Arc<AtomicU64>,
}

/// Whether this platform can capture system audio with the screen.
pub fn audio_supported() -> bool {
	supported()
}

/// A stopped shared-audio reason with the generation that produced it.
///
/// `pub(crate)` on Linux/test (`own_cpal_client` precedent): `examples/linux_screen.rs`
/// includes `screen/linux.rs` at the crate root, where `super` is not this module.
#[cfg(any(target_os = "linux", test))]
pub(crate) type AudioFailure = (u64, Cow<'static, str>);
#[cfg(not(any(target_os = "linux", test)))]
type AudioFailure = (u64, Cow<'static, str>);
/// The pending audio failure shared between capture and the desktop.
#[cfg(any(target_os = "linux", test))]
pub(crate) type PendingAudioFailure = Arc<Mutex<Option<AudioFailure>>>;
#[cfg(not(any(target_os = "linux", test)))]
type PendingAudioFailure = Arc<Mutex<Option<AudioFailure>>>;

pub fn supported() -> bool {
	cfg!(any(
		target_os = "macos",
		target_os = "windows",
		target_os = "linux"
	))
}

/// Called on the source worker only when the user opens the app audio list.
pub fn audio_apps(_filter: client_core::screen::AudioFilter) -> Vec<client_core::screen::AudioApp> {
	#[cfg(target_os = "linux")]
	let apps = audio_linux::audio_apps(_filter).unwrap_or_default();
	#[cfg(target_os = "macos")]
	let apps = capture::audio_apps(_filter);
	#[cfg(target_os = "windows")]
	let apps = capture::audio_apps(_filter);
	#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
	let apps: Vec<client_core::screen::AudioApp> = Vec::new();
	let mut bounded = Vec::new();
	for app in apps {
		if !bounded
			.iter()
			.any(|entry: &client_core::screen::AudioApp| entry.id == app.id)
		{
			bounded.push(app);
			if bounded.len() == client_core::screen::MAX_AUDIO_APPS {
				break;
			}
		}
	}
	bounded.sort_by(|a, b| a.name.cmp(&b.name));
	bounded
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
	#[cfg(any(test, feature = "test-support"))]
	_synthetic_frames: Option<tokio::sync::mpsc::Sender<EncodedFrame>>,
	state: Arc<CaptureState>,
	replacement: tokio::sync::mpsc::Sender<Replacement>,
	stop: Arc<AtomicBool>,
	ready: Arc<AtomicBool>,
	preview: Arc<Mutex<Option<image::RgbaImage>>>,
	/// Why shared audio stopped, with the generation that produced it. The
	/// pair is consumed together so a stale failure cannot warn for (or
	/// suppress) a later generation.
	audio_failure: PendingAudioFailure,
	/// Bumped when a replacement source brings fresh audio.
	audio_generation: Arc<AtomicU64>,
	done: Option<mpsc::Receiver<Result<(), Cow<'static, str>>>>,
	#[cfg(target_os = "linux")]
	status: Arc<Mutex<linux::CaptureStatus>>,
	preview_visible: Arc<AtomicBool>,
	captured: Arc<AtomicBool>,
	#[cfg(target_os = "windows")]
	updates: mpsc::SyncSender<Change>,
}

pub type ChangeResult = Result<(), Cow<'static, str>>;

#[cfg(any(target_os = "windows", test))]
fn can_reconfigure(current: Settings, next: Settings) -> bool {
	current.audio == next.audio
		&& current.audio_filter == next.audio_filter
		&& current.cursor == next.cursor
}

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
	/// A privately captured source for desktop tests, with no OS or network access.
	#[doc(hidden)]
	pub fn synthetic_preview(settings: Settings) -> (Self, Video) {
		let mut worker = Self::synthetic(mpsc::sync_channel(1).1);
		let (replace, replacement) = tokio::sync::mpsc::channel(1);
		worker.replacement = replace;
		worker.captured.store(true, Ordering::Release);
		worker.preview = Arc::new(Mutex::new(Some(image::RgbaImage::new(32, 18))));
		let (send, frames) = tokio::sync::mpsc::channel(1);
		worker._synthetic_frames = Some(send);
		let max_bitrate = maximum_bitrate(settings);
		let video = Video {
			prepared_audio: None,
			state: worker.state.clone(),
			replacement,
			settings,
			max_bitrate,
			frames,
			ready: worker.ready.clone(),
			keyframe: Arc::new(AtomicBool::new(true)),
			bitrate: Arc::new(AtomicU32::new(max_bitrate)),
			audio: None,
			audio_epoch: Arc::default(),
		};
		(worker, video)
	}

	/// Deterministic worker handle for lifecycle tests; no capture thread starts.
	#[doc(hidden)]
	pub fn synthetic(done: mpsc::Receiver<Result<(), Cow<'static, str>>>) -> Self {
		Self {
			_synthetic_frames: None,
			state: Arc::default(),
			replacement: tokio::sync::mpsc::channel(1).0,
			stop: Arc::new(AtomicBool::new(false)),
			ready: Arc::new(AtomicBool::new(false)),
			preview: Arc::new(Mutex::new(None)),
			audio_failure: Arc::new(Mutex::new(None)),
			audio_generation: Arc::new(AtomicU64::new(0)),
			done: Some(done),
			#[cfg(target_os = "linux")]
			status: Arc::default(),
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
		replacement_preview: bool,
		wake: impl Fn() + Send + 'static,
	) -> Result<(Self, Video), &'static str> {
		if !settings.valid() || !supported() {
			return Err("Screen sharing is unavailable for these settings or this platform");
		}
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
		let audio_failure: PendingAudioFailure = Arc::new(Mutex::new(None));
		let worker_audio_failure = audio_failure.clone();
		let audio_generation = Arc::new(AtomicU64::new(0));
		let worker_audio_generation = audio_generation.clone();
		#[cfg(target_os = "linux")]
		let status = Arc::new(Mutex::new(linux::CaptureStatus {
			label: "Choose a screen or window in the system picker",
			..Default::default()
		}));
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
		let (prepare_audio, prepared_audio) = (replacement_preview && audio.is_some())
			.then(tokio::sync::oneshot::channel)
			.unzip();
		let (worker_stop, worker_ready, worker_keyframe) =
			(stop.clone(), ready.clone(), keyframe.clone());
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
				// Configure Opus on the worker before any private frame can enable Apply.
				if let Some(send_encoder) = prepare_audio {
					match audio_encoder() {
						Ok(encoder) => {
							if send_encoder.send(encoder).is_err() {
								return;
							}
						}
						Err(reason) => {
							let _ = complete.try_send(Err(Cow::Borrowed(reason)));
							wake();
							return;
						}
					}
				}
				let finished_ready = worker_ready.clone();
				#[cfg(target_os = "linux")]
				let result = linux::run(
					settings,
					worker_stop,
					worker_ready,
					worker_keyframe,
					worker_bitrate,
					send,
					audio_send,
					worker_audio_epoch,
					worker_audio_failure.clone(),
					worker_audio_generation.clone(),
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
					#[cfg(target_os = "windows")]
					replacement_preview,
					worker_audio_failure,
					worker_audio_generation,
					worker_stop,
					worker_ready,
					worker_keyframe,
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
		let state = Arc::<CaptureState>::default();
		let (replacement, receive) = tokio::sync::mpsc::channel(1);
		Ok((
			Self {
				#[cfg(any(test, feature = "test-support"))]
				_synthetic_frames: None,
				state: state.clone(),
				replacement,
				stop,
				ready: ready.clone(),
				preview,
				audio_failure,
				audio_generation,
				done: Some(done),
				#[cfg(target_os = "linux")]
				status,
				preview_visible,
				captured,
				#[cfg(target_os = "windows")]
				updates,
			},
			Video {
				prepared_audio,
				state,
				replacement: receive,
				settings,
				max_bitrate,
				frames,
				ready,
				keyframe,
				bitrate,
				audio,
				audio_epoch,
			},
		))
	}

	/// Stop all OS capture, including sound, without ending the transport.
	/// Resuming requires a new, explicitly confirmed capture.
	pub fn pause(&self) {
		self.state.paused.store(true, Ordering::Release);
		self.ready.store(false, Ordering::Release);
		self.stop.store(true, Ordering::Release);
		if let Ok(mut slot) = self.preview.try_lock() {
			slot.take();
		}
	}

	/// Cleared after adoption or refusal. A refused source stays paused.
	pub fn awaiting_adoption(&self) -> bool {
		self.state.pending.load(Ordering::Acquire)
	}

	pub fn paused(&self) -> bool {
		self.state.paused.load(Ordering::Acquire)
	}

	/// Transfer the preview's media receivers to the existing stream. The caller
	/// keeps the new worker and drops this handle only after successful transfer.
	pub fn replace_with(&self, mut video: Video) -> Result<(), &'static str> {
		if self.awaiting_adoption()
			|| Arc::ptr_eq(&self.state, &video.state)
			|| video.state.paused.load(Ordering::Acquire)
			|| video.frames.is_closed()
		{
			return Err("The selected capture is not available");
		}
		// Never pause the live capture for an unprepared audio receiver.
		let encoder = if video.audio.is_some() {
			Some(
				video
					.prepared_audio
					.take()
					.and_then(|mut rx| rx.try_recv().ok())
					.ok_or("Stream audio encoder is not ready")?,
			)
		} else {
			None
		};
		let permit = self
			.replacement
			.try_reserve()
			.map_err(|_| "Could not switch the shared source")?;
		video.state.pending.store(true, Ordering::Release);
		self.pause();
		permit.send((video, encoder));
		Ok(())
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
		return self.status.try_lock().ok().map(|status| status.label);
		#[cfg(not(target_os = "linux"))]
		None
	}

	/// An AMD VA frame reached the outgoing queue, not just the local preview.
	#[cfg(target_os = "linux")]
	pub fn used_amd_border_scaling(&self) -> bool {
		self.status
			.try_lock()
			.is_ok_and(|status| status.amd_border_safe)
	}

	/// Why shared audio stopped while the share kept going, with its generation.
	/// Video is unaffected, so this is a warning rather than the end of the
	/// share. A failure from an older generation than the current one is
	/// discarded here rather than warned for.
	pub fn take_audio_failure(&self) -> Option<AudioFailure> {
		let pending = self
			.audio_failure
			.lock()
			.ok()
			.and_then(|mut slot| slot.take());
		match pending {
			Some((generation, reason))
				if generation == self.audio_generation.load(Ordering::Acquire) =>
			{
				Some((generation, reason))
			}
			_ => None,
		}
	}

	/// How many times a replacement source has brought fresh audio.
	pub fn audio_generation(&self) -> u64 {
		self.audio_generation.load(Ordering::Acquire)
	}

	/// How the share ended, once it has. The reason is owned because it can carry a Windows
	/// error code that is only known at run time.
	pub fn result(&self) -> Option<Result<(), Cow<'static, str>>> {
		if self.paused() {
			return None;
		}
		self.done.as_ref()?.try_recv().ok()
	}

	/// A refused replacement stays paused, but its capture error is still useful to the sender.
	pub fn take_replacement_error(&self) -> Option<Cow<'static, str>> {
		self.done.as_ref()?.try_recv().ok()?.err()
	}

	/// One local RGBA image at the captured size, replaced at the chosen frame rate while visible.
	pub fn take_preview(&self) -> Option<image::RgbaImage> {
		let image = self.preview.try_lock().ok()?.take()?;
		(!self.paused()).then_some(image)
	}

	/// Stops the worker and hands over the channel that reports how it ended.
	pub fn shutdown(mut self) -> mpsc::Receiver<Result<(), Cow<'static, str>>> {
		self.done.take().expect("screen worker completion")
	}
}

/// Records an audio failure for `generation`, unless one from the same
/// generation is already pending. A pending failure from an older generation
/// is superseded, so a replacement's failure is never lost behind a stale one.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn record_audio_failure(
	slot: &PendingAudioFailure,
	generation: u64,
	reason: Cow<'static, str>,
) {
	if let Ok(mut pending) = slot.lock()
		&& pending
			.as_ref()
			.is_none_or(|(pending_gen, _)| *pending_gen < generation)
	{
		*pending = Some((generation, reason));
	}
}

#[cfg(not(any(target_os = "linux", test)))]
fn record_audio_failure(slot: &PendingAudioFailure, generation: u64, reason: Cow<'static, str>) {
	if let Ok(mut pending) = slot.lock()
		&& pending
			.as_ref()
			.is_none_or(|(pending_gen, _)| *pending_gen < generation)
	{
		*pending = Some((generation, reason));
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
	#[cfg(target_os = "windows")] replacement_preview: bool,
	audio_failure: PendingAudioFailure,
	audio_generation: Arc<AtomicU64>,
	stop: Arc<AtomicBool>,
	ready: Arc<AtomicBool>,
	keyframe: Arc<AtomicBool>,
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
	// ScreenCaptureKit has one process-wide picker. Wait on the capture worker
	// for a retiring capture to deactivate it before presenting the next one.
	#[cfg(target_os = "macos")]
	let _picker = if settings.source == SourceId::SystemPicker {
		static PICKER: Mutex<()> = Mutex::new(());
		let deadline = Instant::now() + Duration::from_secs(5);
		loop {
			if stop.load(Ordering::Acquire) || send.is_closed() {
				return Ok(());
			}
			if let Ok(guard) = PICKER.try_lock() {
				break Some(guard);
			}
			if Instant::now() >= deadline {
				return Err("The previous system picker is still closing".into());
			}
			std::thread::sleep(Duration::from_millis(20));
		}
	} else {
		None
	};
	// The worker's stop also reaches a pending macOS picker, so call teardown closes it now.
	#[cfg(not(target_os = "windows"))]
	let mut _native = capture::Capture::start(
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
	let mut prepared = None;
	#[cfg(target_os = "windows")]
	let mut settings = settings;
	#[cfg(target_os = "windows")]
	let mut source_change: Option<SourceChange> = None;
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
					);
					install_live_encoder(&mut encoding, replacement, || {
						// Once the old capture stops, discard any audio already queued by it.
						drop(std::mem::replace(&mut native, prepared.session));
						audio_epoch.fetch_add(1, Ordering::AcqRel);
						// A replacement source brings fresh audio: re-arm its warning.
						audio_generation.fetch_add(1, Ordering::AcqRel);
						native.start_audio();
						settings = chosen;
						latest_frame = None;
						keyframe.store(true, Ordering::Release);
						first_frame = Some(prepared.first_frame);
					})
				});
				let _ = change.request.reply.try_send(result);
				wake();
			}
			if source_change.is_none()
				&& let Ok(request) = updates.try_recv()
			{
				if !can_reconfigure(settings, request.settings) {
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
						);
						install_live_encoder(&mut encoding, replacement, || {
							settings = chosen;
							native.set_quality(chosen);
							keyframe.store(true, Ordering::Release);
						})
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
			} else if let Some(reason) = native.audio_failure() {
				// Shared audio stopped, but the picture continues: note the reason once
				// for a warning instead of ending the share. Tag it with the generation
				// current now, so a replacement source supersedes it.
				let generation = audio_generation.load(Ordering::Acquire);
				record_audio_failure(&audio_failure, generation, reason);
				wake();
				native.frame(Duration::from_millis(100))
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
			#[cfg(target_os = "macos")]
			if let Some(reason) = _native.audio_failure() {
				// Shared audio could not start, but the picture continues: note the
				// reason once for a warning instead of ending the share.
				let generation = audio_generation.load(Ordering::Acquire);
				record_audio_failure(&audio_failure, generation, reason);
				wake();
			}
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
				// Apply can retire the old worker as soon as a preview is visible.
				// Probe the actual encoder first, discarding the private access unit.
				#[cfg(target_os = "windows")]
				if replacement_preview {
					prepared = Some(ScreenEncoder::prepare_live_change(
						settings,
						encoder_bitrate(&bitrate, settings),
						Some(frame),
					)?);
				}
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
		if let Some(probed) = prepared.take() {
			encoding = Some(probed);
		}
		if encoding.is_none() {
			encoding = Some(ScreenEncoder::new(settings, target)?);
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
		let (data, is_keyframe) = encoding.as_mut().expect("secure screen encoder").encode(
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

/// Screen encoder preferring the platform hardware H.264 encoder (Media Foundation on
/// Windows, VideoToolbox on macOS) and falling back to openh264 when it is unavailable or
/// fails mid-stream.
#[cfg(not(target_os = "linux"))]
struct ScreenEncoder {
	diagnostics: crate::diagnostics::EncoderRegistration,
	color_workers: convert::Workers,
	software: Option<Encoder>,
	/// Reused I420 picture for openh264.
	i420: Vec<u8>,
	hardware: Option<crate::video_encode::hardware::Encoder>,
	settings: Settings,
	bitrate: u32,
}

#[cfg(not(target_os = "linux"))]
impl ScreenEncoder {
	#[cfg(target_os = "windows")]
	fn prepare_live_change(
		settings: Settings,
		bitrate: u32,
		frame: Option<&RawFrame>,
	) -> Result<Self, &'static str> {
		let mut encoder = Self::new(settings, bitrate)?;
		if let Some(frame) = frame {
			// OpenH264 initializes at the first picture size. Try it before retiring the
			// current encoder, then request a fresh keyframe for the transport.
			encoder.encode(frame, true)?;
		}
		Ok(encoder)
	}

	fn new(settings: Settings, bitrate: u32) -> Result<Self, &'static str> {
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
		#[cfg(target_os = "windows")]
		let hardware = crate::video_encode::hardware::Encoder::new(config).ok();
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
			settings,
			bitrate,
		})
	}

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
			*self = Self::new(self.settings, bitrate)?;
		}
		Ok(true)
	}

	fn encode(
		&mut self,
		frame: &RawFrame,
		force_keyframe: bool,
	) -> Result<(Vec<u8>, bool), &'static str> {
		let (width, height) = (self.settings.width as usize, self.settings.height as usize);
		let mut software_force = force_keyframe;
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
			if let Ok(encoded) = encoded {
				return Ok(encoded);
			}
			// The viewer must restart from a keyframe once the software encoder takes over.
			self.hardware = None;
			self.diagnostics.set(None);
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
		encode_yuv(
			self.software.as_mut().expect("software screen encoder"),
			&openh264::formats::YUVSlices::new(
				(y, u, v),
				(width, height),
				(width, width / 2, width / 2),
			),
			software_force,
		)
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

/// A small standalone black IDR replaces the last visible desktop image on pause.
/// It has no reference frames or input buffers from either capture.
pub(crate) fn privacy_frame() -> Result<Vec<u8>, &'static str> {
	let mut encoder = Encoder::new().map_err(|_| "Screen video encoder is unavailable")?;
	let (data, keyframe) = encode_pixels(
		&mut encoder,
		&mut YUVBuffer::new(320, 180),
		&vec![0; 320 * 180 * 4],
		(320, 180),
		true,
	)?;
	if !keyframe || data.is_empty() {
		return Err("Could not encode a private screen");
	}
	Ok(data)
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
	fn refused_replacement_reports_capture_error_without_ending_share() {
		let (complete, done) = mpsc::sync_channel(1);
		let worker = Worker::synthetic(done);
		let reason: Cow<'static, str> = Cow::Owned("synthetic capture failure".to_owned());
		complete.send(Err(reason.clone())).unwrap();
		worker.pause();

		assert!(worker.result().is_none());
		assert_eq!(worker.take_replacement_error(), Some(reason));
		assert!(worker.take_replacement_error().is_none());
		assert!(worker.paused());
	}

	#[test]
	fn live_quality_change_cannot_silently_narrow_system_audio() {
		use client_core::screen::{AudioFilter, MAX_AUDIO_APPS};
		let current = Settings {
			source: SourceId::Display(1),
			width: 1280,
			height: 720,
			fps: 30,
			audio: true,
			cursor: true,
			va_scaling: Default::default(),
			audio_filter: AudioFilter::System,
		};
		let mut next = Settings { fps: 60, ..current };
		assert!(can_reconfigure(current, next));
		let mut ids = [0; MAX_AUDIO_APPS];
		ids[0] = 1;
		next.audio_filter = AudioFilter::Apps(ids);
		assert!(!can_reconfigure(current, next));
	}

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
		let worker = Worker::synthetic(mpsc::sync_channel(1).1);
		*worker.preview.lock().unwrap() = Some(preview);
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
			va_scaling: Default::default(),
			audio: false,
			audio_filter: Default::default(),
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
}
