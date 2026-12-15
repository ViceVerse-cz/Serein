//! Linked-account playback, independent of local game detection or Spotify IPC.
//! The same task publishes the shared listening presence whenever the user is
//! visible, and, while the owner opts in, runs Listen Along following and the
//! account's own transport controls. The Spotify bearer never leaves the API
//! client; this task only forwards actions and fixed notice kinds.
use discord_api::spotify::{
	ControlError, ListenAction, ListenAlong, Playback, follow_retry_delay, should_pause_owned,
};
use discord_protocol::spotify::{Activity, FriendTrack};
use std::{sync::Arc, time::Duration};
use tokio::sync::{mpsc, watch};

/// One playback action picked in the interface. The host drains one per frame into a
/// bounded queue; a full queue drops the newest click rather than blocking the UI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
	ListenAlong { user: model::Id, track: FriendTrack },
	StopListenAlong,
	Play,
	Pause,
	Next,
	Previous,
}

/// Which fixed notice a Spotify action produced. Wording stays in the UI catalogs;
/// no error text or response body crosses into this type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
	Started,
	Stopped,
	PremiumRequired,
	NoActiveDevice,
	Expired,
	RateLimited,
	Unavailable,
	Failed,
}

impl From<ControlError> for Notice {
	fn from(error: ControlError) -> Self {
		match error {
			ControlError::PremiumRequired => Self::PremiumRequired,
			ControlError::NoActiveDevice => Self::NoActiveDevice,
			ControlError::Expired => Self::Expired,
			ControlError::RateLimited => Self::RateLimited,
			ControlError::Unavailable => Self::Unavailable,
			ControlError::Network | ControlError::Protocol => Self::Failed,
		}
	}
}

/// The signed-in account's own playback for its transport row, paused included.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnPlaying {
	pub playing: bool,
	pub title: String,
	pub artist: String,
}

/// Host-visible Spotify state. `notice` carries a sequence so the host toasts each
/// outcome once instead of repeating the latest one every frame. `busy` is set
/// while a control request is in flight so the interface disables its buttons
/// instead of queueing clicks behind a request that takes seconds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
	pub own_playing: Option<OwnPlaying>,
	pub listening_user: Option<model::Id>,
	pub notice: Option<(u64, Notice)>,
	pub busy: bool,
}

/// What the task may do this pass. Polling and presence publishing run whenever
/// the user is visible; the opt-in gates only following and control.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Gate {
	Hidden,
	PollOnly,
	Control,
}

fn gate(visible: bool, enabled: bool) -> Gate {
	if !visible {
		Gate::Hidden
	} else if enabled {
		Gate::Control
	} else {
		Gate::PollOnly
	}
}

/// Minimum spacing between follow plays, so a presence flap that flips the
/// announced track back and forth cannot hammer the player endpoint.
const FOLLOW_PLAY_MIN_INTERVAL: Duration = Duration::from_secs(2);

/// Overall bound for one playback operation (Discord lookup + token + Spotify
/// request), so a click or follow cannot hang the worker indefinitely.
const CONTROL_TIMEOUT: Duration = Duration::from_secs(30);

/// The announced track for `user`'s follow, if the latest friend update names
/// that user. Updates are bound to the active follow target so a stale update
/// for a previous friend can never be applied to the current follow.
fn followed_track(
	friend: &Option<(model::Id, FriendTrack)>,
	user: Option<model::Id>,
) -> Option<FriendTrack> {
	match (friend, user) {
		(Some((id, track)), Some(owner)) if *id == owner => Some(track.clone()),
		_ => None,
	}
}

/// The later of an already-scheduled retry deadline and the follow-play spacing
/// bound: deferring a new track for spacing must never shorten a cooldown-driven
/// retry into a locally-blocked attempt that burns a retry slot.
fn spacing_retry(
	existing: Option<tokio::time::Instant>,
	earliest: tokio::time::Instant,
) -> tokio::time::Instant {
	existing.map_or(earliest, |at| at.max(earliest))
}

fn controls_active(
	enabled: &watch::Receiver<bool>,
	presence: &watch::Receiver<model::OwnPresence>,
) -> bool {
	*enabled.borrow() && presence.borrow().status != model::PresenceStatus::Invisible
}

#[allow(clippy::too_many_arguments)]
pub async fn run(
	api: Arc<discord_api::DiscordApi>,
	user: model::Id,
	mut presence: watch::Receiver<model::OwnPresence>,
	activity: watch::Sender<Option<Activity>>,
	mut enabled: watch::Receiver<bool>,
	mut commands: mpsc::Receiver<Command>,
	mut friend: watch::Receiver<Option<(model::Id, FriendTrack)>>,
	status: watch::Sender<Status>,
	ctx: eframe::egui::Context,
) {
	let Ok(mut playback) = Playback::new() else {
		return;
	};
	let mut listen = ListenAlong::Idle;
	let mut current = Status::default();
	let mut seq = 0_u64;
	let mut retry: Option<tokio::time::Instant> = None;
	let mut retry_attempts = 0_u32;
	let mut poll_at = tokio::time::Instant::now();
	// The device's current track as last polled or commanded here.
	let mut device_sync: Option<String> = None;
	// The last follow track that started successfully. A pending (deferred or
	// retrying) track replaces `listen`'s id before it ever plays, so stops
	// compare against this started track, not the pending one.
	let mut started_sync: Option<String> = None;
	let mut last_follow_play: Option<tokio::time::Instant> = None;
	// A command taken while a poll was in flight, handled at the loop top so
	// the poll could be dropped instead of delaying the click.
	let mut pending_command: Option<Command> = None;
	loop {
		if api.stopped() {
			publish(&activity, None, &ctx);
			return;
		}
		let visible = presence.borrow().status != model::PresenceStatus::Invisible;
		let opt_in = *enabled.borrow();
		match gate(visible, opt_in) {
			Gate::Hidden => {
				// Invisible stops polling, drops the bearer and ends any follow, so
				// no Stop button outlives the presence that fed it.
				if listen.sync_id().is_some() {
					listen.force_idle();
					current.listening_user = None;
					// Pause only a track this follow actually started; a pending
					// or failed first play must not pause the user's own playback.
					if let Some(target) = started_sync.clone()
						&& let Err(error) = pause_if_owned(
							&mut playback,
							&api,
							user,
							&mut device_sync,
							&target,
							&status,
							&mut current,
							&ctx,
						)
						.await
					{
						seq += 1;
						current.notice = Some((seq, Notice::from(error)));
					}
				}
				pending_command = None;
				publish(&activity, None, &ctx);
				playback.clear_token();
				current.own_playing = None;
				device_sync = None;
				started_sync = None;
				retry = None;
				retry_attempts = 0;
				publish_status(&status, &current, &ctx);
				tokio::select! {
					biased;
					changed = presence.changed() => {
						if changed.is_err() { publish(&activity, None, &ctx); return; }
					}
					changed = enabled.changed() => {
						if changed.is_err() { return; }
					}
					command = commands.recv() => {
						if command.is_none() { return; }
					}
				}
				continue;
			}
			Gate::PollOnly => {
				// Turning the opt-in off abandons a follow it started; polling and
				// presence publishing continue below, as they did before the opt-in.
				if listen.sync_id().is_some() {
					listen.stop();
					current.listening_user = None;
					retry = None;
					retry_attempts = 0;
					if let Some(target) = started_sync.clone()
						&& let Err(error) = pause_if_owned(
							&mut playback,
							&api,
							user,
							&mut device_sync,
							&target,
							&status,
							&mut current,
							&ctx,
						)
						.await
					{
						seq += 1;
						current.notice = Some((seq, Notice::from(error)));
					}
					started_sync = None;
					publish_status(&status, &current, &ctx);
				}
			}
			Gate::Control => {}
		}
		let control = opt_in;
		if let Some(command) = pending_command.take() {
			if control {
				handle_command(
					&mut playback,
					&api,
					user,
					command,
					&mut listen,
					&mut current,
					&mut seq,
					&mut retry,
					&mut retry_attempts,
					&status,
					&ctx,
					&mut poll_at,
					&mut device_sync,
					&mut started_sync,
					&mut last_follow_play,
					&enabled,
					&presence,
				)
				.await;
			}
			continue;
		}
		// Wake also at the followed announcement's end: no further presence
		// update may arrive to end the follow.
		let mut wake = retry.unwrap_or(poll_at);
		if listen.user().is_some() {
			let pair = friend.borrow().clone();
			if let Some(end) = followed_track(&pair, listen.user()).and_then(|track| track.ends_at)
			{
				let delay = Duration::from_millis(end.saturating_sub(now_ms()));
				wake = wake.min(tokio::time::Instant::now() + delay);
			}
		}
		tokio::select! {
			biased;
			changed = presence.changed() => {
				if changed.is_err() { publish(&activity, None, &ctx); return; }
				continue;
			}
			changed = enabled.changed() => {
				if changed.is_err() { return; }
				continue;
			}
			command = commands.recv() => {
				let Some(command) = command else { return; };
				if control {
					handle_command(
						&mut playback, &api, user, command, &mut listen, &mut current, &mut seq,
						&mut retry, &mut retry_attempts, &status, &ctx, &mut poll_at,
						&mut device_sync, &mut started_sync, &mut last_follow_play, &enabled,
						&presence,
					).await;
				}
				continue;
			}
			changed = friend.changed() => {
				if changed.is_err() { return; }
				if !control {
					continue;
				}
				let pair = friend.borrow().clone();
				let track = followed_track(&pair, listen.user());
				match listen.on_track(track.as_ref(), now_ms()) {
					Some(action @ ListenAction::Play { .. }) => {
						let now = tokio::time::Instant::now();
						if let Some(played) = last_follow_play
							&& now.duration_since(played) < FOLLOW_PLAY_MIN_INTERVAL
						{
							retry = Some(spacing_retry(retry, played + FOLLOW_PLAY_MIN_INTERVAL));
							continue;
						}
						follow_play(
							&mut playback, &api, user, &action, &mut listen, &mut current,
							&mut seq, &mut retry, &mut retry_attempts, &status, &ctx,
							&mut poll_at, &mut device_sync, &mut started_sync,
							&mut last_follow_play, false, &enabled, &presence,
						).await;
					}
					Some(ListenAction::Pause) => {
						retry = None;
						retry_attempts = 0;
						let pause_failed = match started_sync.clone() {
							Some(target) => {
								pause_if_owned(
									&mut playback, &api, user, &mut device_sync, &target,
									&status, &mut current, &ctx,
								)
								.await
								.is_err()
							}
							None => false,
						};
						started_sync = None;
						current.listening_user = None;
						if pause_failed {
							seq += 1;
							current.notice = Some((seq, Notice::Failed));
						}
						publish_status(&status, &current, &ctx);
						poll_at = tokio::time::Instant::now();
					}
					None => {}
				}
				continue;
			}
			_ = tokio::time::sleep_until(wake) => {
				let now = tokio::time::Instant::now();
				if retry.is_none()
					&& listen.user().is_some()
					&& followed_track(&friend.borrow().clone(), listen.user())
						.and_then(|track| track.ends_at)
						.is_some_and(|end| end <= now_ms())
				{
					// The announced track ended with no newer update: recheck via
					// the retry path, whose on_track ends the follow.
					retry = Some(now);
					continue;
				}
				if retry.is_some_and(|at| at <= now) {
					retry = None;
					// Still cooling down: reschedule at the deadline instead of
					// spending a retry attempt on a locally-blocked request.
					if let Some(at) = playback.cooldown_until() {
						retry = Some(tokio::time::Instant::from_std(at));
						continue;
					}
					if listen.user().is_some() {
						let pair = friend.borrow().clone();
						let track = followed_track(&pair, listen.user());
						match track.as_ref().and_then(|track| listen.play_for(track, now_ms())) {
							Some(action) => {
								follow_play(
									&mut playback, &api, user, &action, &mut listen, &mut current,
									&mut seq, &mut retry, &mut retry_attempts, &status, &ctx,
									&mut poll_at, &mut device_sync, &mut started_sync,
									&mut last_follow_play, false, &enabled, &presence,
								).await;
							}
							None => {
								match listen.on_track(track.as_ref(), now_ms()) {
									Some(action @ ListenAction::Play { .. }) => {
										follow_play(
											&mut playback, &api, user, &action, &mut listen,
											&mut current, &mut seq, &mut retry, &mut retry_attempts,
											&status, &ctx, &mut poll_at, &mut device_sync,
											&mut started_sync, &mut last_follow_play, false,
											&enabled, &presence,
										).await;
									}
									Some(ListenAction::Pause) => {
										retry_attempts = 0;
										let pause_failed = match started_sync.clone() {
											Some(target) => {
												pause_if_owned(
													&mut playback, &api, user, &mut device_sync,
													&target, &status, &mut current, &ctx,
												)
												.await
												.is_err()
											}
											None => false,
										};
										started_sync = None;
										current.listening_user = None;
										if pause_failed {
											seq += 1;
											current.notice = Some((seq, Notice::Failed));
										}
										publish_status(&status, &current, &ctx);
										poll_at = tokio::time::Instant::now();
									}
									None => {}
								}
							}
						}
					}
					continue;
				}
				// Let the next track arrive before replacing the current activity.
				// A zero timeout at track end used to cancel the poll and clear presence.
				// The poll is cancellable: presence/preference changes and clicks drop
				// it (a click is kept as `pending_command`) instead of waiting out the
				// poll timeout. At most one poll is in flight; dropping the future is
				// safe because a poll only refreshes cached token/account state.
				let deadline = poll_timeout(remaining(&activity));
				let poll = playback.poll_state(&api, user, control);
				tokio::select! {
					biased;
					changed = presence.changed() => {
						if changed.is_err() { publish(&activity, None, &ctx); return; }
						continue;
					}
					changed = enabled.changed() => {
						if changed.is_err() { return; }
						continue;
					}
					command = commands.recv() => {
						let Some(command) = command else { return; };
						pending_command = Some(command);
						continue;
					}
					result = tokio::time::timeout(deadline, poll) => {
						match result {
							Ok(Ok((next, controller))) => {
								device_sync = controller
									.as_ref()
									.and_then(|controller| controller.sync_id.clone())
									.or_else(|| next.as_ref().map(|next| next.sync_id.clone()));
								publish(&activity, next, &ctx);
								current.own_playing = controller.map(|controller| OwnPlaying {
									playing: controller.is_playing,
									title: controller.title,
									artist: controller.artist,
								});
								publish_status(&status, &current, &ctx);
							}
							_ => {
								device_sync = None;
								current.own_playing = None;
								publish(&activity, None, &ctx);
								publish_status(&status, &current, &ctx);
							}
						}
						poll_at = tokio::time::Instant::now()
							+ remaining(&activity).clamp(Duration::from_secs(1), Duration::from_secs(15));
					}
				}
				continue;
			}
		}
	}
}

async fn play(
	playback: &mut Playback,
	api: &discord_api::DiscordApi,
	user: model::Id,
	action: &ListenAction,
) -> Result<(), ControlError> {
	match action {
		ListenAction::Play {
			sync_id,
			position_ms,
		} => playback.play_track(api, user, sync_id, *position_ms).await,
		ListenAction::Pause => playback.pause(api, user).await,
	}
}

/// Handle one playback command taken from the queue (or kept pending while a
/// poll was in flight). Only called while the opt-in is on.
#[allow(clippy::too_many_arguments)]
async fn handle_command(
	playback: &mut Playback,
	api: &discord_api::DiscordApi,
	user: model::Id,
	command: Command,
	listen: &mut ListenAlong,
	current: &mut Status,
	seq: &mut u64,
	retry: &mut Option<tokio::time::Instant>,
	retry_attempts: &mut u32,
	status: &watch::Sender<Status>,
	ctx: &eframe::egui::Context,
	poll_at: &mut tokio::time::Instant,
	device_sync: &mut Option<String>,
	started_sync: &mut Option<String>,
	last_follow_play: &mut Option<tokio::time::Instant>,
	enabled: &watch::Receiver<bool>,
	presence: &watch::Receiver<model::OwnPresence>,
) {
	match command {
		Command::ListenAlong {
			user: friend_user,
			track,
		} => match listen.start(friend_user, &track, now_ms()) {
			Some(action) => {
				current.listening_user = Some(friend_user);
				*retry = None;
				*retry_attempts = 0;
				// Keep any previously started track as the cleanup target until
				// this follow's first play actually succeeds.
				follow_play(
					playback,
					api,
					user,
					&action,
					listen,
					current,
					seq,
					retry,
					retry_attempts,
					status,
					ctx,
					poll_at,
					device_sync,
					started_sync,
					last_follow_play,
					true,
					enabled,
					presence,
				)
				.await;
			}
			None => {
				*seq += 1;
				current.notice = Some((*seq, Notice::Failed));
				publish_status(status, current, ctx);
			}
		},
		Command::StopListenAlong => {
			if listen.stop().is_some() {
				let pause_failed = match started_sync.clone() {
					Some(target) => pause_if_owned(
						playback,
						api,
						user,
						device_sync,
						&target,
						status,
						current,
						ctx,
					)
					.await
					.is_err(),
					None => false,
				};
				*started_sync = None;
				current.listening_user = None;
				*retry = None;
				*retry_attempts = 0;
				*seq += 1;
				current.notice = Some((
					*seq,
					if pause_failed {
						Notice::Failed
					} else {
						Notice::Stopped
					},
				));
				publish_status(status, current, ctx);
				*poll_at = tokio::time::Instant::now();
			}
		}
		Command::Play => {
			set_busy(status, current, ctx, true);
			let result =
				match tokio::time::timeout(CONTROL_TIMEOUT, playback.resume(api, user)).await {
					Ok(result) => result,
					Err(_) => Err(ControlError::Network),
				};
			transport_result(result, status, current, seq, ctx, poll_at);
		}
		Command::Pause => {
			set_busy(status, current, ctx, true);
			let result =
				match tokio::time::timeout(CONTROL_TIMEOUT, playback.pause(api, user)).await {
					Ok(result) => result,
					Err(_) => Err(ControlError::Network),
				};
			transport_result(result, status, current, seq, ctx, poll_at);
		}
		Command::Next => {
			set_busy(status, current, ctx, true);
			let result = match tokio::time::timeout(CONTROL_TIMEOUT, playback.next(api, user)).await
			{
				Ok(result) => result,
				Err(_) => Err(ControlError::Network),
			};
			if result.is_ok() {
				*device_sync = None;
			}
			transport_result(result, status, current, seq, ctx, poll_at);
		}
		Command::Previous => {
			set_busy(status, current, ctx, true);
			let result =
				match tokio::time::timeout(CONTROL_TIMEOUT, playback.previous(api, user)).await {
					Ok(result) => result,
					Err(_) => Err(ControlError::Network),
				};
			if result.is_ok() {
				*device_sync = None;
			}
			transport_result(result, status, current, seq, ctx, poll_at);
		}
	}
}

/// Issue one follow play and fold its outcome into the retry state: a transient
/// failure schedules a bounded, backed-off retry and toasts once per follow, a
/// later failure gives the follow up silently, and a success restarts polling.
/// Only `Play` actions reach here; pauses go through `pause_if_owned`.
#[allow(clippy::too_many_arguments)]
async fn follow_play(
	playback: &mut Playback,
	api: &discord_api::DiscordApi,
	user: model::Id,
	action: &ListenAction,
	listen: &mut ListenAlong,
	current: &mut Status,
	seq: &mut u64,
	retry: &mut Option<tokio::time::Instant>,
	retry_attempts: &mut u32,
	status: &watch::Sender<Status>,
	ctx: &eframe::egui::Context,
	poll_at: &mut tokio::time::Instant,
	device_sync: &mut Option<String>,
	started_sync: &mut Option<String>,
	last_follow_play: &mut Option<tokio::time::Instant>,
	announce_started: bool,
	enabled: &watch::Receiver<bool>,
	presence: &watch::Receiver<model::OwnPresence>,
) {
	set_busy(status, current, ctx, true);
	let result =
		match tokio::time::timeout(CONTROL_TIMEOUT, play(playback, api, user, action)).await {
			Ok(result) => result,
			Err(_) => Err(ControlError::Network),
		};
	// Spacing is measured from completion, so admission delays inside `play`
	// cannot let the next follow play land inside the interval.
	*last_follow_play = Some(tokio::time::Instant::now());
	current.busy = false;
	if !controls_active(enabled, presence) {
		// The opt-in was withdrawn (or the user went Invisible) while the request
		// was in flight: reject the stale completion and undo a play that may
		// have landed, instead of announcing a follow the user just cancelled.
		listen.force_idle();
		current.listening_user = None;
		*retry = None;
		*retry_attempts = 0;
		if let ListenAction::Play { sync_id, .. } = action {
			*started_sync = Some(sync_id.clone());
			let _ = pause_if_owned(
				playback,
				api,
				user,
				device_sync,
				sync_id,
				status,
				current,
				ctx,
			)
			.await;
			*started_sync = None;
		}
		publish_status(status, current, ctx);
		return;
	}
	match result {
		Ok(()) => {
			*retry = None;
			*retry_attempts = 0;
			if let ListenAction::Play { sync_id, .. } = action {
				*device_sync = Some(sync_id.clone());
				*started_sync = Some(sync_id.clone());
			}
			*poll_at = tokio::time::Instant::now();
			if announce_started {
				*seq += 1;
				current.notice = Some((*seq, Notice::Started));
			}
		}
		Err(error) => {
			if *retry_attempts == 0 {
				*seq += 1;
				current.notice = Some((*seq, Notice::from(error)));
			}
			let cooldown = playback.cooldown_until().map_or(Duration::ZERO, |at| {
				at.saturating_duration_since(std::time::Instant::now())
			});
			match follow_retry_delay(error, *retry_attempts, cooldown) {
				Some(delay) => {
					*retry_attempts += 1;
					*retry = Some(tokio::time::Instant::now() + delay);
				}
				None => {
					listen.force_idle();
					current.listening_user = None;
					*retry = None;
					*retry_attempts = 0;
				}
			}
		}
	}
	publish_status(status, current, ctx);
}

/// Refresh the device track with one bounded request, then pause only while it
/// still plays the track this follow started; content the user switched to
/// themselves is left alone. A failed refresh falls back to the last polled track.
#[allow(clippy::too_many_arguments)]
async fn pause_if_owned(
	playback: &mut Playback,
	api: &discord_api::DiscordApi,
	user: model::Id,
	device_sync: &mut Option<String>,
	followed_sync_id: &str,
	status: &watch::Sender<Status>,
	current: &mut Status,
	ctx: &eframe::egui::Context,
) -> Result<(), ControlError> {
	if let Ok(Ok((next, controller))) =
		tokio::time::timeout(CONTROL_TIMEOUT, playback.poll_state(api, user, true)).await
	{
		*device_sync = controller
			.as_ref()
			.and_then(|controller| controller.sync_id.clone())
			.or_else(|| next.as_ref().map(|next| next.sync_id.clone()));
	}
	if !should_pause_owned(device_sync.as_deref(), followed_sync_id) {
		return Ok(());
	}
	set_busy(status, current, ctx, true);
	let result = match tokio::time::timeout(CONTROL_TIMEOUT, playback.pause(api, user)).await {
		Ok(result) => result,
		Err(_) => Err(ControlError::Network),
	};
	set_busy(status, current, ctx, false);
	result
}

fn set_busy(
	status: &watch::Sender<Status>,
	current: &mut Status,
	ctx: &eframe::egui::Context,
	busy: bool,
) {
	current.busy = busy;
	publish_status(status, current, ctx);
}

fn transport_result(
	result: Result<(), ControlError>,
	status: &watch::Sender<Status>,
	current: &mut Status,
	seq: &mut u64,
	ctx: &eframe::egui::Context,
	poll_at: &mut tokio::time::Instant,
) {
	current.busy = false;
	match result {
		Ok(()) => *poll_at = tokio::time::Instant::now(),
		Err(error) => {
			*seq += 1;
			current.notice = Some((*seq, Notice::from(error)));
		}
	}
	publish_status(status, current, ctx);
}

fn publish_status(sender: &watch::Sender<Status>, next: &Status, ctx: &eframe::egui::Context) {
	if sender.send_if_modified(|current| {
		if current == next {
			return false;
		}
		*current = next.clone();
		true
	}) {
		ctx.request_repaint();
	}
}

fn now_ms() -> u64 {
	std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.unwrap_or_default()
		.as_millis()
		.min(u64::MAX as u128) as u64
}

fn remaining(activity: &watch::Sender<Option<Activity>>) -> Duration {
	let now = now_ms();
	activity
		.borrow()
		.as_ref()
		.and_then(|a| a.timestamps.end)
		.map_or(Duration::from_secs(30), |end| {
			Duration::from_millis(end.saturating_sub(now))
		})
}

fn publish(
	sender: &watch::Sender<Option<Activity>>,
	next: Option<Activity>,
	ctx: &eframe::egui::Context,
) {
	if sender.send_if_modified(|current| {
		if *current == next {
			return false;
		}
		*current = next;
		true
	}) {
		ctx.request_repaint();
	}
}

fn poll_timeout(remaining: Duration) -> Duration {
	remaining.clamp(Duration::from_secs(10), Duration::from_secs(30))
}

#[cfg(all(debug_assertions, feature = "demo"))]
pub fn debug_check() {
	for remaining in [
		Duration::ZERO,
		Duration::from_millis(1),
		Duration::from_secs(5),
	] {
		assert_eq!(poll_timeout(remaining), Duration::from_secs(10));
	}
	assert_eq!(
		poll_timeout(Duration::from_secs(90)),
		Duration::from_secs(30)
	);
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn presence_polling_survives_the_opt_in_being_off() {
		// Regression: the opt-in gates following and control, never the polling
		// that publishes the linked Spotify presence.
		assert_eq!(gate(true, false), Gate::PollOnly);
		assert_eq!(gate(true, true), Gate::Control);
		assert_eq!(gate(false, true), Gate::Hidden);
		assert_eq!(gate(false, false), Gate::Hidden);
	}

	#[test]
	fn followed_track_matches_only_the_followed_user() {
		let track = FriendTrack {
			sync_id: "AAAAAAAAAAAAAAAAAAAAAA".into(),
			started_at: None,
			ends_at: None,
		};
		let pair = Some((model::Id(9), track.clone()));
		assert_eq!(followed_track(&pair, Some(model::Id(9))), Some(track));
		assert_eq!(followed_track(&pair, Some(model::Id(7))), None);
		assert_eq!(followed_track(&pair, None), None);
		assert_eq!(followed_track(&None, Some(model::Id(9))), None);
	}

	#[test]
	fn spacing_retry_keeps_the_later_deadline() {
		let now = tokio::time::Instant::now();
		let cooldown = now + Duration::from_secs(60);
		let spacing = now + Duration::from_secs(2);
		// A cooldown-driven retry must not be shortened by the spacing bound.
		assert_eq!(spacing_retry(Some(cooldown), spacing), cooldown);
		assert_eq!(spacing_retry(None, spacing), spacing);
		assert_eq!(spacing_retry(Some(spacing), cooldown), cooldown);
	}
}
