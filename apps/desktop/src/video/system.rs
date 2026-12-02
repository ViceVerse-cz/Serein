//! Lane choice on macOS and the system lane itself: `AVPlayer` owns the clock, the
//! decoders and the audio output; its loop carries commands to it and its pictures and
//! state to the ui.
use super::Session;
use crate::gpu_video::{Frame, Wake};
use platform::video::{
	Lane, Route,
	avplayer::{Player, Status},
	probe::{Container, Probe},
};
use std::{
	io::SeekFrom,
	sync::atomic::Ordering,
	time::{Duration, Instant},
};
use ui::VideoState;

/// Pictures are asked for this long before they are due: the renderer shows them at its
/// next refresh.
const PICTURE_LEAD: f64 = 0.01;
/// A scrub seek is followed by an exact one once no newer seek arrived for this long.
const SEEK_SETTLE: Duration = Duration::from_millis(150);
/// How long after a seek finished its picture is still waited for: one that has not come
/// by then is the picture already shown.
const SEEK_GRACE: Duration = Duration::from_millis(100);
/// Longest sleep while playing; commands unpark the worker sooner.
const IDLE_WAIT: f64 = 0.05;
/// How soon to look again for a picture that was due and has not arrived, for the first
/// [`RETRIES`] looks; after those the wait is half a picture interval.
const RETRY_WAIT: f64 = 0.002;
const RETRIES: u32 = 4;
/// The player's state is read on the main thread this often, and right after a command.
const STATUS_INTERVAL: Duration = Duration::from_millis(100);
/// Playing this long without a single picture means the video track does not decode.
const PICTURE_TIMEOUT: Duration = Duration::from_secs(1);

/// Probes the attachment and plays it on the lane the route names, which `lane` is set
/// to: the system player, or the owned lane's decoder in the shared player loop. An error
/// that [`platform::video::recoverable`] accepts is the caller's cue to reopen the
/// attachment on the other lane: the owned lane after the system player, and, when
/// `system_next` is set, the system player after the owned lane.
pub(super) fn play(
	mut source: Box<dyn platform::video::ReadSeek>,
	session: &Session,
	wake: &Wake,
	lane: &mut Lane,
	system_next: &mut bool,
) -> Result<(), &'static str> {
	let (probe, route) = platform::video::plan(source.as_mut())?;
	match route {
		Route::Unsupported(reason) => Err(reason),
		Route::Owned => {
			// The system player only takes MPEG-4 and QuickTime files.
			*system_next = matches!(probe.container, Container::Mp4 | Container::QuickTime);
			super::play_decoded(platform::video::open_owned(source)?, session, wake)
		}
		Route::System => {
			*lane = Lane::System;
			play_system(source, &probe, session, wake)
		}
	}
}

/// Plays on the system player an attachment the owned lane was given first and could not
/// play.
pub(super) fn play_after_owned(
	mut source: Box<dyn platform::video::ReadSeek>,
	session: &Session,
	wake: &Wake,
) -> Result<(), &'static str> {
	let (probe, _) = platform::video::plan(source.as_mut())?;
	play_system(source, &probe, session, wake)
}

/// Plays on the system player until the end or cancellation. A file it refuses, one whose
/// video track shows no picture, and a failure during playback are all errors.
fn play_system(
	mut source: Box<dyn platform::video::ReadSeek>,
	probe: &Probe,
	session: &Session,
	wake: &Wake,
) -> Result<(), &'static str> {
	let len = source
		.seek(SeekFrom::End(0))
		.map_err(|_| platform::video::avplayer::SOURCE_FAILED)?;
	let player = Player::open(source, len, probe, &session.cancelled)?;
	let duration = player.duration();
	// The GPU samples the player's own surfaces; without it each picture is copied out.
	let surfaces = crate::gpu_video::installed();
	let interval = match f64::from(player.frame_rate()) {
		rate if rate >= 1.0 => (1.0 / rate).min(IDLE_WAIT),
		_ => 1.0 / 60.0,
	};
	let mut volume = f32::from_bits(session.volume.load(Ordering::Acquire));
	player.set_volume(volume);
	let mut paused = session.paused.load(Ordering::Acquire);
	if !paused {
		player.play();
	}
	// Nothing of this file was shown yet.
	let mut blank = true;
	// The picture for the current position (the first one, or a seek's) has not arrived.
	let mut awaiting = true;
	// A scrub seek's target, refined once seeking settles.
	let mut settle: Option<(f64, Instant)> = None;
	// Since when the last seek has been finished with its picture still awaited.
	let mut seek_done: Option<Instant> = None;
	// Where that scrub seek landed: the time of the first picture after it.
	let mut landed: Option<f64> = None;
	let mut target = 0.0;
	let mut last_progress = Instant::now();
	let mut last_kick = Instant::now();
	// Since when the player has been playing without having shown a picture.
	let mut unseen: Option<Instant> = None;
	let mut status = Status::Loading;
	let mut status_due = Instant::now();
	// Looks for a picture since the last one arrived.
	let mut misses = 0_u32;
	loop {
		if session.cancelled.load(Ordering::Acquire) {
			return Ok(());
		}
		let now = Instant::now();
		let seek = session.seek.swap(u64::MAX, Ordering::AcqRel);
		if seek != u64::MAX {
			target = (seek as f64 / 1000.).min((duration - 0.001).max(0.));
			player.seek(target, false);
			settle = Some((target, now));
			landed = None;
			awaiting = true;
			last_progress = now;
			unseen = None;
			status_due = now;
			if let Ok(mut update) = session.update.lock() {
				update.frame = None;
				update.state = VideoState::Loading;
				update.position = target;
			}
			wake.ui();
		} else if let Some((exact, since)) = settle
			&& now.duration_since(since) >= SEEK_SETTLE
		{
			settle = None;
			// A scrub seek that found no keyframe nearby is already exact: its picture is
			// the one that covers the target. Where it landed is judged by that picture,
			// not by the clock, which has played on since.
			if landed.is_none_or(|pts| !(0.0..interval).contains(&(exact + 0.001 - pts))) {
				player.seek(exact, true);
				status_due = now;
			}
		}
		let wanted = session.paused.load(Ordering::Acquire);
		if wanted != paused {
			paused = wanted;
			if paused {
				player.pause();
			} else {
				player.play();
			}
			last_kick = now;
			status_due = now;
		}
		let wanted = f32::from_bits(session.volume.load(Ordering::Acquire));
		if wanted != volume {
			volume = wanted;
			player.set_volume(volume);
		}
		// Everything else in a pass stays on this thread; only this waits for the main one.
		if now >= status_due {
			status = player.status();
			status_due = now + STATUS_INTERVAL;
			if awaiting {
				// A paused player waiting for a seek's picture is not `Loading` to
				// AVFoundation, but may be just as short of data.
				player.need_data();
			}
		}
		// A seek that has finished without a new picture landed on the one already shown.
		if awaiting && !blank && !player.seeking() {
			if seek_done.is_some_and(|since| now.duration_since(since) > SEEK_GRACE) {
				awaiting = false;
			}
			seek_done.get_or_insert(now);
		} else {
			seek_done = None;
		}
		// A picture decoded before a failure is still shown; the failure ends the next pass.
		let picture = match (player.frame(PICTURE_LEAD)?, status) {
			(None, Status::Failed(error)) => return Err(error),
			(picture, _) => picture,
		};
		// While a seek settles the bar stays where it was put.
		let position = match player.position() {
			Some(position) if settle.is_none() && (!awaiting || picture.is_some()) => position,
			_ => target,
		};
		let mut due = None;
		let frame = match picture {
			Some((pts, asked, surface)) => {
				// The next picture is one interval after this one; `asked` is already
				// `PICTURE_LEAD` ahead of now.
				due = Some(pts + interval - asked);
				if settle.is_some() && landed.is_none() {
					landed = Some(pts);
				}
				misses = 0;
				blank = false;
				awaiting = false;
				Some(if surfaces {
					Frame::Surface(surface)
				} else {
					Frame::Packed(surface.to_picture()?)
				})
			}
			None => None,
		};
		// A seek to the very end may have no picture of its own to wait for.
		let ended = status == Status::Ended
			&& (!awaiting || now.duration_since(last_progress) > Duration::from_millis(500));
		let state = if ended {
			VideoState::Ended
		} else if paused {
			VideoState::Paused
		} else if awaiting || status != Status::Playing {
			VideoState::Loading
		} else {
			VideoState::Playing
		};
		let (mut changed, mut moved) = (false, false);
		let pictured = frame.is_some();
		let mut spent = None;
		if let Ok(mut update) = session.update.lock() {
			spent = update.spent.take();
			changed = update.state != state;
			moved = (update.position * 10.) as u64 != (position * 10.) as u64;
			update.state = state;
			update.position = position;
			update.duration = duration;
			if frame.is_some() {
				update.frame = frame;
			}
		}
		if changed || (moved && session.position_shown.load(Ordering::Acquire)) {
			wake.ui();
		} else if pictured {
			wake.picture();
		}
		// The surface goes back to AVFoundation's pool here, off the ui thread.
		drop(spent);
		if ended {
			return Ok(());
		}
		if blank && status == Status::Playing {
			// Sound without pictures: the video track is one AVFoundation does not decode.
			if now.duration_since(*unseen.get_or_insert(now)) > PICTURE_TIMEOUT {
				return Err(platform::video::UNSUPPORTED);
			}
		} else {
			unseen = None;
		}
		// A paused player still waiting for a seek's picture is not making progress either.
		if state != VideoState::Loading && !awaiting {
			last_progress = now;
		} else if now.duration_since(last_progress) > Duration::from_secs(15) {
			return Err(platform::video::avplayer::TIMED_OUT);
		}
		if paused && !awaiting && settle.is_none() {
			// Resume, seek and stop unpark the worker.
			std::thread::park_timeout(Duration::from_millis(250));
			continue;
		}
		if !paused
			&& status == Status::Paused
			&& now.duration_since(last_kick) > Duration::from_millis(500)
		{
			// Something outside this session paused the player (a media key, an audio
			// route change); the session still says play.
			player.play();
			last_kick = now;
			status_due = now;
		}
		// Sleep until the next picture is due. One that is late is looked for again shortly
		// a few times, then at half the picture interval; a player that is not playing has
		// none coming. Nothing here spins: commands unpark the worker.
		let wait = match due {
			Some(due) => due.clamp(RETRY_WAIT, IDLE_WAIT),
			None if status == Status::Playing || awaiting => {
				misses += 1;
				if misses <= RETRIES {
					RETRY_WAIT
				} else {
					(interval / 2.0).clamp(RETRY_WAIT, IDLE_WAIT)
				}
			}
			None => IDLE_WAIT / 2.0,
		};
		std::thread::park_timeout(Duration::from_secs_f64(wait));
	}
}
