//! Desktop ownership for one watched screen share. The choice is an
//! explicit click; frames are decoded off the render thread and never written to disk.
use crate::gpu_video::Wake;
use client_core::{Command, Event, State, screen, voice};
use diagnostics::{Category, Level};
use discord_voice::{Identity, Status};
use eframe::egui;
use model::Id;
use std::{
	sync::{Arc, Mutex, OnceLock},
	time::{Duration, Instant},
};
use tokio::{runtime::Runtime, sync::watch, task::JoinHandle};
use zeroize::Zeroizing;

const SIGNAL_TIMEOUT: Duration = Duration::from_secs(30);
const FIRST_PICTURE_TIMEOUT: Duration = Duration::from_secs(30);
const WAITING_FOR_VIDEO: &str = "Stream secured · waiting for video";
// Eight UHD YUV pictures plus the displayed picture fit without increasing the item bound.
const DECODED_BUDGET: usize = 128 * 1024 * 1024;

/// Latest stream picture and whether the UI still has to upload it.
type Slot = Option<(platform::video::Picture, bool)>;

/// Replace the latest picture in place: a plain copy of the decoder's planes into one reused
/// allocation. Colour conversion happens on the GPU when the UI uploads it.
fn store_frame(slot: &mut Slot, frame: discord_voice::RemoteFrame<'_>) -> bool {
	let picture = frame.picture;
	if !picture.is_valid() {
		return false;
	}
	let len = picture.data.len();
	let mut data = slot.take().map(|(old, _)| old.data).unwrap_or_default();
	if data.capacity() > 1024 * 1024 && data.capacity() > len.saturating_mul(4) {
		// Release a previous large resolution while keeping ordinary resize reuse.
		data = Vec::new();
	}
	data.clear();
	// Exact growth: never double a previous resolution's allocation beyond the frame.
	data.reserve_exact(len);
	data.extend_from_slice(picture.data);
	*slot = Some((picture.with_data(data), true));
	true
}

// Decode early, display on the audio/device clock. Only decoded pictures may be
// skipped here: the H.264 decoder has already consumed their reference state.
#[derive(Default)]
struct Scheduled {
	limit: Option<u32>,
	last_frame: Option<Instant>,
	sample: Option<(Instant, u64)>,
	last_received: Option<Instant>,
	accepted: u32,
	dropped: u64,
	metrics: (u32, u64),
	latest: Slot,
	pending: std::collections::VecDeque<(platform::video::Picture, discord_voice::Presentation)>,
	bytes: usize,
}
impl Scheduled {
	/// Rate-limit decoded pictures only. Dropping interdependent encoded frames
	/// would corrupt the decoder until the next keyframe.
	fn receive(&mut self, frame: discord_voice::RemoteFrame<'_>, now: Instant) -> bool {
		// Keep a one-fps sample across display expiry, but restart after a stall.
		if self
			.last_received
			.is_some_and(|last| now.saturating_duration_since(last) >= Duration::from_secs(2))
		{
			self.metrics = (0, 0);
			self.sample = None;
			self.accepted = 0;
		}
		self.last_received = Some(now);
		let (start, bytes) = *self.sample.get_or_insert((now, frame.encoded_total));
		let elapsed = now.saturating_duration_since(start);
		if elapsed >= Duration::from_secs(1) {
			self.metrics = (
				(self.accepted as f64 / elapsed.as_secs_f64()).round() as u32,
				(frame.encoded_total.saturating_sub(bytes) as f64 * 8.0 / elapsed.as_secs_f64())
					.round() as u64,
			);
			self.sample = Some((now, frame.encoded_total));
			self.accepted = 0;
		}
		if let (Some(limit), Some(last)) = (self.limit, self.last_frame)
			&& (limit == 0
				|| now.saturating_duration_since(last) + Duration::from_millis(2)
					< Duration::from_secs_f64(1.0 / f64::from(limit)))
		{
			self.dropped += 1;
			return false;
		}
		if !self.store(frame) {
			self.dropped += 1;
			return false;
		}
		self.accepted += 1;
		self.last_frame = Some(now);
		true
	}
	fn rates(&self, now: Instant) -> (u32, u64, u64) {
		if self
			.last_received
			.is_some_and(|last| now.saturating_duration_since(last) >= Duration::from_secs(1))
		{
			return (0, 0, self.dropped);
		}
		(self.metrics.0, self.metrics.1, self.dropped)
	}
	fn store(&mut self, frame: discord_voice::RemoteFrame<'_>) -> bool {
		let Some(presentation) = frame.presentation.clone() else {
			return store_frame(&mut self.latest, frame);
		};
		if !presentation.is_current() || !frame.picture.is_valid() {
			return false;
		}
		let length = frame.picture.data.len();
		if length > DECODED_BUDGET {
			return false;
		}
		let old = if self.latest.as_ref().is_some_and(|(_, fresh)| !*fresh) {
			self.latest.take()
		} else {
			None
		};
		let mut data = old.map(|(picture, _)| picture.data).unwrap_or_default();
		if data.capacity() > length.saturating_mul(4) {
			data = Vec::new();
		}
		let required = data.capacity().max(length);
		while self.pending.len() >= 8
			|| self.bytes
				+ required
				+ self
					.latest
					.as_ref()
					.map_or(0, |(picture, _)| picture.data.capacity())
				> DECODED_BUDGET
		{
			let Some((old, _)) = self.pending.pop_front() else {
				return false;
			};
			self.bytes -= old.data.capacity();
			self.dropped += 1;
		}
		data.clear();
		data.reserve_exact(length);
		data.extend_from_slice(frame.picture.data);
		self.bytes += data.capacity();
		self.pending
			.push_back((frame.picture.with_data(data), presentation));
		true
	}
	/// When the ui next has something to show: `None` for now, else the deadline of the
	/// earliest queued picture.
	fn due(&self, now: Instant) -> Option<Instant> {
		if self.latest.as_ref().is_some_and(|(_, fresh)| *fresh) {
			return None;
		}
		let (_, stamp) = self.pending.front()?;
		let deadline = stamp.deadline(now);
		(stamp.is_current() && deadline > now).then_some(deadline)
	}
	fn advance(&mut self, now: Instant) -> Option<Instant> {
		while let Some((_, stamp)) = self.pending.front() {
			if stamp.is_current() && stamp.deadline(now) > now {
				return Some(stamp.deadline(now));
			}
			let (picture, stamp) = self.pending.pop_front().expect("front exists");
			self.bytes -= picture.data.capacity();
			if stamp.is_current() {
				if matches!(self.latest, Some((_, true))) {
					self.dropped += 1;
				}
				self.latest = Some((picture, true));
			}
		}
		None
	}
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Context {
	generation: u64,
	channel: Id,
	request: u64,
	stream_request: u64,
	streamer: Id,
}
struct Pending {
	context: Context,
	user: Id,
	peer: Option<Id>,
	stage: bool,
	session: Zeroizing<String>,
	identity: Arc<Identity>,
	audio: Option<std::sync::mpsc::SyncSender<discord_voice::PlaybackFrame>>,
	rtc: Option<(Id, Id)>,
	server: Option<(voice::Secret, String)>,
	started: Instant,
}
#[derive(Clone, Copy)]
enum Notice {
	Status(&'static str),
	Failed(&'static str),
}
#[derive(Default)]
struct WatchUpdate {
	notice: Option<Notice>,
	// Keep the first Ready timestamp even when an intermediate notice is overwritten.
	first_secured_at: Option<Instant>,
}
impl WatchUpdate {
	fn update_status(
		&mut self,
		event: Status,
		stage: bool,
		now: Instant,
	) -> Result<bool, &'static str> {
		let status = match event {
			Status::Connecting => "Connecting to the stream…",
			Status::Discovering => "Checking the stream network…",
			Status::TransportReady | Status::Securing => "Securing the stream…",
			Status::WaitingForPeer => "Waiting for the streamer…",
			Status::Ready { privacy_code } => {
				if !stage && privacy_code.is_none() {
					return Err("Discord did not negotiate encrypted stream media");
				}
				self.first_secured_at.get_or_insert(now);
				diagnostics::record(Category::Voice, Level::Debug, "stream_watch_secured");
				WAITING_FOR_VIDEO
			}
			Status::RemoteAudio
			| Status::Speaking(_)
			| Status::CameraAvailable(_)
			| Status::Latency(_) => return Ok(false),
		};
		self.notice = Some(Notice::Status(status));
		Ok(true)
	}
}
struct Live {
	context: Context,
	task: JoinHandle<()>,
	events: watch::Receiver<WatchUpdate>,
	frames: Arc<Mutex<Scheduled>>,
	wake: Wake,
}

/// Stores the streamer's pictures and asks for a frame when the next one is due. Only the
/// picture changes then, so the request is for a paint-only frame.
fn sink(frames: Arc<Mutex<Scheduled>>, streamer: u64, wake: Wake) -> discord_voice::VideoSink {
	Arc::new(move |frame: discord_voice::RemoteFrame| {
		if frame.user != streamer {
			return;
		}
		let now = Instant::now();
		let due = frames
			.lock()
			.ok()
			.and_then(|mut slot| slot.receive(frame, now).then(|| slot.due(now)));
		match due {
			Some(Some(deadline)) => wake.picture_after(deadline.saturating_duration_since(now)),
			Some(None) => wake.picture(),
			None => {}
		}
	})
}

/// `--demo-call-stream-live`: the offline stream stage receives generated pictures through
/// the same queue, deadlines and wake-ups as a real stream, so playback can be checked and
/// measured without a call.
#[cfg(feature = "demo")]
fn synthetic_stream() -> bool {
	static LIVE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
	*LIVE.get_or_init(|| std::env::args().any(|arg| arg == "--demo-call-stream-live"))
}
#[cfg(not(feature = "demo"))]
fn synthetic_stream() -> bool {
	false
}

#[derive(Default)]
pub(super) struct Watch {
	pending: Option<Pending>,
	live: Option<Live>,
	/// The streamer stopped or Discord failed the view; the state choice is cleared next poll.
	ended: Option<(ui::design::Level, &'static str)>,
	sequence: u64,
	status: &'static str,
	/// GPU texture for this watch slot.
	texture: crate::gpu_video::VideoTexture,
	/// Asks the renderer for a frame that only presents a new picture.
	presenter: Option<eframe::PaintOnlyRequester>,
}
impl Watch {
	/// Hands over the renderer's paint-only handle once it exists; `None` keeps full repaints.
	pub fn set_presenter(&mut self, presenter: Option<eframe::PaintOnlyRequester>) {
		if self.presenter.is_none() {
			self.presenter = presenter;
		}
	}
	/// A stream is being received; its pictures are presented by [`Self::paint_only`].
	pub fn live(&self) -> bool {
		self.live.is_some()
	}
	/// Shows the stream's due picture in the texture the last ui pass drew, without a ui
	/// pass. `false` when the ui has to run instead: a first picture or another size.
	pub fn paint_only(&mut self, ctx: &egui::Context) -> bool {
		let Some(live) = &self.live else {
			return true;
		};
		// The decoder holds the lock only while it copies a picture in; its own wake follows.
		let Ok(mut slot) = live.frames.try_lock() else {
			return true;
		};
		let now = Instant::now();
		if let Some(deadline) = slot.advance(now) {
			live.wake
				.picture_after(deadline.saturating_duration_since(now));
		}
		match slot.latest.as_mut() {
			Some((picture, fresh)) if *fresh => {
				if !self.texture.fits_picture(&picture.borrow()) {
					return false;
				}
				*fresh = false;
				self.texture
					.upload(ctx, "remote-stream", picture.borrow())
					.is_some()
			}
			_ => true,
		}
	}
	pub fn stop(&mut self) {
		self.pending = None;
		self.ended = None;
		if let Some(live) = self.live.take() {
			live.task.abort();
		}
		// Logout stops polling, so release the GPU picture here; disposal waits a frame.
		self.texture = Default::default();
	}
	pub fn request_for(&self, user: Id) -> Option<u64> {
		self.context()
			.filter(|c| c.streamer == user)
			.map(|c| c.stream_request)
	}
	fn context(&self) -> Option<Context> {
		self.pending
			.as_ref()
			.map(|pending| pending.context)
			.or_else(|| self.live.as_ref().map(|live| live.context))
	}
	/// Take negotiation secrets before the UI reduces the event. Nothing is persisted.
	pub fn observe(&mut self, state: &State, event: &mut Event) {
		let Event::Voice(voice::Event::Watch {
			channel,
			request,
			stream_request,
			streamer,
			event,
		}) = event
		else {
			return;
		};
		let Some(context) = self.context() else {
			return;
		};
		if context.generation != state.generation
			|| (
				context.channel,
				context.request,
				context.stream_request,
				context.streamer,
			) != (*channel, *request, *stream_request, *streamer)
		{
			return;
		}
		match event {
			screen::Event::Created {
				rtc_server,
				rtc_channel,
			} => {
				if let Some(pending) = &mut self.pending {
					pending.rtc = Some((*rtc_server, *rtc_channel));
				}
			}
			screen::Event::Server { token, endpoint } => {
				if let Some(pending) = &mut self.pending {
					match (token.take(), endpoint.take()) {
						(Some(token), Some(endpoint)) => pending.server = Some((token, endpoint)),
						// A null endpoint means Discord is still allocating the stream server.
						(_, None) => pending.server = None,
						(None, Some(_)) => {
							self.ended = Some((
								ui::design::Level::Warning,
								"Discord omitted the stream connection token",
							));
						}
					}
				}
			}
			screen::Event::Deleted { reason } => {
				self.ended = Some((
					ui::design::Level::Info,
					reason.unwrap_or("The stream ended"),
				));
			}
			screen::Event::Failed(message) => {
				self.ended = Some((ui::design::Level::Warning, message));
			}
			screen::Event::Viewers(_) => {}
		}
	}
	#[allow(clippy::too_many_arguments)] // Each slot has its own state, texture and audio queue.
	pub fn poll(
		&mut self,
		runtime: &Runtime,
		state: &mut State,
		ui: &mut ui::MessagingUi,
		ctx: &egui::Context,
		slot: usize,
		call: Option<&super::screen::Call<'_>>,
		audio: Option<std::sync::mpsc::SyncSender<discord_voice::PlaybackFrame>>,
	) -> Option<Command> {
		let wanted = state.voice.active.as_ref().and_then(|active| {
			let streamer = active.watching[slot]?;
			// The separate stream transport survives call rekeys and voice resumption.
			(active.phase != voice::Phase::Failed).then_some((
				state.generation,
				active.channel,
				active.request,
				streamer,
			))
		});
		let current = self.context();
		let limit = wanted.and_then(|(_, _, _, id)| ui.stream_fps_limit(id));
		let view = &mut ui.voice_streams[slot];
		let streamer = wanted.map(|(_, _, _, streamer)| streamer);
		if view.streamer != streamer {
			ui.stream_metrics[slot] = Default::default();
			*view = ui::WatchedStream {
				streamer,
				..Default::default()
			};
		}
		let mut command = None;
		let synthetic = state.demo && synthetic_stream();
		if let Some(context) = current
			&& ((state.demo && !synthetic)
				|| wanted
					!= Some((
						context.generation,
						context.channel,
						context.request,
						context.streamer,
					))) {
			self.stop();
			view.texture = None;
			self.status = "Stopped watching";
			if context.generation == state.generation && !state.demo {
				command = Some(Command::Voice(voice::Command::StopWatching {
					channel: context.channel,
					request: context.request,
					stream_request: context.stream_request,
				}));
			}
		}
		if let Some((level, message)) = self.ended.take() {
			diagnostics::record_fields(
				Category::Voice,
				if level == ui::design::Level::Info {
					Level::Info
				} else {
					Level::Warn
				},
				"stream_watch_ended",
				&[("reason", message.into())],
			);
			let context = self.context();
			self.stop();
			self.status = message;
			// Said once; the stage keeps no line for a view that already ended.
			ui.toasts.push(level, message);
			if let Some(context) = context {
				state.stop_watching(context.streamer);
			}
			*view = ui::WatchedStream::default();
			return command.or_else(|| {
				let context = context.filter(|context| context.generation == state.generation)?;
				Some(Command::Voice(voice::Command::StopWatching {
					channel: context.channel,
					request: context.request,
					stream_request: context.stream_request,
				}))
			});
		}
		if state.demo && !synthetic {
			view.status = if wanted.is_some() {
				"Offline preview · no stream is received"
			} else {
				""
			};
			return command;
		}
		#[cfg(feature = "demo")]
		if synthetic
			&& let Some((generation, channel, request, streamer)) = wanted
			&& self.live.is_none()
		{
			self.sequence = self.sequence.wrapping_add(1);
			let context = Context {
				generation,
				channel,
				request,
				stream_request: self
					.sequence
					.wrapping_mul(voice::MAX_WATCHED_STREAMS as u64)
					.wrapping_add(slot as u64),
				streamer,
			};
			self.start_synthetic(runtime, context, ctx);
		}
		if !synthetic
			&& let Some((generation, channel, request, streamer)) = wanted
			&& self.context().is_none()
			&& command.is_none()
		{
			let Some(call) = call.filter(|call| {
				call.generation == generation && call.channel == channel && call.request == request
			}) else {
				view.status = "Connect the call before watching a stream";
				return None;
			};
			self.sequence = self.sequence.wrapping_add(1);
			let context = Context {
				generation,
				channel,
				request,
				stream_request: self
					.sequence
					.wrapping_mul(voice::MAX_WATCHED_STREAMS as u64)
					.wrapping_add(slot as u64),
				streamer,
			};
			self.pending = Some(Pending {
				context,
				user: call.user,
				peer: call.peer,
				stage: call.stage,
				session: Zeroizing::new(call.session.to_owned()),
				identity: call.identity.clone(),
				audio,
				rtc: None,
				server: None,
				started: Instant::now(),
			});
			self.status = "Requesting the stream…";
			diagnostics::record(Category::Voice, Level::Debug, "stream_watch_requested");
			command = Some(Command::Voice(voice::Command::WatchStream {
				channel,
				request,
				stream_request: context.stream_request,
				streamer,
			}));
		}
		if let Some(pending) = &self.pending {
			if pending.started.elapsed() >= SIGNAL_TIMEOUT {
				self.ended = Some((
					ui::design::Level::Warning,
					"Discord did not provide the stream connection; try again",
				));
				ctx.request_repaint();
			} else {
				ctx.request_repaint_after(SIGNAL_TIMEOUT.saturating_sub(pending.started.elapsed()));
			}
		}
		if self
			.pending
			.as_ref()
			.is_some_and(|pending| pending.rtc.is_some() && pending.server.is_some())
		{
			let pending = self.pending.take().expect("complete stream negotiation");
			if let Err(error) = self.start(runtime, pending, ctx) {
				self.ended = Some((ui::design::Level::Warning, error));
			}
		}
		if let Some(live) = &mut self.live {
			if live.events.has_changed().unwrap_or(true) {
				match live.events.borrow_and_update().notice {
					Some(Notice::Status(status)) => {
						self.status = status;
					}
					Some(Notice::Failed(error)) => {
						self.ended = Some((ui::design::Level::Warning, error));
					}
					None => {}
				}
			}
			if live.task.is_finished() && self.ended.is_none() {
				self.ended = Some((ui::design::Level::Warning, "The stream connection ended"));
			}
			// Uploading copies the planes into GPU staging, so it runs under the slot lock
			// and the decoder keeps refilling the same allocation.
			if let Ok(mut queue) = live.frames.try_lock() {
				queue.limit = limit;
				let now = Instant::now();
				if let Some(deadline) = queue.advance(now) {
					live.wake
						.picture_after(deadline.saturating_duration_since(now));
				}
				ui.stream_metrics[slot] = queue.rates(now);
				if let Some((picture, fresh)) = queue.latest.as_mut()
					&& std::mem::take(fresh)
					&& let Some(texture) =
						self.texture.upload(ctx, "remote-stream", picture.borrow())
				{
					if view.texture.is_none() {
						diagnostics::record(Category::Voice, Level::Debug, "stream_first_picture");
					}
					view.texture = Some(texture);
					self.status = "Watching the stream";
				}
			}
			let first_secured_at = live.events.borrow().first_secured_at;
			if view.texture.is_none()
				&& self.ended.is_none()
				&& let Some(first_secured_at) = first_secured_at
			{
				let remaining = FIRST_PICTURE_TIMEOUT.saturating_sub(first_secured_at.elapsed());
				if remaining.is_zero() {
					self.ended = Some((
						ui::design::Level::Warning,
						"No video arrived from the stream. Try watching again.",
					));
					ctx.request_repaint();
				} else {
					ctx.request_repaint_after(remaining);
				}
			}
		} else {
			view.texture = None;
			self.texture = Default::default();
		}
		view.status = if wanted.is_some() { self.status } else { "" };
		command
	}
	fn start(
		&mut self,
		runtime: &Runtime,
		mut pending: Pending,
		ctx: &egui::Context,
	) -> Result<(), &'static str> {
		let (rtc_server, rtc_channel) = pending.rtc.take().ok_or("Missing stream RTC identity")?;
		let (token, endpoint) = pending.server.take().ok_or("Missing stream server")?;
		let session = voice::Secret::new(pending.session.to_string())
			.map_err(|_| "Invalid stream voice session")?;
		let stage = pending.stage && pending.peer.is_none();
		let credentials = voice::VoiceConnection {
			channel: rtc_channel,
			guild: Some(rtc_server),
			user: pending.user,
			peer: pending.peer,
			stage,
			session,
			token,
			endpoint,
			request: pending.context.stream_request,
		};
		let frames = Arc::new(Mutex::new(Scheduled::default()));
		let pictures = Wake::new(ctx, self.presenter.clone());
		let sink = sink(frames.clone(), pending.context.streamer.0, pictures.clone());
		let (send, events) = watch::channel(WatchUpdate::default());
		let wake = ctx.clone();
		let identity = pending.identity;
		let audio = pending.audio;
		let task = runtime.spawn(async move {
			let (status_send, status_wake) = (send.clone(), wake.clone());
			let status_failure = Arc::new(OnceLock::new());
			let transport_failure = status_failure.clone();
			let result =
				discord_voice::watch_stream(credentials, identity, sink, audio, move |event| {
					let now = Instant::now();
					let mut rejected = None;
					let changed = status_send.send_if_modified(|update| {
						match update.update_status(event, stage, now) {
							Ok(changed) => changed,
							Err(error) => {
								rejected = Some(error);
								false
							}
						}
					});
					if let Some(error) = rejected {
						let _ = status_failure.set(error);
						return Err(());
					}
					if changed {
						status_wake.request_repaint();
					}
					Ok(())
				})
				.await;
			if let Err(error) = result {
				let error = transport_failure.get().copied().unwrap_or(error);
				send.send_modify(|updates| updates.notice = Some(Notice::Failed(error)));
			}
			wake.request_repaint();
		});
		self.status = "Connecting to the stream…";
		self.live = Some(Live {
			context: pending.context,
			task,
			events,
			frames,
			wake: pictures,
		});
		Ok(())
	}
	/// Generated 1080p60 pictures, stamped 80 ms ahead like a jitter-buffered stream.
	#[cfg(feature = "demo")]
	fn start_synthetic(&mut self, runtime: &Runtime, context: Context, ctx: &egui::Context) {
		use platform::video::{Color, Layout, Picture};
		const SIZE: (u32, u32) = (1920, 1080);
		let frames = Arc::new(Mutex::new(Scheduled::default()));
		let wake = Wake::new(ctx, self.presenter.clone());
		let sink = sink(frames.clone(), context.streamer.0, wake.clone());
		let user = context.streamer.0;
		let task = runtime.spawn(async move {
			let (width, height) = (SIZE.0 as usize, SIZE.1 as usize);
			let mut data = vec![128_u8; width * height * 3 / 2];
			let mut ticks = tokio::time::interval(Duration::from_micros(16_667));
			let mut frame = (user as usize).wrapping_mul(35);
			ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
			loop {
				ticks.tick().await;
				frame = frame.wrapping_add(1);
				// A diagonal ramp that moves a little every picture.
				for (y, row) in data[..width * height].chunks_exact_mut(width).enumerate() {
					let start = (y / 4).wrapping_add(frame.wrapping_mul(3)) as u8;
					for (x, luma) in row.iter_mut().enumerate() {
						*luma = start.wrapping_add((x / 8) as u8);
					}
				}
				sink(discord_voice::RemoteFrame {
					encoded_total: 0,
					presentation: Some(discord_voice::Presentation::new(
						Instant::now() + Duration::from_millis(80),
					)),
					user,
					picture: Picture {
						width: SIZE.0,
						height: SIZE.1,
						layout: Layout::Nv12,
						color: Color::WEBRTC,
						rotation: 0,
						data: data.as_slice(),
					},
				});
			}
		});
		self.status = "Watching the stream";
		self.live = Some(Live {
			context,
			task,
			events: watch::channel(WatchUpdate::default()).1,
			frames,
			wake,
		});
	}
}
impl Drop for Watch {
	fn drop(&mut self) {
		self.stop();
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn two_watch_slots_use_distinct_requests_and_late_failures_stay_isolated() {
		let runtime = tokio::runtime::Builder::new_current_thread()
			.enable_all()
			.build()
			.unwrap();
		let mut state = test_support::voice_demo_state();
		state.demo = false;
		let active = state.voice.active.as_mut().unwrap();
		active
			.participants
			.iter_mut()
			.find(|p| p.user == Id(2))
			.unwrap()
			.streaming = true;
		let (channel, request) = (active.channel, active.request);
		state.watch_stream(Id(2)).unwrap();
		state.watch_stream(Id(3)).unwrap();
		let call = crate::screen::Call {
			generation: state.generation,
			channel,
			request,
			user: Id(1),
			peer: None,
			stage: false,
			session: "synthetic-session",
			identity: Identity::generate(),
		};
		let mut watches = [Watch::default(), Watch::default()];
		let ctx = egui::Context::default();
		let mut ui = ui::MessagingUi::default();
		let attempts = std::array::from_fn::<_, 2, _>(|slot| {
			match watches[slot].poll(&runtime, &mut state, &mut ui, &ctx, slot, Some(&call), None) {
				Some(Command::Voice(voice::Command::WatchStream {
					streamer,
					stream_request,
					..
				})) => (streamer, stream_request),
				_ => panic!("expected watch command"),
			}
		});
		assert_ne!(attempts[0].1, attempts[1].1);
		let (streamer, stream_request) = attempts[0];
		let mut failure = Event::Voice(voice::Event::Watch {
			channel,
			request,
			stream_request,
			streamer,
			event: screen::Event::Failed("Synthetic failure"),
		});
		for watch in &mut watches {
			watch.observe(&state, &mut failure);
		}
		assert!(
			matches!(watches[0].poll(&runtime, &mut state, &mut ui, &ctx, 0, Some(&call), None),
			Some(Command::Voice(voice::Command::StopWatching { stream_request: stopped, .. })) if stopped == stream_request)
		);
		assert!(
			watches[1]
				.poll(&runtime, &mut state, &mut ui, &ctx, 1, Some(&call), None)
				.is_none()
		);
		assert!(watches[1].pending.is_some());
		assert_eq!(
			state.voice.active.as_ref().unwrap().watching,
			[None, Some(Id(3)), None, None]
		);
	}

	#[test]
	fn watch_survives_call_recovery_until_its_selection_ends() {
		let runtime = tokio::runtime::Builder::new_current_thread()
			.enable_all()
			.build()
			.unwrap();
		let mut state = test_support::voice_demo_state();
		state.demo = false;
		state.watch_stream(Id(3)).unwrap();
		let call = state.voice.active.as_ref().unwrap();
		let context = Context {
			generation: state.generation,
			channel: call.channel,
			request: call.request,
			stream_request: 2,
			streamer: Id(3),
		};
		let mut ui = ui::MessagingUi::default();
		let ctx = egui::Context::default();
		for failed in [false, true] {
			state.voice.active.as_mut().unwrap().watching[0] = Some(context.streamer);
			let (_send, events) = watch::channel(WatchUpdate::default());
			let mut watch = Watch {
				pending: None,
				live: Some(Live {
					context,
					task: runtime.spawn(std::future::pending()),
					events,
					frames: Arc::new(Mutex::new(Scheduled::default())),
					wake: Wake::new(&ctx, None),
				}),
				ended: None,
				sequence: 0,
				status: "",
				texture: Default::default(),
				presenter: None,
			};
			for phase in [
				voice::Phase::Connected,
				voice::Phase::Securing,
				voice::Phase::ConnectingTransport,
				voice::Phase::OpeningAudio,
				voice::Phase::Waiting,
				voice::Phase::Connected,
			] {
				state.voice.active.as_mut().unwrap().phase = phase;
				assert!(
					watch
						.poll(&runtime, &mut state, &mut ui, &ctx, 0, None, None)
						.is_none()
				);
				assert!(watch.live.is_some());
			}
			if failed {
				state.voice.active.as_mut().unwrap().phase = voice::Phase::Failed;
			} else {
				state.stop_watching(context.streamer);
			}
			assert!(matches!(
				watch.poll(&runtime, &mut state, &mut ui, &ctx, 0, None, None),
				Some(Command::Voice(voice::Command::StopWatching {
					channel, request, stream_request: 2,
				})) if channel == context.channel && request == context.request
			));
			assert!(watch.live.is_none());
		}
	}

	#[test]
	fn secured_watch_times_out_even_when_the_ui_misses_ready() {
		let runtime = tokio::runtime::Builder::new_current_thread()
			.build()
			.unwrap();
		let mut state = test_support::voice_demo_state();
		state.demo = false;
		state.watch_stream(Id(3)).unwrap();
		let call = state.voice.active.as_ref().unwrap();
		let context = Context {
			generation: state.generation,
			channel: call.channel,
			request: call.request,
			stream_request: 2,
			streamer: Id(3),
		};
		let mut ui = ui::MessagingUi::default();
		let ctx = egui::Context::default();
		let (send, events) = watch::channel(WatchUpdate::default());
		let mut watch = Watch::default();
		watch.live = Some(Live {
			context,
			task: runtime.spawn(std::future::pending()),
			events,
			frames: Arc::new(Mutex::new(Scheduled::default())),
			wake: Wake::new(&ctx, None),
		});
		let now = Instant::now();
		let first = now - FIRST_PICTURE_TIMEOUT;
		for at in [first, now] {
			send.send_if_modified(|update| {
				update
					.update_status(
						Status::Ready {
							privacy_code: Some("".into()),
						},
						false,
						at,
					)
					.unwrap()
			});
			send.send_if_modified(|update| {
				update.update_status(Status::Securing, false, at).unwrap()
			});
		}
		assert_eq!(send.borrow().first_secured_at, Some(first));
		assert!(
			watch
				.poll(&runtime, &mut state, &mut ui, &ctx, 0, None, None)
				.is_none()
		);
		assert_eq!(watch.status, "Securing the stream…");
		assert!(matches!(
			watch.poll(&runtime, &mut state, &mut ui, &ctx, 0, None, None),
			Some(Command::Voice(voice::Command::StopWatching {
				stream_request: 2,
				..
			}))
		));
		assert!(state.voice.active.as_ref().unwrap().watching[0].is_none());
		assert!(state.watch_stream(Id(3)).is_some());
	}

	fn frame(width: u32, height: u32, data: &[u8]) -> discord_voice::RemoteFrame<'_> {
		discord_voice::RemoteFrame {
			encoded_total: 0,
			presentation: None,
			user: 7,
			picture: platform::video::Picture {
				width,
				height,
				layout: platform::video::Layout::I420,
				color: platform::video::Color::WEBRTC,
				rotation: 0,
				data,
			},
		}
	}

	fn i420(width: u32, height: u32, value: u8) -> Vec<u8> {
		vec![value; platform::video::Layout::I420.len(width, height).unwrap()]
	}

	#[test]
	fn hidden_stream_skips_uploads_then_recovers_without_resetting_clock() {
		let mut queue = Scheduled::default();
		let pixels = i420(2, 2, 9);
		let now = Instant::now();
		assert!(queue.receive(frame(2, 2, &pixels), now));
		queue.limit = Some(0);
		assert!(!queue.receive(frame(2, 2, &pixels), now + Duration::from_millis(100)));
		queue.limit = Some(15);
		assert!(queue.receive(frame(2, 2, &pixels), now + Duration::from_millis(200)));
		assert!(!queue.receive(frame(2, 2, &pixels), now + Duration::from_millis(216)));
		queue.limit = None;
		let mut next = frame(2, 2, &pixels);
		next.encoded_total = 1000;
		assert!(queue.receive(next, now + Duration::from_secs(1)));
		assert_eq!(queue.rates(now + Duration::from_millis(1999)), (2, 8000, 2));
		assert_eq!(queue.rates(now + Duration::from_secs(2)), (0, 0, 2));
		for ms in [4000, 4500, 5000] {
			let mut resumed = frame(2, 2, &pixels);
			resumed.encoded_total = ms * 2;
			assert!(queue.receive(resumed, now + Duration::from_millis(ms)));
		}
		assert_eq!(queue.rates(now + Duration::from_secs(5)), (2, 16000, 2));
		// No poll during the gap. The first frame starts a fresh window.
		let later = now + Duration::from_secs(8);
		let mut resumed = frame(2, 2, &pixels);
		resumed.encoded_total = 12000;
		assert!(queue.receive(resumed, later));
		assert_eq!(queue.rates(later), (0, 0, 2));
		let sparse = later + Duration::from_secs(1);
		assert_eq!(queue.rates(sparse), (0, 0, 2));
		let mut next = frame(2, 2, &pixels);
		next.encoded_total = 13000;
		assert!(queue.receive(next, sparse));
		assert_eq!(queue.rates(sparse), (1, 8000, 2));
	}

	#[test]
	fn watch_reuses_the_frame_buffer_and_flags_only_updates() {
		let mut slot = None;
		assert!(store_frame(&mut slot, frame(2, 2, &i420(2, 2, 1))));
		let planes = slot.as_ref().unwrap().0.data.as_ptr();
		for value in 0..20 {
			slot.as_mut().unwrap().1 = false;
			assert!(store_frame(&mut slot, frame(2, 2, &i420(2, 2, value))));
			let (picture, fresh) = slot.as_ref().unwrap();
			assert!(*fresh);
			assert_eq!(picture.data.as_ptr(), planes);
			assert_eq!(picture.data, i420(2, 2, value));
		}
		// A smaller picture reuses the allocation too.
		assert!(store_frame(&mut slot, frame(1, 1, &i420(1, 1, 9))));
		let (picture, _) = slot.as_ref().unwrap();
		assert_eq!(picture.data.as_ptr(), planes);
		assert_eq!((picture.width, picture.height), (1, 1));
	}

	#[test]
	fn watch_invalid_frames_preserve_the_last_valid_picture() {
		let mut slot = None;
		assert!(store_frame(&mut slot, frame(1, 1, &i420(1, 1, 4))));
		let planes = slot.as_ref().unwrap().0.data.as_ptr();
		for invalid in [
			frame(0, 1, &[]),
			frame(1, 0, &[]),
			frame(1, 1, &[0; 2]),
			frame(u32::MAX, u32::MAX, &[]),
		] {
			assert!(!store_frame(&mut slot, invalid));
			let (picture, _) = slot.as_ref().unwrap();
			assert_eq!(picture.data.as_ptr(), planes);
			assert_eq!((picture.width, picture.height), (1, 1));
		}
	}

	#[test]
	fn watch_releases_large_capacity_after_a_resolution_drop() {
		let mut slot = None;
		assert!(store_frame(
			&mut slot,
			frame(1920, 1080, &i420(1920, 1080, 0))
		));
		assert!(store_frame(&mut slot, frame(16, 16, &i420(16, 16, 0))));
		let (picture, _) = slot.take().unwrap();
		assert_eq!(picture.data.len(), 16 * 16 * 3 / 2);
		assert!(picture.data.capacity() <= 16 * 16 * 6);
	}

	#[test]
	fn watch_resolution_growth_does_not_double_the_capacity() {
		let mut slot = None;
		assert!(store_frame(
			&mut slot,
			frame(1600, 900, &i420(1600, 900, 0))
		));
		assert!(store_frame(
			&mut slot,
			frame(1920, 1080, &i420(1920, 1080, 0))
		));
		let (picture, _) = slot.take().unwrap();
		assert_eq!(picture.data.len(), 1920 * 1080 * 3 / 2);
		assert!(picture.data.capacity() <= 1920 * 1080 * 3 / 2);
	}
	#[test]
	fn decoded_stream_pictures_wait_for_presentation_and_pressure_skips_only_decoded_frames() {
		let now = Instant::now();
		let mut queue = Scheduled::default();
		let pixels = i420(3840, 2160, 4);
		for n in 0..16 {
			let mut picture = frame(3840, 2160, &pixels);
			picture.presentation = Some(discord_voice::Presentation::new(
				now + Duration::from_millis(100 + n * 16),
			));
			assert!(queue.store(picture));
		}
		assert_eq!(queue.pending.len(), 8);
		assert!(queue.bytes <= DECODED_BUDGET);
		assert!(queue.latest.is_none());
		assert_eq!(queue.advance(now), Some(now + Duration::from_millis(228)));
		let before = queue.rates(now).2;
		queue.advance(now + Duration::from_millis(260));
		assert_eq!(queue.rates(now + Duration::from_millis(260)).2, before + 2);
		assert_eq!(queue.pending.len(), 5);
		assert!(queue.latest.as_ref().unwrap().1);
		assert!(queue.bytes + queue.latest.as_ref().unwrap().0.data.capacity() <= DECODED_BUDGET);
		drop(queue);
		// A backend's RGBA fallback reaches the byte bound before the eight-picture bound.
		let mut queue = Scheduled::default();
		let pixels = vec![4; 3840 * 2160 * 4];
		for n in 0..16 {
			let mut picture = frame(3840, 2160, &pixels);
			picture.picture.layout = platform::video::Layout::Rgba;
			picture.presentation = Some(discord_voice::Presentation::new(
				now + Duration::from_millis(100 + n * 16),
			));
			assert!(queue.store(picture));
		}
		assert_eq!(queue.pending.len(), 4);
		assert!(queue.bytes <= DECODED_BUDGET);
		queue.advance(now + Duration::from_secs(1));
		assert!(queue.pending.is_empty());
		assert_eq!(queue.bytes, 0);
		assert!(queue.latest.as_ref().unwrap().1);
	}

	#[test]
	fn stage_watch_propagates_stage_flag_and_accepts_transport_only_ready() {
		let runtime = tokio::runtime::Builder::new_current_thread()
			.build()
			.unwrap();
		let mut state = test_support::voice_demo_state();
		state.demo = false;
		state.channels.push(model::Channel {
			user_limit: None,
			bitrate: None,
			topic: None,
			slowmode: 0,
			id: Id(38),
			guild: Some(Id(10)),
			kind: 13,
			name: "town-hall".into(),
			last_message: None,
			parent_id: None,
			position: 2,
			recipients: vec![],
			icon: None,
			obfuscated: false,
			member_list_id: None,
			tags: None,
			message_count: None,
			owner: None,
		});
		state.invalidate_navigation();
		let active = state.voice.active.as_mut().unwrap();
		active.channel = Id(38);
		let request = active.request;
		state.watch_stream(Id(3)).unwrap();
		let call = crate::screen::Call {
			generation: state.generation,
			channel: Id(38),
			request,
			user: Id(1),
			peer: None,
			stage: state.is_stage_channel(Id(38)),
			session: "synthetic-session",
			identity: Identity::generate(),
		};
		let mut ui = ui::MessagingUi::default();
		let ctx = egui::Context::default();
		let mut watch = Watch::default();
		assert!(matches!(
			watch.poll(&runtime, &mut state, &mut ui, &ctx, 0, Some(&call), None),
			Some(Command::Voice(voice::Command::WatchStream { .. }))
		));
		assert!(watch.pending.as_ref().unwrap().stage);
		let now = Instant::now();
		let mut update = WatchUpdate::default();
		assert_eq!(
			update.update_status(Status::Ready { privacy_code: None }, false, now),
			Err("Discord did not negotiate encrypted stream media")
		);
		assert_eq!(update.first_secured_at, None);
		assert_eq!(
			update.update_status(Status::Ready { privacy_code: None }, true, now),
			Ok(true)
		);
		assert_eq!(update.first_secured_at, Some(now));
		assert!(matches!(
			update.notice,
			Some(Notice::Status(WAITING_FOR_VIDEO))
		));
	}
}
