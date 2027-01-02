//! Desktop ownership for one explicitly requested screen share.
use client_core::{
	Command, Event, State,
	screen::{self, Settings},
	voice,
};
use discord_voice::{
	Identity, Status,
	screen::{Video, Worker},
};
use eframe::egui;
use model::Id;
use std::{
	borrow::Cow,
	sync::{Arc, OnceLock, mpsc},
	time::{Duration, Instant},
};
use tokio::{runtime::Runtime, sync::watch, task::JoinHandle};
use zeroize::Zeroizing;

const SIGNAL_TIMEOUT: Duration = Duration::from_secs(30);
/// How long the capture worker may still name its cause after the transport ended.
const CAPTURE_GRACE: Duration = Duration::from_secs(2);

/// Names why a share ended, under the same opt-in variable as the voice reports. A share
/// that stops by itself otherwise leaves only the latest status, which the stop overwrites.
fn note(event: &str, reason: &str) {
	if std::env::var_os("SEREIN_VOICE_DIAGNOSTICS").is_some_and(|value| value == "1") {
		eprintln!("[Serein voice Screen] {event}={reason}");
	}
}

#[derive(Clone)]
pub(super) struct Call<'a> {
	pub generation: u64,
	pub channel: Id,
	pub request: u64,
	pub user: Id,
	pub peer: Option<Id>,
	pub stage: bool,
	pub session: &'a str,
	pub identity: Arc<Identity>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Context {
	generation: u64,
	channel: Id,
	request: u64,
	stream_request: u64,
}
struct Pending {
	context: Context,
	settings: Settings,
	user: Id,
	peer: Option<Id>,
	stage: bool,
	session: Zeroizing<String>,
	identity: Arc<Identity>,
	rtc: Option<(Id, Id)>,
	server: Option<(voice::Secret, String)>,
	started: Instant,
}
#[derive(Clone, Copy)]
enum Notice {
	Status(&'static str),
	Failed(&'static str),
}
struct Live {
	replacement: Option<Settings>,
	source: screen::SourceId,
	context: Context,
	worker: Worker,
	task: JoinHandle<()>,
	events: watch::Receiver<Option<Notice>>,
	/// When the transport task was first seen finished while the capture worker's
	/// own outcome had not been reported yet.
	task_finished_at: Option<Instant>,
	/// StopStream was already queued as soon as the transport task finished, before
	/// waiting for the capture worker's more specific outcome.
	stop_sent: bool,
	/// Shared audio stopped while video continued; warned once per audio
	/// generation (a source change that restores audio re-arms the warning).
	audio_warned_generation: u64,
	audio_warned: bool,
}
impl Live {
	/// Hide the inventory until the outgoing display can no longer capture the dialog.
	fn protect_audio_inventory(&self, show_inventory: bool) -> bool {
		if matches!(self.source, screen::SourceId::Window(_)) || self.worker.paused() {
			return false;
		}
		if show_inventory {
			self.worker.pause();
		}
		!self.worker.paused()
	}
}

struct Closing {
	context: Context,
	started: Instant,
	timed_out: bool,
	/// The stop never reached Discord, as when signaling was down; it is sent again once the
	/// Gateway is back, since only Discord's stream deletion ends the LIVE state.
	unsent: bool,
}
struct SourceList {
	sources: Vec<screen::Source>,
	audio_apps: Option<Vec<screen::AudioApp>>,
}
/// A capture outcome still awaited after Discord deleted an early-stopped share.
struct RetiringReport {
	/// Counted from the transport ending, not from the deletion.
	deadline: Instant,
	/// Discord named why it ended the share; that reason stays the status.
	named: bool,
}
struct SourceScan {
	filter: Option<screen::AudioFilter>,
	generation: u64,
	context: Option<(u64, Id, u64)>,
	receive: mpsc::Receiver<Result<SourceList, &'static str>>,
}

struct Preview {
	context: (u64, Id, u64),
	worker: Worker,
	video: Video,
	shown: bool,
}

#[derive(Default)]
pub(super) struct Screen {
	/// Shared across capture attempts so a stop or replacement cannot drop the first send.
	#[cfg(target_os = "linux")]
	amd_border_safe: Arc<std::sync::atomic::AtomicBool>,
	preview: Option<Preview>,
	preview_retiring: Option<mpsc::Receiver<Result<(), Cow<'static, str>>>>,
	pending: Option<Pending>,
	live: Option<Live>,
	closing: Option<Closing>,
	retiring: Option<mpsc::Receiver<Result<(), Cow<'static, str>>>>,
	/// Set while a capture failure may still be surfaced for the retiring share.
	retiring_report: Option<RetiringReport>,
	source_scan: Option<SourceScan>,
	command: Option<Command>,
	sequence: u64,
	/// Owned when it carries a run-time detail such as a Windows error code.
	status: Cow<'static, str>,
	/// Outcome to state once as a toast on the next poll; the stage keeps no status line.
	toast: Option<(ui::design::Level, Cow<'static, str>)>,
	/// Last viewer count Discord reported for the own stream, and a cue waiting for `poll`.
	viewers: Option<(Context, u16)>,
	viewer_cue: bool,
	share_cued: bool,
}
impl Screen {
	fn discard_preview(&mut self) {
		if let Some(preview) = self.preview.take() {
			self.preview_retiring = Some(preview.worker.shutdown());
		}
	}
	pub fn stop(&mut self) {
		self.discard_preview();
		self.pending = None;
		self.command = None;
		self.closing = None;
		self.viewers = None;
		self.viewer_cue = false;
		self.retiring_report = None;
		// Keep one in-flight OS enumeration tracked until it completes.
		self.retire_live();
		self.status = "Screen sharing stopped".into();
	}

	fn retire_live(&mut self) {
		if let Some(live) = self.live.take() {
			live.task.abort();
			self.retiring = Some(live.worker.shutdown());
		}
	}

	/// Collects a retired worker's outcome and returns a capture error still worth a toast.
	fn finish_retiring(&mut self, now: Instant) -> Option<Cow<'static, str>> {
		// Expiry comes first, so an outcome that is ready but late stays unreported.
		if self
			.retiring_report
			.as_ref()
			.is_some_and(|report| now >= report.deadline)
		{
			self.retiring_report = None;
		}
		let result = match self.retiring.as_ref()?.try_recv() {
			Ok(result) => result,
			Err(mpsc::TryRecvError::Disconnected) => Err(Cow::Borrowed("Screen capture stopped")),
			Err(mpsc::TryRecvError::Empty) => return None,
		};
		self.retiring = None;
		let report = self.retiring_report.take()?;
		let error = result.err()?;
		if !report.named {
			self.status = error.clone();
		}
		Some(error)
	}

	fn context(&self) -> Option<Context> {
		self.pending
			.as_ref()
			.map(|pending| pending.context)
			.or_else(|| self.live.as_ref().map(|live| live.context))
			.or_else(|| self.closing.as_ref().map(|closing| closing.context))
	}

	/// The live settings dialog has no status line, and the transport status replaces ours on
	/// the same poll, so a discovery failure during a share needs a toast.
	fn discovery_failed(&mut self, sharing: bool, message: &'static str) {
		self.status = message.into();
		if sharing {
			self.toast = Some((ui::design::Level::Warning, message.into()));
		}
	}

	/// Stops sharing because something went wrong, and says so once.
	fn fail(&mut self, message: impl Into<Cow<'static, str>>) {
		let message = message.into();
		// The share dialog already shows this reason; the log keeps it for a report too. The
		// log takes fixed text only, so a reason built at run time is recorded by a label.
		let reason: &'static str = match &message {
			Cow::Borrowed(reason) => reason,
			Cow::Owned(_) => "Screen sharing stopped with a system error",
		};
		diagnostics::record_fields(
			diagnostics::Category::Voice,
			diagnostics::Level::Error,
			"share_failed",
			&[("reason", diagnostics::Value::Text(reason))],
		);
		self.toast = Some((ui::design::Level::Error, message.clone()));
		self.request_stop(message);
	}

	/// Starts closing the share, or only records the reason when no call owns it.
	fn request_stop(&mut self, message: impl Into<Cow<'static, str>>) {
		let message = message.into();
		note("share_stopped", &message);
		let Some(context) = self.context() else {
			self.status = message;
			return;
		};
		self.close(context, message);
	}

	/// Retires the live share, asks Discord to stop the stream, and shows `message`.
	fn close(&mut self, context: Context, message: impl Into<Cow<'static, str>>) {
		self.discard_preview();
		self.pending = None;
		let already_stopping =
			self.closing.is_some() || self.live.as_ref().is_some_and(|live| live.stop_sent);
		self.retire_live();
		if !already_stopping {
			self.closing = Some(Closing {
				context,
				started: Instant::now(),
				timed_out: false,
				unsent: false,
			});
			self.command = Some(Command::Voice(voice::Command::StopStream {
				channel: context.channel,
				request: context.request,
				stream_request: context.stream_request,
			}));
		}
		self.status = message.into();
	}

	/// Take matching stream secrets before core reduction. Nothing is persisted.
	pub fn observe(&mut self, state: &State, event: &mut Event) {
		let Event::Voice(voice::Event::Stream {
			channel,
			request,
			stream_request,
			event,
		}) = event
		else {
			return;
		};
		let incoming = Context {
			generation: state.generation,
			channel: *channel,
			request: *request,
			stream_request: *stream_request,
		};
		if self.context() != Some(incoming) {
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
				if self.live.is_some() {
					let _ = token.take();
					let _ = endpoint.take();
					self.fail("Discord changed the active screen-share server");
					return;
				}
				let Some(pending) = &mut self.pending else {
					return;
				};
				let Some(endpoint) = endpoint.take() else {
					let _ = token.take();
					self.fail("Discord screen-share server is unavailable");
					return;
				};
				let Some(token) = token.take() else {
					self.fail("Discord omitted the screen-share token");
					return;
				};
				pending.server = Some((token, endpoint));
			}
			screen::Event::Deleted { reason } => {
				self.discard_preview();
				self.pending = None;
				let finished = self.live.as_ref().and_then(|live| live.task_finished_at);
				self.retire_live();
				self.retiring_report = finished.map(|finished| RetiringReport {
					deadline: finished + CAPTURE_GRACE,
					named: reason.is_some(),
				});
				self.closing = None;
				// A server-side end names its cause, so it is never mistaken for a local stop.
				self.status = reason.unwrap_or("Screen sharing stopped").into();
				if let Some(reason) = reason {
					self.toast = Some((ui::design::Level::Info, (*reason).into()));
				}
			}
			screen::Event::Failed(message) => match &mut self.closing {
				// Only the stop is in flight, so this is that stop being refused.
				Some(closing)
					if self.pending.is_none()
						&& (self.live.is_none()
							|| self
								.live
								.as_ref()
								.is_some_and(|live| live.stop_sent && live.task.is_finished())) =>
				{
					note("stop_unsent", message);
					closing.unsent = true;
				}
				_ => self.fail(*message),
			},
			screen::Event::Viewers(count) => {
				// As in Discord: chime when this stream gains a viewer while it had at most 25.
				let previous = self
					.viewers
					.filter(|(context, _)| *context == incoming)
					.map_or(0, |(_, count)| count);
				self.viewer_cue |= self.live.is_some() && *count > previous && previous <= 25;
				self.viewers = Some((incoming, *count));
			}
		}
	}

	pub fn poll(
		&mut self,
		runtime: &Runtime,
		state: &State,
		ui: &mut ui::MessagingUi,
		ctx: &egui::Context,
		call: Option<Call<'_>>,
	) -> Option<Command> {
		#[cfg(target_os = "linux")]
		if !ui.screen_share_amd_border_safe {
			ui.screen_share_amd_border_safe = self
				.amd_border_safe
				.load(std::sync::atomic::Ordering::Relaxed);
		}
		// Pushed directly: a deletion reason may already hold the single toast slot.
		if let Some(error) = self.finish_retiring(Instant::now()) {
			ui.toasts.push(ui::design::Level::Error, error);
		}
		if state.demo {
			if self.context().is_some() || self.live.is_some() || self.preview.is_some() {
				self.stop();
			}
			ui.screen.refresh_requested = false;
			ui.screen.request = None;
			ui.screen.busy = false;
			ui.screen.restarting = false;
			ui.screen.sharing = false;
			ui.screen.supported = false;
			ui.screen.preview = None;
			ui.screen.preview_paused = false;
			ui.screen.capture_status = None;
			return None;
		}
		ui.screen.supported = discord_voice::screen::supported();
		let cue = model::notification_preferences::Sound::ViewerJoin;
		if std::mem::take(&mut self.viewer_cue) && ui.notification_options.allows(cue) {
			ui.notification_preview = Some(cue);
			ctx.request_repaint();
		}
		if !ui.screen.open && ui.screen.request.is_none() && self.context().is_none() {
			ui.screen.sources.clear();
			ui.screen.selected = None;
		}

		if ui.screen.refresh_requested {
			ui.screen.refresh_requested = false;
			if !state.demo && self.source_scan.is_none() && ui.screen.supported {
				let (send, receive) = mpsc::sync_channel(1);
				let wake = ctx.clone();
				let filter = ui.screen.selected_audio_apps();
				self.status = "Looking for screens and windows…".into();
				match std::thread::Builder::new()
					.name("screen-sources".into())
					.spawn(move || {
						let _ =
							send.send(discord_voice::screen::sources().map(|sources| SourceList {
								sources,
								audio_apps: filter.map(discord_voice::screen::audio_apps),
							}));
						wake.request_repaint();
					}) {
					Ok(_) => {
						self.source_scan = Some(SourceScan {
							filter,
							generation: state.generation,
							context: ui.screen.context,
							receive,
						})
					}
					Err(_) => self.discovery_failed(
						ui.screen.sharing,
						"Could not start screen source discovery",
					),
				}
			} else if !ui.screen.supported {
				self.status = "Screen sharing is unavailable on this platform".into();
			}
		}
		if let Some(scan) = &self.source_scan {
			match scan.receive.try_recv() {
				Ok(_)
					if !ui.screen.open
						|| scan.generation != state.generation
						|| scan.context != ui.screen.context
						|| scan.filter != ui.screen.selected_audio_apps() =>
				{
					self.source_scan = None;
					if ui.screen.open {
						ui.screen.refresh_requested = true;
						ctx.request_repaint();
					}
				}
				Ok(Ok(SourceList {
					sources,
					audio_apps,
				})) => {
					if let Some(apps) = audio_apps {
						ui.screen.audio_apps = apps;
					}
					ui.screen.sources = sources;
					ui.screen.selected = ui
						.screen
						.selected
						.filter(|selected| {
							ui.screen
								.sources
								.iter()
								.any(|source| source.id == *selected)
						})
						.or_else(|| {
							if ui.screen.sharing {
								None
							} else {
								ui.screen.sources.first().map(|source| source.id)
							}
						});
					self.status = if ui.screen.sources.is_empty() {
						"No shareable screens or windows were found".into()
					} else if cfg!(target_os = "linux") {
						"Choose the system picker or, on X11, explicitly share the entire desktop"
							.into()
					} else {
						"Choose a screen or window".into()
					};
					self.source_scan = None;
				}
				Ok(Err(error)) => {
					self.discovery_failed(ui.screen.sharing, error);
					self.source_scan = None;
				}
				Err(mpsc::TryRecvError::Disconnected) => {
					self.discovery_failed(ui.screen.sharing, "Screen source discovery stopped");
					self.source_scan = None;
				}
				Err(mpsc::TryRecvError::Empty) => {}
			}
		}

		let call_context = call
			.as_ref()
			.map(|call| (call.generation, call.channel, call.request));
		if let Some(current) = self.context()
			&& call_context != Some((current.generation, current.channel, current.request))
		{
			self.stop();
		}
		if let Some(context) = self
			.pending
			.as_ref()
			.map(|pending| pending.context)
			.or_else(|| self.live.as_ref().map(|live| live.context))
			&& !state.has_stream_access(context.channel)
		{
			self.fail("Screen-share permission was removed; stopping sharing");
		}

		if self
			.preview_retiring
			.as_ref()
			.is_some_and(|rx| !matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)))
		{
			self.preview_retiring = None;
		}
		let window_visible =
			ctx.input(|input| input.focused && !input.viewport().minimized.unwrap_or(false));
		if let Some(preview) = &mut self.preview {
			let visible = ui.screen.open && window_visible;
			preview.worker.set_preview_visible(visible);
			let valid = Some(preview.context) == call_context
				&& ui.screen.context == call_context
				&& state.has_stream_access(preview.context.1)
				&& (self.pending.is_some()
					|| (ui.screen.staging == Some(preview.video.settings)
						&& (ui.screen.open || ui.screen.request.is_some())));
			if !valid {
				self.discard_preview();
			} else if let Some(result) = preview.worker.result() {
				let reason = result
					.err()
					.unwrap_or(Cow::Borrowed("Screen capture stopped"));
				// A failed replacement must not restart an exposed display behind
				// the user's back. Restore the last selection for explicit Resume.
				if preview.shown && self.live.as_ref().is_some_and(|live| live.worker.paused()) {
					ui.screen.finish_settings_change(None);
					ui.screen.open = false;
				}
				self.preview = None;
				if self.pending.is_some() {
					self.fail(reason);
				} else {
					self.toast = Some((ui::design::Level::Warning, reason));
				}
			} else if visible && let Some(frame) = preview.worker.take_preview() {
				// Never render a private frame on a display that is still being sent.
				if !preview.shown
					&& let Some(live) = &self.live
					&& !matches!(live.source, screen::SourceId::Window(_))
					&& !live.worker.paused()
				{
					live.worker.pause();
					ui.screen.preview = None;
				}
				let image = egui::ColorImage::from_rgba_unmultiplied(
					[frame.width() as usize, frame.height() as usize],
					frame.as_raw(),
				);
				if let Some(texture) = &mut ui.screen.private_preview {
					texture.set(image, egui::TextureOptions::LINEAR);
				} else {
					ui.screen.private_preview = Some(ctx.load_texture(
						"private-preview",
						image,
						egui::TextureOptions::LINEAR,
					));
				}
				preview.shown = true;
			}
		}
		if let Some(request) = ui.screen.request.take() {
			match request {
				ui::screen::Request::Preview(settings) => {
					if let Some(context) = call_context
						&& Some(context) == ui.screen.context
						&& settings.valid()
						&& ui.screen.open
						&& self.preview.is_none()
						&& self.preview_retiring.is_none()
						&& self.retiring.is_none()
						&& self.pending.is_none()
						&& self.closing.is_none()
						&& state.has_stream_access(context.1)
						&& (self.live.is_some() || state.can_stream(context.1))
					{
						// Native pickers can appear on the shared display immediately.
						// Windows direct capture can prepare behind a spinner instead.
						if let Some(live) = &self.live
							&& (matches!(
								settings.source,
								screen::SourceId::SystemPicker | screen::SourceId::Portal
							) || (!cfg!(target_os = "windows")
								&& !matches!(live.source, screen::SourceId::Window(_))))
						{
							live.worker.pause();
							ui.screen.preview = None;
						}
						let wake = ctx.clone();
						match Worker::start(
							settings,
							self.live.is_some(),
							#[cfg(target_os = "linux")]
							self.amd_border_safe.clone(),
							move || wake.request_repaint(),
						) {
							Ok((worker, video)) => {
								self.preview = Some(Preview {
									context,
									worker,
									video,
									shown: false,
								});
								ui.screen.staging = Some(settings);
								ui.screen.private_preview = None;
							}
							Err(error) => {
								self.toast = Some((ui::design::Level::Warning, error.into()))
							}
						}
						ctx.request_repaint();
					}
				}
				ui::screen::Request::Start(settings) => {
					let requested = ui.screen.context;
					let valid = settings
						.valid()
						.then_some(())
						.and(call.as_ref())
						.filter(|call| {
							requested == Some((call.generation, call.channel, call.request))
								&& state.generation == call.generation
								&& state.can_stream(call.channel)
								&& state.voice.active.as_ref().is_some_and(|active| {
									active.channel == call.channel
										&& active.request == call.request
										&& matches!(
											active.phase,
											voice::Phase::Connected | voice::Phase::Waiting
										)
								})
						});
					if self.context().is_some() || self.retiring.is_some() {
						self.status = "Previous screen share is still closing".into();
						self.toast = Some((ui::design::Level::Warning, self.status.clone()));
					} else if let Some(call) = valid
						&& self.preview.as_ref().is_some_and(|p| {
							p.shown && p.video.settings == settings && Some(p.context) == requested
						}) {
						self.sequence = self.sequence.wrapping_add(1).max(1);
						let context = Context {
							generation: call.generation,
							channel: call.channel,
							request: call.request,
							stream_request: self.sequence,
						};
						self.pending = Some(Pending {
							context,
							settings,
							user: call.user,
							peer: call.peer,
							stage: call.stage,
							session: Zeroizing::new(call.session.to_owned()),
							identity: call.identity.clone(),
							rtc: None,
							server: None,
							started: Instant::now(),
						});
						self.status = "Requesting screen-share connection…".into();
						self.command = Some(Command::Voice(voice::Command::StartStream {
							channel: context.channel,
							request: context.request,
							stream_request: context.stream_request,
						}));
					} else {
						self.status = "Screen sharing requires the current connected call".into();
						self.toast = Some((ui::design::Level::Error, self.status.clone()));
					}
				}
				ui::screen::Request::Reconfigure(settings) => {
					let mut queued = false;
					if let Some(live) = &mut self.live
						&& let Some(preview) = self.preview.take()
						&& Some(preview.context) == call_context
						&& preview.shown
						&& preview.video.settings == settings
					{
						match live.worker.replace_with(preview.video) {
							Ok(()) => {
								live.replacement = Some(settings);
								let old = std::mem::replace(&mut live.worker, preview.worker);
								live.audio_warned = false;
								self.preview_retiring = Some(old.shutdown());
								ui.screen.preview = None;
								queued = true;
							}
							Err(error) => {
								self.toast = Some((ui::design::Level::Warning, error.into()))
							}
						}
					}
					if !queued {
						ui.screen.finish_settings_change(None);
					}
				}
				ui::screen::Request::Stop => {
					// Discord cues the end of this device's own share, like its start.
					let cue = model::notification_preferences::Sound::ScreenShareOff;
					if self.live.is_some() && ui.notification_options.allows(cue) {
						ui.notification_preview = Some(cue);
						ctx.request_repaint();
					}
					self.request_stop("Stopping screen sharing…")
				}
			}
		}

		if self
			.pending
			.as_ref()
			.is_some_and(|pending| pending.started.elapsed() >= SIGNAL_TIMEOUT)
		{
			self.fail("Discord did not provide screen-share connection details within 30 seconds");
		}
		if let Some(pending) = &self.pending {
			ctx.request_repaint_after(SIGNAL_TIMEOUT.saturating_sub(pending.started.elapsed()));
		}

		if self
			.pending
			.as_ref()
			.is_some_and(|pending| pending.rtc.is_some() && pending.server.is_some())
		{
			self.finish_start(runtime, ctx);
		}

		let mut failure: Option<Cow<'static, str>> = None;
		if let Some(live) = &mut self.live {
			match *live.events.borrow_and_update() {
				Some(Notice::Status(status)) => self.status = status.into(),
				Some(Notice::Failed(error)) => failure = Some(error.into()),
				None => {}
			}
			if live.worker.audio_generation() != live.audio_warned_generation {
				live.audio_warned_generation = live.worker.audio_generation();
				live.audio_warned = false;
			}
			if !live.audio_warned
				&& let Some((generation, reason)) = live.worker.take_audio_failure()
			{
				// The failure carries its generation; adopt it so a later loss
				// in the same generation does not warn twice.
				live.audio_warned_generation = generation;
				live.audio_warned = true;
				note("system_audio_stopped", &reason);
				// The toast is localized; the diagnostic line above keeps the native reason.
				// Publish directly: a discovery warning may already occupy the
				// deferred slot this poll, and must not be overwritten.
				ui.toasts.push(
					ui::design::Level::Warning,
					ui::i18n::translate("voice-screen-share-system-audio-failed"),
				);
			}
			if failure.is_none() && !live.worker.awaiting_adoption() {
				failure = live.worker.result().map(|result| {
					result
						.err()
						.unwrap_or(Cow::Borrowed("Screen capture stopped"))
				});
			}
			if let Some(settings) = live.replacement {
				if failure.is_some() || live.task.is_finished() {
					live.replacement = None;
					ui.screen.finish_settings_change(None);
				} else if live.worker.awaiting_adoption() {
					ctx.request_repaint_after(Duration::from_millis(50));
				} else if live.worker.paused() {
					live.replacement = None;
					ui.screen.finish_settings_change(None);
					let warning = live.worker.take_replacement_error().unwrap_or_else(|| {
						ui::i18n::translate("screen-replacement-refused").into()
					});
					ui.toasts.push(ui::design::Level::Warning, warning);
				} else {
					live.source = settings.source;
					live.replacement = None;
					ui.screen.finish_settings_change(Some(settings));
				}
			}
			if live.task.is_finished() && failure.is_none() {
				// Retire the Discord share immediately; the ended transport must not wait
				// for the capture worker's diagnostic. Keep polling the worker briefly so
				// its specific outcome can still replace the generic message.
				if !live.stop_sent {
					live.stop_sent = true;
					if self.closing.is_none() {
						let context = live.context;
						self.closing = Some(Closing {
							context,
							started: Instant::now(),
							timed_out: false,
							unsent: false,
						});
						self.command = Some(Command::Voice(voice::Command::StopStream {
							channel: context.channel,
							request: context.request,
							stream_request: context.stream_request,
						}));
					}
				}
				// The capture worker reports its outcome on a separate channel, which can
				// lag the transport task ending (the worker closes the frame channel
				// first). Give that report a brief grace period so its cause is not
				// masked by the generic end-of-share message; a worker that never
				// reports still fails here once the grace expires.
				let since = live.task_finished_at.get_or_insert_with(Instant::now);
				if since.elapsed() >= CAPTURE_GRACE {
					failure = Some("Screen-share connection ended".into());
				} else {
					ctx.request_repaint_after(Duration::from_millis(50));
				}
			}
		}
		if let Some(error) = failure {
			self.fail(error);
		}
		ui.screen.sharing = self
			.live
			.as_ref()
			.is_some_and(|live| live.worker.captured());
		// The worker is live while the Linux system picker is still open.
		if self
			.live
			.as_ref()
			.is_some_and(|live| live.worker.captured())
			&& !self.share_cued
		{
			self.share_cued = true;
			let cue = model::notification_preferences::Sound::ScreenShareOn;
			if ui.notification_options.allows(cue) {
				ui.notification_preview = Some(cue);
				ctx.request_repaint();
			}
		}
		if self.live.is_none() {
			self.share_cued = false;
		}
		if let Some(live) = &self.live {
			let on_channel = state.selected == Some(live.context.channel);
			let shown = on_channel && window_visible;
			live.worker.set_preview_visible(shown);
			ui.screen.preview_paused = !shown;
			if !shown {
				// The pause message covers the tile. Keeping the texture stops the tile from
				// unmounting, and the worker republishes its retained frame when preview returns.
				let _ = live.worker.take_preview();
			} else if let Some(frame) = live.worker.take_preview() {
				let image = egui::ColorImage::from_rgba_unmultiplied(
					[frame.width() as usize, frame.height() as usize],
					frame.as_raw(),
				);
				if let Some(texture) = &mut ui.screen.preview {
					texture.set(image, egui::TextureOptions::LINEAR);
				} else {
					ui.screen.preview =
						Some(ctx.load_texture("local-screen", image, egui::TextureOptions::LINEAR));
				}
			}
		} else {
			ui.screen.preview = None;
			ui.screen.preview_paused = false;
		}

		if let Some(closing) = &mut self.closing
			&& closing.unsent
			&& state.gateway_connected
			&& self.command.is_none()
		{
			closing.unsent = false;
			closing.started = Instant::now();
			closing.timed_out = false;
			self.command = Some(Command::Voice(voice::Command::StopStream {
				channel: closing.context.channel,
				request: closing.context.request,
				stream_request: closing.context.stream_request,
			}));
		}
		if let Some(closing) = &mut self.closing
			&& !closing.unsent
		{
			if !closing.timed_out && closing.started.elapsed() >= SIGNAL_TIMEOUT {
				closing.timed_out = true;
				self.status = "Discord did not acknowledge stopping screen share; leave the call before sharing again".into();
				self.toast = Some((ui::design::Level::Warning, self.status.clone()));
			}
			if !closing.timed_out {
				ctx.request_repaint_after(SIGNAL_TIMEOUT.saturating_sub(closing.started.elapsed()));
			}
		}
		if self.retiring_report.is_some() {
			ctx.request_repaint_after(Duration::from_millis(50));
		}
		// Retiring only blocks new shares; after Discord confirms deletion the old
		// share must no longer present as active.
		ui.screen.busy = self.pending.is_some() || self.live.is_some() || self.closing.is_some();
		ui.screen.restarting = self.retiring.is_some() || self.preview_retiring.is_some();
		if ui.screen.restarting {
			ctx.request_repaint_after(Duration::from_millis(80));
		}
		ui.screen.capturing_display = self.live.as_ref().is_some_and(|live| {
			live.protect_audio_inventory(ui.screen.open && ui.screen.list_audio_apps())
		});
		ui.screen.privacy_paused = self
			.live
			.as_ref()
			.is_some_and(|live| live.worker.paused() || live.replacement.is_some());
		if self.preview.is_none() || !ui.screen.open {
			ui.screen.staging = None;
			ui.screen.private_preview = None;
		}
		if let Some((level, message)) = self.toast.take() {
			ui.toasts.push(level, message);
		}
		ui.screen.status = self.status.clone();
		ui.screen.capture_status = self
			.live
			.as_ref()
			.and_then(|live| live.worker.capture_status());
		self.command.take()
	}
	fn finish_start(&mut self, runtime: &Runtime, ctx: &egui::Context) {
		let pending = self.pending.take().expect("complete screen negotiation");
		let context = pending.context;
		if let Err(error) = self.start(runtime, pending, ctx) {
			self.toast = Some((ui::design::Level::Error, error.into()));
			self.close(context, error);
		}
	}

	fn start(
		&mut self,
		runtime: &Runtime,
		mut pending: Pending,
		ctx: &egui::Context,
	) -> Result<(), &'static str> {
		let (rtc_server, rtc_channel) = pending.rtc.take().ok_or("Missing screen RTC identity")?;
		let (token, endpoint) = pending.server.take().ok_or("Missing screen server")?;
		let session = voice::Secret::new(pending.session.to_string())
			.map_err(|_| "Invalid screen voice session")?;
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
		let preview = self
			.preview
			.take()
			.filter(|p| {
				p.shown
					&& p.video.settings == pending.settings
					&& p.context
						== (
							pending.context.generation,
							pending.context.channel,
							pending.context.request,
						)
			})
			.ok_or("Screen capture stopped")?;
		let (worker, video) = (preview.worker, preview.video);
		let (send, events) = watch::channel(None);
		let wake = ctx.clone();
		let identity = pending.identity;
		let task = runtime.spawn(async move {
			let (status_send, status_wake) = (send.clone(), wake.clone());
			let status_failure = Arc::new(OnceLock::new());
			let transport_failure = status_failure.clone();
			let result = discord_voice::run_stream(credentials, identity, video, move |event| {
				let status = match event {
					Status::Connecting => "Connecting screen-share transport…",
					Status::Discovering => "Checking screen-share network…",
					Status::TransportReady | Status::Securing => "Securing screen video…",
					Status::WaitingForPeer => "Screen preview · waiting for others",
					Status::Ready { privacy_code } => {
						if !stage && privacy_code.is_none() {
							let _ = status_failure
								.set("Discord did not negotiate encrypted stream media");
							return Err(());
						}
						"Sharing your screen"
					}
					Status::RemoteAudio
					| Status::Speaking(_)
					| Status::CameraAvailable(_)
					| Status::Latency(_) => {
						return Ok(());
					}
				};
				status_send.send_replace(Some(Notice::Status(status)));
				status_wake.request_repaint();
				Ok(())
			})
			.await;
			match result {
				Ok(()) => note("stream_transport_stopped", "ok"),
				Err(error) => {
					let error = transport_failure.get().copied().unwrap_or(error);
					note("stream_transport_stopped", error);
					send.send_replace(Some(Notice::Failed(error)));
				}
			}
			wake.request_repaint();
		});
		self.status = "Connecting screen-share transport…".into();
		self.live = Some(Live {
			replacement: None,
			source: pending.settings.source,
			context: pending.context,
			worker,
			task,
			events,

			task_finished_at: None,
			stop_sent: false,
			audio_warned_generation: 0,
			audio_warned: false,
		});
		Ok(())
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn waiting_dm_and_guild_calls_must_confirm_the_exact_preview() {
		let runtime = tokio::runtime::Builder::new_current_thread()
			.enable_all()
			.build()
			.unwrap();
		let ctx = egui::Context::default();
		for channel in [Id(22), Id(25)] {
			let mut state = test_support::demo_state();
			state.demo = false;
			let mut role = state.permissions.guilds[&Id(10)].roles.as_ref().unwrap()[0].clone();
			role.bits |= model::permissions::STREAM;
			state.apply(client_core::Envelope {
				generation: state.generation,
				event: Event::Permissions(client_core::permissions::Event::Role {
					guild: Id(10),
					role,
				}),
			});
			state.start_call(channel, false).unwrap();
			let active = state.voice.active.as_mut().unwrap();
			active.phase = voice::Phase::Waiting;
			let request = active.request;
			let mut ui = ui::MessagingUi::default();
			ui.screen.context = Some((state.generation, channel, request));
			ui.screen.request = Some(ui::screen::Request::Start(Settings {
				source: screen::SourceId::Display(1),
				width: 1280,
				height: 720,
				fps: 30,
				cursor: true,
				va_scaling: Default::default(),
				audio: false,
				audio_filter: Default::default(),
			}));
			let call = Call {
				generation: state.generation,
				channel,
				request,
				user: Id(1),
				peer: (channel == Id(22)).then_some(Id(2)),
				stage: false,
				session: "synthetic-session",
				identity: Identity::generate(),
			};
			let mut screen = Screen::default();
			stage_preview(&mut screen, &mut ui);
			let settings = ui.screen.staging.unwrap();
			// A stale confirmation must not request signaling for a different source.
			ui.screen.request = Some(ui::screen::Request::Start(Settings {
				source: screen::SourceId::Display(2),
				..settings
			}));
			assert!(
				screen
					.poll(&runtime, &state, &mut ui, &ctx, Some(call.clone()))
					.is_none()
			);
			assert!(screen.pending.is_none());
			ui.screen.request = Some(ui::screen::Request::Start(settings));
			stage_preview(&mut screen, &mut ui);
			assert!(matches!(
				screen.poll(&runtime, &state, &mut ui, &ctx, Some(call)),
				Some(Command::Voice(voice::Command::StartStream { .. }))
			));
			assert!(screen.pending.is_some());
			assert!(screen.live.is_none());

			// A routine Gateway reconnect must not read as a revoked share permission.
			for event in [Event::Disconnected, Event::Resumed] {
				state.apply(client_core::Envelope {
					generation: state.generation,
					event,
				});
				let call = Call {
					generation: state.generation,
					channel,
					request,
					user: Id(1),
					peer: (channel == Id(22)).then_some(Id(2)),
					stage: false,
					session: "synthetic-session",
					identity: Identity::generate(),
				};
				assert!(
					screen
						.poll(&runtime, &state, &mut ui, &ctx, Some(call))
						.is_none()
				);
				assert!(screen.pending.is_some() && screen.closing.is_none());
			}
		}
	}

	fn stage_preview(screen: &mut Screen, ui: &mut ui::MessagingUi) {
		let Some(ui::screen::Request::Start(settings)) = &ui.screen.request else {
			panic!()
		};
		let (worker, video) = Worker::synthetic_preview(*settings);
		ui.screen.staging = Some(*settings);
		screen.preview = Some(Preview {
			context: ui.screen.context.unwrap(),
			worker,
			video,
			shown: true,
		});
	}
	fn pending(context: Context, settings: Settings) -> Pending {
		Pending {
			context,
			settings,
			user: Id(1),
			peer: None,
			stage: false,
			session: Zeroizing::new("synthetic-session".into()),
			identity: Identity::generate(),
			rtc: Some((Id(30), Id(31))),
			server: Some((
				voice::Secret::new("synthetic-token".into()).unwrap(),
				"voice.discord.media:443".into(),
			)),
			started: Instant::now(),
		}
	}

	#[test]
	fn changed_audio_filter_discards_completed_scan_and_requests_refresh() {
		let runtime = tokio::runtime::Builder::new_current_thread()
			.build()
			.unwrap();
		let mut state = test_support::demo_state();
		state.demo = false;
		let mut ui = ui::MessagingUi::default();
		ui.screen.open = true;
		ui.screen.audio_apps.push(screen::AudioApp {
			id: 2,
			name: "Cached app".into(),
		});
		let (send, receive) = mpsc::sync_channel(1);
		send.send(Ok(SourceList {
			sources: Vec::new(),
			audio_apps: Some(Vec::new()),
		}))
		.unwrap();
		let mut ids = [0; screen::MAX_AUDIO_APPS];
		ids[0] = 1;
		let mut desktop = Screen {
			source_scan: Some(SourceScan {
				filter: Some(screen::AudioFilter::Apps(ids)),
				generation: state.generation,
				context: ui.screen.context,
				receive,
			}),
			..Default::default()
		};

		desktop.poll(&runtime, &state, &mut ui, &egui::Context::default(), None);
		assert_eq!(ui.screen.audio_apps[0].id, 2);
		assert!(ui.screen.refresh_requested);
		assert!(desktop.source_scan.is_none());
	}

	#[test]
	fn discovery_failure_warns_only_during_a_share() {
		let mut screen = Screen::default();
		screen.discovery_failed(false, "Synthetic discovery failure");
		assert!(screen.toast.is_none());
		screen.discovery_failed(true, "Synthetic discovery failure");
		assert!(matches!(
			screen.toast,
			Some((ui::design::Level::Warning, ref message)) if message == "Synthetic discovery failure"
		));
	}

	#[test]
	fn startup_failure_and_permission_revocation_request_stream_cleanup() {
		let runtime = tokio::runtime::Builder::new_current_thread()
			.enable_all()
			.build()
			.unwrap();
		let ctx = egui::Context::default();
		let context = Context {
			generation: State::default().generation,
			channel: Id(20),
			request: 7,
			stream_request: 8,
		};
		let mut screen = Screen {
			pending: Some(pending(
				context,
				Settings {
					source: screen::SourceId::Display(1),
					width: 1,
					height: 1,
					fps: 30,
					cursor: true,
					va_scaling: Default::default(),
					audio: false,
					audio_filter: Default::default(),
				},
			)),
			..Screen::default()
		};
		screen.finish_start(&runtime, &ctx);
		assert!(screen.pending.is_none() && screen.closing.is_some());
		assert!(matches!(
			screen.command.take(),
			Some(Command::Voice(voice::Command::StopStream {
				stream_request: 8,
				..
			}))
		));

		let mut state = State::default();
		state.voice.active = Some(voice::Call {
			channel: Id(20),
			guild: Some(Id(10)),
			connected_at: Some(Instant::now()),
			channel_started_at: None,
			server_muted: false,
			server_deafened: false,
			request: 7,
			phase: voice::Phase::Connected,
			muted: false,
			deafened: false,
			participants: vec![],
			error: None,
			reconnecting: None,
			camera: false,
			watching: [None; client_core::voice::MAX_WATCHED_STREAMS],
			suppressed: false,
			request_to_speak: false,
		});
		let mut screen = Screen {
			pending: Some(Pending {
				rtc: None,
				server: None,
				..pending(
					context,
					Settings {
						source: screen::SourceId::Display(1),
						width: 1280,
						height: 720,
						fps: 30,
						cursor: true,
						va_scaling: Default::default(),
						audio: false,
						audio_filter: Default::default(),
					},
				)
			}),
			..Screen::default()
		};
		let mut ui = ui::MessagingUi::default();
		let call = Call {
			generation: state.generation,
			channel: Id(20),
			request: 7,
			user: Id(1),
			peer: None,
			stage: false,
			session: "synthetic-session",
			identity: Identity::generate(),
		};
		assert!(matches!(
			screen.poll(&runtime, &state, &mut ui, &ctx, Some(call)),
			Some(Command::Voice(voice::Command::StopStream {
				stream_request: 8,
				..
			}))
		));
		assert!(ui.screen.busy);
		assert!(ui.screen.status.contains("permission"));

		// Signaling refused that stop: it must go out again after reconnecting, or Discord keeps
		// the stream LIVE and the share button stays stuck.
		let call = || Call {
			generation: state.generation,
			channel: Id(20),
			request: 7,
			user: Id(1),
			peer: None,
			stage: false,
			session: "synthetic-session",
			identity: Identity::generate(),
		};
		let mut refused = Event::Voice(voice::Event::Stream {
			channel: Id(20),
			request: 7,
			stream_request: 8,
			event: screen::Event::Failed(
				"Voice signaling is disconnected; screen-share action was not sent",
			),
		});
		screen.observe(&state, &mut refused);
		assert!(!state.gateway_connected);
		assert!(
			screen
				.poll(&runtime, &state, &mut ui, &ctx, Some(call()))
				.is_none()
		);
		assert!(ui.screen.busy);
		state.gateway_connected = true;
		assert!(matches!(
			screen.poll(&runtime, &state, &mut ui, &ctx, Some(call())),
			Some(Command::Voice(voice::Command::StopStream {
				stream_request: 8,
				..
			}))
		));
		assert!(
			screen
				.poll(&runtime, &state, &mut ui, &ctx, Some(call()))
				.is_none()
		);
	}

	#[test]
	fn stage_screen_share_propagates_stage_flag_without_opening_capture() {
		let runtime = tokio::runtime::Builder::new_current_thread()
			.enable_all()
			.build()
			.unwrap();
		let ctx = egui::Context::default();
		let mut state = test_support::demo_state();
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
		state
			.permissions
			.replace(test_support::permission_snapshot(&state))
			.unwrap();
		let mut role = state.permissions.guilds[&Id(10)].roles.as_ref().unwrap()[0].clone();
		role.bits |= model::permissions::STREAM;
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: Event::Permissions(client_core::permissions::Event::Role {
				guild: Id(10),
				role,
			}),
		});
		state.start_call(Id(38), false).unwrap();
		let active = state.voice.active.as_mut().unwrap();
		active.phase = voice::Phase::Connected;
		active.suppressed = false;
		let request = active.request;
		let mut ui = ui::MessagingUi::default();
		ui.screen.context = Some((state.generation, Id(38), request));
		ui.screen.request = Some(ui::screen::Request::Start(Settings {
			source: screen::SourceId::Display(1),
			width: 1280,
			height: 720,
			fps: 30,
			cursor: true,
			va_scaling: Default::default(),
			audio: false,
			audio_filter: Default::default(),
		}));
		let call = Call {
			generation: state.generation,
			channel: Id(38),
			request,
			user: Id(1),
			peer: None,
			stage: state.is_stage_channel(Id(38)),
			session: "synthetic-session",
			identity: Identity::generate(),
		};
		let mut screen = Screen::default();
		stage_preview(&mut screen, &mut ui);
		assert!(matches!(
			screen.poll(&runtime, &state, &mut ui, &ctx, Some(call)),
			Some(Command::Voice(voice::Command::StartStream { .. }))
		));
		assert!(screen.pending.as_ref().unwrap().stage);
		assert!(screen.live.is_none());
	}
	fn live_screen(
		runtime: &Runtime,
		result: mpsc::Receiver<Result<(), Cow<'static, str>>>,
	) -> (
		Screen,
		State,
		ui::MessagingUi,
		egui::Context,
		Call<'static>,
		Context,
	) {
		let channel = Id(22);
		let mut state = test_support::demo_state();
		state.demo = false;
		let mut role = state.permissions.guilds[&Id(10)].roles.as_ref().unwrap()[0].clone();
		role.bits |= model::permissions::STREAM;
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: Event::Permissions(client_core::permissions::Event::Role {
				guild: Id(10),
				role,
			}),
		});
		state.start_call(channel, false).unwrap();
		let active = state.voice.active.as_mut().unwrap();
		active.phase = voice::Phase::Connected;
		let request = active.request;
		let mut ui = ui::MessagingUi::default();
		ui.screen.context = Some((state.generation, channel, request));
		let call = Call {
			generation: state.generation,
			channel,
			request,
			user: Id(1),
			peer: Some(Id(2)),
			stage: false,
			session: "synthetic-session",
			identity: Identity::generate(),
		};
		let context = Context {
			generation: state.generation,
			channel,
			request,
			stream_request: 9,
		};
		let (_, events) = watch::channel(None);
		let mut task = runtime.spawn(async {});
		runtime.block_on(async { (&mut task).await.unwrap() });
		let live = Live {
			replacement: None,
			source: screen::SourceId::Display(1),
			context,
			worker: Worker::synthetic(result),
			task,
			events,

			task_finished_at: None,
			stop_sent: false,
			audio_warned_generation: 0,
			audio_warned: false,
		};
		(
			Screen {
				live: Some(live),
				..Screen::default()
			},
			state,
			ui,
			egui::Context::default(),
			call,
			context,
		)
	}

	#[test]
	#[cfg(target_os = "linux")]
	fn amd_scaling_survives_stop_before_the_next_poll() {
		let runtime = tokio::runtime::Builder::new_current_thread()
			.build()
			.unwrap();
		let (done, result) = mpsc::sync_channel(1);
		let (mut desktop, state, mut ui, ctx, _, _) = live_screen(&runtime, result);
		let sent = desktop.amd_border_safe.clone();
		desktop.stop();
		// The last frame was queued while shutdown raced the encoder's status update.
		sent.store(true, std::sync::atomic::Ordering::Relaxed);
		done.send(Ok(())).unwrap();
		desktop.poll(&runtime, &state, &mut ui, &ctx, None);
		assert!(ui.screen_share_amd_border_safe);
		assert!(!ui.screen_share_va.force_non_amd);
	}

	#[test]
	fn app_inventory_pauses_the_outgoing_display_before_preview() {
		let runtime = tokio::runtime::Builder::new_current_thread()
			.build()
			.unwrap();
		let (_done, result) = mpsc::sync_channel(1);
		let (mut desktop, _, _, _, _, _) = live_screen(&runtime, result);
		let live = desktop.live.as_mut().unwrap();
		live.source = screen::SourceId::Window(1);
		assert!(!live.protect_audio_inventory(true));
		assert!(!live.worker.paused());

		live.source = screen::SourceId::Display(1);
		assert!(live.protect_audio_inventory(false));
		assert!(!live.protect_audio_inventory(true));
		assert!(live.worker.paused());
		assert!(!live.protect_audio_inventory(false));
	}

	#[test]
	fn private_display_preview_pauses_before_presentation_and_stays_paused_on_cancel() {
		let runtime = tokio::runtime::Builder::new_current_thread()
			.build()
			.unwrap();
		let (_done, result) = mpsc::sync_channel(1);
		let (mut desktop, state, mut ui, ctx, call, _) = live_screen(&runtime, result);
		desktop.live.as_mut().unwrap().task = runtime.spawn(std::future::pending());
		let settings = Settings {
			source: screen::SourceId::Display(2),
			width: 1280,
			height: 720,
			fps: 30,
			cursor: true,
			va_scaling: Default::default(),
			audio: false,
			audio_filter: Default::default(),
		};
		ui.screen.open = true;
		ui.screen.staging = Some(settings);
		// A failed encoder probe must leave the display running and allow a retry.
		let (failed, result) = mpsc::sync_channel(1);
		failed.send(Err("Encoder unavailable".into())).unwrap();
		let (_, video) = Worker::synthetic_preview(settings);
		desktop.preview = Some(Preview {
			context: ui.screen.context.unwrap(),
			worker: Worker::synthetic(result),
			video,
			shown: false,
		});
		desktop.poll(&runtime, &state, &mut ui, &ctx, Some(call.clone()));
		assert!(desktop.preview.is_none());
		assert!(!desktop.live.as_ref().unwrap().worker.paused());
		assert!(ui.screen.private_preview.is_none());

		ui.screen.staging = Some(settings);
		let (worker, video) = Worker::synthetic_preview(settings);
		desktop.preview = Some(Preview {
			context: ui.screen.context.unwrap(),
			worker,
			video,
			shown: false,
		});
		ctx.input_mut(|input| input.focused = false);
		desktop.poll(&runtime, &state, &mut ui, &ctx, Some(call.clone()));
		assert!(ui.screen.private_preview.is_none() && !ui.screen.privacy_paused);
		ctx.input_mut(|input| input.focused = true);
		desktop.poll(&runtime, &state, &mut ui, &ctx, Some(call.clone()));
		assert!(ui.screen.private_preview.is_some() && ui.screen.privacy_paused);
		ui.screen.open = false;
		desktop.poll(&runtime, &state, &mut ui, &ctx, Some(call));
		assert!(ui.screen.private_preview.is_none() && ui.screen.privacy_paused);
	}

	#[test]
	fn early_transport_stop_waits_for_delayed_capture_outcome_after_deletion() {
		let runtime = tokio::runtime::Builder::new_current_thread()
			.enable_all()
			.build()
			.unwrap();
		let (done, result) = mpsc::sync_channel(1);
		let (mut desktop, state, mut ui, ctx, call, context) = live_screen(&runtime, result);

		assert!(matches!(
			desktop.poll(&runtime, &state, &mut ui, &ctx, Some(call.clone())),
			Some(Command::Voice(voice::Command::StopStream {
				stream_request,
				..
			})) if stream_request == context.stream_request
		));
		assert!(desktop.live.is_some() && desktop.closing.is_some());
		assert!(
			desktop
				.poll(&runtime, &state, &mut ui, &ctx, Some(call.clone()))
				.is_none()
		);

		let mut deleted = Event::Voice(voice::Event::Stream {
			channel: context.channel,
			request: context.request,
			stream_request: context.stream_request,
			event: screen::Event::Deleted { reason: None },
		});
		desktop.observe(&state, &mut deleted);
		assert!(desktop.live.is_none());
		assert!(desktop.closing.is_none());
		assert!(desktop.retiring_report.is_some());
		assert_eq!(desktop.status, "Screen sharing stopped");
		assert!(
			desktop
				.poll(&runtime, &state, &mut ui, &ctx, Some(call.clone()))
				.is_none()
		);
		assert_eq!(desktop.status, "Screen sharing stopped");
		assert!(!ui.screen.busy && !ui.screen.sharing);
		assert!(ui.screen.restarting);
		assert!(ui.screen.preview.is_none());

		// A new share stays blocked until the retiring worker finishes.
		ui.screen.request = Some(ui::screen::Request::Start(Settings {
			source: screen::SourceId::Display(1),
			width: 1280,
			height: 720,
			fps: 30,
			cursor: true,
			va_scaling: Default::default(),
			audio: false,
			audio_filter: Default::default(),
		}));
		assert!(
			desktop
				.poll(&runtime, &state, &mut ui, &ctx, Some(call.clone()))
				.is_none()
		);
		assert!(desktop.pending.is_none() && desktop.retiring.is_some());
		assert!(desktop.status.contains("still closing"));

		done.send(Err(Cow::Borrowed("Synthetic capture failure")))
			.unwrap();
		assert!(
			desktop
				.poll(&runtime, &state, &mut ui, &ctx, Some(call))
				.is_none()
		);
		assert!(desktop.retiring.is_none());
		assert!(desktop.retiring_report.is_none());
		assert!(!ui.screen.restarting);
		assert_eq!(desktop.status, "Synthetic capture failure");
	}

	#[test]
	fn early_stop_failure_is_retried_after_reconnect() {
		let runtime = tokio::runtime::Builder::new_current_thread()
			.enable_all()
			.build()
			.unwrap();
		let (_done, result) = mpsc::sync_channel(1);
		let (mut desktop, mut state, mut ui, ctx, call, context) = live_screen(&runtime, result);

		assert!(matches!(
			desktop.poll(&runtime, &state, &mut ui, &ctx, Some(call.clone())),
			Some(Command::Voice(voice::Command::StopStream {
				stream_request,
				..
			})) if stream_request == context.stream_request
		));
		state.gateway_connected = false;
		let mut failed = Event::Voice(voice::Event::Stream {
			channel: context.channel,
			request: context.request,
			stream_request: context.stream_request,
			event: screen::Event::Failed(
				"Voice signaling is disconnected; screen-share action was not sent",
			),
		});
		desktop.observe(&state, &mut failed);
		assert!(
			desktop
				.closing
				.as_ref()
				.is_some_and(|closing| closing.unsent)
		);
		assert!(
			desktop
				.poll(&runtime, &state, &mut ui, &ctx, Some(call.clone()))
				.is_none()
		);
		state.gateway_connected = true;
		assert!(matches!(
			desktop.poll(&runtime, &state, &mut ui, &ctx, Some(call)),
			Some(Command::Voice(voice::Command::StopStream {
				stream_request,
				..
			})) if stream_request == context.stream_request
		));
		assert!(
			desktop
				.closing
				.as_ref()
				.is_some_and(|closing| !closing.unsent)
		);
	}

	#[test]
	fn named_deletion_reason_survives_a_delayed_capture_error() {
		let runtime = tokio::runtime::Builder::new_current_thread()
			.enable_all()
			.build()
			.unwrap();
		for in_time in [true, false] {
			let (done, result) = mpsc::sync_channel(1);
			let (mut desktop, state, mut ui, ctx, call, context) = live_screen(&runtime, result);
			desktop.poll(&runtime, &state, &mut ui, &ctx, Some(call));
			// Discord's deletion arrives a second after the transport ended.
			let finished = Instant::now().checked_sub(Duration::from_secs(1)).unwrap();
			desktop.live.as_mut().unwrap().task_finished_at = Some(finished);
			let mut deleted = Event::Voice(voice::Event::Stream {
				channel: context.channel,
				request: context.request,
				stream_request: context.stream_request,
				event: screen::Event::Deleted {
					reason: Some("Synthetic server reason"),
				},
			});
			desktop.observe(&state, &mut deleted);
			assert!(desktop.finish_retiring(finished).is_none());

			done.send(Err(Cow::Borrowed("Synthetic capture failure")))
				.unwrap();
			let now = if in_time {
				finished + CAPTURE_GRACE - Duration::from_millis(1)
			} else {
				finished + CAPTURE_GRACE
			};
			assert_eq!(
				desktop.finish_retiring(now).as_deref(),
				in_time.then_some("Synthetic capture failure")
			);
			assert!(desktop.retiring.is_none() && desktop.retiring_report.is_none());
			assert_eq!(desktop.status, "Synthetic server reason");
			assert!(matches!(
				desktop.toast,
				Some((ui::design::Level::Info, ref reason)) if reason == "Synthetic server reason"
			));
		}
	}
}
