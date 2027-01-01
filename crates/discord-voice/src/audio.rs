//! Device I/O starts only for an explicit call or a user-started local microphone preview.
//! CPAL callbacks use preallocated lock-free rings; codecs and channels stay off them.
use crate::Frame;
use crate::diagnostics::{CaptureError, CaptureEvent, Metrics, Scope, Stage};
mod echo;
mod monitor;
use model::voice_settings::{NoiseSuppression, Processing, VoiceProcessing};
#[cfg(target_os = "macos")]
mod permission_macos;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::{
	Arc,
	atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering},
	mpsc,
};
use std::{
	task::Poll,
	time::{Duration, Instant},
};

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Devices {
	pub input: Option<String>,
	pub output: Option<String>,
}
pub struct DeviceList {
	pub inputs: Vec<(String, String)>,
	pub outputs: Vec<(String, String)>,
}
pub fn devices() -> Result<DeviceList, &'static str> {
	let host = cpal::default_host();
	let mut list = DeviceList {
		inputs: vec![],
		outputs: vec![],
	};
	for device in host
		.devices()
		.map_err(|_| "Audio devices are unavailable")?
		.take(64)
	{
		let Ok(id) = device.id() else {
			continue;
		};
		let id = id.to_string();
		if id.len() > 512 {
			continue;
		}
		let name: String = device.to_string().chars().take(128).collect();
		if device.supports_input() && list.inputs.len() < 32 {
			list.inputs.push((id.clone(), name.clone()));
		}
		if device.supports_output() && list.outputs.len() < 32 {
			list.outputs.push((id, name));
		}
	}
	Ok(list)
}
pub struct Gate {
	pub ready: AtomicBool,
	pub muted: AtomicBool,
	pub deafened: AtomicBool,
	stopped: AtomicBool,
	failed_revision: AtomicU64,
	input_failed_revision: AtomicU64,
	/// Revision of the started microphone installed on the audio worker, or zero.
	input_open_revision: AtomicU64,
	/// A failed microphone is being retried; the warning stays up until the retry succeeds.
	input_retrying: AtomicBool,
	/// A live call has no usable device; it keeps retrying instead of ending.
	devices_missing: AtomicBool,
	/// Whether this call ever opened audio, so the startup deadline stops applying to it.
	opened: AtomicBool,
	input_callbacks: AtomicU64,
	revision: AtomicU64,
	acknowledged_revision: AtomicU64,
	/// Bumped when the microphone gate changes; only capture drops partial PCM.
	capture_generation: AtomicU64,
	/// Bumped when the speaker gate changes; only playback drops queued audio.
	playback_generation: AtomicU64,
	input_enabled: AtomicBool,
	#[cfg(target_os = "linux")]
	microphone_paused: AtomicBool,
	#[cfg(target_os = "linux")]
	shared_input_generation: AtomicU64,
	input_gain: AtomicU16,
	output_gain: AtomicU16,
	echo_reset: AtomicBool,
	preview_level: AtomicU16,
	// Odd epochs are enabled; each toggle invalidates previously queued sidetone.
	monitor_generation: AtomicU64,
	processing_ready: AtomicBool,
	/// Automatic noise suppression moved from DeepFilterNet to RNNoise.
	suppression_fell_back: AtomicBool,
	diagnostics: bool,
	output_gaps: [AtomicU64; 2],
	/// Fatal capture errors by backend kind, drained into the diagnostics report.
	input_errors: [AtomicU64; crate::diagnostics::CAPTURE_ERROR_SLOTS],
}
impl Default for Gate {
	fn default() -> Self {
		Self {
			ready: AtomicBool::new(false),
			muted: AtomicBool::new(false),
			deafened: AtomicBool::new(false),
			stopped: AtomicBool::new(false),
			failed_revision: AtomicU64::new(0),
			input_failed_revision: AtomicU64::new(0),
			input_open_revision: AtomicU64::new(0),
			input_retrying: AtomicBool::new(false),
			devices_missing: AtomicBool::new(false),
			opened: AtomicBool::new(false),
			input_callbacks: AtomicU64::new(0),
			revision: AtomicU64::new(1),
			acknowledged_revision: AtomicU64::new(0),
			capture_generation: AtomicU64::new(0),
			playback_generation: AtomicU64::new(0),
			input_enabled: AtomicBool::new(true),
			#[cfg(target_os = "linux")]
			microphone_paused: AtomicBool::new(false),
			#[cfg(target_os = "linux")]
			shared_input_generation: AtomicU64::new(0),
			input_gain: AtomicU16::new(100),
			output_gain: AtomicU16::new(100),
			echo_reset: AtomicBool::new(false),
			preview_level: AtomicU16::new(0),
			monitor_generation: AtomicU64::new(0),
			processing_ready: AtomicBool::new(true),
			suppression_fell_back: AtomicBool::new(false),
			diagnostics: crate::diagnostics::enabled(),
			output_gaps: std::array::from_fn(|_| AtomicU64::new(0)),
			input_errors: std::array::from_fn(|_| AtomicU64::new(0)),
		}
	}
}
impl Gate {
	fn is_ready(&self) -> bool {
		let revision = self.revision.load(Ordering::Acquire);
		self.ready.load(Ordering::Acquire)
			&& !self.stopped.load(Ordering::Acquire)
			&& self.failed_revision.load(Ordering::Acquire) != revision
			&& self.acknowledged_revision.load(Ordering::Acquire) == revision
	}
	fn acknowledge(&self, revision: u64) -> bool {
		if self.revision.load(Ordering::Acquire) != revision
			|| !self.ready.load(Ordering::Acquire)
			|| self.stopped.load(Ordering::Acquire)
		{
			return false;
		}
		self.acknowledged_revision
			.store(revision, Ordering::Release);
		self.is_ready()
	}
	fn can_open_input(&self, revision: u64) -> bool {
		self.wants_input()
			&& self.ready.load(Ordering::Acquire)
			&& !self.stopped.load(Ordering::Acquire)
			&& self.revision.load(Ordering::Acquire) == revision
	}
	/// None means capture was canceled. Keep an existing warning until a real open succeeds.
	fn reopen_input<T>(
		&self,
		attempt: InputAttempt,
		open: impl FnOnce() -> Result<Option<T>, &'static str>,
	) -> Result<Option<T>, &'static str> {
		if !attempt.is_current(self) {
			return Ok(None);
		}
		let revision = attempt.revision;
		// Clear the previous failure before callbacks from the replacement can run.
		let retrying = microphone_failed(self, revision);
		self.input_retrying.store(retrying, Ordering::Release);
		self.input_failed_revision.store(0, Ordering::Release);
		let result = open();
		let result = if attempt.is_current(self) {
			result
		} else {
			Ok(None)
		};
		if result.is_err() || (retrying && matches!(result, Ok(None))) {
			self.input_failed_revision
				.fetch_max(revision, Ordering::AcqRel);
		}
		self.input_retrying.store(false, Ordering::Release);
		result
	}
	fn input_attempt(&self, revision: u64) -> InputAttempt {
		InputAttempt {
			revision,
			#[cfg(target_os = "linux")]
			key: self.shared_input_key(revision),
		}
	}
	#[cfg(target_os = "linux")]
	fn shared_input_key(&self, revision: u64) -> SharedInputKey {
		(
			revision,
			self.shared_input_generation.load(Ordering::Acquire),
		)
	}
	fn wants_input(&self) -> bool {
		#[cfg(target_os = "linux")]
		if self.microphone_paused.load(Ordering::Acquire) {
			return false;
		}
		self.input_enabled.load(Ordering::Acquire)
	}
	fn capture(&self) -> bool {
		self.is_ready()
			&& self.processing_ready.load(Ordering::Acquire)
			&& self.wants_input()
			&& self.input_failed_revision.load(Ordering::Acquire)
				!= self.revision.load(Ordering::Acquire)
			&& !self.muted.load(Ordering::Acquire)
			&& !self.stopped.load(Ordering::Acquire)
	}
	fn cancel_monitor(&self) {
		let _ =
			self.monitor_generation
				.try_update(Ordering::AcqRel, Ordering::Acquire, |generation| {
					(generation & 1 == 1).then(|| generation.wrapping_add(1))
				});
	}
	fn monitor_request_epoch(&self) -> Option<monitor::Epoch> {
		let generation = self.monitor_generation.load(Ordering::Acquire);
		let capture_generation = self.capture_generation.load(Ordering::Acquire);
		let revision = self.revision.load(Ordering::Acquire);
		(generation & 1 == 1
			&& self.capture()
			&& self.playback()
			&& generation == self.monitor_generation.load(Ordering::Acquire)
			&& capture_generation == self.capture_generation.load(Ordering::Acquire)
			&& revision == self.revision.load(Ordering::Acquire))
		.then_some(monitor::Epoch(generation, capture_generation, revision))
	}
	fn monitor_epoch(&self) -> Option<monitor::Epoch> {
		if self.echo_reset.load(Ordering::Acquire) {
			return None;
		}
		self.monitor_request_epoch()
	}
	fn playback(&self) -> bool {
		self.is_ready()
			&& !self.deafened.load(Ordering::Acquire)
			&& !self.stopped.load(Ordering::Acquire)
	}
}
pub struct Audio {
	pub gate: Arc<Gate>,
	settings: tokio::sync::watch::Sender<Devices>,
	processing: tokio::sync::watch::Sender<Processing>,
	thread: std::thread::Thread,
	done: Option<mpsc::Receiver<()>>,
}
impl Audio {
	pub fn start(
		settings: Devices,
		capture: mpsc::SyncSender<Frame>,
		playback: crate::PlaybackReceiver,
		emit: impl Fn(Result<(), &'static str>) + Send + 'static,
	) -> Result<Self, &'static str> {
		Self::start_inner(settings, capture, playback, emit, false)
	}
	/// Local loopback only: never creates a transport or retains a recording.
	pub fn preview(
		settings: Devices,
		emit: impl Fn(Result<(), &'static str>) + Send + 'static,
	) -> Result<Self, &'static str> {
		let (capture, _) = mpsc::sync_channel(1);
		let (_, playback) = crate::playback_channel();
		Self::start_inner(settings, capture, playback, emit, true)
	}
	pub fn preview_level_db(&self) -> f32 {
		if !self.gate.capture() {
			return -100.0;
		}
		f32::from(self.gate.preview_level.load(Ordering::Relaxed)) - 100.0
	}
	fn start_inner(
		settings: Devices,
		capture: mpsc::SyncSender<Frame>,
		playback: crate::PlaybackReceiver,
		emit: impl Fn(Result<(), &'static str>) + Send + 'static,
		preview: bool,
	) -> Result<Self, &'static str> {
		let gate = Arc::new(Gate::default());
		let worker_gate = gate.clone();
		let (settings, mut selected) = tokio::sync::watch::channel(settings);
		let (processing, mut selected_processing) =
			tokio::sync::watch::channel(VoiceProcessing::from_legacy(false).effective());
		let (finished, done) = mpsc::sync_channel(1);
		let thread = std::thread::Builder::new()
			.name("voice-audio".into())
			.spawn(move || {
				let mut metrics = Metrics::new(Scope::Audio);
				let mut streams: Option<(u64, Streams)> = None;
				let mut echo = echo::Echo::new();
				// Calls apply speaker volume in the transport; the microphone test applies it here.
				let mut preview_gain = crate::limiter::Ramp::default();
				let mut preview_limiter = crate::limiter::Limiter::default();
				let mut monitor_output = monitor::Processor::default();
				let mut opened_at: Option<Instant> = None;
				let mut last_selection: Option<Devices> = None;
				let mut opened_once = false;
				// Unplugged headphones or a changed system default reopen devices instead of
				// ending the call; only a persistent failure is reported.
				let mut recovery_attempts = 0u8;
				let mut next_default_check = Instant::now();
				let mut next_input_retry = Instant::now() + Duration::from_secs(2);
				#[cfg(target_os = "linux")]
				let mut shared_input = SharedInputJobs::default();
				let mut rebuild_devices_for_input = false;
				'audio: while !worker_gate.stopped.load(Ordering::Acquire) {
					let revision = worker_gate.revision.load(Ordering::Acquire);
					let current = selected.borrow_and_update().clone();
					// Drain before any path can continue, so a failing device keeps its
					// backend kinds even while the worker only retries.
					if worker_gate.diagnostics {
						metrics.capture_errors(
							worker_gate
								.input_errors
								.each_ref()
								.map(|value| value.swap(0, Ordering::Relaxed)),
						);
					}
					if last_selection.as_ref() != Some(&current) {
						last_selection = Some(current.clone());
						recovery_attempts = 0;
						rebuild_devices_for_input = false;
					}
					if streams.is_some()
						&& opened_at.is_some_and(|at| at.elapsed() >= Duration::from_secs(5))
					{
						recovery_attempts = 0;
					}
					if streams
						.as_ref()
						.is_some_and(|(opened, _)| *opened != revision)
					{
						worker_gate.cancel_monitor();
						metrics.capture_event(CaptureEvent::Revision);
						streams = None;
					}
					if let Some((_, active)) = &mut streams
						&& Instant::now() >= next_default_check
					{
						next_default_check = Instant::now() + Duration::from_secs(1);
						if active.default_changed(&current) {
							worker_gate.cancel_monitor();
							worker_gate.revision.fetch_add(1, Ordering::AcqRel);
							metrics.capture_event(CaptureEvent::DefaultChanged);
							streams = None;
							continue;
						}
						#[cfg(target_os = "linux")]
						if worker_gate.can_open_input(revision)
							&& active.shared_default_changed(
								&current,
								&mut shared_input.default_device,
								worker_gate.shared_input_key(revision),
							) {
							active.close_microphone(&worker_gate);
							next_input_retry = Instant::now();
							metrics.capture_event(CaptureEvent::DefaultChanged);
							emit(Ok(())); // The microphone is pending while its old stream closes.
						}
					}
					#[cfg(target_os = "linux")]
					if !worker_gate.wants_input() {
						// Release capture even during a rekey. Never rebuild the
						// speaker or count intentional silence as a device error.
						if let Some((_, active)) = &mut streams
							&& active._input.is_some()
						{
							active.close_microphone(&worker_gate);
							emit(Ok(()));
						}
						next_input_retry = Instant::now();
						rebuild_devices_for_input = false;
					}
					if !worker_gate.ready.load(Ordering::Acquire) {
						// An established stream can stay open across a brief MLS rekey.
						// The callback gate silences it, and the generation flushes old PCM.
						for _ in 0..8 {
							if playback.try_recv().is_err() {
								break;
							}
						}
						metrics.poll(false, 0, false, 0);
						std::thread::park_timeout(Duration::from_millis(10));
						continue;
					}
					if worker_gate.failed_revision.load(Ordering::Acquire) == revision
						&& worker_gate.revision.load(Ordering::Acquire) == revision
					{
						// A live call keeps its place in the channel: the device is reopened as soon
						// as the system offers it again, exactly as in the official client.
						if worker_gate
							.revision
							.compare_exchange(
								revision,
								revision + 1,
								Ordering::AcqRel,
								Ordering::Acquire,
							)
							.is_err()
						{
							// A device change landed first; the next iteration owns it.
							continue;
						}
						worker_gate.cancel_monitor();
						let next = revision + 1;
						recovery_attempts += 1;
						metrics.capture_event(CaptureEvent::DeviceError);
						streams = None;
						if recovery_attempts >= MAX_RECOVERY_ATTEMPTS {
							worker_gate.devices_missing.store(true, Ordering::Release);
							recovery_attempts = 0;
							emit(Ok(())); // Wake the interface for the unavailable-audio state.
							wait_recovery(&worker_gate, next, RECOVERY_PATIENCE, || {
								metrics.publish()
							});
						} else {
							wait_recovery(&worker_gate, next, RECOVERY_DELAY, || metrics.publish());
						}
						continue;
					}
					if streams.is_none() {
						let mut discarded = 0;
						let opened = Streams::open_with_fallback(
							&current,
							worker_gate.clone(),
							revision,
							recovery_attempts > 0,
							&mut rebuild_devices_for_input,
							&mut discarded,
							#[cfg(target_os = "linux")]
							&mut shared_input,
						);
						metrics.capture_events(CaptureEvent::MicrophoneDiscarded, discarded);
						match opened {
							Ok(value) => {
								if !worker_gate.acknowledge(revision) {
									// The call moved on, so this pair is dropped with its
									// microphone already open.
									if value._input.is_some() {
										metrics.capture_event(CaptureEvent::MicrophoneDiscarded);
									}
									continue;
								}
								let input_open = value._input.is_some();
								streams = Some((revision, value));
								worker_gate.input_open_revision.store(
									if input_open { revision } else { 0 },
									Ordering::Release,
								);
								metrics.capture_event(CaptureEvent::Opened);
								worker_gate.echo_reset.store(true, Ordering::Release);
								worker_gate.devices_missing.store(false, Ordering::Release);
								worker_gate.opened.store(true, Ordering::Release);
								opened_at = Some(Instant::now());
								opened_once = true;
								emit(Ok(()));
							}
							Err(error) => {
								metrics.capture_event(CaptureEvent::OpenFailed);
								if worker_gate.revision.load(Ordering::Acquire) != revision
									|| !worker_gate.ready.load(Ordering::Acquire)
								{
									continue;
								}
								// A call that never opened audio reports the failure. A live call
								// waits for the device instead of losing the channel.
								if opened_once {
									worker_gate.devices_missing.store(true, Ordering::Release);
									recovery_attempts = 0;
									emit(Ok(()));
									wait_recovery(
										&worker_gate,
										revision,
										RECOVERY_PATIENCE,
										|| metrics.publish(),
									);
									continue;
								}
								if recovery_attempts < MAX_RECOVERY_ATTEMPTS {
									recovery_attempts += 1;
									wait_recovery(&worker_gate, revision, RECOVERY_DELAY, || {
										metrics.publish()
									});
									continue;
								}
								emit(Err(error));
								break;
							}
						}
					}
					let Some((_, active)) = &mut streams else {
						continue;
					};
					let callbacks = worker_gate.input_callbacks.load(Ordering::Acquire);
					if callbacks != active.input_callbacks {
						active.input_callbacks = callbacks;
						heard_microphone(
							&mut rebuild_devices_for_input,
							active.input_opened.elapsed(),
							microphone_failed(&worker_gate, revision),
						);
					}
					if microphone_retired(&worker_gate, revision, active._input.is_some()) {
						metrics.capture_event(CaptureEvent::MicrophoneError);
						active.close_microphone(&worker_gate);
						next_input_retry = Instant::now() + Duration::from_secs(2);
						emit(Ok(())); // Wake the UI for the recoverable microphone warning.
					}
					let input_attempt = worker_gate.input_attempt(revision);
					#[cfg(target_os = "linux")]
					let input_available = shared_input.capture_available();
					#[cfg(not(target_os = "linux"))]
					let input_available = true;
					if active._input.is_none()
						&& input_available
						&& input_attempt.is_current(&worker_gate)
						&& Instant::now() >= next_input_retry
						&& let Poll::Ready(device) = active.retry_input_device(
							current.input.as_ref(),
							#[cfg(target_os = "linux")]
							&mut shared_input,
							#[cfg(target_os = "linux")]
							input_attempt.key,
						)
						&& input_attempt.is_current(&worker_gate)
					{
						next_input_retry = Instant::now() + Duration::from_secs(2);
						let was_failed = microphone_failed(&worker_gate, revision);
						if device.as_ref().is_some_and(|(_, host)| host.is_some()) {
							// A different backend does not need to reconfigure working ALSA playback.
							rebuild_devices_for_input = false;
						}
						match microphone_retry(
							device,
							&mut rebuild_devices_for_input,
							&worker_gate,
							revision,
						) {
							// The next iteration retires the pair for the new revision.
							MicrophoneRetry::ReopenDevices => continue,
							MicrophoneRetry::ReopenInput((input, host)) => {
								match active.try_reopen_input(
									&input,
									host,
									&worker_gate,
									input_attempt,
									#[cfg(target_os = "linux")]
									&mut shared_input,
								) {
									Ok(Some(healthy)) => {
										metrics.capture_event(CaptureEvent::Opened);
										if healthy {
											emit(Ok(()));
										}
									}
									Ok(None) => {}
									Err(_) => metrics.capture_event(CaptureEvent::OpenFailed),
								}
							}
							MicrophoneRetry::Missing => {}
						}
						if !was_failed && microphone_failed(&worker_gate, revision) {
							emit(Ok(())); // The first resume attempt can fail without a prior callback.
						}
					}
					let reset = worker_gate.echo_reset.swap(false, Ordering::AcqRel);
					let mut drops = 0;
					let mut noise_frames = 0;
					if reset {
						echo.reset();
						preview_gain.reset();
						preview_limiter.reset();
						monitor_output.reset();
						active.input_gate = crate::activity::InputGate::default();
						for _ in 0..8 {
							let _ = active.input.pop();
							let _ = active.reference.pop();
						}
					}
					let processing = *selected_processing.borrow_and_update();
					if active.processing != processing {
						active.input_gate = crate::activity::InputGate::default();
						active.processing = processing;
					}
					if let Err(error) = echo.configure(processing) {
						emit(Err(error));
						break 'audio;
					}
					// Publish readiness under the same watch lock as configuration changes.
					let latest_processing = selected_processing.borrow();
					let prepared = *latest_processing == processing;
					if !worker_gate
						.processing_ready
						.swap(prepared, Ordering::AcqRel)
						&& prepared
					{
						emit(Ok(()));
					}
					drop(latest_processing);
					let noise = processing.suppression != NoiseSuppression::Off;
					for _ in 0..8 {
						let Ok(frame) = active.reference.pop() else {
							break;
						};
						if worker_gate.capture() {
							let start = metrics.start();
							let result = echo.render(&frame);
							metrics.finish(Stage::EchoRender, start);
							if let Err(error) = result {
								emit(Err(error));
								break 'audio;
							}
						}
					}
					for _ in 0..8 {
						let monitor_epoch = worker_gate.monitor_epoch();
						let Ok(mut frame) = active.input.pop() else {
							break;
						};
						if worker_gate.capture() {
							let start = metrics.start();
							let result = echo.capture(&mut frame, start.is_some());
							metrics.finish(Stage::EchoCapture, start);
							noise_frames += u64::from(noise);
							match result {
								Ok(noise_time) => metrics.add(Stage::Noise, noise_time),
								Err(error) => {
									emit(Err(error));
									break 'audio;
								}
							}
							let gain =
								f32::from(worker_gate.input_gain.load(Ordering::Relaxed)) / 100.0;
							for sample in &mut frame {
								*sample = amplify(*sample, gain);
							}
							if worker_gate.capture()
								&& !worker_gate.echo_reset.load(Ordering::Acquire)
							{
								worker_gate.preview_level.store(
									(crate::activity::level_db(&frame) + 100.0) as u16,
									Ordering::Relaxed,
								);
								let audible = active
									.input_gate
									.apply(&mut frame, processing.sensitivity_db);
								if preview {
									let mut heard = frame;
									let gain =
										f32::from(worker_gate.output_gain.load(Ordering::Relaxed))
											/ 100.0;
									preview_gain.apply(&mut heard, gain);
									preview_limiter.apply(&mut heard);
									drops += u64::from(
										active.output.push(PreparedPlayback::from(heard)).is_err(),
									);
								} else {
									if let Some(epoch) = monitor_epoch
										&& worker_gate.monitor_epoch() == Some(epoch)
									{
										let gain = f32::from(
											worker_gate.output_gain.load(Ordering::Relaxed),
										) / 100.0;
										// A local copy only; never submit it to the capture channel.
										active
											.monitor
											.push(monitor_output.prepare(epoch, frame, gain));
									}
									if audible {
										drops += u64::from(capture.try_send(frame).is_err());
									}
								}
							}
						}
					}
					drops += prepare_playback(
						&mut active.output,
						&playback,
						&mut active.monitor,
						&worker_gate,
					);
					if worker_gate.monitor_epoch().is_none() {
						let _ = active.monitor.take(None);
						monitor_output.reset();
					}
					if worker_gate.diagnostics {
						metrics.device_playback(
							worker_gate
								.output_gaps
								.each_ref()
								.map(|value| value.swap(0, Ordering::Relaxed)),
						);
					}
					let fell_back = echo.fell_back();
					if worker_gate
						.suppression_fell_back
						.swap(fell_back, Ordering::Relaxed)
						!= fell_back
					{
						emit(Ok(())); // Wake the UI to name the suppressor now running.
					}
					metrics.poll(reset, drops, false, noise_frames);
					std::thread::park_timeout(Duration::from_millis(5));
				}
				worker_gate.stopped.store(true, Ordering::Release);
				if streams.is_some() {
					metrics.capture_event(CaptureEvent::CallEnded);
				}
				drop(streams);
				// Playback has ended. Only now wait for Linux input work to retire.
				#[cfg(target_os = "linux")]
				shared_input.finish();
				// The final attempt can fail without another loop pass, so drain once more
				// before the report is flushed on drop.
				if worker_gate.diagnostics {
					metrics.capture_errors(
						worker_gate
							.input_errors
							.each_ref()
							.map(|value| value.swap(0, Ordering::Relaxed)),
					);
				}
				let _ = finished.send(());
			})
			.map_err(|_| "Could not start audio device worker")?;
		Ok(Self {
			gate,
			settings,
			processing,
			thread: thread.thread().clone(),
			done: Some(done),
		})
	}
	/// The worker ended. A failing device alone is not final: the worker reopens it first.
	pub fn is_stopped(&self) -> bool {
		self.gate.stopped.load(Ordering::Acquire)
	}
	/// True while a live call has no usable device and keeps retrying in the background. The call
	/// itself stays up, so the interface can say audio is temporarily unavailable.
	pub fn devices_missing(&self) -> bool {
		self.gate.devices_missing.load(Ordering::Acquire)
	}
	/// Whether audio opened at least once for this call. A call that already had sound keeps its
	/// place while devices come back, so the startup deadline no longer applies to it.
	pub fn opened_once(&self) -> bool {
		self.gate.opened.load(Ordering::Acquire)
	}
	pub fn shutdown(mut self) -> mpsc::Receiver<()> {
		self.done.take().expect("audio owns completion")
	}
	pub fn set_devices(&self, settings: Devices) {
		self.settings.send_if_modified(|current| {
			if *current == settings {
				return false;
			}
			self.set_monitor(false);
			self.gate.revision.fetch_add(1, Ordering::AcqRel);
			*current = settings;
			true
		});
		self.thread.unpark();
	}
	/// Opt-in monitoring of the currently active capture, with no second device stream.
	pub fn monitor_request(&self) -> Option<(u64, u64, u64)> {
		self.gate
			.monitor_request_epoch()
			.map(|epoch| (epoch.0, epoch.1, epoch.2))
	}
	pub fn set_monitor(&self, enabled: bool) {
		if self
			.gate
			.monitor_generation
			.try_update(Ordering::AcqRel, Ordering::Acquire, |generation| {
				((generation & 1 == 1) != enabled).then(|| generation.wrapping_add(1))
			})
			.is_ok()
		{
			self.thread.unpark();
		}
	}
	pub fn set_ready(&self, ready: bool) {
		let established = self.gate.is_ready();
		if !ready {
			self.set_monitor(false);
		}
		if self.gate.ready.swap(ready, Ordering::AcqRel) && !ready {
			self.gate.capture_generation.fetch_add(1, Ordering::AcqRel);
			self.gate.playback_generation.fetch_add(1, Ordering::AcqRel);
			self.gate.echo_reset.store(true, Ordering::Release);
			if !established {
				// An in-flight open must not acknowledge a later security epoch.
				self.gate.revision.fetch_add(1, Ordering::AcqRel);
			}
		}
		self.thread.unpark();
	}
	/// Release Linux capture while persistently muted. Push-to-talk is a
	/// per-frame gate and must not renegotiate Bluetooth profiles on keypress.
	#[cfg(target_os = "linux")]
	pub fn set_microphone_paused(&self, paused: bool) {
		if self.gate.microphone_paused.swap(paused, Ordering::AcqRel) != paused {
			if paused {
				self.set_monitor(false);
			}
			self.gate
				.shared_input_generation
				.fetch_add(1, Ordering::AcqRel);
			self.gate.capture_generation.fetch_add(1, Ordering::AcqRel);
			self.gate.echo_reset.store(true, Ordering::Release);
			self.thread.unpark();
		}
	}
	/// Permission-driven microphone availability, independent of mute and push-to-talk.
	pub fn set_input_enabled(&self, enabled: bool) {
		if self.gate.input_enabled.swap(enabled, Ordering::AcqRel) != enabled {
			self.set_monitor(false);
			self.gate.revision.fetch_add(1, Ordering::AcqRel);
			self.thread.unpark();
		}
	}
	/// True only after streams for the current device/security revision have opened.
	pub fn is_ready(&self) -> bool {
		self.gate.is_ready() && self.gate.processing_ready.load(Ordering::Acquire)
	}
	/// A microphone is started for the current configuration and available for transmission.
	pub fn microphone_ready(&self) -> bool {
		self.is_ready()
			&& self.gate.wants_input()
			&& self.gate.input_open_revision.load(Ordering::Acquire)
				== self.gate.revision.load(Ordering::Acquire)
			&& !self.microphone_unavailable()
	}
	/// Automatic noise suppression found DeepFilterNet too costly and runs RNNoise instead.
	pub fn suppression_fell_back(&self) -> bool {
		self.gate.suppression_fell_back.load(Ordering::Relaxed)
	}
	pub fn microphone_unavailable(&self) -> bool {
		self.gate.wants_input()
			&& (self.gate.input_retrying.load(Ordering::Acquire)
				|| self.gate.input_failed_revision.load(Ordering::Acquire)
					== self.gate.revision.load(Ordering::Acquire))
	}
	/// Idempotent: repeated calls with the same state change nothing. Each gate invalidates only
	/// its own direction, so a burst of mute clicks never drops what you hear and the echo
	/// canceller restarts only when the microphone resumes.
	pub fn set_controls(&self, muted: bool, deafened: bool) {
		let muted = muted || deafened;
		if self.gate.muted.swap(muted, Ordering::AcqRel) != muted {
			if muted {
				self.set_monitor(false);
			}
			// A quick mute/unmute may happen between callbacks: invalidate partial PCM too.
			self.gate.capture_generation.fetch_add(1, Ordering::AcqRel);
			if !muted {
				// The canceller hears the far end only while capturing; restart it on resume.
				self.gate.echo_reset.store(true, Ordering::Release);
			}
		}
		if self.gate.deafened.swap(deafened, Ordering::AcqRel) != deafened {
			self.gate.playback_generation.fetch_add(1, Ordering::AcqRel);
		}
	}
	/// Changes are coalesced and applied on the worker, never in device callbacks. The interface
	/// repeats the current settings every frame, so only a real change may wake the worker.
	pub fn set_processing(&self, mut settings: Processing) {
		settings.suppression_level = settings.suppression_level.min(3);
		settings.sensitivity_db = settings.sensitivity_db.map(|db| db.clamp(-80, 0));
		let changed = self.processing.send_if_modified(|current| {
			if *current == settings {
				return false;
			}
			self.set_monitor(false);
			self.gate.processing_ready.store(false, Ordering::Release);
			*current = settings;
			true
		});
		if changed {
			self.thread.unpark();
		}
	}
	/// Adjusts software gain without reopening devices. Defaults to 100%; clamps to 0..=200%.
	pub fn set_gain(&self, input_percent: u16, output_percent: u16) {
		self.gate
			.input_gain
			.store(input_percent.min(200), Ordering::Relaxed);
		self.gate
			.output_gain
			.store(output_percent.min(200), Ordering::Relaxed);
	}
}
impl Drop for Audio {
	fn drop(&mut self) {
		self.gate.stopped.store(true, Ordering::Release);
		self.gate.ready.store(false, Ordering::Release);
		self.thread.unpark();
	}
}

/// Six seconds of reopen attempts before an initial device failure fails the *call attempt*.
/// Once a call is live, a missing device never ends it: a headset can sleep or switch Bluetooth
/// profiles for minutes, and the person stays in the channel exactly as in the official client.
const MAX_RECOVERY_ATTEMPTS: u8 = 24;
const RECOVERY_DELAY: Duration = Duration::from_millis(250);
/// How long a live call waits between attempts while its devices stay away.
const RECOVERY_PATIENCE: Duration = Duration::from_secs(5);

/// Longest a recovery wait sleeps before letting the worker publish a due report.
const RECOVERY_TICK: Duration = Duration::from_secs(1);

/// Waits out a recovery delay. The interface wakes this worker for unrelated reasons, so a bare
/// park would collapse the retry window to one frame; only a call change ends the wait early.
/// The wait is sliced so a report that comes due during it is still published on time.
fn wait_recovery(gate: &Gate, revision: u64, delay: Duration, tick: impl FnMut()) {
	wait_recovery_with(
		delay,
		Instant::now,
		std::thread::park_timeout,
		|| {
			gate.stopped.load(Ordering::Acquire)
				|| gate.revision.load(Ordering::Acquire) != revision
		},
		tick,
	);
}

fn wait_recovery_with(
	delay: Duration,
	now: impl Fn() -> Instant,
	park: impl Fn(Duration),
	changed: impl Fn() -> bool,
	mut tick: impl FnMut(),
) {
	let deadline = now() + delay;
	loop {
		let remaining = deadline.saturating_duration_since(now());
		if remaining.is_zero() || changed() {
			return;
		}
		tick();
		park(remaining.min(RECOVERY_TICK));
	}
}

/// How long a microphone must stay open before its loss may rebuild the stream pair.
const MICROPHONE_SETTLED: Duration = Duration::from_secs(5);

/// Only the device retires its own stream. A backend may stop delivering capture callbacks
/// without the device being gone, so a gap in the callbacks is never evidence of failure.
fn microphone_failed(gate: &Gate, revision: u64) -> bool {
	gate.input_failed_revision.load(Ordering::Acquire) == revision
}

/// Whether the worker must retire the open microphone. A closed one is left alone.
fn microphone_retired(gate: &Gate, revision: u64, input_open: bool) -> bool {
	input_open && microphone_failed(gate, revision)
}

enum MicrophoneRetry<T> {
	Missing,
	ReopenDevices,
	ReopenInput(T),
}

// A replacement that delivers a callback and then fails must not rebuild playback again,
// even when a paused worker only sees both events after the settle time.
fn heard_microphone(rebuild_devices: &mut bool, input_age: Duration, failed: bool) {
	if !failed && input_age >= MICROPHONE_SETTLED {
		*rebuild_devices = true;
	}
}

/// Opens the pair's microphone. Both failures mark the microphone unavailable; only one
/// that could not be selected earns an input-first rebuild when it returns.
fn open_microphone<D, T>(
	gate: &Gate,
	attempt: InputAttempt,
	rebuild_devices: &mut bool,
	select: impl FnOnce() -> Result<D, &'static str>,
	open: impl FnOnce(D) -> Result<Option<T>, &'static str>,
) -> Result<Option<T>, &'static str> {
	gate.reopen_input(attempt, || {
		let selected = select();
		if !attempt.is_current(gate) {
			return Ok(None);
		}
		let device = selected.inspect_err(|_| *rebuild_devices = true)?;
		open(device)
	})
}

fn microphone_retry<T>(
	device: Option<T>,
	rebuild_devices: &mut bool,
	gate: &Gate,
	revision: u64,
) -> MicrophoneRetry<T> {
	match device {
		// Open the microphone first so a Bluetooth headset can switch to its call profile.
		Some(_) if *rebuild_devices => {
			*rebuild_devices = false;
			// Leave a revision another change already advanced as it is.
			let _ = gate.revision.compare_exchange(
				revision,
				revision + 1,
				Ordering::AcqRel,
				Ordering::Acquire,
			);
			MicrophoneRetry::ReopenDevices
		}
		Some(device) => MicrophoneRetry::ReopenInput(device),
		None => {
			*rebuild_devices = true;
			gate.input_failed_revision
				.fetch_max(revision, Ordering::AcqRel);
			MicrophoneRetry::Missing
		}
	}
}

/// A capture attempt belongs to the microphone demand that started its lookup.
#[derive(Clone, Copy)]
struct InputAttempt {
	revision: u64,
	#[cfg(target_os = "linux")]
	key: SharedInputKey,
}
impl InputAttempt {
	fn is_current(self, gate: &Gate) -> bool {
		#[cfg(target_os = "linux")]
		{
			gate.can_open_input(self.revision) && self.key == gate.shared_input_key(self.revision)
		}
		#[cfg(not(target_os = "linux"))]
		{
			gate.can_open_input(self.revision)
		}
	}
}

#[cfg(target_os = "linux")]
type SharedInputKey = (u64, u64);

type InputDevice = (cpal::Device, Option<Arc<cpal::Host>>);
type OpenedInput = (InputStream, rtrb::Consumer<Frame>, Option<String>);

#[cfg(target_os = "linux")]
type InputStream = DeferredInputDrop<cpal::Stream>;
#[cfg(not(target_os = "linux"))]
type InputStream = cpal::Stream;

#[cfg(target_os = "linux")]
struct SharedInputJobs {
	device: SharedInputDiscovery<InputDevice>,
	default_device: SharedInputDiscovery<String>,
	retirement: Option<InputRetirement<cpal::Stream>>,
}

#[cfg(target_os = "linux")]
impl Default for SharedInputJobs {
	fn default() -> Self {
		static DEVICE_LOOKUP: AtomicBool = AtomicBool::new(false);
		static DEFAULT_LOOKUP: AtomicBool = AtomicBool::new(false);
		Self {
			device: SharedInputDiscovery::new(&DEVICE_LOOKUP),
			default_device: SharedInputDiscovery::new(&DEFAULT_LOOKUP),
			retirement: None,
		}
	}
}

#[cfg(target_os = "linux")]
impl SharedInputJobs {
	fn finish(self) {
		if let Some(retirement) = self.retirement {
			retirement.finish();
		}
		self.device.finish();
		self.default_device.finish();
	}

	fn capture_available(&self) -> bool {
		self.retirement
			.as_ref()
			.is_none_or(|worker| worker.ready.load(Ordering::Acquire))
	}

	fn retirement(&mut self) -> Result<&InputRetirement<cpal::Stream>, &'static str> {
		match &mut self.retirement {
			Some(worker) => Ok(worker),
			slot @ None => Ok(slot.insert(
				InputRetirement::new().map_err(|_| "Could not start microphone cleanup worker")?,
			)),
		}
	}
}

/// One Linux capture can be active or retiring. Playback can keep running while
/// CPAL joins a native recording thread that is waiting on a driver or server.
#[cfg(target_os = "linux")]
struct InputRetirement<T> {
	ready: Arc<AtomicBool>,
	send: mpsc::SyncSender<T>,
	worker: std::thread::JoinHandle<()>,
}
#[cfg(target_os = "linux")]
impl<T: Send + 'static> InputRetirement<T> {
	fn new() -> std::io::Result<Self> {
		let (send, receive) = mpsc::sync_channel::<T>(1);
		let ready = Arc::new(AtomicBool::new(true));
		let worker_ready = ready.clone();
		let worker = std::thread::Builder::new()
			.name("voice-input-retirement".into())
			.spawn(move || {
				while let Ok(input) = receive.recv() {
					drop(input);
					worker_ready.store(true, Ordering::Release);
				}
			})?;
		Ok(Self {
			ready,
			send,
			worker,
		})
	}

	fn finish(self) {
		drop(self.send);
		let _ = self.worker.join();
	}

	fn defer(&self, input: T) -> DeferredInputDrop<T> {
		self.ready.store(false, Ordering::Release);
		DeferredInputDrop {
			input: Some(input),
			send: self.send.clone(),
		}
	}
}

#[cfg(target_os = "linux")]
struct DeferredInputDrop<T> {
	input: Option<T>,
	send: mpsc::SyncSender<T>,
}
#[cfg(target_os = "linux")]
impl<T> Drop for DeferredInputDrop<T> {
	fn drop(&mut self) {
		// A new input cannot open while a previous one is active or retiring.
		if let Some(input) = self.input.take() {
			let _ = self.send.try_send(input);
		}
	}
}

/// Keep one lookup of this kind in flight across calls and previews.
#[cfg(target_os = "linux")]
struct SharedInputDiscovery<T> {
	busy: &'static AtomicBool,
	pending: Option<DiscoveryJob<T>>,
}

#[cfg(target_os = "linux")]
struct DiscoveryJob<T> {
	key: SharedInputKey,
	result: mpsc::Receiver<Option<T>>,
	worker: std::thread::JoinHandle<()>,
}

#[cfg(target_os = "linux")]
struct DiscoveryPermit(&'static AtomicBool);

#[cfg(target_os = "linux")]
impl Drop for DiscoveryPermit {
	fn drop(&mut self) {
		self.0.store(false, Ordering::Release);
	}
}

#[cfg(target_os = "linux")]
impl<T: Send + 'static> SharedInputDiscovery<T> {
	fn new(busy: &'static AtomicBool) -> Self {
		Self {
			busy,
			pending: None,
		}
	}

	fn finish(self) {
		if let Some(job) = self.pending {
			drop(job.result);
			let _ = job.worker.join();
		}
	}

	fn poll<F: FnOnce() -> Option<T> + Send + 'static>(
		&mut self,
		key: SharedInputKey,
		discover: impl FnOnce() -> F,
	) -> Poll<Option<T>> {
		if let Some(job) = &self.pending {
			if !job.worker.is_finished() {
				return Poll::Pending;
			}
			let current = job.key == key;
			let result = job.result.try_recv().unwrap_or(None);
			self.pending = None;
			return if current {
				Poll::Ready(result)
			} else {
				Poll::Pending
			};
		}
		if self
			.busy
			.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
			.is_err()
		{
			return Poll::Pending;
		}

		let permit = DiscoveryPermit(self.busy);
		let (send, result) = mpsc::sync_channel(1);
		let discover = discover();
		let Ok(worker) = std::thread::Builder::new()
			.name("voice-input-discovery".into())
			.spawn(move || {
				let _permit = permit;
				let _ = send.try_send(discover());
			})
		else {
			return Poll::Ready(None);
		};
		self.pending = Some(DiscoveryJob {
			key,
			result,
			worker,
		});
		Poll::Pending
	}
}

struct Streams {
	// Reuse the connection that owns these streams for polling and microphone retries.
	// A new PulseAudio host opens a server connection and reactor thread.
	host: cpal::Host,
	// Present when shared capture recovered independently of the playback host.
	input_host: Option<Arc<cpal::Host>>,
	processing: Processing,
	input_gate: crate::activity::InputGate,
	input_callbacks: u64,
	input_opened: Instant,
	_input: Option<InputStream>,
	_output: cpal::Stream,
	input: rtrb::Consumer<Frame>,
	output: PreparedOutput,
	monitor: monitor::Pending,
	reference: rtrb::Consumer<Frame>,
	/// Devices actually opened, so a changed system default can be followed.
	output_id: Option<String>,
	input_id: Option<String>,
}
impl Streams {
	fn open_with_fallback(
		settings: &Devices,
		gate: Arc<Gate>,
		revision: u64,
		prefer_default: bool,
		rebuild_devices: &mut bool,
		discarded: &mut u64,
		#[cfg(target_os = "linux")] shared: &mut SharedInputJobs,
	) -> Result<Self, &'static str> {
		let mut candidates = [
			settings.clone(),
			Devices {
				input: settings.input.clone(),
				output: None,
			},
		];
		if prefer_default {
			candidates.rotate_right(1);
		}
		let mut attempted = Vec::with_capacity(candidates.len());
		let mut last_error = "No default audio device is available";
		for candidate in candidates {
			if attempted.contains(&candidate) {
				continue;
			}
			attempted.push(candidate.clone());
			let mut microphone_opened = false;
			match Self::open(
				&candidate,
				gate.clone(),
				revision,
				rebuild_devices,
				&mut microphone_opened,
				#[cfg(target_os = "linux")]
				shared,
			) {
				Ok(streams) => return Ok(streams),
				Err(error) => {
					// A failed attempt that had already opened the microphone dropped it
					// again, which is a capture close of its own.
					*discarded = discarded.saturating_add(u64::from(microphone_opened));
					last_error = error;
				}
			}
			if gate.stopped.load(Ordering::Acquire)
				|| !gate.ready.load(Ordering::Acquire)
				|| gate.revision.load(Ordering::Acquire) != revision
			{
				break;
			}
		}
		Err(last_error)
	}
	/// True when the call follows the system default and that default now points elsewhere.
	fn default_changed(&self, settings: &Devices) -> bool {
		let id = |device: Option<cpal::Device>| {
			device.and_then(|d| d.id().ok()).map(|id| id.to_string())
		};
		default_device_changed(
			settings.output.as_deref(),
			self.output_id.as_deref(),
			|| id(self.host.default_output_device()),
		) || (self.input_host.is_none() && self.default_input_changed(settings))
	}
	fn default_input_changed(&self, settings: &Devices) -> bool {
		default_device_changed(settings.input.as_deref(), self.input_id.as_deref(), || {
			self.host
				.default_input_device()?
				.id()
				.ok()
				.map(|id| id.to_string())
		})
	}

	#[cfg(target_os = "linux")]
	fn shared_default_changed(
		&self,
		settings: &Devices,
		discovery: &mut SharedInputDiscovery<String>,
		key: SharedInputKey,
	) -> bool {
		if let (Some(host), Some(opened)) = (&self.input_host, &self.input_id)
			&& settings.input.is_none()
			&& let Poll::Ready(Some(current)) = discovery.poll(key, || {
				let host = host.clone();
				move || {
					host.default_input_device()?
						.id()
						.ok()
						.map(|id| id.to_string())
				}
			}) {
			current != *opened
		} else {
			false
		}
	}
	fn retry_input_device(
		&self,
		selection: Option<&String>,
		#[cfg(target_os = "linux")] shared: &mut SharedInputJobs,
		#[cfg(target_os = "linux")] key: SharedInputKey,
	) -> Poll<Option<InputDevice>> {
		#[cfg(target_os = "linux")]
		if self.host.id() == cpal::HostId::Alsa
			&& selection.is_none_or(|id| selection_for_host(cpal::HostId::PulseAudio, id))
		{
			return shared.device.poll(key, || {
				let selection = selection.cloned();
				move || {
					// Shared host connection and device discovery can block.
					let host = cpal::default_host();
					if host.id() == cpal::HostId::Alsa {
						return None;
					}
					let input = choose(&host, selection.as_deref(), true).ok()?;
					Some((input, Some(Arc::new(host))))
				}
			});
		}
		Poll::Ready(
			choose(&self.host, selection.map(String::as_str), true)
				.ok()
				.map(|input| (input, None)),
		)
	}
	fn open(
		settings: &Devices,
		gate: Arc<Gate>,
		revision: u64,
		rebuild_devices: &mut bool,
		microphone_opened: &mut bool,
		#[cfg(target_os = "linux")] shared: &mut SharedInputJobs,
	) -> Result<Self, &'static str> {
		if gate.stopped.load(Ordering::Acquire)
			|| !gate.ready.load(Ordering::Acquire)
			|| gate.revision.load(Ordering::Acquire) != revision
		{
			return Err("Call changed before audio devices could open");
		}
		let attempt = gate.input_attempt(revision);
		let host = cpal::default_host();
		#[cfg(target_os = "linux")]
		let input_available = shared.capture_available();
		#[cfg(not(target_os = "linux"))]
		let input_available = true;
		let (input_stream, input_read, input_id) = if input_available && attempt.is_current(&gate) {
			match open_microphone(
				&gate,
				attempt,
				rebuild_devices,
				|| choose(&host, settings.input.as_deref(), true),
				|input| {
					open_input_stream(
						&host,
						&input,
						&gate,
						attempt,
						#[cfg(target_os = "linux")]
						shared,
					)
				},
			) {
				Ok(Some((stream, read, id))) => {
					*microphone_opened = true;
					(Some(stream), read, id)
				}
				Ok(None) | Err(_) => (None, rtrb::RingBuffer::new(8).1, None),
			}
		} else {
			(None, rtrb::RingBuffer::new(8).1, None)
		};
		// Starting a Bluetooth microphone can switch the paired speaker to its call format.
		let output = choose(&host, settings.output.as_deref(), false)?;
		let output_id = output.id().ok().map(|id| id.to_string());
		let output_config = platform::audio::output_config(
			&output,
			platform::audio::OutputConfigPreference::Voice,
		)?;
		let stream_config = output_config.config();
		#[cfg(target_os = "linux")]
		let stream_config = {
			let mut config = stream_config;
			if host.id() == cpal::HostId::PulseAudio {
				// Server-default playback buffers add seconds of latency and
				// desync the echo-cancellation reference from what is heard.
				config.buffer_size = cpal::BufferSize::Fixed(config.sample_rate / 50);
			}
			config
		};
		let (output_write, output_read) = prepared_channel();
		let (reference_write, reference_read) = rtrb::RingBuffer::new(8);
		let render = Playback::new(output_config.sample_rate(), output_read, reference_write);
		let output_stream = match output_config.sample_format() {
			cpal::SampleFormat::F32 => {
				output_stream::<f32>(&output, &stream_config, render, gate.clone(), revision)
			}
			cpal::SampleFormat::I16 => {
				output_stream::<i16>(&output, &stream_config, render, gate.clone(), revision)
			}
			cpal::SampleFormat::I32 => {
				output_stream::<i32>(&output, &stream_config, render, gate.clone(), revision)
			}
			cpal::SampleFormat::U16 => {
				output_stream::<u16>(&output, &stream_config, render, gate.clone(), revision)
			}
			_ => Err("Speaker sample format is not supported"),
		}?;
		if !gate.ready.load(Ordering::Acquire)
			|| gate.stopped.load(Ordering::Acquire)
			|| gate.revision.load(Ordering::Acquire) != revision
		{
			return Err("Call ended before audio devices were ready");
		}
		output_stream
			.play()
			.map_err(|_| "Could not start speaker playback")?;
		Ok(Self {
			host,
			input_host: None,
			input_callbacks: gate.input_callbacks.load(Ordering::Acquire),
			input_opened: Instant::now(),
			_input: input_stream,
			_output: output_stream,
			input: input_read,
			output: output_write,
			monitor: monitor::Pending::new(),
			reference: reference_read,
			processing: VoiceProcessing::from_legacy(false).effective(),
			input_gate: crate::activity::InputGate::default(),
			output_id,
			input_id,
		})
	}
	fn close_microphone(&mut self, gate: &Gate) {
		gate.cancel_monitor();
		gate.input_open_revision.store(0, Ordering::Release);
		self._input = None;
		#[cfg(target_os = "linux")]
		if self.input_host.is_some() {
			gate.shared_input_generation.fetch_add(1, Ordering::AcqRel);
		}
		self.input_host = None;
		self.input_id = None;
		self.input = rtrb::RingBuffer::new(8).1;
		gate.echo_reset.store(true, Ordering::Release);
	}
	/// Reopens the microphone alone. A canceled open does not count as a device failure.
	fn try_reopen_input(
		&mut self,
		input: &cpal::Device,
		input_host: Option<Arc<cpal::Host>>,
		gate: &Arc<Gate>,
		attempt: InputAttempt,
		#[cfg(target_os = "linux")] shared: &mut SharedInputJobs,
	) -> Result<Option<bool>, &'static str> {
		let opened = gate.reopen_input(attempt, || {
			open_input_stream(
				input_host.as_deref().unwrap_or(&self.host),
				input,
				gate,
				attempt,
				#[cfg(target_os = "linux")]
				shared,
			)
		})?;
		Ok(opened.map(|(stream, input_read, id)| {
			self._input = Some(stream);
			self.input_host = input_host;
			self.input = input_read;
			self.input_id = id;
			self.input_callbacks = gate.input_callbacks.load(Ordering::Acquire);
			self.input_opened = Instant::now();
			gate.echo_reset.store(true, Ordering::Release);
			gate.input_open_revision
				.store(attempt.revision, Ordering::Release);
			!microphone_failed(gate, attempt.revision)
		}))
	}
}
// A failed lookup is not evidence that a healthy stream's default changed. Device
// callback failures still trigger recovery and replace the host along with the streams.
fn default_device_changed(
	selection: Option<&str>,
	opened: Option<&str>,
	lookup: impl FnOnce() -> Option<String>,
) -> bool {
	selection.is_none()
		&& opened.is_some_and(|opened| lookup().is_some_and(|current| current != opened))
}
fn open_input_stream(
	_host: &cpal::Host,
	input: &cpal::Device,
	gate: &Arc<Gate>,
	attempt: InputAttempt,
	#[cfg(target_os = "linux")] shared: &mut SharedInputJobs,
) -> Result<Option<OpenedInput>, &'static str> {
	let revision = attempt.revision;
	#[cfg(target_os = "linux")]
	if !shared.capture_available() {
		return Ok(None);
	}
	#[cfg(target_os = "macos")]
	permission_macos::authorize(gate, revision)?;
	let input_id = input.id().ok().map(|id| id.to_string());
	let input_config = input_config(input)?;
	let stream_config = input_config.config();
	#[cfg(target_os = "linux")]
	let stream_config = {
		let mut config = stream_config;
		if _host.id() == cpal::HostId::PulseAudio {
			// Server-default record fragments can exceed our 160 ms ring. An
			// overrun resets and drains it, repeatedly discarding captured speech.
			config.buffer_size = cpal::BufferSize::Fixed(config.sample_rate / 50);
		}
		config
	};
	let (input_write, input_read) = rtrb::RingBuffer::new(8);
	let capture = Capture::new(input_config.sample_rate(), input_write);
	#[cfg(target_os = "linux")]
	let retirement = shared.retirement()?;
	if !attempt.is_current(gate) {
		return Ok(None);
	}
	let stream = match input_config.sample_format() {
		cpal::SampleFormat::F32 => {
			input_stream::<f32>(input, &stream_config, capture, gate.clone(), revision)
		}
		cpal::SampleFormat::I16 => {
			input_stream::<i16>(input, &stream_config, capture, gate.clone(), revision)
		}
		cpal::SampleFormat::I32 => {
			input_stream::<i32>(input, &stream_config, capture, gate.clone(), revision)
		}
		cpal::SampleFormat::U16 => {
			input_stream::<u16>(input, &stream_config, capture, gate.clone(), revision)
		}
		_ => Err("Microphone sample format is not supported"),
	}?;
	#[cfg(target_os = "linux")]
	let stream = retirement.defer(stream);
	if !attempt.is_current(gate) {
		return Ok(None);
	}
	#[cfg(target_os = "linux")]
	let native = stream.input.as_ref().expect("owned Linux capture");
	#[cfg(not(target_os = "linux"))]
	let native = &stream;
	native
		.play()
		.map_err(|_| "Could not start microphone; check system microphone permission")?;
	Ok(Some((stream, input_read, input_id)))
}
/// True when a serialized `host:device` selection belongs to the current host.
/// Device IDs store the host lowercase; `HostId::name()` keeps display case.
fn selection_for_host(host: cpal::HostId, selection: &str) -> bool {
	selection
		.split_once(':')
		.is_none_or(|(saved, _)| saved.eq_ignore_ascii_case(host.name()))
}

fn choose(host: &cpal::Host, id: Option<&str>, input: bool) -> Result<cpal::Device, &'static str> {
	#[cfg(target_os = "linux")]
	if input && id.is_none() && host.id() == cpal::HostId::Alsa {
		// A temporarily missing PulseAudio/PipeWire service must not turn a
		// default shared capture into direct hardware access.
		return Err("Selected microphone is unavailable");
	}
	if let Some(id) = id {
		if selection_for_host(host.id(), id) {
			let id = id.parse().map_err(|_| "Invalid audio device selection")?;
			if let Some(device) = host.device_by_id(&id) {
				return Ok(device);
			}
		}
		// A saved preference never silently picks a different microphone.
		if input {
			return Err("Selected microphone is unavailable");
		}
	}
	// Output keeps playing on the default while the selected device is absent.
	if input {
		host.default_input_device()
	} else {
		host.default_output_device()
	}
	.ok_or("No default audio device is available")
}
fn input_config(device: &cpal::Device) -> Result<cpal::SupportedStreamConfig, &'static str> {
	let supported: Vec<_> = device
		.supported_input_configs()
		.map_err(|_| "Microphone formats are unavailable")?
		.take(64)
		.collect();
	if let Some(config) = supported
		.into_iter()
		.filter(|c| c.channels() > 0)
		.filter(|c| supported_format(c.sample_format()))
		.filter_map(|c| c.try_with_sample_rate(48_000))
		.min_by_key(|c| c.channels())
	{
		return Ok(config);
	}
	let config = device
		.default_input_config()
		.map_err(|_| "Default audio format is unavailable")?;
	if config.channels() == 0
		|| !(8_000..=192_000).contains(&config.sample_rate())
		|| !supported_format(config.sample_format())
	{
		return Err("Audio device format is unsupported; choose another device");
	}
	Ok(config)
}
fn supported_format(format: cpal::SampleFormat) -> bool {
	matches!(
		format,
		cpal::SampleFormat::F32
			| cpal::SampleFormat::I16
			| cpal::SampleFormat::I32
			| cpal::SampleFormat::U16
	)
}
fn is_fatal_error(error: &cpal::Error) -> bool {
	!matches!(
		error.kind(),
		cpal::ErrorKind::Xrun | cpal::ErrorKind::RealtimeDenied | cpal::ErrorKind::DeviceChanged
	)
}
fn input_stream<T>(
	device: &cpal::Device,
	config: &cpal::StreamConfig,
	mut capture: Capture,
	gate: Arc<Gate>,
	revision: u64,
) -> Result<cpal::Stream, &'static str>
where
	T: cpal::SizedSample,
	f32: cpal::FromSample<T>,
{
	let channels = usize::from(config.channels);
	let failure = gate.clone();
	device
		.build_input_stream(
			*config,
			move |data: &[T], _| {
				if !data.is_empty() {
					gate.input_callbacks.fetch_add(1, Ordering::Release);
				}
				capture.process(data, channels, &gate);
			},
			move |error| {
				if is_fatal_error(&error) {
					if failure.diagnostics {
						let slot = CaptureError::from_kind(error.kind()) as usize;
						failure.input_errors[slot].fetch_add(1, Ordering::Relaxed);
					}
					if failure.revision.load(Ordering::Acquire) == revision {
						failure.cancel_monitor();
					}
					failure
						.input_failed_revision
						.fetch_max(revision, Ordering::AcqRel);
				}
			},
			None,
		)
		.map_err(|_| "Could not open microphone; check device and microphone permission")
}
fn output_stream<T>(
	device: &cpal::Device,
	config: &cpal::StreamConfig,
	mut output: Playback,
	gate: Arc<Gate>,
	revision: u64,
) -> Result<cpal::Stream, &'static str>
where
	T: cpal::SizedSample + cpal::FromSample<f32>,
{
	let channels = usize::from(config.channels);
	let failure = gate.clone();
	device
		.build_output_stream(
			*config,
			move |data: &mut [T], info| {
				let timestamp = info.timestamp();
				let latency = timestamp
					.playback
					.duration_since(timestamp.callback)
					.min(Duration::from_secs(1));
				output.render_at(data, channels, &gate, Instant::now() + latency);
			},
			move |error| {
				if is_fatal_error(&error) {
					if failure.revision.load(Ordering::Acquire) == revision {
						failure.cancel_monitor();
					}
					failure
						.failed_revision
						.fetch_max(revision, Ordering::AcqRel);
				}
			},
			None,
		)
		.map_err(|error| match error.kind() {
			cpal::ErrorKind::DeviceBusy => {
				"Could not open speaker device: device is busy; close other audio apps and retry"
			}
			cpal::ErrorKind::DeviceNotAvailable | cpal::ErrorKind::StreamInvalidated => {
				"Could not open speaker device: device disconnected or changed; select another output"
			}
			cpal::ErrorKind::UnsupportedConfig => {
				"Could not open speaker device: audio format is unsupported; check system sound settings"
			}
			cpal::ErrorKind::PermissionDenied => {
				"Could not open speaker device: system denied audio access"
			}
			_ => "Could not open speaker device: audio driver failed; check system sound settings",
		})
}
fn amplify(sample: f32, gain: f32) -> f32 {
	if sample.is_finite() {
		(sample * gain).clamp(-1.0, 1.0)
	} else {
		0.0
	}
}
// ponytail: linear conversion is a fallback for devices lacking 48 kHz; use a band-limited resampler if aliasing is measured to matter.
struct Capture {
	media_generation: u64,
	previous: Option<f32>,
	phase: f64,
	step: f64,
	frame: Frame,
	index: usize,
	output: rtrb::Producer<Frame>,
	overrun: bool,
}
impl Capture {
	fn process<T: cpal::SizedSample>(&mut self, data: &[T], channels: usize, gate: &Gate)
	where
		f32: cpal::FromSample<T>,
	{
		let generation = gate.capture_generation.load(Ordering::Acquire);
		if generation != self.media_generation {
			self.media_generation = generation;
			self.reset();
		}
		if !gate.capture() {
			self.reset();
			return;
		}
		for frame in data.chunks_exact(channels) {
			// Multichannel virtual devices (e.g. BlackHole 16ch) carry the source on
			// the first pair; averaging every channel would dilute it with silence.
			let frame = if channels > 8 { &frame[..2] } else { frame };
			let sample =
				frame.iter().map(|v| v.to_sample::<f32>()).sum::<f32>() / frame.len() as f32;
			// Keep microphone gain after AEC to avoid clipping the echo before cancellation.
			self.sample(amplify(sample, 1.0));
		}
		if std::mem::take(&mut self.overrun) {
			gate.echo_reset.store(true, Ordering::Release);
		}
	}
	fn new(rate: u32, output: rtrb::Producer<Frame>) -> Self {
		Self {
			media_generation: 0,
			previous: None,
			phase: 0.0,
			step: f64::from(rate) / 48_000.0,
			frame: [0.0; 960],
			index: 0,
			output,
			overrun: false,
		}
	}
	fn reset(&mut self) {
		self.previous = None;
		self.phase = 0.0;
		self.index = 0;
		self.frame.fill(0.0);
	}
	fn sample(&mut self, sample: f32) {
		if let Some(previous) = self.previous {
			while self.phase < 1.0 {
				self.frame[self.index] = previous + (sample - previous) * self.phase as f32;
				self.index += 1;
				if self.index == 960 {
					self.overrun |= self.output.push(self.frame).is_err();
					self.index = 0;
				}
				self.phase += self.step;
			}
			self.phase -= 1.0;
		}
		self.previous = Some(sample);
	}
}
// Keep exactly the existing remote backlog, independently of local-only
// monitor slots. The local backlog remains bounded at the previous six slots.
// A canceled monitor session cannot consume any remote admission capacity.
const REMOTE_PLAYBACK_CAPACITY: usize = 8;
const MONITOR_PLAYBACK_CAPACITY: usize = 6;
const PREPARED_PLAYBACK_CAPACITY: usize = REMOTE_PLAYBACK_CAPACITY + MONITOR_PLAYBACK_CAPACITY;

struct PreparedOutput {
	queue: rtrb::Producer<PreparedPlayback>,
	// Worker-only ledger of the enqueued frames. Retire entries using the
	// existing ring's consumer-head snapshot; the callback needs no new state.
	queued: std::collections::VecDeque<Option<monitor::Epoch>>,
}
fn prepared_channel() -> (PreparedOutput, rtrb::Consumer<PreparedPlayback>) {
	let (write, read) = rtrb::RingBuffer::new(PREPARED_PLAYBACK_CAPACITY);
	(
		PreparedOutput {
			queue: write,
			queued: std::collections::VecDeque::with_capacity(PREPARED_PLAYBACK_CAPACITY),
		},
		read,
	)
}
impl PreparedOutput {
	fn retire_consumed(&mut self) {
		// Only this producer appends. A consumer can retire more frames after
		// the snapshot, which merely makes this pass conservatively full.
		let occupied = PREPARED_PLAYBACK_CAPACITY - self.queue.slots();
		let consumed = self.queued.len() - occupied;
		self.queued.drain(..consumed);
	}
	fn remote_available(&mut self) -> bool {
		self.retire_consumed();
		self.queued.iter().filter(|entry| entry.is_none()).count() < REMOTE_PLAYBACK_CAPACITY
	}
	fn monitor_available(&mut self) -> bool {
		self.retire_consumed();
		self.queued.iter().filter(|entry| entry.is_some()).count() < MONITOR_PLAYBACK_CAPACITY
	}
	fn active_slot_available(&mut self, epoch: monitor::Epoch) -> bool {
		self.retire_consumed();
		// Preserve the old active playback latency bound, without counting
		// local-only entries from a stopped or replaced monitor epoch.
		self.queued
			.iter()
			.filter(|entry| entry.is_none_or(|tag| tag == epoch))
			.count()
			< REMOTE_PLAYBACK_CAPACITY
	}
	fn push(&mut self, frame: PreparedPlayback) -> Result<(), ()> {
		let local = frame.remote.monitor_tick.is_some();
		let tag = if local {
			Some(frame.monitor.as_ref().ok_or(())?.epoch)
		} else {
			None
		};
		if if local {
			!self.monitor_available()
		} else {
			!self.remote_available()
		} {
			return Err(());
		}
		// A successful enqueue always has exactly one ledger entry, even if
		// the consumer has already popped it before the next worker pass.
		self.queue.push(frame).map_err(|_| ())?;
		self.queued.push_back(tag);
		Ok(())
	}
}

fn prepare_playback(
	output: &mut PreparedOutput,
	playback: &crate::PlaybackReceiver,
	pending: &mut monitor::Pending,
	gate: &Gate,
) -> u64 {
	let mut drops = 0;
	for _ in 0..8 {
		// Keep remote PCM in the priority-aware worker queue until
		// the device ring has space. Canceled local ticks must
		// not cause the worker to drop remote speech.
		if gate.playback()
			&& (!output.remote_available()
				|| gate
					.monitor_epoch()
					.is_some_and(|epoch| !output.active_slot_available(epoch)))
		{
			break;
		}
		let Ok(frame) = playback.try_recv() else {
			break;
		};
		if gate.playback() {
			let epoch = gate.monitor_epoch();
			if frame
				.monitor_tick
				.is_some_and(|generation| epoch.is_none_or(|e| e.0 != generation))
			{
				continue;
			}
			let local = pending.take(epoch);
			if frame.monitor_tick.is_some() && (local.is_none() || !output.monitor_available()) {
				continue;
			}
			drops += u64::from(output.push(PreparedPlayback::new(frame, local)).is_err());
		}
	}
	drops
}

#[derive(Debug)]
struct PreparedPlayback {
	remote: crate::PlaybackFrame,
	monitor: Option<monitor::Prepared>,
}
impl PreparedPlayback {
	fn new(remote: crate::PlaybackFrame, local: Option<monitor::Packet>) -> Self {
		let monitor = local.map(|local| monitor::Prepared::new(&remote.samples, local));
		Self { remote, monitor }
	}
}
impl From<Frame> for PreparedPlayback {
	fn from(frame: Frame) -> Self {
		Self::new(frame.into(), None)
	}
}
impl From<crate::PlaybackFrame> for PreparedPlayback {
	fn from(frame: crate::PlaybackFrame) -> Self {
		Self::new(frame, None)
	}
}
#[derive(Clone, Copy, Default)]
struct PlaybackSample {
	remote: f32,
	prepared: Option<(monitor::Epoch, f32)>,
}
impl PlaybackSample {
	fn select(self, epoch: Option<monitor::Epoch>) -> f32 {
		match self.prepared {
			Some((tag, sample)) if Some(tag) == epoch => sample,
			_ => self.remote,
		}
	}
}
struct Playback {
	local_only: bool,
	prepared: Option<monitor::Prepared>,
	media_generation: u64,
	gaps: [u64; 2],
	input: rtrb::Consumer<PreparedPlayback>,
	reference: Capture,
	frame: Frame,
	index: usize,
	previous: PlaybackSample,
	next: PlaybackSample,
	phase: f64,
	step: f64,
	rate: u32,
}
impl Playback {
	#[cfg(test)]
	fn render<T: cpal::SizedSample + cpal::FromSample<f32>>(
		&mut self,
		data: &mut [T],
		channels: usize,
		gate: &Gate,
	) {
		self.render_at(data, channels, gate, Instant::now());
	}
	fn render_at<T: cpal::SizedSample + cpal::FromSample<f32>>(
		&mut self,
		data: &mut [T],
		channels: usize,
		gate: &Gate,
		at: Instant,
	) {
		let generation = gate.playback_generation.load(Ordering::Acquire);
		if generation != self.media_generation {
			self.media_generation = generation;
			self.reset();
		}
		let monitor_epoch = gate.monitor_epoch();
		if !gate.playback() {
			self.reset();
			data.fill(T::from_sample(0.0));
			for _ in data.chunks_exact(channels) {
				self.reference.sample(0.0);
			}
		} else {
			// Speaker volume and limiting happen before frames reach this callback.
			for (n, frame) in data.chunks_mut(channels).enumerate() {
				let at = at + Duration::from_secs_f64(n as f64 / f64::from(self.rate));
				let sample = self.sample_at(Some(at), monitor_epoch);
				frame.fill(T::from_sample(sample));
				// Reference actual output, including gain, underrun silence and resampling.
				self.reference.sample(sample);
			}
		}
		if gate.diagnostics {
			for (counter, value) in gate.output_gaps.iter().zip(std::mem::take(&mut self.gaps)) {
				if value != 0 {
					counter.fetch_add(value, Ordering::Relaxed);
				}
			}
		}
		if std::mem::take(&mut self.reference.overrun) {
			gate.echo_reset.store(true, Ordering::Release);
		}
	}
	fn new(
		rate: u32,
		input: rtrb::Consumer<PreparedPlayback>,
		reference: rtrb::Producer<Frame>,
	) -> Self {
		Self {
			local_only: false,
			prepared: None,
			media_generation: 0,
			gaps: [0; 2],
			input,
			reference: Capture::new(rate, reference),
			frame: [0.0; 960],
			index: 960,
			previous: PlaybackSample::default(),
			next: PlaybackSample::default(),
			phase: 1.0,
			step: 48_000.0 / f64::from(rate),
			rate,
		}
	}
	fn reset(&mut self) {
		for _ in 0..PREPARED_PLAYBACK_CAPACITY {
			if self.input.pop().is_err() {
				break;
			}
		}
		self.reference.reset();
		self.frame.fill(0.0);
		self.index = 960;
		self.previous = PlaybackSample::default();
		self.next = PlaybackSample::default();
		self.prepared = None;
		self.local_only = false;
		self.phase = 1.0;
	}
	#[cfg(test)]
	fn pull(&mut self, at: Option<Instant>) -> f32 {
		self.pull_prepared(at, None).remote
	}
	fn pull_prepared(
		&mut self,
		at: Option<Instant>,
		epoch: Option<monitor::Epoch>,
	) -> PlaybackSample {
		if self.local_only
			&& self
				.prepared
				.as_ref()
				.is_none_or(|local| Some(local.epoch) != epoch)
		{
			self.index = 960;
		}
		if self.index == 960 {
			self.local_only = false;
			self.frame = [0.0; 960];
			self.prepared = None;
			for _ in 0..PREPARED_PLAYBACK_CAPACITY {
				let Ok(PreparedPlayback {
					remote: frame,
					monitor,
				}) = self.input.pop()
				else {
					self.gaps[0] += 1;
					break;
				};
				if frame.monitor_tick.is_some()
					&& monitor
						.as_ref()
						.is_none_or(|local| Some(local.epoch) != epoch)
				{
					continue;
				}
				let stale = !frame.mixed
					&& frame
						.presentation
						.as_ref()
						.is_some_and(|tag| !tag.is_current());
				// The first millisecond may come from the previous frame's source; see `Lead`.
				let lead_stale = match &frame.lead {
					crate::presentation::Lead::Same => stale,
					crate::presentation::Lead::Call => false,
					crate::presentation::Lead::Stream(tag) => !tag.is_current(),
				};
				if stale && lead_stale {
					self.gaps[1] += 1;
					if let Some(mut local) = monitor.filter(|local| Some(local.epoch) == epoch) {
						local.mixed = local.local;
						self.local_only = true;
						self.prepared = Some(local);
						break;
					}
					continue;
				}
				if let Some(at) = at {
					for tag in std::iter::once(frame.presentation)
						.chain(frame.extra_presentations)
						.flatten()
					{
						tag.played(at);
					}
				}
				self.local_only = frame.monitor_tick.is_some();
				self.frame = frame.samples;
				self.prepared = monitor;
				let block = crate::limiter::BLOCK;
				if stale {
					self.frame[block..].fill(0.0);
					if let Some(local) = &mut self.prepared {
						local.mixed[block..].copy_from_slice(&local.local[block..]);
					}
				} else if lead_stale {
					self.frame[..block].fill(0.0);
					if let Some(local) = &mut self.prepared {
						local.mixed[..block].copy_from_slice(&local.local[..block]);
					}
				}
				break;
			}
			self.index = 0;
		}
		let value = self.frame[self.index];
		let prepared = self
			.prepared
			.as_ref()
			.map(|frame| (frame.epoch, frame.mixed[self.index]));
		self.index += 1;
		PlaybackSample {
			remote: if value.is_finite() {
				value.clamp(-1.0, 1.0)
			} else {
				0.0
			},
			prepared,
		}
	}
	#[cfg(test)]
	fn sample(&mut self) -> f32 {
		self.sample_at(None, None)
	}
	fn sample_at(&mut self, at: Option<Instant>, epoch: Option<monitor::Epoch>) -> f32 {
		while self.phase >= 1.0 {
			self.previous = self.next;
			self.next = self.pull_prepared(at, epoch);
			self.phase -= 1.0;
		}
		let previous = self.previous.select(epoch);
		let next = self.next.select(epoch);
		let value = previous + (next - previous) * self.phase as f32;
		self.phase += self.step;
		value
	}
}
/// Offline processing exercise: no audio host, native streams or Discord transport.
#[cfg(debug_assertions)]
pub fn debug_processing_check() {
	use model::voice_settings::InputProfile;
	let mut settings = VoiceProcessing::default();
	settings.custom.sensitivity_db = Some(-63);
	settings.profile = InputProfile::Studio;
	assert_eq!(settings.effective(), Processing::studio());
	settings.profile = InputProfile::Custom;
	assert_eq!(settings.effective().sensitivity_db, Some(-63));
	assert!(
		!Processing {
			sensitivity_db: Some(-1000),
			..Processing::default()
		}
		.is_valid()
	);
	for legacy in [false, true] {
		let migrated = VoiceProcessing::from_legacy(legacy).effective();
		assert_eq!(migrated.suppression == NoiseSuppression::RnNoise, legacy);
		assert!(
			migrated.echo_cancellation
				&& !migrated.automatic_gain
				&& migrated.sensitivity_db.is_none()
		);
	}
	let mut gate = crate::activity::InputGate::default();
	let mut quiet = [0.0001; 960];
	assert!(!gate.apply(&mut quiet, Some(-55)) && quiet == [0.0; 960]);
	let mut speech = [0.1; 960];
	assert!(gate.apply(&mut speech, Some(-55)));
	assert!(speech[0] < speech[959]);
	for _ in 0..11 {
		gate.apply(&mut [0.0; 960], Some(-55));
	}
	assert!(!gate.apply(&mut [0.0; 960], Some(-55)));
	let mut quiet = [0.0001; 960];
	assert!(gate.apply(&mut quiet, None) && quiet == [0.0001; 960]);
	let mut dsp = echo::Echo::new();
	dsp.configure(Processing::studio()).unwrap();
	let original = std::array::from_fn(|i| (i as f32 * 0.04).sin() * 0.2);
	let mut frame = original;
	dsp.capture(&mut frame, false).unwrap();
	assert_eq!(frame, original, "Studio must bypass DSP");
	for suppression in [
		NoiseSuppression::RnNoise,
		NoiseSuppression::WebRtc,
		NoiseSuppression::DeepFilterNet,
	] {
		dsp.configure(Processing {
			suppression,
			..Processing::default()
		})
		.unwrap();
		for _ in 0..40 {
			let mut frame = original;
			dsp.render(&[0.0; 960]).unwrap();
			dsp.capture(&mut frame, false).unwrap();
			assert!(frame.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
		}
		dsp.reset();
		let mut first = original;
		dsp.capture(&mut first, false).unwrap();
		dsp.reset();
		let mut second = original;
		dsp.capture(&mut second, false).unwrap();
		assert_eq!(first, second, "Reset must discard processor history");
	}
	dsp.configure(Processing::studio()).unwrap();
	let mut frame = original;
	dsp.capture(&mut frame, false).unwrap();
	assert_eq!(
		frame, original,
		"Live switch back to Studio must bypass DSP"
	);
	println!(
		"Offline voice processing passed: profiles, legacy mapping, sensitivity/release, Studio bypass, RNNoise/WebRTC/DeepFilterNet inference and history reset. No devices opened."
	);
}

#[cfg(test)]
mod tests {
	use super::*;
	#[cfg(target_os = "linux")]
	#[test]
	fn a_saved_selection_matches_only_its_own_host() {
		use cpal::HostId;
		assert!(selection_for_host(HostId::Alsa, "alsa:hw:0,0"));
		assert!(selection_for_host(
			HostId::PulseAudio,
			"pulseaudio:alsa_output.pci"
		));
		assert!(!selection_for_host(HostId::PulseAudio, "alsa:hw:0,0"));
		assert!(!selection_for_host(HostId::Alsa, "pulseaudio:bluez_input"));
	}
	#[test]
	fn deepfilternet_caps_strength_and_resets_history() {
		let mut dsp = echo::Echo::new();
		let full = Processing {
			suppression: NoiseSuppression::DeepFilterNet,
			suppression_level: 2,
			..Processing::studio()
		};
		dsp.configure(full).unwrap();
		let mut seed = 17_u32;
		let mut noise = || -> Frame {
			std::array::from_fn(|_| {
				seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
				(seed as i32 as f32 / i32::MAX as f32) * 0.05
			})
		};
		fn residual(dsp: &mut echo::Echo, noise: &mut impl FnMut() -> Frame) -> f32 {
			let (mut before, mut after) = (0.0, 0.0);
			for tick in 0..60 {
				let raw = noise();
				let mut clean = raw;
				dsp.capture(&mut clean, false).unwrap();
				if tick >= 30 {
					before += raw.iter().map(|s| s * s).sum::<f32>();
					after += clean.iter().map(|s| s * s).sum::<f32>();
				}
			}
			after / before
		}
		let full_residual = residual(&mut dsp, &mut noise);
		assert!(full_residual < 0.1, "{full_residual}");
		// Low caps attenuation at 12 dB: residual energy 0.063.
		dsp.configure(Processing {
			suppression_level: 0,
			..full
		})
		.unwrap();
		let low_residual = residual(&mut dsp, &mut noise);
		assert!((0.03..0.13).contains(&low_residual), "{low_residual}");
		// Look-ahead and recurrent state hold earlier microphone audio; a reset must drop it.
		let probe = noise();
		let [mut first, mut second] = [probe; 2];
		dsp.reset();
		dsp.capture(&mut first, false).unwrap();
		dsp.reset();
		dsp.capture(&mut second, false).unwrap();
		assert_eq!(first, second);
	}
	fn audio_without_devices() -> Audio {
		let (settings, _) = tokio::sync::watch::channel(Devices::default());
		let (processing, _) =
			tokio::sync::watch::channel(VoiceProcessing::from_legacy(false).effective());
		Audio {
			gate: Arc::new(Gate::default()),
			settings,
			processing,
			thread: std::thread::current(),
			done: None,
		}
	}

	#[cfg(target_os = "linux")]
	#[test]
	fn microphone_readiness_distinguishes_mute_pending_and_failure() {
		let audio = audio_without_devices();
		let gate = &audio.gate;
		audio.set_ready(true);
		let revision = gate.revision.load(Ordering::Acquire);
		assert!(gate.acknowledge(revision));
		gate.input_open_revision.store(revision, Ordering::Release);
		assert!(audio.microphone_ready());

		audio.set_microphone_paused(true);
		assert!(!audio.microphone_ready() && !audio.microphone_unavailable());
		gate.input_open_revision.store(0, Ordering::Release);
		audio.set_microphone_paused(false);
		assert!(audio.is_ready() && gate.playback());
		assert!(!audio.microphone_ready() && !audio.microphone_unavailable());

		gate.input_open_revision.store(revision, Ordering::Release);
		assert!(audio.microphone_ready());
		gate.input_failed_revision
			.store(revision, Ordering::Release);
		assert!(!audio.microphone_ready() && audio.microphone_unavailable());
		assert!(audio.is_ready() && gate.playback());
	}

	#[test]
	fn rapid_mute_toggles_never_flush_playback_and_end_in_the_latest_state() {
		let audio = audio_without_devices();
		let gate = &audio.gate;
		let generations = || {
			(
				gate.capture_generation.load(Ordering::Acquire),
				gate.playback_generation.load(Ordering::Acquire),
			)
		};
		for _ in 0..10 {
			audio.set_controls(true, false);
			audio.set_controls(false, false);
		}
		assert_eq!(generations(), (20, 0));
		assert!(!gate.muted.load(Ordering::Acquire) && !gate.deafened.load(Ordering::Acquire));
		// Repeating the current state is a no-op.
		gate.echo_reset.store(false, Ordering::Release);
		audio.set_controls(false, false);
		assert_eq!(generations(), (20, 0));
		assert!(!gate.echo_reset.load(Ordering::Acquire));
		// Muting never restarts the canceller; only resuming the microphone does.
		audio.set_controls(true, false);
		assert!(!gate.echo_reset.load(Ordering::Acquire));
		// Deafening implies muted; a deafen burst from muted leaves capture untouched.
		for _ in 0..3 {
			audio.set_controls(true, true);
			audio.set_controls(true, false);
		}
		assert_eq!(generations(), (21, 6));
		audio.set_controls(false, true);
		assert!(gate.muted.load(Ordering::Acquire) && gate.deafened.load(Ordering::Acquire));
		audio.set_controls(false, false);
		assert!(!gate.muted.load(Ordering::Acquire) && gate.echo_reset.load(Ordering::Acquire));
	}

	#[test]
	fn default_device_polling_preserves_ready_streams_until_a_confirmed_change() {
		let audio = audio_without_devices();
		audio.set_ready(true);
		let revision = audio.gate.revision.load(Ordering::Acquire);
		assert!(audio.gate.acknowledge(revision));
		let mut opened = "pulse:headphones".to_owned();
		let mut reopens = 0;
		// Ten minutes of one-second polls, including transient lookup failures,
		// must leave an established call ready. Then follow one real change once.
		for poll in 0..602 {
			let observed = match poll {
				600.. => Some("pulse:speakers"),
				_ if poll % 3 == 0 => None,
				_ => Some("pulse:headphones"),
			};
			if default_device_changed(None, Some(&opened), || observed.map(str::to_owned)) {
				reopens += 1;
				let next = audio.gate.revision.fetch_add(1, Ordering::AcqRel) + 1;
				assert!(!audio.is_ready());
				opened = observed.unwrap().to_owned();
				assert!(audio.gate.acknowledge(next));
			}
			assert!(audio.is_ready());
			assert_eq!(reopens, usize::from(poll >= 600));
		}
		assert_eq!(audio.gate.revision.load(Ordering::Acquire), revision + 1);
	}

	#[test]
	fn explicit_or_unopened_devices_do_not_query_system_defaults() {
		assert!(!default_device_changed(
			Some("selected"),
			Some("opened"),
			|| { panic!("Explicit device selection must not query the default") }
		));
		assert!(!default_device_changed(None, None, || {
			panic!("Disabled or unavailable input has no active default to follow")
		}));
	}

	#[test]
	fn a_quiet_microphone_is_not_a_failed_one() {
		let audio = audio_without_devices();
		audio.set_ready(true);
		let revision = audio.gate.revision.load(Ordering::Acquire);
		assert!(audio.gate.acknowledge(revision));
		// The worker retires an open microphone only when the device reported a fatal error.
		// A stream that stays open and delivers nothing for as long as the call lasts is
		// kept: a backend may stop delivering callbacks without the device being gone.
		assert!(!microphone_retired(&audio.gate, revision, true));
		assert!(!audio.microphone_unavailable());
		audio
			.gate
			.input_failed_revision
			.fetch_max(revision, Ordering::AcqRel);
		assert!(microphone_retired(&audio.gate, revision, true));
		// A closed microphone is not retired again, and a failure belongs to the call
		// revision that saw it.
		assert!(!microphone_retired(&audio.gate, revision, false));
		assert!(!microphone_retired(&audio.gate, revision + 1, true));
	}

	#[test]
	fn recovery_wait_survives_unrelated_wake_ups() {
		let start = Instant::now();
		let elapsed = std::cell::Cell::new(Duration::ZERO);
		let parks = std::cell::Cell::new(0u32);
		let ticks = std::cell::Cell::new(0u32);
		wait_recovery_with(
			Duration::from_millis(250),
			|| start + elapsed.get(),
			|requested| {
				parks.set(parks.get() + 1);
				// The interface wakes the worker every frame; that must not end the wait.
				elapsed.set(elapsed.get() + Duration::from_millis(16).min(requested));
			},
			|| false,
			|| ticks.set(ticks.get() + 1),
		);
		assert!(elapsed.get() >= Duration::from_millis(250));
		assert!(parks.get() > 1);
		assert_eq!(ticks.get(), parks.get());
		// A long wait is sliced, so a report that comes due during it is still published.
		let parks = std::cell::Cell::new(0u32);
		let longest = std::cell::Cell::new(Duration::ZERO);
		let elapsed = std::cell::Cell::new(Duration::ZERO);
		wait_recovery_with(
			Duration::from_secs(5),
			|| start + elapsed.get(),
			|requested| {
				parks.set(parks.get() + 1);
				longest.set(longest.get().max(requested));
				elapsed.set(elapsed.get() + requested);
			},
			|| false,
			|| {},
		);
		assert!(elapsed.get() >= Duration::from_secs(5));
		assert!(longest.get() <= RECOVERY_TICK);
		// A call change ends the wait instead of holding the worker for the full delay.
		let parks = std::cell::Cell::new(0u32);
		let ticks = std::cell::Cell::new(0u32);
		wait_recovery_with(
			Duration::from_secs(5),
			|| start,
			|_| parks.set(parks.get() + 1),
			|| true,
			|| ticks.set(ticks.get() + 1),
		);
		assert_eq!(parks.get(), 0);
		assert_eq!(ticks.get(), 0);
	}

	#[test]
	fn device_readiness_rejects_stale_open_and_fast_security_transitions() {
		let audio = audio_without_devices();
		audio.set_ready(true);
		let first = audio.gate.revision.load(Ordering::Acquire);
		assert!(!audio.is_ready());
		assert!(audio.gate.acknowledge(first));
		assert!(audio.is_ready() && audio.gate.capture() && audio.gate.playback());
		audio.set_ready(false);
		assert!(!audio.is_ready() && !audio.gate.capture() && !audio.gate.playback());
		audio.set_ready(true); // Worker has not observed the intervening pause.
		let second = audio.gate.revision.load(Ordering::Acquire);
		assert_eq!(first, second); // Established devices survive a security pause.
		assert!(audio.is_ready());
		assert_eq!(audio.gate.capture_generation.load(Ordering::Acquire), 1);
		assert_eq!(audio.gate.playback_generation.load(Ordering::Acquire), 1);
		// A pause while devices are still opening must invalidate their late result.
		audio.gate.acknowledged_revision.store(0, Ordering::Release);
		audio.set_ready(false);
		audio.set_ready(true);
		let pending = audio.gate.revision.load(Ordering::Acquire);
		assert_ne!(second, pending);
		assert!(!audio.gate.acknowledge(second));
		assert!(audio.gate.acknowledge(pending));
		audio.set_ready(true);
		assert_eq!(audio.gate.revision.load(Ordering::Acquire), pending);
		audio.set_devices(Devices::default());
		assert_eq!(audio.gate.revision.load(Ordering::Acquire), pending);
		audio.set_devices(Devices {
			input: Some("synthetic-device".into()),
			output: None,
		});
		let third = audio.gate.revision.load(Ordering::Acquire);
		assert_ne!(pending, third);
		assert!(!audio.is_ready() && !audio.gate.capture());
		assert!(!audio.gate.acknowledge(pending));
		audio.gate.failed_revision.store(pending, Ordering::Release);
		assert!(!audio.is_stopped()); // A retired device cannot fail the new configuration.
		assert!(audio.gate.acknowledge(third));
		assert!(audio.is_ready());
		audio.gate.failed_revision.store(third, Ordering::Release);
		// A failing device pauses media for the reopen; only the worker ending is final.
		assert!(!audio.is_stopped());
		assert!(!audio.is_ready());
	}

	#[test]
	fn listen_only_keeps_playback_without_input_and_mute_does_not_reopen_devices() {
		let audio = audio_without_devices();
		audio.set_input_enabled(false);
		audio.set_ready(true);
		let revision = audio.gate.revision.load(Ordering::Acquire);
		assert!(audio.gate.acknowledge(revision));
		assert!(audio.is_ready() && audio.gate.playback());
		assert!(!audio.gate.capture());
		let (send, mut received) = rtrb::RingBuffer::new(8);
		let mut capture = Capture::new(48_000, send);
		capture.process(&[0.25_f32; 961], 1, &audio.gate);
		assert!(received.pop().is_err());
		audio.set_controls(true, false);
		audio.set_controls(false, false);
		audio.set_input_enabled(false);
		assert_eq!(audio.gate.revision.load(Ordering::Acquire), revision);
		assert!(!audio.gate.capture() && audio.gate.playback());
		audio.set_input_enabled(true);
		let next = audio.gate.revision.load(Ordering::Acquire);
		assert_ne!(next, revision);
		assert!(!audio.is_ready() && !audio.gate.capture());
		assert!(audio.gate.acknowledge(next));
		assert!(audio.gate.capture() && audio.gate.playback());
		#[cfg(target_os = "linux")]
		{
			audio.set_microphone_paused(true);
			assert!(!audio.gate.wants_input() && !audio.gate.capture());
			assert!(audio.gate.playback());
			audio.set_controls(true, false);
			audio.set_microphone_paused(false);
			assert!(audio.gate.wants_input() && !audio.gate.capture());
			assert_eq!(audio.gate.revision.load(Ordering::Acquire), next);
		}
	}

	#[test]
	fn multichannel_input_downmixes_only_the_first_pair() {
		let audio = audio_without_devices();
		audio.set_ready(true);
		assert!(
			audio
				.gate
				.acknowledge(audio.gate.revision.load(Ordering::Acquire))
		);
		let (send, mut received) = rtrb::RingBuffer::new(8);
		let mut capture = Capture::new(48_000, send);
		// 16-channel frames with the signal on the first pair only.
		let mut data = vec![0.0f32; 961 * 16];
		for frame in data.as_chunks_mut::<16>().0 {
			frame[0] = 0.5;
			frame[1] = 0.5;
		}
		capture.process(&data, 16, &audio.gate);
		let frame = received.pop().unwrap();
		assert!(frame.iter().all(|s| (s - 0.5).abs() < 0.01), "{frame:?}");
	}

	#[test]
	fn gain_defaults_clamps_and_sanitizes_without_devices() {
		let audio = audio_without_devices();
		assert_eq!(audio.gate.input_gain.load(Ordering::Relaxed), 100);
		assert_eq!(audio.gate.output_gain.load(Ordering::Relaxed), 100);
		audio.set_ready(true);
		assert!(
			audio
				.gate
				.acknowledge(audio.gate.revision.load(Ordering::Acquire))
		);
		for (percent, expected) in [(0, 0.0), (100, 0.75), (200, 1.0), (u16::MAX, 1.0)] {
			audio.set_gain(percent, percent);
			for sample in [0.75_f32, -0.75] {
				let expected = expected * sample.signum();
				let (send, mut receive) = rtrb::RingBuffer::new(8);
				let mut capture = Capture::new(48_000, send);
				capture.process(&[sample; 961], 1, &audio.gate);
				assert!(receive.pop().unwrap().iter().all(|s| *s == sample));
				assert_eq!(
					amplify(sample, f32::from(percent.min(200)) / 100.0),
					expected
				);
				let (mut send, receive) = prepared_channel();
				send.push([sample; 960].into()).unwrap();
				let mut playback = Playback::new(48_000, receive, rtrb::RingBuffer::new(8).0);
				let mut rendered = [0.0_f32; 1920];
				playback.render(&mut rendered, 2, &audio.gate);
				assert_eq!(&rendered[..2], &[0.0, 0.0]);
				// Speaker volume is applied before the limiter, upstream of the callback.
				assert!(rendered[2..].iter().all(|s| *s == sample));
			}
		}
		for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
			let (send, mut receive) = rtrb::RingBuffer::new(8);
			let mut capture = Capture::new(48_000, send);
			capture.process(&[invalid; 961], 1, &audio.gate);
			assert_eq!(receive.pop().unwrap(), [0.0; 960]);
			let (mut send, receive) = prepared_channel();
			send.push([invalid; 960].into()).unwrap();
			let mut playback = Playback::new(48_000, receive, rtrb::RingBuffer::new(8).0);
			let mut rendered = [1.0_f32; 960];
			playback.render(&mut rendered, 1, &audio.gate);
			assert_eq!(rendered, [0.0; 960]);
		}
	}

	#[test]
	fn in_call_monitor_mixes_locally_and_stop_preserves_remote_playback() {
		let audio = audio_without_devices();
		audio.set_ready(true);
		let revision = audio.gate.revision.load(Ordering::Acquire);
		assert!(audio.gate.acknowledge(revision));
		let (mut remote, receive) = prepared_channel();
		let mut playback = Playback::new(48_000, receive, rtrb::RingBuffer::new(8).0);
		audio.set_monitor(true);
		let epoch = audio.gate.monitor_epoch().unwrap();
		remote
			.push(PreparedPlayback::new(
				[0.25; 960].into(),
				Some(monitor::Packet {
					epoch,
					samples: [0.5; 960],
				}),
			))
			.unwrap();
		let mut rendered = [0.0; 2];
		playback.render(&mut rendered, 1, &audio.gate);
		assert_eq!(rendered, [0.0, 0.625]);
		audio.set_monitor(false);
		playback.render(&mut rendered, 1, &audio.gate);
		assert_eq!(rendered, [0.25; 2]);
		// Muting gates capture and local feedback but not the remote lane.
		audio.set_monitor(true);
		audio.set_controls(true, false);
		assert!(audio.gate.monitor_epoch().is_none());
		playback.render(&mut rendered, 1, &audio.gate);
		assert_eq!(rendered, [0.25; 2]);
		audio.set_controls(false, false);
		audio.gate.echo_reset.store(false, Ordering::Release);
		audio.set_monitor(true);
		let request = audio.monitor_request().unwrap();
		audio.gate.echo_reset.store(true, Ordering::Release);
		assert_eq!(audio.monitor_request(), Some(request));
		assert!(audio.gate.monitor_epoch().is_none());
		audio.gate.echo_reset.store(false, Ordering::Release);
		assert_eq!(audio.monitor_request(), Some(request));
		audio.set_ready(false);
		audio.set_ready(true);
		audio.gate.echo_reset.store(false, Ordering::Release);
		assert!(audio.monitor_request().is_none());
		audio.set_monitor(true);
		assert!(audio.monitor_request().is_some());
		audio.set_devices(Devices {
			input: None,
			output: Some("replacement".into()),
		});
		let revision = audio.gate.revision.load(Ordering::Acquire);
		assert!(audio.gate.acknowledge(revision));
		assert!(audio.monitor_request().is_none());
	}

	#[test]
	fn boosted_sidetone_is_limited_and_a_restarted_monitor_cannot_leak_its_tail() {
		let gate = Gate::default();
		gate.ready.store(true, Ordering::Release);
		assert!(gate.acknowledge(gate.revision.load(Ordering::Acquire)));
		gate.monitor_generation.store(1, Ordering::Release);
		let epoch = gate.monitor_epoch().unwrap();
		let mut monitor_output = monitor::Processor::default();
		let (mut queue, read) = prepared_channel();
		let (transport, playback_queue) = crate::playback_channel();
		let mut pending = monitor::Pending::new();
		let mut playback = Playback::new(48_000, read, rtrb::RingBuffer::new(8).0);
		let original =
			std::array::from_fn(|index| 0.8 * (index as f32 * std::f32::consts::TAU / 48.0).sin());
		pending.push(monitor_output.prepare(epoch, original, 2.0));
		transport
			.try_send(crate::PlaybackFrame::monitor_tick(epoch.0))
			.unwrap();
		assert_eq!(
			prepare_playback(&mut queue, &playback_queue, &mut pending, &gate),
			0
		);
		let mut rendered = [0.0_f32; 960];
		playback.render(&mut rendered, 1, &gate);
		assert!(
			rendered
				.iter()
				.all(|sample| sample.is_finite() && sample.abs() < 1.0)
		);
		assert!(rendered.iter().any(|sample| sample.abs() > 0.9));
		assert!(
			rendered[..crate::limiter::BLOCK]
				.iter()
				.all(|sample| *sample == 0.0)
		);
		// Stop immediately: remote samples do not pass through the local limiter.
		gate.cancel_monitor();
		transport
			.try_send(crate::PlaybackFrame::from([0.25; 960]))
			.unwrap();
		assert_eq!(
			prepare_playback(&mut queue, &playback_queue, &mut pending, &gate),
			0
		);
		let mut remote = [0.0; 960];
		playback.render(&mut remote, 1, &gate);
		assert!(remote[1..].iter().all(|sample| *sample == 0.25));
		// A new epoch resets gain and the one-millisecond delayed block even when
		// Stop and Start both occur before the worker observes the intermediate state.
		gate.monitor_generation.store(3, Ordering::Release);
		let next = gate.monitor_epoch().unwrap();
		pending.push(monitor_output.prepare(next, [0.0; 960], 0.0));
		transport
			.try_send(crate::PlaybackFrame::monitor_tick(next.0))
			.unwrap();
		assert_eq!(
			prepare_playback(&mut queue, &playback_queue, &mut pending, &gate),
			0
		);
		let mut restarted = [1.0; 960];
		playback.render(&mut restarted, 1, &gate);
		assert!(restarted[1..].iter().all(|sample| *sample == 0.0));
		// Echo/reference reset can leave the same request epoch. Explicit reset must
		// discard its delayed block and initial gain too.
		let _ = monitor_output.prepare(next, original, 2.0);
		monitor_output.reset();
		let clean = monitor_output.prepare(next, [0.0; 960], 0.0);
		assert_eq!(clean.samples, [0.0; 960]);
	}

	#[test]
	fn monitor_prepared_blocks_cover_a_two_frame_device_callback() {
		let audio = audio_without_devices();
		audio.set_ready(true);
		assert!(
			audio
				.gate
				.acknowledge(audio.gate.revision.load(Ordering::Acquire))
		);
		audio.set_monitor(true);
		let epoch = audio.gate.monitor_epoch().unwrap();
		let (mut queue, read) = prepared_channel();
		for _ in 0..2 {
			queue
				.push(PreparedPlayback::new(
					crate::PlaybackFrame::monitor_tick(epoch.0),
					Some(monitor::Packet {
						epoch,
						samples: [0.5; 960],
					}),
				))
				.unwrap();
		}
		let mut playback = Playback::new(48_000, read, rtrb::RingBuffer::new(8).0);
		let mut output = [0.0; 1920];
		playback.render(&mut output, 1, &audio.gate);
		assert_eq!(output[0], 0.0);
		assert!(output[1..].iter().all(|sample| *sample == 0.5));
	}

	#[test]
	fn canceled_device_backlog_leaves_room_for_remote_speech() {
		for callback_frames in [1, 2, 3, 4] {
			let audio = audio_without_devices();
			audio.set_ready(true);
			assert!(
				audio
					.gate
					.acknowledge(audio.gate.revision.load(Ordering::Acquire))
			);
			audio.set_monitor(true);
			let epoch = audio.gate.monitor_epoch().unwrap();
			let (mut queue, read) = prepared_channel();
			let (transport, playback_queue) = crate::playback_channel();
			let mut pending = monitor::Pending::new();
			for _ in 0..8 {
				pending.push(monitor::Packet {
					epoch,
					samples: [0.5; 960],
				});
				transport
					.try_send(crate::PlaybackFrame::monitor_tick(epoch.0))
					.unwrap();
			}
			assert_eq!(
				prepare_playback(&mut queue, &playback_queue, &mut pending, &audio.gate),
				0
			);
			audio.set_monitor(false);
			// A backend may invoke the callback for multiple 20 ms blocks.
			// All remote PCM already available to the worker must be heard.
			for frame in 1..=callback_frames {
				transport
					.try_send(crate::PlaybackFrame::from([frame as f32 / 8.0; 960]))
					.unwrap();
			}
			assert_eq!(
				prepare_playback(&mut queue, &playback_queue, &mut pending, &audio.gate),
				0
			);
			let mut playback = Playback::new(48_000, read, rtrb::RingBuffer::new(8).0);
			let mut output = vec![0.0; callback_frames * 960];
			playback.render(&mut output, 1, &audio.gate);
			assert_eq!(output[0], 0.0);
			for (i, sample) in output[1..].iter().enumerate() {
				assert_eq!(
					*sample,
					(i / 960 + 1) as f32 / 8.0,
					"callback {callback_frames}, sample {i}"
				);
			}
		}
	}

	#[test]
	fn pending_echo_reset_leaves_room_for_remote_speech_and_preserves_monitor_request() {
		let gate = Gate::default();
		gate.ready.store(true, Ordering::Release);
		assert!(gate.acknowledge(gate.revision.load(Ordering::Acquire)));
		gate.monitor_generation.store(1, Ordering::Release);
		let epoch = gate.monitor_epoch().unwrap();
		let (mut queue, read) = prepared_channel();
		let (transport, playback_queue) = crate::playback_channel();
		let mut pending = monitor::Pending::new();
		for _ in 0..6 {
			pending.push(monitor::Packet {
				epoch,
				samples: [0.75; 960],
			});
			transport
				.try_send(crate::PlaybackFrame::monitor_tick(epoch.0))
				.unwrap();
		}
		assert_eq!(
			prepare_playback(&mut queue, &playback_queue, &mut pending, &gate),
			0
		);
		gate.echo_reset.store(true, Ordering::Release);
		assert_eq!(gate.monitor_request_epoch(), Some(epoch));
		assert!(gate.monitor_epoch().is_none());
		for frame in 1..=3 {
			transport
				.try_send(crate::PlaybackFrame::from([frame as f32 / 8.0; 960]))
				.unwrap();
		}
		assert_eq!(
			prepare_playback(&mut queue, &playback_queue, &mut pending, &gate),
			0
		);
		let mut playback = Playback::new(48_000, read, rtrb::RingBuffer::new(8).0);
		let mut rendered = [0.0; 2880];
		playback.render(&mut rendered, 1, &gate);
		assert_eq!(rendered[0], 0.0);
		for (i, value) in rendered[1..].iter().enumerate() {
			assert_eq!(*value, (i / 960 + 1) as f32 / 8.0, "sample {i}");
		}
		assert!(playback_queue.try_recv().is_err());
		assert!(gate.echo_reset.swap(false, Ordering::AcqRel));
		assert_eq!(gate.monitor_epoch(), Some(epoch));
		pending.push(monitor::Packet {
			epoch,
			samples: [0.125; 960],
		});
		transport
			.try_send(crate::PlaybackFrame::monitor_tick(epoch.0))
			.unwrap();
		assert_eq!(
			prepare_playback(&mut queue, &playback_queue, &mut pending, &gate),
			0
		);
		let mut recovered = [0.0; 960];
		playback.render(&mut recovered, 1, &gate);
		assert!(recovered[1..].iter().all(|value| *value == 0.125));
	}

	#[test]
	fn recovered_monitor_keeps_active_admission_bound_before_device_drains() {
		let gate = Gate::default();
		gate.ready.store(true, Ordering::Release);
		assert!(gate.acknowledge(gate.revision.load(Ordering::Acquire)));
		gate.monitor_generation.store(1, Ordering::Release);
		let epoch = gate.monitor_epoch().unwrap();
		let (mut queue, read) = prepared_channel();
		let (transport, playback_queue) = crate::playback_channel();
		let mut pending = monitor::Pending::new();
		for _ in 0..6 {
			pending.push(monitor::Packet {
				epoch,
				samples: [0.5; 960],
			});
			transport
				.try_send(crate::PlaybackFrame::monitor_tick(epoch.0))
				.unwrap();
		}
		assert_eq!(
			prepare_playback(&mut queue, &playback_queue, &mut pending, &gate),
			0
		);
		gate.echo_reset.store(true, Ordering::Release);
		for frame in 1..=8 {
			transport
				.try_send(crate::PlaybackFrame::from([frame as f32 / 8.0; 960]))
				.unwrap();
		}
		assert_eq!(
			prepare_playback(&mut queue, &playback_queue, &mut pending, &gate),
			0
		);
		assert_eq!(queue.queued.len(), PREPARED_PLAYBACK_CAPACITY);
		assert!(gate.echo_reset.swap(false, Ordering::AcqRel));
		assert_eq!(gate.monitor_epoch(), Some(epoch));
		transport
			.try_send(crate::PlaybackFrame::from([0.25; 960]))
			.unwrap();
		assert_eq!(
			prepare_playback(&mut queue, &playback_queue, &mut pending, &gate),
			0
		);
		assert_eq!(queue.queued.len(), PREPARED_PLAYBACK_CAPACITY);
		let mut playback = Playback::new(48_000, read, rtrb::RingBuffer::new(8).0);
		let mut rendered = [0.0; 960];
		playback.render(&mut rendered, 1, &gate);
		assert_eq!(rendered[0], 0.0);
		assert!(rendered[1..].iter().all(|value| *value == 0.5));
		assert_eq!(
			prepare_playback(&mut queue, &playback_queue, &mut pending, &gate),
			0
		);
		assert_eq!(queue.queued.len(), PREPARED_PLAYBACK_CAPACITY - 1);
		assert!(!queue.active_slot_available(epoch));
		assert_eq!(playback_queue.try_recv().unwrap().samples, [0.25; 960]);
	}

	#[test]
	fn active_monitor_does_not_expand_the_existing_playback_backlog() {
		let audio = audio_without_devices();
		audio.set_ready(true);
		assert!(
			audio
				.gate
				.acknowledge(audio.gate.revision.load(Ordering::Acquire))
		);
		audio.set_monitor(true);
		let epoch = audio.gate.monitor_epoch().unwrap();
		let (mut queue, read) = prepared_channel();
		let (transport, playback_queue) = crate::playback_channel();
		let mut pending = monitor::Pending::new();
		for _ in 0..6 {
			pending.push(monitor::Packet {
				epoch,
				samples: [0.5; 960],
			});
			transport
				.try_send(crate::PlaybackFrame::monitor_tick(epoch.0))
				.unwrap();
		}
		assert_eq!(
			prepare_playback(&mut queue, &playback_queue, &mut pending, &audio.gate),
			0
		);
		for frame in 1..=3 {
			transport
				.try_send(crate::PlaybackFrame::from([frame as f32 / 8.0; 960]))
				.unwrap();
		}
		assert_eq!(
			prepare_playback(&mut queue, &playback_queue, &mut pending, &audio.gate),
			0
		);
		// The third remote slot remains upstream while the six local and two
		// remote slots are pending, exactly as with the old eight-slot ring.
		assert!(!queue.active_slot_available(epoch));
		let mut playback = Playback::new(48_000, read, rtrb::RingBuffer::new(8).0);
		let mut rendered = [0.0; 960];
		playback.render(&mut rendered, 1, &audio.gate);
		assert_eq!(rendered[0], 0.0);
		assert!(rendered[1..].iter().all(|value| *value == 0.5));
		assert_eq!(
			prepare_playback(&mut queue, &playback_queue, &mut pending, &audio.gate),
			0
		);
		assert!(playback_queue.try_recv().is_err());
		let mut rendered = [0.0; 8 * 960 + 1];
		playback.render(&mut rendered, 1, &audio.gate);
		assert!(rendered[..5 * 960 + 1].iter().all(|value| *value == 0.5));
		for (i, value) in rendered[5 * 960 + 1..].iter().enumerate() {
			assert_eq!(*value, (i / 960 + 1) as f32 / 8.0);
		}
	}

	#[test]
	fn prepared_queue_remote_cap_and_capacity_recover_after_reset() {
		let (mut send, receive) = prepared_channel();
		for _ in 0..MONITOR_PLAYBACK_CAPACITY {
			send.push(PreparedPlayback::new(
				crate::PlaybackFrame::monitor_tick(1),
				Some(monitor::Packet {
					epoch: monitor::Epoch(1, 0, 1),
					samples: [0.5; 960],
				}),
			))
			.unwrap();
		}
		assert!(!send.monitor_available());
		for _ in 0..REMOTE_PLAYBACK_CAPACITY {
			send.push([0.25; 960].into()).unwrap();
		}
		assert!(send.push([0.25; 960].into()).is_err());
		let mut playback = Playback::new(48_000, receive, rtrb::RingBuffer::new(8).0);
		playback.reset();
		assert!(send.monitor_available());
		assert!(send.remote_available());
		// Reset releases all old entries; ordinary speech retains its exact original cap.
		for _ in 0..8 {
			send.push([0.25; 960].into()).unwrap();
		}
		assert!(send.push([0.25; 960].into()).is_err());
		assert_eq!(playback.pull(None), 0.25);
		assert!(send.remote_available());
	}

	#[test]
	fn prepared_queue_preserves_order_across_concurrent_admission_and_dequeue() {
		let (mut send, mut receive) = prepared_channel();
		std::thread::scope(|scope| {
			let writer = scope.spawn(move || {
				for sequence in 0..2000 {
					let local = sequence % 3 == 0;
					loop {
						let frame = if local {
							crate::PlaybackFrame::monitor_tick(sequence)
						} else {
							crate::PlaybackFrame::from([sequence as f32; 960])
						};
						let packet = local.then_some(monitor::Packet {
							epoch: monitor::Epoch(sequence, 0, 1),
							samples: [0.5; 960],
						});
						if send.push(PreparedPlayback::new(frame, packet)).is_ok() {
							break;
						}
						std::thread::yield_now();
					}
				}
				send
			});
			for sequence in 0..2000 {
				let frame = loop {
					if let Ok(frame) = receive.pop() {
						break frame.remote;
					}
					std::thread::yield_now();
				};
				if sequence % 3 == 0 {
					assert_eq!(frame.monitor_tick, Some(sequence));
				} else {
					assert_eq!(frame.samples[0], sequence as f32);
				}
			}
			let mut send = writer.join().unwrap();
			assert!(receive.pop().is_err());
			for _ in 0..8 {
				send.push([0.25; 960].into()).unwrap();
			}
			assert!(send.push([0.25; 960].into()).is_err());
		});
	}

	#[test]
	fn canceled_monitor_samples_cannot_reappear_after_restart() {
		let audio = audio_without_devices();
		audio.set_ready(true);
		assert!(
			audio
				.gate
				.acknowledge(audio.gate.revision.load(Ordering::Acquire))
		);
		audio.set_monitor(true);
		let first = audio.gate.monitor_epoch().unwrap();
		let (mut queue, read) = prepared_channel();
		let (transport, playback_queue) = crate::playback_channel();
		let mut pending = monitor::Pending::new();
		for _ in 0..6 {
			pending.push(monitor::Packet {
				epoch: first,
				samples: [0.75; 960],
			});
			transport
				.try_send(crate::PlaybackFrame::monitor_tick(first.0))
				.unwrap();
		}
		assert_eq!(
			prepare_playback(&mut queue, &playback_queue, &mut pending, &audio.gate),
			0
		);
		audio.set_monitor(false);
		audio.set_monitor(true);
		let second = audio.gate.monitor_epoch().unwrap();
		assert_ne!(first, second);
		for frame in 1..=3 {
			pending.push(monitor::Packet {
				epoch: second,
				samples: [0.125; 960],
			});
			transport
				.try_send(crate::PlaybackFrame::from([frame as f32 / 4.0; 960]))
				.unwrap();
		}
		assert_eq!(
			prepare_playback(&mut queue, &playback_queue, &mut pending, &audio.gate),
			0
		);
		let mut playback = Playback::new(48_000, read, rtrb::RingBuffer::new(8).0);
		let mut rendered = [0.0; 2880];
		playback.render(&mut rendered, 1, &audio.gate);
		assert_eq!(rendered[0], 0.0);
		for (i, value) in rendered[1..].iter().enumerate() {
			let remote = (i / 960 + 1) as f32 / 4.0;
			assert_eq!(*value, remote + 0.125 * (1.0 - remote));
		}
	}

	#[test]
	fn stopped_monitor_skips_queued_silent_ticks_and_preserves_remote_pcm() {
		let audio = audio_without_devices();
		audio.set_ready(true);
		assert!(
			audio
				.gate
				.acknowledge(audio.gate.revision.load(Ordering::Acquire))
		);
		audio.set_monitor(true);
		let epoch = audio.gate.monitor_epoch().unwrap();
		let (mut queue, read) = prepared_channel();
		let clock = Arc::new(crate::presentation::Clock::default());
		let stale_stream = crate::PlaybackFrame {
			presentation: Some(clock.stamp(Instant::now())),
			..crate::PlaybackFrame::from([0.75; 960])
		};
		clock.reset();
		for frame in [stale_stream, crate::PlaybackFrame::monitor_tick(epoch.0)] {
			queue
				.push(PreparedPlayback::new(
					frame,
					Some(monitor::Packet {
						epoch,
						samples: [0.5; 960],
					}),
				))
				.unwrap();
		}
		queue.push([0.25; 960].into()).unwrap();
		let mut playback = Playback::new(48_000, read, rtrb::RingBuffer::new(8).0);
		let mut output = [0.0; 2];
		playback.render(&mut output, 1, &audio.gate);
		assert_eq!(output, [0.0, 0.5]);
		audio.set_monitor(false);
		playback.render(&mut output, 1, &audio.gate);
		assert_eq!(output, [0.0, 0.25]);
	}
	#[test]
	fn runtime_gain_updates_preserve_gates_and_discard_buffered_audio() {
		let audio = audio_without_devices();
		let (capture_send, mut captured) = rtrb::RingBuffer::new(8);
		let mut capture = Capture::new(48_000, capture_send);
		let (mut playback_send, playback_receive) = prepared_channel();
		let mut playback = Playback::new(48_000, playback_receive, rtrb::RingBuffer::new(8).0);
		let mut rendered = [1.0_f32; 2];
		playback_send.push([0.25; 960].into()).unwrap();
		capture.process(&[0.25; 961], 1, &audio.gate);
		playback.render(&mut rendered, 1, &audio.gate);
		assert!(captured.pop().is_err());
		assert_eq!(rendered, [0.0; 2]);
		audio.set_ready(true);
		assert!(
			audio
				.gate
				.acknowledge(audio.gate.revision.load(Ordering::Acquire))
		);
		playback.render(&mut rendered, 1, &audio.gate);
		assert_eq!(rendered, [0.0; 2]);

		// The same callback state observes new controls; no stream needs recreation.
		playback.reset();
		playback_send.push([0.25; 960].into()).unwrap();
		playback.render(&mut rendered, 1, &audio.gate);
		assert_eq!(rendered, [0.0, 0.25]);
		audio.set_gain(200, 0);
		capture.process(&[0.25; 961], 1, &audio.gate);
		assert_eq!(captured.pop().unwrap(), [0.25; 960]);
		playback.render(&mut rendered, 1, &audio.gate);
		assert_eq!(rendered, [0.25; 2]);
		audio.set_gain(0, 200);
		capture.process(&[0.25; 960], 1, &audio.gate);
		let frame = captured.pop().unwrap();
		assert_eq!(frame, [0.25; 960]); // Microphone gain now follows AEC on the worker.
		playback.render(&mut rendered, 1, &audio.gate);
		assert_eq!(rendered, [0.25; 2]);

		audio.set_controls(true, false);
		capture.process(&[0.75; 961], 1, &audio.gate);
		assert!(captured.pop().is_err());
		playback.render(&mut rendered, 1, &audio.gate);
		// Muting the microphone never drops what you are hearing.
		assert_eq!(rendered, [0.25; 2]);
		audio.set_controls(false, true);
		playback_send.push([0.75; 960].into()).unwrap();
		capture.process(&[0.75; 961], 1, &audio.gate);
		playback.render(&mut rendered, 1, &audio.gate);
		assert!(captured.pop().is_err());
		assert_eq!(rendered, [0.0; 2]);
		audio.set_controls(false, false);
		audio.set_gain(100, 100);
		capture.process(&[0.25; 961], 1, &audio.gate);
		assert_eq!(captured.pop().unwrap(), [0.25; 960]);
		playback.render(&mut rendered, 1, &audio.gate);
		assert_eq!(rendered, [0.0; 2]);
		audio.gate.stopped.store(true, Ordering::Release);
		capture.process(&[0.75; 961], 1, &audio.gate);
		playback_send.push([0.75; 960].into()).unwrap();
		playback.render(&mut rendered, 1, &audio.gate);
		assert!(captured.pop().is_err());
		assert_eq!(rendered, [0.0; 2]);
	}

	#[test]
	fn resampling_buffers_and_capture_gate_are_bounded_without_devices() {
		let gate = Gate::default();
		assert!(!gate.capture());
		gate.ready.store(true, Ordering::Release);
		assert!(gate.acknowledge(gate.revision.load(Ordering::Acquire)));
		assert!(gate.capture());
		gate.muted.store(true, Ordering::Release);
		assert!(!gate.capture());
		assert!(gate.playback());
		gate.deafened.store(true, Ordering::Release);
		assert!(!gate.playback());
		for rate in [44_100, 48_000, 96_000] {
			let (send, mut receive) = rtrb::RingBuffer::new(8);
			let mut capture = Capture::new(rate, send);
			let mut count = 0;
			for _ in 0..rate {
				capture.sample(0.25);
				while let Ok(frame) = receive.pop() {
					assert!(frame.iter().all(|s| (*s - 0.25).abs() < 0.0001));
					count += 960;
				}
			}
			assert!((47_040..=48_000).contains(&count));
		}
		let (mut send, receive) = prepared_channel();
		for _ in 0..8 {
			send.push([0.5; 960].into()).unwrap();
		}
		assert!(send.push([0.5; 960].into()).is_err());
		let mut playback = Playback::new(44_100, receive, rtrb::RingBuffer::new(8).0);
		for _ in 0..7000 {
			assert!(playback.sample().is_finite());
		}
		playback.reset();
		assert_eq!(playback.sample(), 0.0);
	}

	#[cfg(target_os = "linux")]
	#[test]
	fn pending_shared_input_keeps_audio_worker_free_and_discards_stale_results() {
		static SLOT: AtomicBool = AtomicBool::new(false);
		let mut discovery = SharedInputDiscovery::new(&SLOT);
		let (release, blocked) = mpsc::sync_channel(1);
		let (started, began) = mpsc::sync_channel(1);
		assert_eq!(
			discovery.poll((1, 0), || move || {
				started.send(()).unwrap();
				blocked.recv().ok()
			}),
			Poll::Pending
		);
		began.recv_timeout(Duration::from_secs(2)).unwrap();
		for key in [(1, 0), (2, 0), (1, 1)] {
			// While the backend is blocked, the worker can keep polling and
			// a new device revision cannot enqueue another lookup.
			assert_eq!(
				discovery.poll(key, || || panic!("duplicate discovery")),
				Poll::Pending
			);
		}
		release.send("old device").unwrap();
		let deadline = Instant::now() + Duration::from_secs(2);
		while !discovery.pending.as_ref().unwrap().worker.is_finished() {
			assert!(Instant::now() < deadline, "discovery did not finish");
			std::thread::yield_now();
		}
		assert_eq!(
			discovery.poll((1, 1), || || panic!("consumes the stale result first")),
			Poll::Pending
		);
		assert!(discovery.pending.is_none());
	}

	#[cfg(target_os = "linux")]
	#[test]
	fn stalled_discovery_keeps_shutdown_pending_and_bounds_replacement_jobs() {
		static DEVICE: AtomicBool = AtomicBool::new(false);
		static DEFAULT: AtomicBool = AtomicBool::new(false);
		let mut jobs = SharedInputJobs {
			device: SharedInputDiscovery::new(&DEVICE),
			default_device: SharedInputDiscovery::new(&DEFAULT),
			retirement: None,
		};
		let (device_started, device_began) = mpsc::sync_channel(1);
		let (default_started, default_began) = mpsc::sync_channel(1);
		let (release_device, device_waiting) = mpsc::sync_channel::<()>(1);
		let (release_default, default_waiting) = mpsc::sync_channel::<()>(1);
		assert!(
			jobs.device
				.poll((1, 0), || move || {
					device_started.send(()).unwrap();
					let _ = device_waiting.recv();
					None
				})
				.is_pending()
		);
		assert!(
			jobs.default_device
				.poll((1, 0), || move || {
					default_started.send(()).unwrap();
					let _ = default_waiting.recv();
					None
				})
				.is_pending()
		);
		device_began.recv_timeout(Duration::from_secs(2)).unwrap();
		default_began.recv_timeout(Duration::from_secs(2)).unwrap();

		let (done, finished) = mpsc::sync_channel(1);
		let shutdown = std::thread::spawn(move || {
			jobs.finish();
			done.send(()).unwrap();
		});
		for revision in 2..10 {
			// An abandoned preview or a replacement trying to discover must not
			// spawn extra native work while the previous call is still retiring.
			let mut device = SharedInputDiscovery::<()>::new(&DEVICE);
			let mut default = SharedInputDiscovery::<()>::new(&DEFAULT);
			assert!(
				device
					.poll((revision, 0), || || panic!("duplicate device worker"))
					.is_pending()
			);
			assert!(
				default
					.poll((revision, 0), || || panic!("duplicate default worker"))
					.is_pending()
			);
			assert!(device.pending.is_none() && default.pending.is_none());
		}
		assert_eq!(
			finished.recv_timeout(Duration::from_millis(50)),
			Err(mpsc::RecvTimeoutError::Timeout)
		);
		release_device.send(()).unwrap();
		assert_eq!(
			finished.recv_timeout(Duration::from_millis(50)),
			Err(mpsc::RecvTimeoutError::Timeout)
		);
		release_default.send(()).unwrap();
		finished.recv_timeout(Duration::from_secs(2)).unwrap();
		shutdown.join().unwrap();
		assert!(!DEVICE.load(Ordering::Acquire) && !DEFAULT.load(Ordering::Acquire));
	}

	#[cfg(target_os = "linux")]
	#[test]
	fn linux_microphone_retirement_does_not_wait_on_playback() {
		struct SlowDrop(mpsc::SyncSender<()>, mpsc::Receiver<()>);
		impl Drop for SlowDrop {
			fn drop(&mut self) {
				self.0.send(()).unwrap();
				let _ = self.1.recv();
			}
		}

		let retirement = InputRetirement::new().unwrap();
		let (started, entered) = mpsc::sync_channel(1);
		let (release, waiting) = mpsc::sync_channel(1);
		let input = retirement.defer(SlowDrop(started, waiting));
		drop(input);
		entered.recv_timeout(Duration::from_secs(2)).unwrap();
		// The playback worker already regained control. A second shared
		// capture must wait for the pending native teardown.
		assert!(!retirement.ready.load(Ordering::Acquire));
		let (finished, completion) = mpsc::sync_channel(1);
		let shutdown = std::thread::spawn(move || {
			retirement.finish();
			finished.send(()).unwrap();
		});
		assert!(matches!(
			completion.recv_timeout(Duration::from_millis(50)),
			Err(mpsc::RecvTimeoutError::Timeout)
		));
		release.send(()).unwrap();
		completion.recv_timeout(Duration::from_secs(2)).unwrap();
		shutdown.join().unwrap();
	}

	#[cfg(target_os = "linux")]
	#[test]
	fn rapid_mute_cycle_invalidates_delivery_even_when_capture_is_allowed_again() {
		let audio = audio_without_devices();
		audio.set_ready(true);
		let gate = &audio.gate;
		let revision = gate.revision.load(Ordering::Acquire);
		assert!(gate.acknowledge(revision));
		let mut rebuild_devices = false;
		let before_mute = gate.input_attempt(revision);
		assert_eq!(
			open_microphone(
				gate,
				before_mute,
				&mut rebuild_devices,
				|| {
					audio.set_microphone_paused(true);
					audio.set_microphone_paused(false);
					assert!(gate.can_open_input(revision) && gate.playback());
					Ok("stale default")
				},
				|_| -> Result<Option<()>, _> { panic!("opened a device selected before mute") },
			),
			Ok(None),
		);
		assert!(!audio.microphone_unavailable() && !rebuild_devices);
		assert!(gate.input_attempt(revision).is_current(gate));
	}

	#[cfg(target_os = "linux")]
	#[test]
	fn linux_capture_uses_one_retirement_slot() {
		let mut shared = SharedInputJobs::default();
		assert!(shared.capture_available());
		let readiness = shared.retirement().unwrap().ready.clone();
		// A pending close blocks the next open even if the playback host changes.
		readiness.store(false, Ordering::Release);
		assert!(!shared.capture_available());
		assert!(Arc::ptr_eq(&shared.retirement().unwrap().ready, &readiness));
		assert!(!shared.capture_available());
		readiness.store(true, Ordering::Release);
		assert!(shared.capture_available());
		shared.retirement.take().unwrap().finish();
	}

	#[cfg(target_os = "linux")]
	#[test]
	fn muting_during_input_selection_or_open_cancels_without_a_failure() {
		let audio = audio_without_devices();
		audio.set_ready(true);
		let gate = &audio.gate;
		let revision = gate.revision.load(Ordering::Acquire);
		assert!(gate.acknowledge(revision));
		let mut rebuild_devices = false;
		assert_eq!(
			open_microphone(
				gate,
				gate.input_attempt(revision),
				&mut rebuild_devices,
				|| {
					audio.set_microphone_paused(true);
					Ok("device")
				},
				|_| -> Result<Option<()>, _> { panic!("capture opened while muted") },
			),
			Ok(None)
		);
		assert!(!microphone_failed(gate, revision) && !rebuild_devices && gate.playback());
		audio.set_microphone_paused(false);
		assert_eq!(
			gate.reopen_input::<()>(gate.input_attempt(revision), || {
				audio.set_microphone_paused(true);
				Err("backend failed as capture was canceled")
			}),
			Ok(None)
		);
		audio.set_microphone_paused(false);
		assert!(!audio.microphone_unavailable() && gate.playback());
	}

	#[test]
	fn returning_headset_rebuilds_the_stream_pair_once() {
		let gate = Gate::default();
		gate.ready.store(true, Ordering::Release);
		let revision = || gate.revision.load(Ordering::Acquire);
		let mut rebuild_devices = false;
		// A replacement that delivers one callback and then fails keeps playback running.
		heard_microphone(&mut rebuild_devices, Duration::from_millis(20), false);
		assert!(!rebuild_devices);
		// A worker paused by a rekey sees that callback and its failure only after settling.
		heard_microphone(&mut rebuild_devices, MICROPHONE_SETTLED * 2, true);
		assert!(!rebuild_devices);
		// A microphone that was in use before it went quiet earns one pair rebuild.
		heard_microphone(&mut rebuild_devices, MICROPHONE_SETTLED, false);
		assert!(rebuild_devices);
		rebuild_devices = false;
		// A selected microphone that fails to open with the pair stays on input-only retries.
		let opened = open_microphone::<_, ()>(
			&gate,
			gate.input_attempt(revision()),
			&mut rebuild_devices,
			|| Ok("headset"),
			|_| Err("busy"),
		);
		assert!(opened.is_err() && !rebuild_devices);
		assert_eq!(
			gate.input_failed_revision.load(Ordering::Acquire),
			revision()
		);
		assert!(matches!(
			microphone_retry(Some("headset"), &mut rebuild_devices, &gate, revision()),
			MicrophoneRetry::ReopenInput("headset")
		));
		// A microphone missing when the pair opens gets the input-first rebuild on return.
		let opened = open_microphone::<&str, ()>(
			&gate,
			gate.input_attempt(revision()),
			&mut rebuild_devices,
			|| Err("missing"),
			|_| Ok(Some(())),
		);
		assert!(opened.is_err());
		assert_eq!(
			gate.input_failed_revision.load(Ordering::Acquire),
			revision()
		);
		let pair = revision();
		assert!(matches!(
			microphone_retry(Some("headset"), &mut rebuild_devices, &gate, pair),
			MicrophoneRetry::ReopenDevices
		));
		assert_eq!(revision(), pair + 1);
		let mut retry = |device: Option<&'static str>| {
			microphone_retry(device, &mut rebuild_devices, &gate, revision())
		};
		// A microphone that never started can be retried without disturbing playback.
		assert!(matches!(
			retry(Some("headset")),
			MicrophoneRetry::ReopenInput("headset")
		));
		assert!(matches!(retry(None), MicrophoneRetry::Missing));
		// Input-only open cannot recover on a headset that needs to switch profiles
		// before playback starts. The next attempt must retire the open pair.
		let start = revision();
		assert!(matches!(
			retry(Some("headset")),
			MicrophoneRetry::ReopenDevices
		));
		assert_eq!(revision(), start + 1);
		// A still-failing microphone must not tear down working playback every poll.
		assert!(matches!(
			retry(Some("headset")),
			MicrophoneRetry::ReopenInput("headset")
		));
		assert!(matches!(retry(None), MicrophoneRetry::Missing));
		assert!(matches!(
			retry(Some("headset")),
			MicrophoneRetry::ReopenDevices
		));
		assert_eq!(revision(), start + 2);
		// A pair another change already retired is not skipped past a second revision.
		let mut rebuild_devices = true;
		let stale = revision();
		gate.revision.fetch_add(1, Ordering::AcqRel);
		assert!(matches!(
			microphone_retry(Some("headset"), &mut rebuild_devices, &gate, stale),
			MicrophoneRetry::ReopenDevices
		));
		assert_eq!(revision(), stale + 1);
	}
	#[test]
	fn microphone_recovery_preserves_startup_failures() {
		let audio = audio_without_devices();
		audio.set_ready(true);
		let revision = audio.gate.revision.load(Ordering::Acquire);
		assert!(audio.gate.acknowledge(revision));
		let gate = &audio.gate;
		#[cfg(target_os = "linux")]
		{
			audio.set_microphone_paused(true);
			assert!(!audio.microphone_unavailable());
			audio.set_microphone_paused(false);
			let mut rebuild = false;
			assert!(matches!(
				microphone_retry::<()>(None, &mut rebuild, gate, revision),
				MicrophoneRetry::Missing
			));
			assert!(audio.microphone_unavailable() && gate.playback() && !gate.capture());
			gate.reopen_input(gate.input_attempt(revision), || Ok(Some(())))
				.unwrap();
			assert!(!audio.microphone_unavailable() && gate.capture());
		}
		assert!(
			gate.reopen_input::<()>(gate.input_attempt(revision), || Err("unavailable"))
				.is_err()
		);
		assert!(audio.microphone_unavailable());
		assert!(
			gate.reopen_input::<()>(gate.input_attempt(revision), || {
				assert!(
					audio.microphone_unavailable(),
					"A retry keeps the warning up"
				);
				Err("unavailable")
			})
			.is_err()
		);
		assert!(audio.microphone_unavailable());
		// A successful open can still report a fatal error through its callback.
		gate.reopen_input(gate.input_attempt(revision), || {
			gate.input_failed_revision
				.fetch_max(revision, Ordering::AcqRel);
			Ok(Some(()))
		})
		.unwrap();
		assert!(audio.microphone_unavailable());
		gate.reopen_input(gate.input_attempt(revision), || Ok(Some(())))
			.unwrap();
		assert!(!audio.microphone_unavailable());

		{
			for non_fatal in [
				cpal::ErrorKind::Xrun,
				cpal::ErrorKind::RealtimeDenied,
				cpal::ErrorKind::DeviceChanged,
			] {
				assert!(!is_fatal_error(&cpal::Error::from(non_fatal)));
			}
			for fatal in [
				cpal::ErrorKind::DeviceNotAvailable,
				cpal::ErrorKind::StreamInvalidated,
				cpal::ErrorKind::PermissionDenied,
				cpal::ErrorKind::DeviceBusy,
			] {
				assert!(is_fatal_error(&cpal::Error::from(fatal)));
			}
		}
	}
	#[test]
	fn mixed_streams_report_device_time_to_all_four_playback_clocks() {
		let first = Arc::new(crate::presentation::Clock::default());
		let second = Arc::new(crate::presentation::Clock::default());
		let third = Arc::new(crate::presentation::Clock::default());
		let fourth = Arc::new(crate::presentation::Clock::default());
		let now = Instant::now();
		let stream = |clock: &Arc<crate::presentation::Clock>, sample| crate::PlaybackFrame {
			samples: [sample; 960],
			presentation: Some(clock.stamp(now)),
			extra_presentations: Default::default(),
			lead: crate::presentation::Lead::Same,
			monitor_tick: None,
			watch_request: 0,
			mixed: false,
		};
		let frame = crate::PlaybackFrame::mix(
			Some([0.125; 960]),
			[
				stream(&first, 0.25),
				stream(&second, 0.25),
				stream(&third, 0.125),
				stream(&fourth, 0.125),
			],
		)
		.unwrap();
		let (mut send, receive) = prepared_channel();
		send.push(frame.into()).unwrap();
		let mut playback = Playback::new(48_000, receive, rtrb::RingBuffer::new(8).0);
		let played_at = now + Duration::from_millis(70);
		assert_eq!(playback.pull(Some(played_at)), 0.875);
		for clock in [first, second, third, fourth] {
			assert_eq!(clock.stamp(now).deadline(played_at), played_at);
		}
	}

	#[test]
	fn stream_retirement_preserves_queued_call_speech_and_rejects_unmixed_pcm() {
		let clock = Arc::new(crate::presentation::Clock::default());
		let now = Instant::now();
		let stream = || crate::PlaybackFrame {
			samples: [0.3; 960],
			presentation: Some(clock.stamp(now)),
			monitor_tick: None,
			watch_request: 0,
			mixed: false,
			extra_presentations: Default::default(),
			lead: crate::presentation::Lead::Same,
		};
		let (mut send, receive) = prepared_channel();
		let mixed = crate::PlaybackFrame::mix(Some([0.2; 960]), Some(stream())).unwrap();
		let stale = stream();
		send.push(mixed.into()).unwrap();
		clock.reset();
		// An already stale stream must not contaminate a new call frame either.
		let call = crate::PlaybackFrame::mix(Some([0.2; 960]), Some(stale.clone())).unwrap();
		assert!(call.samples.iter().all(|sample| *sample == 0.2));
		assert!(call.presentation.is_none());
		send.push(stale.into()).unwrap();
		send.push(call.into()).unwrap();
		let mut playback = Playback::new(48_000, receive, rtrb::RingBuffer::new(8).0);
		for _ in 0..960 {
			assert_eq!(playback.pull(Some(now)), 0.5);
		}
		for _ in 0..960 {
			assert_eq!(playback.pull(Some(now)), 0.2);
		}
		assert_eq!(playback.gaps, [0, 1]);
		// The limiter's delayed millisecond keeps its own owner: a stale stream frame still
		// plays the call audio ahead of it, and a call frame drops the stale stream ahead of it.
		let lead = |lead, samples: [f32; 960], presentation| crate::PlaybackFrame {
			lead,
			presentation,
			..crate::PlaybackFrame::from(samples)
		};
		let stale = clock.stamp(now);
		clock.reset();
		send.push(
			lead(
				crate::presentation::Lead::Call,
				[0.4; 960],
				Some(stale.clone()),
			)
			.into(),
		)
		.unwrap();
		send.push(lead(crate::presentation::Lead::Stream(stale), [0.6; 960], None).into())
			.unwrap();
		let played: Vec<_> = (0..1920).map(|_| playback.pull(Some(now))).collect();
		let block = crate::limiter::BLOCK;
		assert!(played[..block].iter().all(|sample| *sample == 0.4));
		assert!(
			played[block..960 + block]
				.iter()
				.all(|sample| *sample == 0.0)
		);
		assert!(played[960 + block..].iter().all(|sample| *sample == 0.6));
		// Invalidated timing metadata cannot move the new stream's output clock.
		assert_eq!(clock.stamp(now).deadline(now), now);
	}
	#[test]
	fn resampled_output_reports_device_time_for_the_matching_stream_frame() {
		let audio = audio_without_devices();
		audio.set_ready(true);
		assert!(
			audio
				.gate
				.acknowledge(audio.gate.revision.load(Ordering::Acquire))
		);
		let clock = Arc::new(crate::presentation::Clock::default());
		let now = Instant::now();
		let (mut send, receive) = prepared_channel();
		send.push(
			crate::PlaybackFrame {
				monitor_tick: None,
				watch_request: 0,
				mixed: false,
				extra_presentations: Default::default(),
				lead: crate::presentation::Lead::Same,
				samples: [0.2; 960],
				presentation: Some(clock.stamp(now)),
			}
			.into(),
		)
		.unwrap();
		let mut playback = Playback::new(44_100, receive, rtrb::RingBuffer::new(8).0);
		let mut output = [0.0f32; 1764];
		playback.render_at(&mut output, 2, &audio.gate, now + Duration::from_millis(73));
		assert!(output.iter().any(|sample| *sample > 0.1));
		assert_eq!(
			clock
				.stamp(now + Duration::from_millis(20))
				.deadline(now + Duration::from_millis(74)),
			now + Duration::from_millis(93)
		);
		clock.reset();
		send.push(
			crate::PlaybackFrame {
				monitor_tick: None,
				watch_request: 0,
				mixed: false,
				extra_presentations: Default::default(),
				lead: crate::presentation::Lead::Same,
				samples: [0.8; 960],
				presentation: Some(clock.stamp(now)),
			}
			.into(),
		)
		.unwrap();
		clock.reset();
		playback.render_at(&mut output, 2, &audio.gate, now + Duration::from_millis(93));
		assert!(output[4..].iter().all(|sample| *sample == 0.0));
		assert_eq!(
			clock.stamp(now).deadline(now + Duration::from_millis(94)),
			now
		);
	}
}
