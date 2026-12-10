//! One bounded, lazy audio worker. Bundled cues never interrupt attachment playback.
//!
//! The output stream is opened once and kept running with silence between cues instead of being
//! recreated for every cue. Recreating it adds and removes a node in the system audio graph on each
//! notification, which some PipeWire session managers misread as a device change and surface as a
//! volume OSD. Pausing is not enough: the PipeWire ALSA plugin unexports a paused stream node, so
//! the node has to stay active to keep the graph stable.
//!
//! On a single-open ALSA route, keeping the stream between cues can block attachment playback;
//! shared backends (PulseAudio, PipeWire's ALSA plugin) open independent streams and are not
//! affected.
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use model::notification_preferences::Sound;
use std::{
	io::Cursor,
	sync::{
		Arc,
		atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering},
		mpsc::{self, Receiver, SyncSender},
	},
	time::{Duration, Instant},
};

// Each complete ringtone plus a short gap; shared with the automatic call timers.
pub const RING_INTERVAL: Duration = Duration::from_secs(6);
pub const OUTGOING_RING_INTERVAL: Duration = Duration::from_secs(3);

#[derive(Default)]
pub struct Sounds {
	send: Option<SyncSender<(u64, Sound, u8)>>,
	generation: Arc<AtomicU64>,
	status: Arc<AtomicU8>,
}
impl Sounds {
	pub fn status(&self) -> &'static str {
		match self.status.load(Ordering::Acquire) {
			1 => "Playing notification sound...",
			2 => "Audio output unavailable. Check your system sound settings.",
			_ => "",
		}
	}
	/// The failure status alone, so a caller can prefer it over another worker's progress text.
	pub fn error(&self) -> &'static str {
		if self.status.load(Ordering::Acquire) == 2 {
			"Audio output unavailable. Check your system sound settings."
		} else {
			""
		}
	}
	pub fn stop(&mut self) {
		let request = self.generation.fetch_add(1, Ordering::AcqRel);
		self.status.store(0, Ordering::Release);
		if let Some(send) = self.send.as_ref() {
			// Wake an idle worker so it releases the stream instead of holding the device.
			let _ = send.try_send((request, Sound::Message, 0));
		}
	}
	pub fn play(&mut self, sound: Sound, volume: u8, ctx: &eframe::egui::Context) {
		if self.send.is_none() {
			// One slot for a cue, one for the wake `stop` sends so it cannot displace
			// a replacement cue queued in the same frame.
			let (send, receive) = mpsc::sync_channel::<(u64, Sound, u8)>(2);
			let generation = self.generation.clone();
			let status = self.status.clone();
			let context = ctx.clone();
			if std::thread::Builder::new()
				.name("serein-notification-audio".into())
				.spawn(move || {
					let mut player: Option<Player> = None;
					while let Ok((request, sound, volume)) = receive.recv() {
						if generation.load(Ordering::Acquire) != request {
							// A stop or a newer request superseded this message; release an
							// idle stream before blocking again.
							player = None;
							continue;
						}
						let mut current = player.take();
						if current
							.as_ref()
							.is_some_and(|player| player.failed.load(Ordering::Acquire))
						{
							current = None;
						}
						if current.is_none() {
							match Player::new(generation.clone()) {
								Ok(created) => current = Some(created),
								Err(()) => {
									if generation.load(Ordering::Acquire) == request {
										status.store(2, Ordering::Release);
									}
									context.request_repaint();
									continue;
								}
							}
						}
						let audio = current.as_ref().expect("player created");
						let sample_rate = audio.sample_rate;
						audio.drain_returns();
						let decoded = match samples(sound, sample_rate, &|| {
							generation.load(Ordering::Acquire) == request
						}) {
							Ok(decoded) => decoded,
							Err(()) => {
								if generation.load(Ordering::Acquire) == request {
									status.store(2, Ordering::Release);
								}
								player = current;
								context.request_repaint();
								continue;
							}
						};
						let mut cue_len = decoded.len();
						let finished = Arc::new(AtomicBool::new(false));
						let cue = Cue {
							samples: decoded,
							gain: (f32::from(volume) / 100.0).clamp(0.0, 1.0),
							request,
							finished: finished.clone(),
						};
						// The callback takes a queued cue within one buffer period. A full slot
						// means a cancelled cue was not consumed yet, so wait briefly for it
						// instead of dropping this sound. A stream that never takes it is stalled
						// and gets rebuilt so the cue still plays.
						if let Err(mut cue) = queue(audio, cue, &|| {
							generation.load(Ordering::Acquire) == request
						}) {
							if generation.load(Ordering::Acquire) != request {
								// A newer request replaced this cue before it could be queued.
								player = current;
								context.request_repaint();
								continue;
							}
							// Release the stalled stream before opening its replacement; a
							// single-open device would otherwise fail the new open as busy.
							drop(current.take());
							if generation.load(Ordering::Acquire) != request {
								// Sounds were disabled while the stalled stream was released.
								context.request_repaint();
								continue;
							}
							current = match Player::new(generation.clone()) {
								Ok(fresh) => Some(fresh),
								Err(()) => {
									if generation.load(Ordering::Acquire) == request {
										status.store(2, Ordering::Release);
									}
									player = None;
									context.request_repaint();
									continue;
								}
							};
							if generation.load(Ordering::Acquire) != request {
								// A newer request cancelled this cue while the replacement opened.
								context.request_repaint();
								continue;
							}
							let rebuilt_rate =
								current.as_ref().expect("player created").sample_rate;
							if rebuilt_rate != sample_rate {
								// The rebuilt stream may run at a different rate; re-decode so the
								// cue keeps its pitch instead of playing the old buffer slowly.
								cue.samples = match samples(sound, rebuilt_rate, &|| {
									generation.load(Ordering::Acquire) == request
								}) {
									Ok(decoded) => decoded,
									Err(()) => {
										if generation.load(Ordering::Acquire) == request {
											status.store(2, Ordering::Release);
										}
										player = current;
										context.request_repaint();
										continue;
									}
								};
								cue_len = cue.samples.len();
							}
							if generation.load(Ordering::Acquire) != request {
								// The request was cancelled while the cue was re-decoded.
								context.request_repaint();
								continue;
							}
							if current
								.as_ref()
								.expect("player created")
								.cues
								.try_send(cue)
								.is_err()
							{
								if generation.load(Ordering::Acquire) == request {
									status.store(2, Ordering::Release);
								}
								player = None;
								context.request_repaint();
								continue;
							}
						}
						let audio = current.as_ref().expect("player created");
						let duration =
							Duration::from_secs_f64(cue_len as f64 / f64::from(audio.sample_rate));
						let deadline = Instant::now() + duration + Duration::from_secs(2);
						// A newer request silences the cue in the callback, so leave the wait as
						// soon as it replaces this one instead of waiting for the cue deadline.
						while !finished.load(Ordering::Acquire)
							&& generation.load(Ordering::Acquire) == request
							&& !audio.failed.load(Ordering::Acquire)
							&& Instant::now() < deadline
						{
							std::thread::sleep(Duration::from_millis(20));
						}
						let completed = finished.load(Ordering::Acquire);
						let failed = audio.failed.load(Ordering::Acquire);
						let cancelled = generation.load(Ordering::Acquire) != request;
						// A cue the callback never finished means the stream stalled; it could
						// still be queued and play late. Mark it unrenderable and retire the
						// stream before publishing failure so a resumed callback cannot render
						// it. A cancelled cue is silenced and returned by the callback, so that
						// stream is still safe to reuse.
						let timed_out = !completed && !cancelled;
						if timed_out {
							finished.store(true, Ordering::Release);
						}
						// Drop a cue the callback returned, so its buffer is freed here instead
						// of on the audio thread.
						audio.drain_returns();
						player = if failed || timed_out { None } else { current };
						// Drop teardown gives a new request time to start; re-check so an older
						// cue cannot publish its failure over that request's status.
						if !cancelled && generation.load(Ordering::Acquire) == request {
							let _ = status.compare_exchange(
								1,
								if completed && !failed { 0 } else { 2 },
								Ordering::AcqRel,
								Ordering::Acquire,
							);
						}
						context.request_repaint();
					}
				})
				.is_err()
			{
				self.status.store(2, Ordering::Release);
				return;
			}
			self.send = Some(send);
		}
		let request = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
		self.status.store(1, Ordering::Release);
		if self
			.send
			.as_ref()
			.expect("worker started")
			.try_send((request, sound, volume))
			.is_err()
		{
			self.status.store(0, Ordering::Release);
		}
	}
}
impl Drop for Sounds {
	fn drop(&mut self) {
		self.stop();
	}
}

fn samples(sound: Sound, rate: u32, current: &impl Fn() -> bool) -> Result<Vec<[f32; 2]>, ()> {
	let bytes: &[u8] = match sound {
		Sound::Message => include_bytes!("../../../assets/sounds/discord/message.mp3"),
		Sound::CurrentChannel => {
			include_bytes!("../../../assets/sounds/discord/current-channel.mp3")
		}
		Sound::IncomingRing => include_bytes!("../../../assets/sounds/discord/incoming-ring.mp3"),
		Sound::OutgoingRing => include_bytes!("../../../assets/sounds/discord/outgoing-ring.mp3"),
		Sound::Mute => include_bytes!("../../../assets/sounds/discord/mute.mp3"),
		Sound::Unmute => include_bytes!("../../../assets/sounds/discord/unmute.mp3"),
		Sound::Deafen => include_bytes!("../../../assets/sounds/discord/deafen.mp3"),
		Sound::Undeafen => include_bytes!("../../../assets/sounds/discord/undeafen.mp3"),
		Sound::CameraOn => include_bytes!("../../../assets/sounds/discord/camera-on.mp3"),
		Sound::ScreenShareOn => {
			include_bytes!("../../../assets/sounds/discord/screen-share-on.mp3")
		}
		Sound::ScreenShareOff => {
			include_bytes!("../../../assets/sounds/discord/screen-share-off.mp3")
		}
		Sound::UserJoin => include_bytes!("../../../assets/sounds/discord/user-join.mp3"),
		Sound::UserLeave => include_bytes!("../../../assets/sounds/discord/user-leave.mp3"),
		Sound::PttStart => include_bytes!("../../../assets/sounds/discord/ptt-start.mp3"),
		Sound::PttStop => include_bytes!("../../../assets/sounds/discord/ptt-stop.mp3"),
		Sound::ViewerJoin => include_bytes!("../../../assets/sounds/discord/viewer-join.mp3"),
	};
	if bytes.len() > 128 * 1024 || !(8000..=192000).contains(&rate) {
		return Err(());
	}
	let mut pcm = Vec::new();
	let mut source_rate = 0;
	crate::audio::decode_stream(
		Box::new(Cursor::new(bytes)),
		current,
		&mut |chunk, channels, rate, _| {
			if channels != 2
				|| !matches!(rate, 44100 | 48000)
				|| (source_rate != 0 && source_rate != rate)
				|| pcm.len() + chunk.len() > rate as usize * 2 * 6
			{
				return Err("Invalid bundled notification sound");
			}
			source_rate = rate;
			pcm.extend(chunk.iter().map(|sample| {
				if sample.is_finite() {
					sample.clamp(-1.0, 1.0)
				} else {
					0.0
				}
			}));
			Ok(())
		},
	)
	.map_err(|_| ())?;
	if !current() || pcm.is_empty() {
		return Err(());
	}
	let frames = pcm.len() / 2;
	// ponytail: linear rate conversion; use a band-limited resampler if quality measurements require it.
	Ok((0..(frames * rate as usize).div_ceil(source_rate as usize))
		.map(|frame| {
			let position = frame as f64 * f64::from(source_rate) / f64::from(rate);
			let index = (position as usize).min(frames - 1);
			let next = (index + 1).min(frames - 1);
			std::array::from_fn(|channel| {
				let a = pcm[index * 2 + channel];
				let b = pcm[next * 2 + channel];
				a + (b - a) * (position - index as f64) as f32
			})
		})
		.collect())
}
/// One decoded cue for the persistent output callback. The callback keeps rendering silence
/// between cues; it only swaps the samples and request when a new cue arrives.
struct Cue {
	samples: Vec<[f32; 2]>,
	gain: f32,
	request: u64,
	finished: Arc<AtomicBool>,
}

/// The worker's cue slot and the callback's return slot, kept together so the regression test
/// exercises the production capacities.
fn cue_channels() -> (
	SyncSender<Cue>,
	Receiver<Cue>,
	SyncSender<Cue>,
	Receiver<Cue>,
) {
	let (cues, receive) = mpsc::sync_channel::<Cue>(1);
	// An active cue, a received replacement, and a third cue in the slot can be returned together
	// with a fourth the worker is still retrying, so leave room for four.
	let (returned, returns) = mpsc::sync_channel::<Cue>(4);
	(cues, receive, returned, returns)
}

/// The worker's output stream, reused for every cue. Keeping it open means notifications do not
/// add and remove a stream node in the system audio graph; the stream renders silence between cues.
struct Player {
	// Held for its lifetime: dropping it removes the stream node.
	_stream: cpal::Stream,
	cues: SyncSender<Cue>,
	// The callback hands a consumed cue back so its buffer is freed off the audio thread.
	returns: Receiver<Cue>,
	sample_rate: u32,
	failed: Arc<AtomicBool>,
}
impl Player {
	fn new(generation: Arc<AtomicU64>) -> Result<Self, ()> {
		let host = cpal::default_host();
		let device = host.default_output_device().ok_or(())?;
		let supported = platform::audio::output_config(
			&device,
			platform::audio::OutputConfigPreference::Notification,
		)
		.map_err(|_| ())?;
		// Bound PulseAudio's server buffer so a cue queued behind silence starts promptly.
		let config = crate::audio::playback_config(host.id(), supported.config());
		let (cues, receive, returned, returns) = cue_channels();
		let failed = Arc::new(AtomicBool::new(false));
		let stream = match supported.sample_format() {
			cpal::SampleFormat::F32 => output::<f32>(
				&device,
				config,
				receive,
				returned,
				generation,
				failed.clone(),
			),
			cpal::SampleFormat::I16 => output::<i16>(
				&device,
				config,
				receive,
				returned,
				generation,
				failed.clone(),
			),
			cpal::SampleFormat::I32 => output::<i32>(
				&device,
				config,
				receive,
				returned,
				generation,
				failed.clone(),
			),
			cpal::SampleFormat::U16 => output::<u16>(
				&device,
				config,
				receive,
				returned,
				generation,
				failed.clone(),
			),
			_ => return Err(()),
		}
		.map_err(|_| ())?;
		stream.play().map_err(|_| ())?;
		Ok(Self {
			_stream: stream,
			cues,
			returns,
			sample_rate: config.sample_rate,
			failed,
		})
	}
	fn drain_returns(&self) {
		while self.returns.try_recv().is_ok() {}
	}
}

/// Queue a cue, briefly waiting for the callback to consume a cancelled one so a replacement
/// sound is not dropped. Returns the cue back when the stream does not take it or has failed.
fn queue(player: &Player, mut cue: Cue, current: &impl Fn() -> bool) -> Result<(), Cue> {
	let deadline = Instant::now() + Duration::from_millis(250);
	loop {
		if !current() || player.failed.load(Ordering::Acquire) {
			return Err(cue);
		}
		match player.cues.try_send(cue) {
			Ok(()) => return Ok(()),
			Err(mpsc::TrySendError::Disconnected(cue)) => return Err(cue),
			Err(mpsc::TrySendError::Full(returned)) => {
				if Instant::now() >= deadline {
					return Err(returned);
				}
				cue = returned;
				std::thread::sleep(Duration::from_millis(5));
			}
		}
	}
}

fn output<T: cpal::SizedSample + cpal::FromSample<f32>>(
	device: &cpal::Device,
	config: cpal::StreamConfig,
	cues: Receiver<Cue>,
	returned: SyncSender<Cue>,
	generation: Arc<AtomicU64>,
	failed: Arc<AtomicBool>,
) -> Result<cpal::Stream, cpal::Error> {
	device.build_output_stream(
		config,
		callback::<T>(config, cues, returned, generation),
		move |error| {
			// The backend self-recovers from underruns and keeps a followed default device
			// active, so only the remaining errors require rebuilding the stream.
			if !matches!(
				error.kind(),
				cpal::ErrorKind::Xrun | cpal::ErrorKind::DeviceChanged
			) {
				failed.store(true, Ordering::Release);
			}
		},
		None,
	)
}
fn callback<T: cpal::SizedSample + cpal::FromSample<f32>>(
	config: cpal::StreamConfig,
	cues: Receiver<Cue>,
	returned: SyncSender<Cue>,
	generation: Arc<AtomicU64>,
) -> impl FnMut(&mut [T], &cpal::OutputCallbackInfo) + Send + 'static {
	let mut cue: Option<Cue> = None;
	let mut position = 0;
	let mut end = None;
	move |data: &mut [T], info: &cpal::OutputCallbackInfo| {
		if let Ok(next) = cues.try_recv() {
			// Return a cue the next one replaces instead of dropping its buffer here.
			if let Some(previous) = cue.take() {
				previous.finished.store(true, Ordering::Release);
				let _ = returned.try_send(previous);
			}
			cue = Some(next);
			position = 0;
			end = None;
		}
		data.fill(T::from_sample(0.0));
		let Some(current) = cue.as_ref() else {
			return;
		};
		let timestamp = info.timestamp();
		if generation.load(Ordering::Acquire) != current.request
			|| current.finished.load(Ordering::Acquire)
			|| end.is_some_and(|end| timestamp.callback >= end)
		{
			// The cue is done or replaced. Hand it back so the worker frees its buffer;
			// the audio thread never deallocates cue samples.
			if let Some(done) = cue.take() {
				done.finished.store(true, Ordering::Release);
				let _ = returned.try_send(done);
			}
			return;
		}
		let Some(cue) = cue.as_ref() else {
			return;
		};
		for frame in data.chunks_exact_mut(usize::from(config.channels)) {
			let Some(sample) = cue.samples.get(position).copied() else {
				break;
			};
			if frame.len() == 1 {
				frame[0] = T::from_sample((sample[0] + sample[1]) * 0.5 * cue.gain);
			} else {
				for (target, value) in frame.iter_mut().zip(sample) {
					*target = T::from_sample(value * cue.gain);
				}
			}
			position += 1;
		}
		if position == cue.samples.len() && end.is_none() {
			// Wait until the final buffer reaches the device, including cold-start latency.
			end = timestamp.playback.checked_add(Duration::from_secs_f64(
				data.len() as f64 / f64::from(config.channels) / f64::from(config.sample_rate),
			));
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn callback_drains_delayed_output_and_reuses_the_stream_for_the_next_cue() {
		let config = cpal::StreamConfig {
			channels: 4,
			sample_rate: 8000,
			buffer_size: cpal::BufferSize::Default,
		};
		let generation = Arc::new(AtomicU64::new(1));
		let (cues, receive, returned, returns) = cue_channels();
		let mut render = callback(config, receive, returned, generation.clone());
		let info = |callback_ms, playback_ms| {
			cpal::OutputCallbackInfo::new(cpal::OutputStreamTimestamp {
				callback: cpal::StreamInstant::from_millis(callback_ms),
				playback: cpal::StreamInstant::from_millis(playback_ms),
			})
		};
		let finished = Arc::new(AtomicBool::new(false));
		cues.send(Cue {
			samples: vec![[0.2, 0.4]; 2],
			gain: 1.0,
			request: 1,
			finished: finished.clone(),
		})
		.unwrap();
		let mut data = [1.0_f32; 8];
		render(&mut data, &info(0, 1000));
		assert_eq!(data, [0.2, 0.4, 0.0, 0.0, 0.2, 0.4, 0.0, 0.0]);
		render(&mut data, &info(500, 1500));
		assert_eq!(data, [0.0; 8]);
		assert!(!finished.load(Ordering::Acquire));
		render(&mut data, &info(1001, 2001));
		assert!(finished.load(Ordering::Acquire));
		assert_eq!(returns.try_recv().unwrap().samples, vec![[0.2, 0.4]; 2]);

		// The same callback serves the next cue; the output stream is never rebuilt.
		let next_finished = Arc::new(AtomicBool::new(false));
		generation.store(2, Ordering::Release);
		cues.send(Cue {
			samples: vec![[0.5, 0.5]; 2],
			gain: 1.0,
			request: 2,
			finished: next_finished.clone(),
		})
		.unwrap();
		render(&mut data, &info(2000, 3000));
		assert_eq!(data, [0.5, 0.5, 0.0, 0.0, 0.5, 0.5, 0.0, 0.0]);
		render(&mut data, &info(3001, 4001));
		assert!(next_finished.load(Ordering::Acquire));
		assert_eq!(returns.try_recv().unwrap().samples, vec![[0.5, 0.5]; 2]);

		// Cancellation stays request-local: a newer generation silences the cue in flight and
		// reports it finished so the worker stops waiting.
		let cancelled = Arc::new(AtomicBool::new(false));
		generation.store(3, Ordering::Release);
		cues.send(Cue {
			samples: vec![[1.0, 1.0]; 4],
			gain: 1.0,
			request: 3,
			finished: cancelled.clone(),
		})
		.unwrap();
		render(&mut data, &info(4002, 5002));
		assert_eq!(data, [1.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0]);
		generation.store(4, Ordering::Release);
		render(&mut data, &info(4010, 5010));
		assert_eq!(data, [0.0; 8]);
		assert!(cancelled.load(Ordering::Acquire));
		assert_eq!(returns.try_recv().unwrap().samples, vec![[1.0, 1.0]; 4]);

		// A replacement cue takes the render slot from an active cue; the replaced buffer is
		// handed back rather than freed in the callback.
		let replaced = Arc::new(AtomicBool::new(false));
		let latest = Arc::new(AtomicBool::new(false));
		generation.store(5, Ordering::Release);
		cues.send(Cue {
			samples: vec![[0.75, 0.75]; 4],
			gain: 1.0,
			request: 5,
			finished: replaced.clone(),
		})
		.unwrap();
		render(&mut data, &info(6000, 7000));
		assert_eq!(data, [0.75, 0.75, 0.0, 0.0, 0.75, 0.75, 0.0, 0.0]);
		generation.store(6, Ordering::Release);
		cues.send(Cue {
			samples: vec![[0.1, 0.1]; 2],
			gain: 1.0,
			request: 6,
			finished: latest.clone(),
		})
		.unwrap();
		render(&mut data, &info(6010, 7010));
		assert_eq!(data, [0.1, 0.1, 0.0, 0.0, 0.1, 0.1, 0.0, 0.0]);
		assert!(replaced.load(Ordering::Acquire));
		assert_eq!(returns.try_recv().unwrap().samples, vec![[0.75, 0.75]; 4]);
		render(&mut data, &info(7100, 8100));
		assert!(latest.load(Ordering::Acquire));
		assert_eq!(returns.try_recv().unwrap().samples, vec![[0.1, 0.1]; 2]);
	}

	#[test]
	fn callback_returns_a_chain_of_displaced_cues_without_dropping_a_buffer() {
		let config = cpal::StreamConfig {
			channels: 2,
			sample_rate: 8000,
			buffer_size: cpal::BufferSize::Default,
		};
		let generation = Arc::new(AtomicU64::new(1));
		let (cues, receive, returned, returns) = cue_channels();
		let mut render = callback(config, receive, returned, generation.clone());
		let info = |callback_ms, playback_ms| {
			cpal::OutputCallbackInfo::new(cpal::OutputStreamTimestamp {
				callback: cpal::StreamInstant::from_millis(callback_ms),
				playback: cpal::StreamInstant::from_millis(playback_ms),
			})
		};
		let mut data = [0.0_f32; 8];
		// The worker can queue the next cue while earlier displaced cues are still undrained,
		// so up to four buffers can be returned before the worker collects them.
		for request in 1..=4_u64 {
			generation.store(request, Ordering::Release);
			cues.send(Cue {
				samples: vec![[request as f32; 2]; 1],
				gain: 1.0,
				request,
				finished: Arc::new(AtomicBool::new(false)),
			})
			.unwrap();
			render(&mut data, &info(request * 10, request * 10 + 1000));
		}
		// Cancelling the active cue returns it as well, without a drain in between.
		generation.store(5, Ordering::Release);
		render(&mut data, &info(50, 1050));
		for request in 1..=4_u64 {
			assert_eq!(
				returns.try_recv().unwrap().samples,
				vec![[request as f32; 2]; 1]
			);
		}
	}

	#[test]
	fn bundled_cues_decode_in_full_at_supported_rates_and_cancel() {
		for rate in [8000, 44100, 48000, 192000] {
			let cues = [
				Sound::Message,
				Sound::CurrentChannel,
				Sound::IncomingRing,
				Sound::Mute,
				Sound::Unmute,
				Sound::Deafen,
				Sound::Undeafen,
				Sound::CameraOn,
				Sound::ScreenShareOn,
				Sound::ScreenShareOff,
				Sound::OutgoingRing,
				Sound::UserJoin,
				Sound::UserLeave,
				Sound::PttStart,
				Sound::PttStop,
				Sound::ViewerJoin,
			]
			.map(|s| samples(s, rate, &|| true).unwrap());
			assert_ne!(cues[0], cues[1]);
			assert_ne!(cues[3], cues[4]);
			assert_ne!(cues[5], cues[6]);
			assert_ne!(cues[8], cues[9]);
			assert_ne!(cues[13], cues[14]);
			let expectations = [
				(0.2, 0.5),
				(0.5, 0.9),
				(5.0, 5.6),
				(0.3, 0.6),
				(0.3, 0.6),
				(0.6, 0.9),
				(0.6, 1.0),
				(0.9, 1.1),
				(1.6, 1.9),
				(1.5, 1.8),
				(2.3, 2.6),
				(1.0, 1.2),
				(0.9, 1.1),
				(0.02, 0.25),
				(0.02, 0.25),
				(1.5, 1.8),
			];
			assert!(
				Duration::from_secs_f64(cues[10].len() as f64 / f64::from(rate))
					+ Duration::from_millis(100)
					< OUTGOING_RING_INTERVAL
			);
			for (index, (cue, (min, max))) in cues.iter().zip(expectations).enumerate() {
				let seconds = cue.len() as f64 / f64::from(rate);
				assert!(
					(min..max).contains(&seconds),
					"unexpected cue {index} duration {seconds} at {rate} Hz"
				);
				assert!(cue.len() <= rate as usize * 6);
				assert!(
					cue.iter()
						.flatten()
						.all(|s| s.is_finite() && s.abs() <= 1.0)
				);
				assert!(cue.iter().flatten().any(|s| s.abs() > 0.01));
				assert!(
					Duration::from_secs_f64(seconds) + Duration::from_millis(100) < RING_INTERVAL
				);
			}
		}
		assert!(samples(Sound::Message, 48000, &|| false).is_err());
		assert!(samples(Sound::Message, 0, &|| true).is_err());
	}
}
