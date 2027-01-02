//! Desktop ownership for one explicitly authorized voice session.
use client_core::{
	Command, Event, State,
	voice::{self, Phase, Secret},
};
use diagnostics::{Category, Level, Value};
use discord_voice::{
	Controls, Status,
	audio::{Audio, Devices},
};
use eframe::egui;
use model::{Id, notification_preferences::Sound};
use std::{
	sync::{Arc, OnceLock, mpsc},
	time::{Duration, Instant},
};
use tokio::{runtime::Runtime, sync::watch, task::JoinHandle};
use zeroize::Zeroizing;

fn permission_mutes_microphone(
	state: &State,
	channel: Id,
	push_to_talk: bool,
	ptt_active: bool,
) -> bool {
	!state.can_speak(channel)
		|| (state.permission(channel, model::permissions::USE_VAD) != Some(true)
			&& !(push_to_talk && ptt_active))
}

/// The microphone transmission gate, shared by the live controls and the local
/// speaking presentation so the ring never claims a transmission the gates forbid.
/// SPEAK is covered here through `permission_mutes_microphone` (`!state.can_speak`),
/// the same check the live path passes to `set_input_enabled`.
fn microphone_muted(state: &State, call: &voice::Call, ui: &ui::MessagingUi) -> bool {
	call.muted
		|| call.stage_listen_only()
		|| permission_mutes_microphone(
			state,
			call.channel,
			ui.voice_push_to_talk,
			ui.voice_ptt_active,
		)
		|| call.server_muted
		|| call.deafened
		|| call.server_deafened
		|| (ui.voice_push_to_talk && !ui.voice_ptt_active)
		|| ui.voice_ptm_active
}

/// Push to Talk is held. While the microphone is otherwise unmuted and still delivering
/// frames, the transport keeps the outgoing speaking notification set, as the official
/// client does in silence.
fn push_to_talk_held(ui: &ui::MessagingUi) -> bool {
	ui.voice_push_to_talk && ui.voice_ptt_active
}

/// Whether an eligible push-to-talk transmission lights the local speaking ring even in
/// silence. `microphone_ready` tracks the live microphone, or `state.demo` for the offline
/// fixture. The call can stay connected while a replacement microphone opens.
fn ptt_lights_local_ring(
	state: &State,
	call: &voice::Call,
	ui: &ui::MessagingUi,
	microphone_ready: bool,
) -> bool {
	ui.voice_push_to_talk
		&& ui.voice_ptt_active
		&& matches!(call.phase, Phase::Connected | Phase::Waiting)
		&& !microphone_muted(state, call, ui)
		&& !ui.voice_microphone_unavailable
		&& microphone_ready
}

fn negotiated_media(confirmed: bool, media_ready: bool) -> bool {
	confirmed && media_ready
}
fn negotiated_phase(confirmed: bool, phase: Phase) -> Phase {
	if !confirmed && matches!(phase, Phase::Waiting | Phase::Connected) {
		Phase::Securing
	} else {
		phase
	}
}
fn device_open_phase(media_ready: bool, waiting_for_peer: bool) -> Phase {
	if media_ready && !waiting_for_peer {
		Phase::OpeningAudio
	} else {
		Phase::Waiting
	}
}
fn media_connected(
	confirmed: bool,
	devices_ready: bool,
	media_ready: bool,
	waiting_for_peer: bool,
) -> bool {
	confirmed && devices_ready && media_ready && !waiting_for_peer
}

/// Whether the account could join `channel` itself, without the exception for a
/// channel Discord placed this session in: a leave-and-rejoin retry must not give
/// up a placement the account cannot re-enter on its own.
fn independently_joinable(state: &State, channel: Id) -> bool {
	state
		.channel(channel)
		.is_some_and(|channel| channel.guild.is_some() && channel.is_guild_voice())
		&& state.permission(
			channel,
			model::permissions::VIEW_CHANNEL | model::permissions::CONNECT,
		) == Some(true)
}

fn end_negotiation(channel: Id, request: u64, established: bool) -> voice::Command {
	if established {
		voice::Command::Leave { channel, request }
	} else {
		voice::Command::AbandonSession { channel, request }
	}
}

const DEVICE_OPEN_TIMEOUT: Duration = Duration::from_secs(20);

fn device_wait(
	deadline: &mut Option<Instant>,
	pending: bool,
	now: Instant,
) -> Result<Option<Duration>, &'static str> {
	if !pending {
		*deadline = None;
		return Ok(None);
	}
	deadline
		.get_or_insert(now + DEVICE_OPEN_TIMEOUT)
		.checked_duration_since(now)
		.filter(|remaining| !remaining.is_zero())
		.map(Some)
		.ok_or(
			"Audio device opening timed out; check device selection and system microphone permission",
		)
}

struct Pending {
	generation: u64,
	channel: Id,
	request: u64,
	ring: bool,
	user: Id,
	peer: Option<Id>,
	guild: Option<Id>,
	session: Option<Secret>,
	negotiation_revision: Option<u64>,
	server: Option<(Secret, String)>,
	started: Instant,
	failed_candidate: bool,
	/// The actionable SOCKS setup failure this candidate waits behind: the call card
	/// shows it while the candidate waits, and the deadline reports it instead of the
	/// generic join text. Cleared whenever new credentials restart the wait.
	failure: Option<&'static str>,
	/// Created by following a channel move: no replacement server may ever be named
	/// for the destination, and its channel kind may arrive after the move.
	followed_move: bool,
	/// For a followed move, whether the abandoned call's local join cue played; it
	/// decides the matching leave cue if replacement credentials never arrive.
	local_join_cued: bool,
}
impl Pending {
	fn confirm_transport(&self, revision: u64) -> Option<Command> {
		(!self.failed_candidate
			&& self.session.is_some()
			&& self.server.is_some()
			&& self.negotiation_revision == Some(revision)
			&& self.started.elapsed() < Duration::from_secs(30))
		.then_some(Command::Voice(voice::Command::ConfirmSession {
			channel: self.channel,
			request: self.request,
			revision,
		}))
	}
	fn accepts_confirmation(&self, channel: Id, request: u64, revision: u64) -> bool {
		self.channel == channel
			&& self.request == request
			&& self.confirm_transport(revision).is_some()
	}
	fn changed(&self, event: &voice::Event) -> bool {
		match event {
			voice::Event::State {
				request: Some(request),
				channel: Some(channel),
				user,
				session: Some(session),
				..
			} => {
				*request == self.request
					&& *channel == self.channel
					&& *user == self.user
					&& self
						.session
						.as_ref()
						.is_some_and(|old| old.expose() != session.expose())
			}
			voice::Event::Server {
				request,
				channel,
				token,
				endpoint,
				..
			} => {
				*request == self.request
					&& *channel == self.channel
					&& self.server.as_ref().is_none_or(|(old, address)| {
						token
							.as_ref()
							.is_none_or(|token| token.expose() != old.expose())
							|| endpoint.as_ref() != Some(address)
					})
			}
			_ => false,
		}
	}
}
enum Notice {
	TransportReady(u64),
	CameraAvailable(bool),
	WaitingForPeer,
	Progress(Phase),
	MediaReady(Option<String>),
	DeviceReady,
	RemoteAudio,
}
struct Live {
	generation: u64,
	channel: Id,
	request: u64,
	user: Id,
	peer: Option<Id>,
	stage: bool,
	/// New outgoing private call: suppress only its local join cue, not remote membership cues.
	new_private_call: bool,
	ring_pending: bool,
	cues: CallCues,
	session: Zeroizing<String>,
	negotiation_revision: u64,
	/// When Discord last moved this session to another channel; its voice server may follow.
	moved: Option<Instant>,
	/// When Discord closed the voice socket, while the gateway may still report a move.
	closed: Option<Instant>,
	/// When Discord named a new voice server before reporting a move: an admin move can
	/// arrive in that order (unverified), so the call waits [`MOVE_GRACE`] for the move.
	server_changed: Option<Instant>,
	// Retained only until Gateway acknowledges the server-accepted local transport candidate.
	negotiation: Option<Pending>,
	media_ready: bool,
	waiting_for_peer: bool,
	identity: Arc<discord_voice::Identity>,
	audio: Audio,
	controls: watch::Sender<Controls>,
	events: mpsc::Receiver<Notice>,
	// Terminal errors must survive a full progress queue; retain the first safe reason.
	failure: Arc<OnceLock<&'static str>>,
	speakers: watch::Receiver<[u64; 64]>,
	latency: watch::Receiver<ui::VoiceLatency>,
	task: JoinHandle<()>,
	devices: Devices,
	device_deadline: Option<Instant>,
	camera_frames: mpsc::SyncSender<discord_voice::camera_video::Frame>,
	camera_negotiated: bool,
	camera_clock: Instant,
	/// Latest decoded camera picture per remote user, replaced (never queued) by the decoder.
	remote_video: Arc<std::sync::Mutex<RemotePictures>>,
	/// Decoded audio of a watched stream, mixed into this call's playback.
	stream_audio: [mpsc::SyncSender<discord_voice::PlaybackFrame>; voice::MAX_WATCHED_STREAMS],
}

#[derive(Default)]
struct CallCues {
	joined: bool,
	/// Whether the local join cue was permitted when this call became ready.
	local_join_cued: bool,
	/// A new outgoing private call has not yet processed its first usable membership snapshot.
	pending_initial_remote: bool,
	peers: Option<[u64; voice::MAX_PARTICIPANTS]>,
	/// Peers announcing Go Live in the last snapshot; the local share cues itself.
	streamers: Option<[u64; voice::MAX_PARTICIPANTS]>,
}
impl CallCues {
	#[cfg(any(test, all(debug_assertions, feature = "demo")))]
	fn poll(
		&mut self,
		ready: bool,
		gateway_connected: bool,
		owner: Id,
		participants: &[voice::Participant],
	) -> Option<Sound> {
		self.poll_with_policy(ready, gateway_connected, owner, participants, false, false)
	}
	fn poll_with_policy(
		&mut self,
		ready: bool,
		gateway_connected: bool,
		owner: Id,
		participants: &[voice::Participant],
		suppress_local_join: bool,
		suppress_membership: bool,
	) -> Option<Sound> {
		let joined = !self.joined && ready;
		self.joined |= ready;
		if !self.joined {
			return None;
		}
		let local_join = joined && !suppress_local_join;
		if joined {
			self.local_join_cued = local_join;
			self.pending_initial_remote = suppress_local_join && !suppress_membership;
		}
		let cue = local_join.then_some(Sound::UserJoin);
		// Someone always comes and goes in a crowd, so a call past the tracked size is quiet.
		if !gateway_connected || participants.len() > voice::MAX_PARTICIPANTS {
			self.peers = None;
			return cue;
		}
		let pending_initial_remote = std::mem::take(&mut self.pending_initial_remote);
		let mut peers = [0; voice::MAX_PARTICIPANTS];
		let mut streamers = [0; voice::MAX_PARTICIPANTS];
		let mut streaming = streamers.iter_mut();
		for (slot, participant) in peers.iter_mut().zip(
			participants
				.iter()
				.filter(|participant| participant.user != owner),
		) {
			*slot = participant.user.0;
			if participant.streaming
				&& let Some(stream) = streaming.next()
			{
				*stream = participant.user.0;
			}
		}
		let previous_streamers = self
			.streamers
			.replace(streamers)
			.unwrap_or([0; voice::MAX_PARTICIPANTS]);
		// Discord ranks a new stream above membership changes made in the same update.
		let stream_cue = self
			.peers
			.is_some_and(|_| {
				streamers
					.iter()
					.any(|user| *user != 0 && !previous_streamers.contains(user))
			})
			.then_some(Sound::ScreenShareOn);
		// ponytail: membership scans are capped at 64 IDs; no per-frame set allocation.
		let previous_peers = self.peers.replace(peers);
		let membership_cue = if suppress_membership {
			None
		} else {
			match previous_peers {
				Some(previous) => {
					if previous
						.iter()
						.any(|user| *user != 0 && !peers.contains(user))
					{
						Some(Sound::UserLeave)
					} else {
						peers
							.iter()
							.any(|user| *user != 0 && !previous.contains(user))
							.then_some(Sound::UserJoin)
					}
				}
				// A peer can answer while devices are still opening; the first usable membership
				// snapshot is then the first baseline. New outgoing calls suppress only the local
				// cue, and the pending announcement survives a gateway outage before that snapshot.
				None if pending_initial_remote && peers.iter().any(|user| *user != 0) => {
					Some(Sound::UserJoin)
				}
				None => None,
			}
		};
		cue.or(stream_cue).or(membership_cue)
	}
}
/// Remote cameras kept as textures at once; matches the transport's source limit.
const MAX_REMOTE_VIDEO: usize = 16;
/// Latest native picture per remote user plus a dirty flag; the UI uploads dirty ones.
type RemotePictures = Vec<(u64, platform::video::Picture, bool)>;
type CameraPicture = Option<(Arc<egui::ColorImage>, bool)>;

/// Replace one user's latest picture in place: a plain copy of the decoder's planes, reusing
/// the previous allocation. Colour conversion happens on the GPU at upload.
fn store_remote_frame(
	pictures: &mut RemotePictures,
	frame: discord_voice::RemoteFrame<'_>,
) -> bool {
	if !frame.picture.is_valid() {
		return false;
	}
	let entry = if let Some(index) = pictures.iter().position(|(user, _, _)| *user == frame.user) {
		&mut pictures[index]
	} else if pictures.len() < MAX_REMOTE_VIDEO {
		pictures.push((frame.user, frame.picture.with_data(Vec::new()), false));
		pictures.last_mut().expect("remote frame inserted")
	} else {
		return false;
	};
	let mut data = std::mem::take(&mut entry.1.data);
	data.clear();
	data.extend_from_slice(frame.picture.data);
	entry.1 = frame.picture.with_data(data);
	entry.2 = true;
	true
}

#[allow(clippy::chunks_exact_to_as_chunks)] // Matches egui's allocation fallback loop.
fn store_camera_frame(picture: &mut CameraPicture, rgb: &[u8]) -> bool {
	let size = [discord_voice::camera::WIDTH, discord_voice::camera::HEIGHT];
	if rgb.len() != size[0] * size[1] * 3 {
		return false;
	}
	let (image, dirty) =
		picture.get_or_insert_with(|| (Arc::new(egui::ColorImage::default()), false));
	if let Some(image) = Arc::get_mut(image)
		&& image.resolution() == size
	{
		for (pixel, rgb) in image.pixels_mut().iter_mut().zip(rgb.chunks_exact(3)) {
			*pixel = egui::Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
		}
	} else {
		*image = Arc::new(egui::ColorImage::from_rgb(size, rgb));
	}
	*dirty = true;
	true
}

struct MicPreview {
	audio: Audio,
	devices: Devices,
	failure: Arc<OnceLock<&'static str>>,
	started: Instant,
}

struct CameraTest {
	camera: discord_voice::camera::Camera,
	device: Option<String>,
	picture: Arc<std::sync::Mutex<CameraPicture>>,
}

/// Waits before each automatic rejoin after joined media dropped, like Discord's client.
/// Once these are spent the call fails and needs an explicit rejoin.
const REJOIN_DELAYS: [Duration; voice::MAX_REJOIN_ATTEMPTS as usize] = [
	Duration::from_secs(1),
	Duration::from_secs(3),
	Duration::from_secs(10),
];
/// A rejoined call must stay connected this long before a new drop starts from attempt one.
const REJOIN_STABLE: Duration = Duration::from_secs(30);
/// How long a rejoin waits for Discord to confirm that this account left the channel.
const REJOIN_DEPARTURE_TIMEOUT: Duration = Duration::from_secs(5);
/// How long after a move Discord may still close the old voice socket or name a new server
/// (unverified; both arrive within moments).
const MOVE_WINDOW: Duration = Duration::from_secs(10);
/// A moved session's old socket can close before the gateway reports the move (unverified
/// order); the close counts as a removal only once this has passed without one.
const MOVE_GRACE: Duration = Duration::from_secs(2);
const SERVER_CHANGED: &str = "Voice server changed; start a new encrypted call";
/// The generic deadline message when a negotiation waits out and no SOCKS setup failure
/// is stored on the candidate.
const JOIN_TIMEOUT_MESSAGE: &str = "Discord did not answer the voice join within 30 seconds; the account may still be in the channel";
/// Shown while a live call has no audio device; the call itself stays connected.
const AUDIO_UNAVAILABLE: &str =
	"Audio devices are unavailable; the call stays connected while they come back";

/// One call-lifecycle line. Every field is a constant or a number, so an attached log needs no
/// redaction; the owner's log level decides whether the line is kept.
fn note(level: Level, label: &'static str, fields: &[(&'static str, Value)]) {
	diagnostics::record_fields(Category::Call, level, label, fields);
}

struct Rejoin {
	generation: u64,
	channel: Id,
	attempt: u8,
	/// When the next attempt sends its join; `None` while that attempt is negotiating.
	at: Option<Instant>,
	/// When the rejoined call connected.
	recovered: Option<Instant>,
	/// The camera was on when media dropped; it comes back with the call.
	camera: bool,
	/// Whether this attempt already asked to leave: a join before the departure is a no-op.
	departed: bool,
	/// Whether Discord confirmed that departure.
	departure_confirmed: bool,
	/// Whether the call's local join cue played, so a failed rejoin mirrors it.
	local_join_cued: bool,
}

#[derive(Default)]
pub struct Voice {
	camera_test: Option<CameraTest>,
	mic_preview: Option<MicPreview>,
	monitor_call: Option<(u64, Id, u64)>,
	monitor_request: Option<(u64, u64, u64)>,
	screen: crate::screen::Screen,
	watches: [crate::watch::Watch; voice::MAX_WATCHED_STREAMS],
	camera: Option<discord_voice::camera::Camera>,
	camera_device: Option<String>,
	camera_generation: u64,
	camera_restart_deadline: Option<Instant>,
	camera_preview: Option<std::sync::Arc<std::sync::Mutex<CameraPicture>>>,
	pending: Option<Pending>,
	live: Option<Live>,
	retiring: Option<mpsc::Receiver<()>>,
	device_scan: Option<mpsc::Receiver<Result<discord_voice::audio::DeviceList, &'static str>>>,
	camera_scan: Option<mpsc::Receiver<Result<discord_voice::camera::DeviceList, &'static str>>>,
	/// Remote camera textures behind `ui.voice_remote_video`, by user.
	remote_textures: Vec<(Id, crate::gpu_video::VideoTexture)>,
	/// Asks the renderer for a frame that only presents a new picture.
	presenter: Option<eframe::PaintOnlyRequester>,
	/// A joined call failed; the next poll plays the leave cue a hangup would.
	leave_cue: bool,
	rejoin: Option<Rejoin>,
	/// Media dropped and a rejoin is scheduled: the main gateway may have died with it, so the
	/// app should confirm that socket before the rejoin depends on it.
	pub gateway_check: bool,
}
impl Voice {
	/// Hands over the renderer's paint-only handle once it exists; `None` keeps full repaints.
	pub fn set_presenter(&mut self, presenter: Option<eframe::PaintOnlyRequester>) {
		if self.presenter.is_none() {
			self.presenter = presenter.clone();
		}
		for watch in &mut self.watches {
			watch.set_presenter(presenter.clone());
		}
	}
	/// A watched stream or a remote camera is on screen: keep the last pass's shapes for
	/// [`Self::paint_only`].
	pub fn shows_video(&self) -> bool {
		self.watches.iter().any(crate::watch::Watch::live) || !self.remote_textures.is_empty()
	}
	/// Shows new stream and camera pictures in the textures the last ui pass drew, without
	/// a ui pass. `false` when the ui has to run instead: a camera with no texture yet, or
	/// a picture of another size.
	pub fn paint_only(&mut self, ctx: &egui::Context) -> bool {
		if !self.watches.iter_mut().all(|watch| watch.paint_only(ctx)) {
			return false;
		}
		let Some(live) = &self.live else {
			return true;
		};
		// The decoder holds the lock only while it copies a picture in; its own wake follows.
		let Ok(mut slot) = live.remote_video.try_lock() else {
			return true;
		};
		let textures = &mut self.remote_textures;
		let fits = slot.iter().all(|(user, picture, dirty)| {
			!*dirty
				|| textures
					.iter()
					.any(|(id, texture)| id.0 == *user && texture.fits_picture(&picture.borrow()))
		});
		if !fits {
			return false;
		}
		for (user, picture, dirty) in slot.iter_mut() {
			if std::mem::take(dirty)
				&& let Some((_, texture)) = textures.iter_mut().find(|(id, _)| id.0 == *user)
			{
				let name = format!("remote-camera-{user}");
				texture.upload(ctx, &name, picture.borrow());
			}
		}
		true
	}
	pub fn stop(&mut self) {
		self.camera_test = None;
		self.mic_preview = None;
		// Logout stops polling; the next poll (or `MessagingUi::clear`) drops the borrowed
		// ids before a frame paints, and disposal waits for the current frame.
		self.remote_textures.clear();
		self.screen.stop();
		for watch in &mut self.watches {
			watch.stop();
		}
		self.pending = None;
		self.stop_camera();
		if let Some(live) = self.live.take() {
			live.audio.set_ready(false);
			live.task.abort();
			self.retiring = Some(live.audio.shutdown());
		}
	}
	/// Hang up this device's call. A call it had joined plays the leave cue on the next poll,
	/// mirroring its local join cue; a call still connecting ends silently.
	pub fn hang_up(&mut self, state: &State) {
		self.leave_cue |= self.live.as_ref().is_some_and(|live| {
			live.cues.joined && live.cues.local_join_cued && live.generation == state.generation
		});
		self.stop();
	}
	pub fn stop_camera(&mut self) {
		self.camera_restart_deadline = None;
		if let Some(camera) = &self.camera {
			camera.stop();
		}
		self.camera_preview = None;
		if let Some(live) = &self.live {
			live.controls.send_if_modified(|controls| {
				let changed = controls.camera != 0;
				controls.camera = 0;
				changed
			});
		}
	}
	fn reap(&mut self) {
		if self.camera_preview.is_none()
			&& self.camera.as_ref().is_some_and(|camera| camera.stopped())
		{
			self.camera = None;
		}
		if self
			.retiring
			.as_ref()
			.is_some_and(|done| !matches!(done.try_recv(), Err(mpsc::TryRecvError::Empty)))
		{
			self.retiring = None;
		}
	}
	pub fn begin(&mut self, state: &State, ring: bool) -> Result<(), &'static str> {
		self.camera_test = None;
		self.mic_preview = None;
		self.reap();
		if self.retiring.is_some() {
			return Err("Previous audio devices are still closing; try again shortly");
		}
		if self.pending.is_some() || self.live.is_some() {
			return Err("A voice call is already active");
		}
		let call = state.voice.active.as_ref().ok_or("No call was requested")?;
		if !state.can_call(call.channel) {
			return Err("Select an existing DM or server voice channel");
		}
		let user = state.user.as_ref().ok_or("Sign in before calling")?.id;
		let channel = state
			.channels
			.iter()
			.find(|c| c.id == call.channel)
			.ok_or("The voice channel is unavailable")?;
		// Only one-to-one DMs pin a peer; group calls use the authenticated voice roster.
		let peer = (channel.guild.is_none() && channel.kind == 1)
			.then(|| channel.recipients.first().map(|u| u.id))
			.flatten();
		if channel.kind == 1 && peer.is_none() {
			return Err("The DM recipient is unavailable");
		}
		self.pending = Some(Pending {
			generation: state.generation,
			channel: call.channel,
			request: call.request,
			user,
			peer,
			guild: channel.guild,
			ring: ring && channel.guild.is_none(),
			session: None,
			negotiation_revision: None,
			server: None,
			started: Instant::now(),
			failed_candidate: false,
			failure: None,
			followed_move: false,
			local_join_cued: false,
		});
		note(
			Level::Info,
			"join requested",
			&[
				(
					"kind",
					if channel.guild.is_some() {
						"guild".into()
					} else if peer.is_some() {
						"dm".into()
					} else {
						"group".into()
					},
				),
				("ring", (ring && channel.guild.is_none()).into()),
			],
		);
		Ok(())
	}
	/// Take negotiation secrets before reducing the UI event. Nothing is persisted.
	pub fn observe(&mut self, state: &mut State, event: &mut Event) -> Option<&'static str> {
		self.screen.observe(state, event);
		for watch in &mut self.watches {
			watch.observe(state, event);
		}
		let Event::Voice(event) = event else {
			return None;
		};
		// A rejoin waits for the departure it asked for: Discord ignores a join for a channel it
		// still has this account in, so the join goes out only once the departure is confirmed.
		if let voice::Event::Departed { channel, request } = event
			&& let Some(rejoin) = self.rejoin.as_mut()
			&& rejoin.generation == state.generation
			&& rejoin.channel == *channel
			&& state
				.voice
				.active
				.as_ref()
				.is_some_and(|call| call.channel == *channel && call.request == *request)
		{
			// The departure counts even when it confirms an earlier attempt whose backoff is
			// still running; the next poll then joins instead of leaving again.
			rejoin.departed = true;
			rejoin.departure_confirmed = true;
			rejoin.at = Some(Instant::now());
		}
		if let voice::Event::Moved {
			from,
			channel,
			request,
		} = event
		{
			let mut restart_for_security_boundary = false;
			if let Some(live) = self.live.as_mut().filter(|live| {
				(live.generation, live.channel, live.request) == (state.generation, *from, *request)
			}) {
				live.channel = *channel;
				live.moved = Some(Instant::now());
				live.server_changed = None;
				if let Some(negotiation) = &mut live.negotiation {
					negotiation.channel = *channel;
				}
				let destination_stage = live.peer.is_none() && state.is_stage_channel(*channel);
				restart_for_security_boundary = live.stage != destination_stage;
			} else if let Some(pending) = self.pending.as_mut().filter(|pending| {
				(pending.generation, pending.channel, pending.request)
					== (state.generation, *from, *request)
			}) {
				// Moved again while media was restarting for the previous move: keep the
				// session, and wait for the voice server Discord names for this channel.
				pending.channel = *channel;
				pending.server = None;
				pending.negotiation_revision = None;
				pending.failed_candidate = false;
				pending.failure = None;
				pending.followed_move = true;
				pending.started = Instant::now();
				// The invalidated candidate owned the card's error: retire it at once, before
				// another event in this batch fails the call and the failed card keeps the
				// stale reason instead of the real one. Failed calls keep their own error.
				if let Some(call) = state.voice.active.as_mut().filter(|call| {
					call.phase != Phase::Failed && (call.channel, call.request) == (*from, *request)
				}) {
					call.error = None;
				}
			}
			if restart_for_security_boundary && !self.follow_move(state) {
				self.stop();
			}
			return None;
		}
		if let voice::Event::TakenOver { channel, request } = event {
			let current = self
				.live
				.as_ref()
				.map(|call| (call.generation, call.channel, call.request))
				.or_else(|| {
					self.pending
						.as_ref()
						.map(|call| (call.generation, call.channel, call.request))
				});
			if current == Some((state.generation, *channel, *request)) {
				// The established local transport was invalidated; stop only local media.
				self.stop();
			}
			return None;
		}
		if let voice::Event::SessionConfirmationFailed {
			channel,
			request,
			revision,
			message,
		} = event
		{
			let pending = self.pending.as_ref().or_else(|| {
				self.live
					.as_ref()
					.and_then(|live| live.negotiation.as_ref())
			});
			let current = pending.is_some_and(|pending| {
				pending.generation == state.generation
					&& pending.accepts_confirmation(*channel, *request, *revision)
					&& state.can_call(*channel)
					&& state.voice.active.as_ref().is_some_and(|call| {
						(call.channel, call.request) == (*channel, *request)
							&& matches!(
								call.phase,
								Phase::Connecting
									| Phase::ConnectingTransport
									| Phase::Discovering
									| Phase::Securing
							)
					})
			});
			// The caller uses fail/end_control; unconfirmed negotiation selects local Abandon.
			return current.then_some(*message);
		}
		if let voice::Event::SessionConfirmed {
			channel,
			request,
			revision,
		} = event
		{
			if let Some(live) = &mut self.live
				&& live.generation == state.generation
				&& live.channel == *channel
				&& live.request == *request
				&& live.negotiation_revision == *revision
				&& state.can_call(live.channel)
				&& state.voice.active.as_ref().is_some_and(|call| {
					call.channel == live.channel
						&& call.request == live.request
						&& call.phase != Phase::Failed
				})
				&& live.negotiation.as_ref().is_some_and(|pending| {
					pending.accepts_confirmation(*channel, *request, *revision)
				}) {
				live.negotiation = None; // Zeroize the extra negotiation credentials now.
				live.audio
					.set_ready(negotiated_media(true, live.media_ready));
			}
			return None;
		}
		// A new candidate during an unconfirmed handshake replaces local negotiation only.
		// Abort and retire the old devices before opening another worker; keep the original deadline.
		let restart = self.live.as_ref().is_some_and(|live| {
			live.generation == state.generation
				&& state.voice.active.as_ref().is_some_and(|call| {
					call.channel == live.channel
						&& call.request == live.request
						&& call.phase != Phase::Failed
				})
				&& live
					.negotiation
					.as_ref()
					.is_some_and(|pending| pending.changed(event))
		});
		if restart {
			let pending = self.live.as_mut().unwrap().negotiation.take();
			self.stop();
			self.pending = pending;
		}
		let mut server_changed = false;
		let mut movable = false;
		if let Some(live) = &self.live {
			match event {
				voice::Event::State {
					request: Some(request),
					user,
					channel: Some(channel),
					session: Some(session),
					..
				} if live.generation == state.generation
					&& *request == live.request
					&& *channel == live.channel
					&& state.user.as_ref().is_some_and(|owner| owner.id == *user) =>
				{
					if session.expose() != live.session.as_str() {
						let (channel, request) = (live.channel, live.request);
						self.stop();
						*event = voice::Event::TakenOver { channel, request };
						return None;
					}
				}
				voice::Event::Server {
					request,
					channel,
					endpoint,
					..
				} if live.generation == state.generation
					&& *request == live.request
					&& *channel == live.channel
					&& live.negotiation.is_none() =>
				{
					server_changed = true;
					// Only a guild session can be moved, and a null endpoint means Discord
					// dropped the old server: that ends the call at once, as before.
					movable = state
						.voice
						.active
						.as_ref()
						.is_some_and(|call| call.guild.is_some())
						&& endpoint
							.as_deref()
							.is_some_and(|value| !value.trim().is_empty());
				}
				_ => {}
			}
		}
		// A move's new voice server is taken below, by the negotiation that follows the move.
		if server_changed && !self.follow_move(state) {
			// No move yet: the move may still follow, and the gateway then names this server
			// again for the new channel. `poll` ends the call once the grace has passed.
			if movable
				&& let Some(live) = self.live.as_mut()
				&& live
					.server_changed
					.get_or_insert_with(Instant::now)
					.elapsed()
					< MOVE_GRACE
			{
				return None;
			}
			return Some(SERVER_CHANGED);
		}
		let pending = self.pending.as_mut()?;
		if pending.generation != state.generation
			|| state.voice.active.as_ref().is_none_or(|c| {
				c.channel != pending.channel
					|| c.request != pending.request
					|| c.phase == Phase::Failed
			}) {
			return None;
		}
		let changed = pending.changed(event);
		if changed {
			// The invalidated candidate owned the card's error: retire it at once, before
			// another event in this batch fails the call and the failed card keeps the
			// stale reason instead of the real one. Failed calls keep their own error.
			pending.failed_candidate = false;
			pending.failure = None;
			if let Some(call) = state.voice.active.as_mut().filter(|call| {
				call.phase != Phase::Failed
					&& (call.channel, call.request) == (pending.channel, pending.request)
			}) {
				call.error = None;
			}
		}
		match event {
			voice::Event::State {
				request: Some(request),
				channel: Some(channel),
				user,
				session,
				negotiation_revision,
				..
			} if *channel == pending.channel
				&& *request == pending.request
				&& *user == pending.user =>
			{
				if let Some(session) = session.take() {
					// Own-user updates may first describe an existing client. Keep the latest
					// candidate until our voice socket authenticates it; never infer actor from order.
					pending.session = Some(session);
					pending.negotiation_revision = *negotiation_revision;
					note(Level::Debug, "session description received", &[]);
				}
			}
			voice::Event::Server {
				request,
				channel,
				token,
				endpoint,
				negotiation_revision,
			} if *request == pending.request && *channel == pending.channel => {
				pending.negotiation_revision = *negotiation_revision;
				let Some(endpoint) = endpoint.take().filter(|value| !value.trim().is_empty())
				else {
					pending.server = None;
					let _ = token.take();
					return None;
				};
				let Some(token) = token.take() else {
					return Some("Discord omitted the voice connection token");
				};
				let has_scheme = endpoint.contains("://");
				let has_slash = endpoint.contains('/');
				let has_query = endpoint.contains('?');
				let discord_media = endpoint.contains(".discord.media");
				let len = endpoint.len();
				pending.server = Some((token, endpoint));
				note(
					Level::Info,
					"voice server received",
					&[
						("len", len.into()),
						("has_scheme", has_scheme.into()),
						("has_slash", has_slash.into()),
						("has_query", has_query.into()),
						("discord_media", discord_media.into()),
					],
				);
			}
			_ => {}
		}
		None
	}
	/// Discord moved this session a moment ago and is replacing its voice server: restart media
	/// for the new channel with the same session. A join would be ignored, and a leave would
	/// drop the account from a channel it may not be able to enter by itself.
	fn follow_move(&mut self, state: &State) -> bool {
		let Some(live) = self.live.as_ref().filter(|live| {
			live.generation == state.generation
				&& live.moved.is_some_and(|at| at.elapsed() < MOVE_WINDOW)
		}) else {
			return false;
		};
		let Ok(session) = Secret::new(live.session.to_string()) else {
			return false;
		};
		let local_join_cued = live.cues.joined && live.cues.local_join_cued;
		let pending = Pending {
			generation: live.generation,
			channel: live.channel,
			request: live.request,
			ring: false,
			user: live.user,
			peer: live.peer,
			guild: state.voice.active.as_ref().and_then(|call| call.guild),
			session: Some(session),
			negotiation_revision: None,
			server: None,
			started: Instant::now(),
			failed_candidate: false,
			failure: None,
			followed_move: true,
			local_join_cued,
		};
		note(Level::Info, "following channel move", &[]);
		self.stop();
		self.pending = Some(pending);
		true
	}
	fn end_control(&self, channel: Id, request: u64) -> Command {
		let established = self.live.as_ref().is_some_and(|live| {
			live.channel == channel && live.request == request && live.negotiation.is_none()
		});
		Command::Voice(end_negotiation(channel, request, established))
	}
	pub fn fail(&mut self, state: &mut State, message: &'static str) -> Option<Command> {
		let call = state.voice.active.as_ref()?;
		let (channel, request) = (call.channel, call.request);
		note(Level::Error, "call failed", &[("reason", message.into())]);
		let command = self.end_control(channel, request);
		self.leave_cue |= self.live.as_ref().is_some_and(|live| {
			live.cues.joined && live.cues.local_join_cued && live.generation == state.generation
		});
		self.stop();
		state.apply_voice(voice::Event::Failed {
			channel,
			request,
			message,
		});
		Some(command)
	}
	/// Media for the active call failed. A call this device had joined rejoins automatically
	/// within the attempt budget; anything else fails as before.
	pub fn fail_or_rejoin(&mut self, state: &mut State, message: &'static str) -> Option<Command> {
		// Discord closes the old voice socket when it moves a session; the server it names next
		// carries the call on.
		if message == discord_voice::DISCONNECTED_BY_DISCORD && self.follow_move(state) {
			return None;
		}
		let call = state.voice.active.as_ref()?;
		let (channel, request, camera) = (call.channel, call.request, call.camera);
		let live_joined = self.live.as_ref().is_some_and(|live| {
			live.cues.joined && live.generation == state.generation && live.channel == channel
		});
		let live_leave_cue = live_joined
			&& self
				.live
				.as_ref()
				.is_some_and(|live| live.cues.local_join_cued);
		let followed_pending = self.pending.as_ref().filter(|pending| {
			pending.followed_move
				&& pending.channel == channel
				&& independently_joinable(state, channel)
		});
		let followed = followed_pending.is_some();
		let followed_cued = followed_pending.is_some_and(|pending| pending.local_join_cued);
		let joined = live_joined || followed;
		let leave_cue = live_leave_cue || followed_cued;
		note(
			Level::Warn,
			"media failure",
			&[("reason", message.into()), ("joined", joined.into())],
		);
		let previous = self
			.rejoin
			.take()
			.filter(|rejoin| rejoin.generation == state.generation && rejoin.channel == channel);
		let attempt = match &previous {
			Some(rejoin) => rejoin.attempt + 1,
			None if joined => 1,
			None => return self.fail(state, message),
		};
		if message == discord_voice::DISCONNECTED_BY_DISCORD
			|| usize::from(attempt) > REJOIN_DELAYS.len()
		{
			self.rejoin = previous;
			self.leave_cue |= leave_cue;
			return self.give_up_rejoin(state, message, true);
		}
		let rejoin_local_join_cued = if live_joined {
			live_leave_cue
		} else {
			previous
				.as_ref()
				.is_some_and(|rejoin| rejoin.local_join_cued)
				|| followed_cued
		};
		self.leave_cue |= leave_cue;
		self.stop();
		self.gateway_check = true;
		note(
			Level::Info,
			"rejoin scheduled",
			&[
				("attempt", attempt.into()),
				(
					"delay_ms",
					(REJOIN_DELAYS[usize::from(attempt) - 1].as_millis() as u64).into(),
				),
			],
		);
		self.rejoin = Some(Rejoin {
			generation: state.generation,
			channel,
			attempt,
			at: Some(Instant::now() + REJOIN_DELAYS[usize::from(attempt) - 1]),
			recovered: None,
			camera: camera || previous.is_some_and(|rejoin| rejoin.camera),
			departed: false,
			departure_confirmed: false,
			local_join_cued: rejoin_local_join_cued,
		});
		// The retired candidate owned the card's error: retire it with the candidate, or
		// exhausting the retries reports the stale reason instead of the join timeout (the
		// Failed event only fills an empty slot). Failed calls keep their own error.
		if let Some(call) = state.voice.active.as_mut().filter(|call| {
			call.phase != Phase::Failed && (call.channel, call.request) == (channel, request)
		}) {
			call.error = None;
		}
		// Discord keeps this account in the channel meanwhile; the next attempt leaves it first.
		state.reconnect_call(request, attempt, message);
		None
	}
	/// Rejoining is over: fail the call and leave the channel Discord still has it in.
	/// `rejoining` covers a joined call or any rejoin attempt, even one that connected.
	fn give_up_rejoin(
		&mut self,
		state: &mut State,
		message: &'static str,
		rejoining: bool,
	) -> Option<Command> {
		let rejoin_local_join_cued = self
			.rejoin
			.as_ref()
			.is_some_and(|rejoin| rejoin.local_join_cued);
		self.rejoin = None;
		note(
			Level::Error,
			"rejoin given up",
			&[("reason", message.into())],
		);
		let (channel, request) = state
			.voice
			.active
			.as_ref()
			.map(|call| (call.channel, call.request))?;
		let command = self.fail(state, message);
		if rejoining {
			// The drop already played its cue; the failed rejoin ends the call audibly too.
			self.leave_cue |= rejoin_local_join_cued;
			Some(Command::Voice(voice::Command::Leave { channel, request }))
		} else {
			command
		}
	}
	/// Drive a pending automatic rejoin; returns its join or a restored camera.
	fn poll_rejoin(
		&mut self,
		state: &mut State,
		ui: &ui::MessagingUi,
		ctx: &egui::Context,
	) -> Option<Command> {
		let rejoin = self.rejoin.as_mut()?;
		let Some(call) = state.voice.active.as_ref().filter(|call| {
			rejoin.generation == state.generation
				&& call.channel == rejoin.channel
				&& call.phase != Phase::Failed
		}) else {
			// Hung up, moved, replaced or signed out: nothing to rejoin.
			self.rejoin = None;
			return None;
		};
		if call.reconnecting.is_none() {
			// Only uninterrupted health renews the budget; a later socket resume restarts it.
			if !matches!(call.phase, Phase::Connected | Phase::Waiting) {
				rejoin.recovered = None;
				return None;
			}
			let recovered = *rejoin.recovered.get_or_insert_with(Instant::now);
			if rejoin.camera && ui.voice_camera_available {
				rejoin.camera = false;
				return state.set_call_camera(true);
			}
			if recovered.elapsed() >= REJOIN_STABLE {
				self.rejoin = None;
			} else {
				ctx.request_repaint_after(REJOIN_STABLE - recovered.elapsed());
			}
			return None;
		}
		let at = rejoin.at?;
		let now = Instant::now();
		if now >= at && !state.gateway_connected {
			// The gateway's reconnect event wakes the next frame.
			return None;
		}
		if now < at || self.retiring.is_some() {
			ctx.request_repaint_after(
				at.saturating_duration_since(now)
					.max(Duration::from_millis(50)),
			);
			return None;
		}
		// A departure this session already observed counts even when its event arrived during the
		// backoff, when no attempt was listening for it: the gateway has forgotten the call and a
		// second leave would send nothing.
		if !rejoin.departure_confirmed
			&& state.voice.departed.is_some_and(|(channel, request)| {
				channel == call.channel && request == call.request
			}) {
			rejoin.departed = true;
			rejoin.departure_confirmed = true;
		}
		// Discord ignores a join for a channel it still has this account in, and no voice
		// credentials ever arrive, so a rejoin leaves first and joins only once the departure is
		// confirmed — the same order the official client uses.
		if !rejoin.departed {
			// A placement Discord moved us into can keep `can_call` true even when we
			// cannot join on our own; never spend that placement on a retry Leave.
			if state
				.channel(call.channel)
				.is_some_and(|channel| channel.guild.is_some())
				&& !independently_joinable(state, call.channel)
				&& state.can_call(call.channel)
			{
				let command = self.fail(
					state,
					"Voice reconnect is no longer allowed in this channel",
				);
				self.rejoin = None;
				return command;
			}

			rejoin.departed = true;
			rejoin.at = Some(now + REJOIN_DEPARTURE_TIMEOUT);
			return Some(Command::Voice(voice::Command::Leave {
				channel: call.channel,
				request: call.request,
			}));
		}
		if !rejoin.departure_confirmed {
			// Silence from the gateway is a failed attempt, not a reason to join blind.
			return self.fail_or_rejoin(
				state,
				"Discord did not confirm leaving the channel before the reconnect",
			);
		}
		rejoin.at = None;
		match state.rejoin_call() {
			Some(command) => {
				note(Level::Info, "rejoin started", &[]);
				Some(command)
			}
			None => self.give_up_rejoin(
				state,
				"Voice reconnect is no longer allowed in this channel",
				true,
			),
		}
	}
	pub fn poll(
		&mut self,
		runtime: &Runtime,
		state: &mut State,
		ui: &mut ui::MessagingUi,
		ctx: &egui::Context,
	) -> Option<Command> {
		self.reap();
		if !state.demo {
			ui.voice_latency = ui::VoiceLatency::default();
		}
		if std::mem::take(&mut self.leave_cue) && ui.notification_options.allows(Sound::UserLeave) {
			ui.notification_preview = Some(Sound::UserLeave);
			ctx.request_repaint();
		}
		if let Some(command) = self.poll_rejoin(state, ui, ctx) {
			return Some(command);
		}
		// A live call keeps its place while the system has no audio device; the audio worker
		// retries on its own and clears this when a device returns. Hanging up clears it too.
		let missing = self
			.live
			.as_ref()
			.is_some_and(|live| live.audio.devices_missing());
		if missing {
			ui.voice_device_status = AUDIO_UNAVAILABLE;
		} else if ui.voice_device_status == AUDIO_UNAVAILABLE {
			ui.voice_device_status = "";
		}
		ui.voice_switch_ready =
			self.pending.is_none() && self.live.is_none() && self.retiring.is_none();
		self.poll_mic_preview(state, ui, ctx);
		self.poll_camera_test(state, ui, ctx);
		ui.voice_speaking.clear();
		ui.voice_microphone_unavailable = false;
		ui.voice_suppression_fell_back = self
			.mic_preview
			.as_ref()
			.is_some_and(|preview| preview.audio.suppression_fell_back());
		self.poll_camera_devices(state.demo, ui, ctx);
		if ui.voice_refresh_devices {
			ui.voice_refresh_devices = false;
			if !state.demo && self.device_scan.is_none() {
				let (send, receive) = mpsc::sync_channel(1);
				let wake = ctx.clone();
				match std::thread::Builder::new()
					.name("audio-devices".into())
					.spawn(move || {
						let _ = send.send(discord_voice::audio::devices());
						wake.request_repaint();
					}) {
					Ok(_) => {
						self.device_scan = Some(receive);
						ui.voice_device_status = ui::VOICE_DEVICES_LOOKING;
					}
					Err(_) => ui.voice_device_status = "Could not start audio device discovery",
				}
			}
		}
		if let Some(scan) = &self.device_scan {
			match scan.try_recv() {
				Ok(Ok(devices)) => {
					ui.voice_inputs = devices.inputs;
					ui.voice_outputs = devices.outputs;
					ui.voice_device_status = ui::VOICE_DEVICES_LOADED;
					self.device_scan = None;
				}
				Ok(Err(error)) => {
					ui.voice_device_status = error;
					self.device_scan = None;
				}
				Err(mpsc::TryRecvError::Disconnected) => {
					ui.voice_device_status = "Audio device discovery stopped";
					self.device_scan = None;
				}
				Err(mpsc::TryRecvError::Empty) => {}
			}
		}
		let expected = state
			.voice
			.active
			.as_ref()
			.filter(|call| call.phase != Phase::Failed)
			.map(|call| (state.generation, call.channel, call.request));
		if expected.is_none() {
			ui.voice_camera_available = false;
			ui.voice_camera_preview = None;
			ui.voice_camera_status = "";
			ui.voice_privacy_code = None;
		}
		// Remote camera textures exist only for live media and are always dropped together
		// with the ids the view borrows, so no tile can draw a freed texture.
		if expected.is_none() || self.live.is_none() {
			ui.voice_privacy_code = None;
			ui.voice_remote_video.clear();
			self.remote_textures.clear();
		}
		let current = self
			.live
			.as_ref()
			.map(|c| (c.generation, c.channel, c.request))
			.or_else(|| {
				self.pending
					.as_ref()
					.map(|c| (c.generation, c.channel, c.request))
			});
		if current.is_some() && current != expected {
			// Leaving a call this account had joined mirrors its local join cue.
			if self.live.as_ref().is_some_and(|live| {
				live.cues.joined && live.cues.local_join_cued && live.generation == state.generation
			}) && ui.notification_options.allows(Sound::UserLeave)
			{
				ui.notification_preview = Some(Sound::UserLeave);
				ctx.request_repaint();
			}
			let command = current.map(|(_, channel, request)| self.end_control(channel, request));
			self.stop();
			ui.voice_privacy_code = None;
			ui.voice_remote_video.clear();
			self.remote_textures.clear();
			// Permission/removal failures must leave the service too; never target a new account.
			return current
				.filter(|(generation, _, _)| *generation == state.generation)
				.and(command);
		}
		// A rejoin hears back over the main gateway, so an outage there loses Discord's answer.
		// Ask again once the gateway is back instead of spending an attempt on the outage.
		if !state.gateway_connected
			&& self.pending.is_some()
			&& let Some(rejoin) = self.rejoin.as_mut()
			&& rejoin.at.is_none()
		{
			rejoin.at = Some(Instant::now());
			self.pending = None;
			return None;
		}
		if let Some(pending) = self.pending.as_ref().or_else(|| {
			self.live
				.as_ref()
				.and_then(|live| live.negotiation.as_ref())
		}) {
			let limit = if self
				.pending
				.as_ref()
				.is_some_and(|pending| pending.followed_move)
			{
				MOVE_WINDOW
			} else {
				Duration::from_secs(30)
			};
			if pending.started.elapsed() >= limit {
				// #826: this branch reported a timeout as a permission problem, and the wait that
				// ran out started at the original join, so record both rather than guess.
				note(
					Level::Warn,
					"connection details missing",
					&[
						(
							"wait_ms",
							(pending.started.elapsed().as_millis() as u64).into(),
						),
						("redial", pending.failed_candidate.into()),
					],
				);
				return self.fail_or_rejoin(state, pending.failure.unwrap_or(JOIN_TIMEOUT_MESSAGE));
				return self.fail_or_rejoin(
                    state,
                    if limit == MOVE_WINDOW {
						"Discord did not name a voice server for the moved call; the account may still be in the channel"
					} else {
						"Discord did not answer the voice join within 30 seconds; the account may still be in the channel"
					},
                );
			}
			if self.live.is_none() && pending.followed_move {
				state.apply_voice(voice::Event::Progress {
					channel: pending.channel,
					request: pending.request,
					phase: Phase::ConnectingTransport,
				});
			}
			ctx.request_repaint_after(limit.saturating_sub(pending.started.elapsed()));
		}
		if self.retiring.is_none()
			&& self.pending.as_ref().is_some_and(|p| {
				!p.failed_candidate
					&& p.session.is_some()
					&& p.negotiation_revision.is_some()
					&& p.server.is_some()
					&& (!p.followed_move || state.channel(p.channel).is_some())
			}) {
			let pending = self.pending.take().expect("pending negotiation");
			let waited = pending.started.elapsed().as_millis() as u64;
			match self.start_media(runtime, state, pending, ui, ctx) {
				Ok(()) => note(Level::Info, "media started", &[("wait_ms", waited.into())]),
				// Initial unconfirmed candidates can belong to another device. Only a rejoin
				// owns a previously established call that this device must explicitly leave.
				Err(error) => return self.give_up_rejoin(state, error, self.rejoin.is_some()),
			}
		}
		if self.pending.is_some() && self.retiring.is_some() {
			ctx.request_repaint_after(Duration::from_millis(50));
		}
		let mut failure = None;
		let mut command = None;
		if let Some(live) = &mut self.live {
			let call = state.voice.active.as_ref().expect("matching active call");
			let deafened = call.deafened || call.server_deafened;
			let muted = microphone_muted(state, call, ui);
			live.audio.set_controls(muted, deafened);
			#[cfg(target_os = "linux")]
			live.audio.set_microphone_paused(
				call.muted || call.server_muted || deafened || call.stage_listen_only(),
			);
			live.audio.set_processing(ui.voice_processing.effective());
			live.audio.set_input_enabled(state.can_speak(call.channel));
			live.audio
				.set_gain(ui.voice_gain.input_percent, ui.voice_gain.output_percent);
			let user_volumes = ui.voice_user_volumes();
			let stream_gains = std::array::from_fn(|slot| {
				let user = call.watching[slot]?;
				let request = self.watches[slot].request_for(user)?;
				let gain = ui.stream_gain[slot]
					.filter(|(id, _)| *id == user)
					.map_or(100, |(_, gain)| gain.min(100));
				Some((request, ui.voice_stream_volume().saturating_mul(gain) / 100))
			});
			let output_volume = ui.voice_gain.output_percent;
			let monitor_generation = live.audio.monitor_request().map_or(0, |request| request.0);
			let activity_threshold_db = ui
				.voice_processing
				.effective()
				.sensitivity_db
				.unwrap_or(-70);
			let push_to_talk = push_to_talk_held(ui);
			let microphone = ui.voice_microphone_quality;
			let channel_bitrate = state
				.channel(call.channel)
				.and_then(|channel| channel.bitrate);
			live.controls.send_if_modified(|control| {
				if control.muted == muted
					&& control.deafened == deafened
					&& control.user_volumes == user_volumes
					&& control.stream_gains == stream_gains
					&& control.output_volume == output_volume
					&& control.monitor_generation == monitor_generation
					&& control.activity_threshold_db == activity_threshold_db
					&& control.push_to_talk == push_to_talk
					&& control.microphone == microphone
					&& control.channel_bitrate == channel_bitrate
				{
					false
				} else {
					control.muted = muted;
					control.deafened = deafened;
					control.user_volumes = user_volumes;
					control.stream_gains = stream_gains;
					control.output_volume = output_volume;
					control.monitor_generation = monitor_generation;
					control.activity_threshold_db = activity_threshold_db;
					control.push_to_talk = push_to_talk;
					control.microphone = microphone;
					control.channel_bitrate = channel_bitrate;
					true
				}
			});
			if ui.voice_input != live.devices.input || ui.voice_output != live.devices.output {
				let devices = Devices {
					input: ui.voice_input.clone(),
					output: ui.voice_output.clone(),
				};
				ui.voice_preview_requested = false;
				self.monitor_request = None;
				live.audio.set_monitor(false);
				live.audio.set_devices(devices.clone());
				live.devices = devices;
				live.device_deadline = None;
			}
			for _ in 0..8 {
				let Ok(event) = live.events.try_recv() else {
					break;
				};
				match event {
					Notice::CameraAvailable(available) => live.camera_negotiated = available,
					Notice::TransportReady(revision) => {
						command = live
							.negotiation
							.as_ref()
							.and_then(|pending| pending.confirm_transport(revision));
						if command.is_some() {
							note(Level::Info, "voice transport ready", &[]);
						}
					}
					Notice::WaitingForPeer => {
						live.waiting_for_peer = true;
						ui.voice_privacy_code = None;
						live.media_ready = true;
						live.audio.set_ready(negotiated_media(
							live.negotiation.is_none(),
							live.media_ready,
						));
						live.device_deadline = None;
						state.apply_voice(voice::Event::Progress {
							channel: live.channel,
							request: live.request,
							phase: negotiated_phase(live.negotiation.is_none(), Phase::Waiting),
						});
					}
					Notice::Progress(phase) => {
						ui.voice_preview_requested = false;
						self.monitor_request = None;
						live.waiting_for_peer = false;
						live.media_ready = false;
						ui.voice_privacy_code = None;
						live.audio.set_ready(false);
						live.device_deadline = None;
						state.apply_voice(voice::Event::Progress {
							channel: live.channel,
							request: live.request,
							phase,
						});
					}
					Notice::MediaReady(code) => {
						if code.is_none()
							&& !(live.stage
								&& live.peer.is_none()
								&& state.is_stage_channel(live.channel))
						{
							let _ = live
								.failure
								.set("Required DAVE version 1 encryption was not negotiated");
							live.waiting_for_peer = false;
							live.media_ready = false;
							ui.voice_privacy_code = None;
							live.audio.set_ready(false);
							live.device_deadline = None;
							break;
						}
						note(
							Level::Info,
							if code.is_some() {
								"encrypted media ready"
							} else {
								"transport-encrypted media ready"
							},
							&[],
						);
						live.waiting_for_peer = false;
						ui.voice_privacy_code = code;
						live.media_ready = true;
						live.audio.set_ready(negotiated_media(
							live.negotiation.is_none(),
							live.media_ready,
						));
					}
					// Notices wake the UI; only the current device configuration can be ready.
					Notice::DeviceReady | Notice::RemoteAudio => {}
				}
			}
			if live.negotiation.is_none() && live.waiting_for_peer {
				state.apply_voice(voice::Event::Progress {
					channel: live.channel,
					request: live.request,
					phase: Phase::Waiting,
				});
			}
			if live.negotiation.is_none() && live.ring_pending && command.is_none() {
				live.ring_pending = false;
				command = Some(Command::Voice(voice::Command::Ring {
					channel: live.channel,
					request: live.request,
				}));
			}
			failure = live.failure.get().copied();
			let devices_ready = live.audio.is_ready();
			ui.voice_microphone_unavailable = live.audio.microphone_unavailable();
			ui.voice_suppression_fell_back |= live.audio.suppression_fell_back();
			if ui.voice_settings_open() {
				ui.voice_preview_level = Some(live.audio.preview_level_db());
				ctx.request_repaint_after(Duration::from_millis(50));
			}
			if failure.is_none() {
				let pending = live
					.audio
					.gate
					.ready
					.load(std::sync::atomic::Ordering::Acquire)
					&& !devices_ready
					// A call that already had sound keeps its place while its devices come back:
					// the startup deadline must not turn a sleeping headset into a dropped call.
					&& !live.audio.opened_once();
				match device_wait(&mut live.device_deadline, pending, Instant::now()) {
					Ok(Some(remaining)) => {
						state.apply_voice(voice::Event::Progress {
							channel: live.channel,
							request: live.request,
							phase: device_open_phase(live.media_ready, live.waiting_for_peer),
						});
						ctx.request_repaint_after(remaining);
					}
					Ok(None) => {}
					Err(error) => failure = Some(error),
				}
			}
			if failure.is_none()
				&& media_connected(
					live.negotiation.is_none(),
					devices_ready,
					live.media_ready,
					live.waiting_for_peer,
				) {
				state.apply_voice(voice::Event::Progress {
					channel: live.channel,
					request: live.request,
					phase: Phase::Connected,
				});
			}
			if live.audio.is_stopped() && failure.is_none() {
				failure =
					Some("Audio devices stopped; check microphone permission and device selection");
			}
			if live.task.is_finished() && failure.is_none() {
				failure = Some("Voice connection ended; start a new call explicitly");
			}
			// A worker can finish between draining notices and checking its lifecycle.
			failure = live.failure.get().copied().or(failure);
			// A new voice server without a move is a real server change once the grace is over.
			if failure.is_none()
				&& let Some(at) = live.server_changed
			{
				match MOVE_GRACE.checked_sub(at.elapsed()) {
					Some(left) if !left.is_zero() => ctx.request_repaint_after(left),
					_ => failure = Some(SERVER_CHANGED),
				}
			}
			if failure.is_none() {
				ui.voice_latency = *live.latency.borrow();
			}
			if failure.is_none()
				&& !state.demo
				&& state.auth == client_core::auth::AuthState::Authenticated
				&& let Some(call) = &state.voice.active
			{
				// Waiting alone still joins voice, but its audio devices may not be open yet.
				let ready =
					devices_ready && matches!(call.phase, Phase::Connected | Phase::Waiting);
				let stage = state.is_stage_channel(call.channel);
				if let Some(cue) = live.cues.poll_with_policy(
					ready,
					state.gateway_connected,
					live.user,
					&call.participants,
					live.new_private_call || stage,
					stage,
				) && ui.notification_options.allows(cue)
				{
					ui.notification_preview = Some(cue);
					ctx.request_repaint();
				}
			}
			// Uploading is a plane copy into GPU staging, so it runs under the slot lock
			// instead of cloning each picture out first.
			if let Ok(mut slot) = live.remote_video.try_lock() {
				for (user, picture, dirty) in slot.iter_mut() {
					if !std::mem::take(dirty) {
						continue;
					}
					let user = Id(*user);
					let index = match self.remote_textures.iter().position(|(id, _)| *id == user) {
						Some(index) => index,
						None if self.remote_textures.len() < MAX_REMOTE_VIDEO => {
							self.remote_textures.push((user, Default::default()));
							self.remote_textures.len() - 1
						}
						None => continue,
					};
					let name = format!("remote-camera-{}", user.0);
					let Some(texture) =
						self.remote_textures[index]
							.1
							.upload(ctx, &name, picture.borrow())
					else {
						continue;
					};
					match ui.voice_remote_video.iter_mut().find(|(id, _)| *id == user) {
						Some((_, shown)) => *shown = texture,
						None => ui.voice_remote_video.push((user, texture)),
					}
				}
			}
			// Cameras announced off, or participants who left, release their textures.
			let visible: Vec<Id> = state
				.voice
				.active
				.as_ref()
				.map(|call| {
					call.participants
						.iter()
						.filter(|participant| participant.video)
						.map(|participant| participant.user)
						.collect()
				})
				.unwrap_or_default();
			ui.voice_remote_video.retain(|(id, _)| visible.contains(id));
			self.remote_textures.retain(|(id, _)| visible.contains(id));
			if let Ok(mut pictures) = live.remote_video.try_lock() {
				pictures.retain(|(id, _, _)| visible.contains(&Id(*id)));
			}
		}
		if failure.is_none()
			&& let Some(live) = &self.live
			&& let Some(call) = &state.voice.active
			&& matches!(call.phase, Phase::Connected | Phase::Waiting)
			&& !call.deafened
			&& !call.server_deafened
		{
			let controls = *live.controls.borrow();
			// In PTT mode the microphone readiness check below owns the local ring.
			let hide_local_activity = controls.muted || ui.voice_push_to_talk;
			ui.voice_speaking.extend(
				live.speakers
					.borrow()
					.iter()
					.copied()
					.filter(|user| {
						*user != 0
							&& !(hide_local_activity
								&& state.user.as_ref().is_some_and(|own| own.id.0 == *user))
					})
					.map(Id),
			);
		}
		// Holding push-to-talk lights the local ring even in silence, matching the observed
		// official-client behavior. This is presentation only: the outgoing op-5 Microphone
		// speaking flag (documented as "normal transmission of voice audio") is already sent
		// by the transport while a transmission is open and is not touched here. Voice
		// Activity keeps the audio-energy detection above; the release delay already lives in
		// voice_ptt_active, so the ring follows the effective transmission.
		if failure.is_none()
			&& let Some(call) = &state.voice.active
			&& ptt_lights_local_ring(
				state,
				call,
				ui,
				// Playback can continue while the microphone is being replaced.
				match &self.live {
					Some(live) => live.audio.microphone_ready(),
					None => state.demo,
				},
			)
			&& let Some(own) = state.user.as_ref()
			&& !ui.voice_speaking.contains(&own.id)
		{
			ui.voice_speaking.push(own.id);
		}
		// While a server change waits for its move, the old transport may close because of
		// that move, even right after a rejoin; the failure is decided once the wait is over.
		if failure.is_some()
			&& let Some(at) = self.live.as_ref().and_then(|live| live.server_changed)
			&& let Some(left) = MOVE_GRACE.checked_sub(at.elapsed())
			&& !left.is_zero()
		{
			ctx.request_repaint_after(left);
			return None;
		}
		// Discord removed this account mid-rejoin; never wait for or retry a replacement. Once
		// the rejoin has connected, the close may be a move's and gets the move grace below;
		// `fail_or_rejoin` still gives up on it.
		if failure == Some(discord_voice::DISCONNECTED_BY_DISCORD)
			&& self
				.rejoin
				.as_ref()
				.is_some_and(|rejoin| rejoin.recovered.is_none())
		{
			note(Level::Error, "removed by the service", &[]);
			return self.give_up_rejoin(state, discord_voice::DISCONNECTED_BY_DISCORD, true);
		}
		if let Some(reason) = failure
			&& self
				.live
				.as_ref()
				.is_some_and(|live| live.negotiation.is_some())
		{
			note(
				Level::Warn,
				"voice negotiation failed",
				&[("reason", reason.into())],
			);
			let mut pending = self.live.as_mut().unwrap().negotiation.take().unwrap();
			pending.failed_candidate = true;
			let socks_failure = client_core::network_bypass::is_socks_error(reason);
			pending.failure = socks_failure.then_some(reason);
			self.stop();
			// The call card renders the call's own error, not the global status: keep the
			// proxy reason on the card while the candidate waits. A later attempt clears it
			// when its transport reports progress, and the deadline below reports the same
			// reason instead of the generic join text.
			if socks_failure
				&& let Some(call) = state.voice.active.as_mut().filter(|call| {
					(call.channel, call.request) == (pending.channel, pending.request)
				}) {
				call.error = Some(reason);
			}
			self.pending = Some(pending);
			// Only new service credentials can retry. Do not hang up another client's candidate.
			// Any SOCKS5 setup failure keeps its actionable reason on the status instead of
			// the generic waiting text, like a proxy without UDP ASSOCIATE does.
			state.status = if socks_failure {
				reason
			} else {
				"Waiting for current voice connection details"
			};
			ctx.request_repaint_after(Duration::from_millis(50));
			return None;
		}
		if failure == Some(discord_voice::DISCONNECTED_BY_DISCORD)
			&& state
				.voice
				.active
				.as_ref()
				.is_some_and(|call| call.guild.is_some())
			&& let Some(live) = self.live.as_mut()
			// A move that kept its socket long ago says nothing about this close.
			&& live.moved.is_none_or(|at| at.elapsed() >= MOVE_WINDOW)
		{
			let waited = live.closed.get_or_insert_with(Instant::now).elapsed();
			if waited < MOVE_GRACE {
				ctx.request_repaint_after(MOVE_GRACE - waited);
				return None;
			}
		}
		let command = if let Some(error) = failure {
			self.fail_or_rejoin(state, error)
		} else {
			command.or_else(|| self.poll_camera(state, ui, ctx))
		};
		if command.is_some() {
			return command;
		}
		let call = self.live.as_ref().map(|live| crate::screen::Call {
			generation: live.generation,
			channel: live.channel,
			request: live.request,
			user: live.user,
			peer: live.peer,
			stage: live.peer.is_none() && state.is_stage_channel(live.channel),
			session: live.session.as_str(),
			identity: live.identity.clone(),
		});
		let watched = call.clone();
		if let Some(command) = self.screen.poll(runtime, state, ui, ctx, call) {
			return Some(command);
		}
		for (slot, watch) in self.watches.iter_mut().enumerate() {
			let audio = self
				.live
				.as_ref()
				.map(|live| live.stream_audio[slot].clone());
			if let Some(command) =
				watch.poll(runtime, state, ui, ctx, slot, watched.as_ref(), audio)
			{
				// The command lane accepts one operation per pass.
				ctx.request_repaint();
				return Some(command);
			}
		}
		None
	}
	fn poll_mic_preview(&mut self, state: &State, ui: &mut ui::MessagingUi, ctx: &egui::Context) {
		let allowed = !state.demo && ui.voice_available && ui.voice_settings_open();
		let in_call = state.voice.active.is_some()
			|| self.pending.is_some()
			|| self.live.is_some()
			|| self.retiring.is_some();
		let call_key = self.live.as_ref().and_then(|live| {
			let call = state.voice.active.as_ref()?;
			(live.generation == state.generation
				&& live.channel == call.channel
				&& live.request == call.request)
				.then_some((live.generation, live.channel, live.request))
		});
		// A request belongs to the observed call, never to a later call or a new standalone preview.
		if self.monitor_call != call_key || !allowed || (in_call && self.mic_preview.is_some()) {
			self.monitor_request = None;
			ui.voice_preview_requested = false;
			ui.voice_preview_status = "";
		}
		self.monitor_call = call_key;
		ui.voice_call_preview_available = false;
		if in_call {
			self.mic_preview = None;
			let available = allowed
				&& call_key.is_some()
				&& self.live.as_ref().is_some_and(|live| {
					state.voice.active.as_ref().is_some_and(|call| {
						matches!(call.phase, Phase::Connected | Phase::Waiting)
							&& call.reconnecting.is_none()
							&& live.negotiation.is_none()
							&& !microphone_muted(state, call, ui)
							&& live.audio.microphone_ready()
					})
				});
			ui.voice_call_preview_available = available;
			if !available {
				ui.voice_preview_requested = false;
			}
			if let Some(live) = &self.live {
				if !ui.voice_preview_requested {
					live.audio.set_monitor(false);
					self.monitor_request = None;
				} else if let Some(request) = self.monitor_request {
					if live.audio.monitor_request() != Some(request) {
						live.audio.set_monitor(false);
						self.monitor_request = None;
						ui.voice_preview_requested = false;
					}
				} else {
					live.audio.set_monitor(true);
					self.monitor_request = live.audio.monitor_request();
					if self.monitor_request.is_none() {
						live.audio.set_monitor(false);
						ui.voice_preview_requested = false;
					}
				}
			}
			ui.voice_preview_status = if ui.voice_preview_requested {
				"voice-microphone-preview-controls-playing"
			} else {
				""
			};
			return;
		}
		if !ui.voice_preview_requested {
			if self.mic_preview.is_some() {
				ui.voice_preview_status = "";
			}
			self.mic_preview = None;
			ui.voice_preview_level = None;
			return;
		}
		if self.mic_preview.is_none() {
			let failure = Arc::new(OnceLock::new());
			let worker_failure = failure.clone();
			let wake = ctx.clone();
			match Audio::preview(
				Devices {
					input: ui.voice_input.clone(),
					output: ui.voice_output.clone(),
				},
				move |result| {
					if let Err(error) = result {
						let _ = worker_failure.set(error);
					}
					wake.request_repaint();
				},
			) {
				Ok(audio) => {
					self.mic_preview = Some(MicPreview {
						audio,
						devices: Devices {
							input: ui.voice_input.clone(),
							output: ui.voice_output.clone(),
						},
						failure,
						started: Instant::now(),
					})
				}
				Err(error) => {
					ui.voice_preview_status = error;
					ui.voice_preview_requested = false;
					return;
				}
			}
		}
		let preview = self.mic_preview.as_mut().expect("preview started");
		let devices = Devices {
			input: ui.voice_input.clone(),
			output: ui.voice_output.clone(),
		};
		if devices != preview.devices {
			preview.audio.set_devices(devices.clone());
			preview.devices = devices;
			preview.started = Instant::now();
		}
		preview
			.audio
			.set_gain(ui.voice_gain.input_percent, ui.voice_gain.output_percent);
		preview
			.audio
			.set_processing(ui.voice_processing.effective());
		preview.audio.set_ready(true);
		let error = preview.failure.get().copied().or_else(|| {
			if preview.audio.is_stopped() {
				Some("Microphone test stopped; try again.")
			} else if !preview.audio.is_ready() && preview.started.elapsed() >= DEVICE_OPEN_TIMEOUT
			{
				Some(
					"Audio devices did not open; check device selection and microphone permission.",
				)
			} else {
				None
			}
		});
		if let Some(error) = error {
			ui.voice_preview_requested = false;
			ui.voice_preview_level = None;
			ui.voice_preview_status = error;
			self.mic_preview = None;
			return;
		}
		ui.voice_preview_level = Some(preview.audio.preview_level_db());
		ui.voice_preview_status = if preview.audio.microphone_unavailable() {
			"Microphone unavailable; check permission or choose another input. Retrying…"
		} else if preview.audio.is_ready() {
			"Playing your microphone through the selected speakers."
		} else {
			"Opening microphone and speakers…"
		};
		ctx.request_repaint_after(Duration::from_millis(50));
	}

	fn poll_camera_test(&mut self, state: &State, ui: &mut ui::MessagingUi, ctx: &egui::Context) {
		let in_call = state.voice.active.is_some() || self.pending.is_some() || self.live.is_some();
		ui.camera_test_available =
			!state.demo && ui.voice_available && discord_voice::camera::SUPPORTED && !in_call;
		ui.camera_test_blocked = if in_call {
			"voice-camera-preview-blocked"
		} else {
			""
		};
		if !ui.camera_test_available || !ui.voice_settings_open() {
			ui.camera_test_requested = false;
			ui.camera_test_status = "";
		}
		if let Some(preview) = &self.camera_test {
			if preview.device != ui.voice_camera_device
				|| preview.camera.frame_rate() != ui.voice_camera_rate
			{
				ui.camera_test_requested = false;
				ui.camera_test_status = "";
				ui.toasts.push(
					ui::design::Level::Info,
					ui::i18n::translate("voice-camera-settings-changed"),
				);
			} else if let Some(error) = preview.camera.error() {
				ui.camera_test_requested = false;
				ui.camera_test_status = "";
				ui.toasts
					.push(ui::design::Level::Error, ui::i18n::translate_if_key(error));
			}
		}
		if !ui.camera_test_requested {
			self.camera_test = None;
			ui.camera_test_texture = None;
			return;
		}
		if self.camera_test.is_none() {
			let picture = Arc::new(std::sync::Mutex::new(None));
			let frames = picture.clone();
			let wake = ctx.clone();
			// No transport sender is captured: these frames can only reach the settings texture.
			let on_frame = Arc::new(move |frame: discord_voice::camera::Frame| {
				if let Ok(mut slot) = frames.try_lock()
					&& store_camera_frame(&mut slot, &frame.rgb)
				{
					wake.request_repaint();
				}
			});
			let wake = ctx.clone();
			match discord_voice::camera::Camera::start_with_frame_rate(
				ui.voice_camera_device.clone(),
				ui.voice_camera_rate,
				on_frame,
				Arc::new(move || wake.request_repaint()),
			) {
				Ok(camera) => {
					self.camera_test = Some(CameraTest {
						camera,
						device: ui.voice_camera_device.clone(),
						picture,
					});
					ui.camera_test_status = "voice-camera-opening";
				}
				Err(error) => {
					ui.camera_test_requested = false;
					ui.camera_test_status = "";
					ui.toasts.push(ui::design::Level::Error, error);
					return;
				}
			}
		}
		let image = self.camera_test.as_ref().and_then(|preview| {
			let mut slot = preview.picture.try_lock().ok()?;
			let (image, dirty) = slot.as_mut()?;
			std::mem::take(dirty).then(|| image.clone())
		});
		if let Some(image) = image {
			if let Some(texture) = &mut ui.camera_test_texture {
				texture.set(image, egui::TextureOptions::LINEAR);
			} else {
				ui.camera_test_texture =
					Some(ctx.load_texture("settings-camera", image, egui::TextureOptions::LINEAR));
			}
			ui.camera_test_status = "voice-camera-local-preview";
		}
	}

	fn poll_camera_devices(&mut self, demo: bool, ui: &mut ui::MessagingUi, ctx: &egui::Context) {
		if demo {
			ui.voice_refresh_cameras = false;
			ui.voice_camera_devices_loading = false;
			self.camera_scan = None;
			return;
		}
		if std::mem::take(&mut ui.voice_refresh_cameras) && self.camera_scan.is_none() {
			let (send, receive) = mpsc::sync_channel(1);
			let wake = ctx.clone();
			match std::thread::Builder::new()
				.name("camera-devices".into())
				.spawn(move || {
					let result = std::panic::catch_unwind(discord_voice::camera::devices)
						.unwrap_or(Err("voice-camera-discovery-failed"));
					let _ = send.send(result);
					wake.request_repaint();
				}) {
				Ok(_) => {
					self.camera_scan = Some(receive);
					ui.voice_camera_devices_loading = true;
					ui.voice_camera_device_status = "voice-camera-looking";
				}
				Err(_) => ui.voice_camera_device_status = "voice-camera-discovery-start-failed",
			}
		}
		if let Some(scan) = &self.camera_scan {
			match scan.try_recv() {
				Ok(result) => {
					ui.voice_camera_device_status = match result {
						Ok(devices) => {
							ui.voice_cameras = devices;
							if ui.voice_cameras.is_empty() {
								"voice-camera-not-found"
							} else {
								"voice-camera-loaded"
							}
						}
						Err(error) => error,
					};
					self.camera_scan = None;
					ui.voice_camera_devices_loading = false;
				}
				Err(mpsc::TryRecvError::Disconnected) => {
					ui.voice_camera_device_status = "voice-camera-discovery-stopped";
					ui.voice_camera_devices_loading = false;
					self.camera_scan = None;
				}
				Err(mpsc::TryRecvError::Empty) => {}
			}
		}
	}
	fn poll_camera(
		&mut self,
		state: &mut State,
		ui: &mut ui::MessagingUi,
		ctx: &egui::Context,
	) -> Option<Command> {
		let supported = discord_voice::camera::SUPPORTED;
		ui.voice_camera_available = supported
			&& self
				.live
				.as_ref()
				.is_some_and(|live| live.camera_negotiated);
		let requested = state.voice.active.as_ref().is_some_and(|call| call.camera);
		if requested && self.camera.is_some() && self.camera_device != ui.voice_camera_device {
			self.stop_camera();
			ui.voice_camera_preview = None;
			ui.voice_camera_status = "";
			ui.toasts.push(
				ui::design::Level::Info,
				"Camera device changed. Turn on the camera to use the selected device.",
			);
			return state.set_call_camera(false);
		}
		if requested
			&& self.camera_preview.is_some()
			&& self
				.camera
				.as_ref()
				.is_some_and(|camera| camera.frame_rate() != ui.voice_camera_rate)
		{
			self.stop_camera();
			self.camera_restart_deadline = Some(Instant::now() + Duration::from_secs(5));
			ui.voice_camera_preview = None;
			ui.voice_camera_status = "Updating camera frame rate…";
			ctx.request_repaint_after(Duration::from_millis(50));
			return None;
		}
		let preview_allowed = camera_preview_allowed(state);
		let error = self.camera.as_ref().and_then(|camera| camera.error());
		if !requested || !preview_allowed || !ui.voice_camera_available || error.is_some() {
			self.stop_camera();
			ui.voice_camera_preview = None;
			if requested {
				ui.voice_camera_status = "";
				ui.toasts.push(
					ui::design::Level::Error,
					ui::i18n::translate_if_key(
						error.unwrap_or("Camera stopped; reconnect securely before turning it on"),
					),
				);
				return state.set_call_camera(false);
			}
			return None;
		}
		if self.camera_preview.is_none() {
			if self.camera.is_some() {
				if self
					.camera_restart_deadline
					.is_some_and(|deadline| Instant::now() < deadline)
				{
					ctx.request_repaint_after(Duration::from_millis(50));
					return None;
				}
				self.camera_restart_deadline = None;
				ui.voice_camera_status = "";
				ui.toasts.push(
					ui::design::Level::Warning,
					"Camera is still closing; try again shortly",
				);
				return state.set_call_camera(false);
			}
			self.camera_restart_deadline = None;
			// An existing preview can survive a Gateway outage, but a new capture must wait.
			let call = state.voice.active.as_ref()?;
			if !state.can_camera(call.channel) {
				return None;
			}
			let live = self.live.as_ref()?;
			self.camera_generation = self.camera_generation.checked_add(1).unwrap_or(1);
			let generation = self.camera_generation;
			let send = live.camera_frames.clone();
			let receive = std::sync::Arc::new(std::sync::Mutex::new(None));
			let preview = receive.clone();
			let start = live.camera_clock;
			let wake = ctx.clone();
			// Numbers every encoded picture, so the transport sees any picture lost on the way.
			let sequence = std::sync::atomic::AtomicU64::new(0);
			let on_frame = std::sync::Arc::new(move |frame: discord_voice::camera::Frame| {
				// Held or dropped pictures carry no H264 but still refresh the local preview.
				let data = frame.h264;
				if !data.is_empty() {
					let sequence = sequence.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
					if data.len() <= discord_voice::camera_video::MAX_FRAME_BYTES {
						let _ = send.try_send(discord_voice::camera_video::Frame {
							generation,
							sequence,
							keyframe: frame.keyframe,
							timestamp: (start.elapsed().as_micros() * 90 / 1000) as u32,
							data,
						});
					}
				}
				if let Ok(mut slot) = preview.try_lock()
					&& store_camera_frame(&mut slot, &frame.rgb)
				{
					wake.request_repaint();
				}
			});
			let wake = ctx.clone();
			match discord_voice::camera::Camera::start_with_frame_rate(
				ui.voice_camera_device.clone(),
				ui.voice_camera_rate,
				on_frame,
				std::sync::Arc::new(move || wake.request_repaint()),
			) {
				Ok(camera) => {
					self.camera_device = ui.voice_camera_device.clone();
					self.camera = Some(camera);
					self.camera_preview = Some(receive);
					ui.voice_camera_status = "Opening camera…";
					live.controls.send_modify(|controls| {
						controls.camera_rate = ui.voice_camera_rate;
						controls.camera = generation;
					});
				}
				Err(error) => {
					ui.voice_camera_status = "";
					ui.toasts.push(ui::design::Level::Error, error);
					return state.set_call_camera(false);
				}
			}
		}
		let image = self.camera_preview.as_ref().and_then(|preview| {
			let mut preview = preview.try_lock().ok()?;
			let (image, dirty) = preview.as_mut()?;
			std::mem::take(dirty).then(|| image.clone())
		});
		if let Some(image) = image {
			if let Some(texture) = &mut ui.voice_camera_preview {
				texture.set(image, egui::TextureOptions::LINEAR);
			} else {
				ui.voice_camera_preview =
					Some(ctx.load_texture("local-camera", image, egui::TextureOptions::LINEAR));
				let cue = model::notification_preferences::Sound::CameraOn;
				if ui.notification_options.allows(cue) {
					ui.notification_preview = Some(cue);
					ctx.request_repaint();
				}
			}
			// The local tile is the confirmation; no lingering status line.
			ui.voice_camera_status = "";
		}
		None
	}
	fn start_media(
		&mut self,
		runtime: &Runtime,
		state: &State,
		pending: Pending,
		ui: &ui::MessagingUi,
		ctx: &egui::Context,
	) -> Result<(), &'static str> {
		let listen_only = permission_mutes_microphone(
			state,
			pending.channel,
			ui.voice_push_to_talk,
			ui.voice_ptt_active,
		) || ui.voice_ptm_active;
		let input_enabled = state.can_speak(pending.channel);
		let stage = pending.guild.is_some()
			&& pending.peer.is_none()
			&& state.is_stage_channel(pending.channel);
		let (capture_send, capture) = mpsc::sync_channel(8);
		// A few pictures of slack: every predicted picture lost here costs a keyframe.
		let (camera_frames, camera_receive) =
			mpsc::sync_channel(discord_voice::camera_video::MAX_QUEUED_FRAMES);
		let mut receivers = std::array::from_fn(|_| None);
		let stream_audio = std::array::from_fn(|index| {
			let (send, receive) = mpsc::sync_channel(8);
			receivers[index] = Some(receive);
			send
		});
		let (playback, playback_receive) = discord_voice::playback_channel();
		let (send, events) = mpsc::sync_channel(8);
		let failure = Arc::new(OnceLock::new());
		let audio_failure = failure.clone();
		let (speaking, speakers) = watch::channel([0; 64]);
		let (latency_send, latency) = watch::channel(ui::VoiceLatency::default());
		let audio_send = send.clone();
		let wake = ctx.clone();
		let devices = Devices {
			input: ui.voice_input.clone(),
			output: ui.voice_output.clone(),
		};
		let audio = Audio::start(
			devices.clone(),
			capture_send,
			playback_receive,
			move |result| {
				match result {
					Ok(()) => {
						let _ = audio_send.try_send(Notice::DeviceReady);
					}
					Err(error) => {
						let _ = audio_failure.set(error);
					}
				}
				wake.request_repaint();
			},
		)?;
		let (controls, control_receive) = watch::channel(Controls {
			monitor_generation: 0,
			activity_threshold_db: ui
				.voice_processing
				.effective()
				.sensitivity_db
				.unwrap_or(-70),
			muted: listen_only || ui.voice_push_to_talk,
			camera: 0,
			camera_rate: ui.voice_camera_rate,
			deafened: false,
			push_to_talk: push_to_talk_held(ui),
			user_volumes: ui.voice_user_volumes(),
			stream_gains: [None; voice::MAX_WATCHED_STREAMS],
			output_volume: ui.voice_gain.output_percent,
			microphone: ui.voice_microphone_quality,
			// Set from the call's channel on the next control update, before media flows.
			channel_bitrate: None,
		});
		let remote_video: Arc<std::sync::Mutex<RemotePictures>> =
			Arc::new(std::sync::Mutex::new(Vec::new()));
		let pictures = remote_video.clone();
		let picture_wake = crate::gpu_video::Wake::new(ctx, self.presenter.clone());
		let sink: discord_voice::VideoSink = Arc::new(move |frame: discord_voice::RemoteFrame| {
			if pictures
				.lock()
				.is_ok_and(|mut pictures| store_remote_frame(&mut pictures, frame))
			{
				picture_wake.picture();
			}
		});
		audio.set_controls(listen_only || ui.voice_push_to_talk, false);
		#[cfg(target_os = "linux")]
		audio.set_microphone_paused(state.voice.active.as_ref().is_none_or(|call| {
			call.muted
				|| call.server_muted
				|| call.deafened
				|| call.server_deafened
				|| call.stage_listen_only()
		}));
		audio.set_input_enabled(input_enabled);
		audio.set_processing(ui.voice_processing.effective());
		audio.set_gain(ui.voice_gain.input_percent, ui.voice_gain.output_percent);
		let session = Secret::new(
			pending
				.session
				.as_ref()
				.ok_or("Missing voice session")?
				.expose()
				.to_owned(),
		)
		.map_err(|_| "Invalid voice session")?;
		let negotiation_revision = pending
			.negotiation_revision
			.ok_or("Missing voice negotiation revision")?;
		let session_copy = Zeroizing::new(session.expose().to_owned());
		let (token, endpoint) = pending.server.as_ref().ok_or("Missing voice server")?;
		let token = Secret::new(token.expose().to_owned()).map_err(|_| "Invalid voice token")?;
		let endpoint = endpoint.clone();
		let credentials = voice::VoiceConnection {
			channel: pending.channel,
			request: pending.request,
			user: pending.user,
			peer: pending.peer,
			guild: pending.guild,
			stage,
			session,
			token,
			endpoint,
		};
		let identity = discord_voice::Identity::generate();
		let media_identity = identity.clone();
		let transport_failure = failure.clone();
		let status_failure = failure.clone();
		let wake = ctx.clone();
		let task = runtime.spawn(async move {
			let status = send.clone();
			let status_wake = wake.clone();
			let result = discord_voice::run_with_identity(
				credentials,
				capture,
				playback,
				control_receive,
				if discord_voice::camera::SUPPORTED {
					Some(camera_receive)
				} else {
					None
				},
				Some(sink),
				receivers,
				move |event| {
					let notice = match event {
						Status::TransportReady => Notice::TransportReady(negotiation_revision),
						Status::CameraAvailable(available) => Notice::CameraAvailable(available),
						Status::Connecting => Notice::Progress(Phase::ConnectingTransport),
						Status::Discovering => Notice::Progress(Phase::Discovering),
						Status::Securing => Notice::Progress(Phase::Securing),
						Status::WaitingForPeer => Notice::WaitingForPeer,
						Status::Ready { privacy_code } => {
							if !stage && privacy_code.is_none() {
								let _ = status_failure
									.set("Required DAVE version 1 encryption was not negotiated");
								return Err(());
							}
							if privacy_code.as_deref().is_some_and(|code| code.len() > 256) {
								return Err(());
							}
							Notice::MediaReady(privacy_code)
						}
						Status::RemoteAudio => Notice::RemoteAudio,
						Status::Latency(sample) => {
							if let Some(sample) = sample {
								latency_send.send_modify(|latency| latency.push(sample));
							} else {
								latency_send.send_replace(ui::VoiceLatency::default());
							}
							status_wake.request_repaint();
							return Ok(());
						}
						Status::Speaking(users) => {
							speaking.send_replace(*users);
							status_wake.request_repaint();
							return Ok(());
						}
					};
					status.try_send(notice).map_err(|_| ())?;
					status_wake.request_repaint();
					Ok(())
				},
				media_identity,
			)
			.await;
			if let Err(error) = result {
				let _ = transport_failure.set(error);
			}
			wake.request_repaint();
		});
		self.live = Some(Live {
			generation: pending.generation,
			channel: pending.channel,
			request: pending.request,
			user: pending.user,
			peer: pending.peer,
			stage,
			new_private_call: pending.ring,
			session: session_copy,
			negotiation_revision,
			media_ready: false,
			waiting_for_peer: false,
			identity,
			ring_pending: pending.ring,
			cues: CallCues::default(),
			audio,
			controls,
			events,
			failure,
			speakers,
			latency,
			task,
			devices,
			device_deadline: None,
			camera_frames,
			camera_negotiated: false,
			camera_clock: Instant::now(),
			remote_video,
			stream_audio,
			moved: None,
			closed: None,
			server_changed: None,
			negotiation: Some(pending),
		});
		Ok(())
	}
}
impl Drop for Voice {
	fn drop(&mut self) {
		self.stop();
	}
}

// A peer joining/leaving rekeys media without revoking the local camera gesture;
// an in-place Stage transport-only resume re-enters ConnectingTransport without a rejoin.
pub(crate) fn camera_preview_allowed(state: &State) -> bool {
	state.voice.active.as_ref().is_some_and(|call| {
		(matches!(call.phase, Phase::Connected | Phase::Waiting)
			|| (call.connected_at.is_some()
				&& (matches!(call.phase, Phase::Securing | Phase::OpeningAudio)
					|| (call.phase == Phase::ConnectingTransport
						&& call.reconnecting.is_none()
						&& state.is_stage_channel(call.channel)))))
			&& state.has_camera_access(call.channel)
	})
}

/// Device-free check of preview rendering and the guards that prevent automatic capture.
#[cfg(all(debug_assertions, feature = "demo"))]
pub fn debug_mic_preview_check() {
	ui::MessagingUi::debug_call_switch_check(test_support::existing_call_demo_state());
	discord_voice::audio::debug_processing_check();
	let ctx = egui::Context::default();
	ui::design::apply(&ctx);
	let mut state = test_support::demo_state();
	let mut view = ui::MessagingUi::default();
	view.voice_available = true;
	view.preview_settings("voice");
	assert!(view.voice_settings_open());
	for (width, profile) in [
		(480.0, model::voice_settings::InputProfile::VoiceIsolation),
		(1120.0, model::voice_settings::InputProfile::Studio),
		(1120.0, model::voice_settings::InputProfile::Custom),
	] {
		view.voice_processing.profile = profile;
		for _ in 0..3 {
			ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(width, 760.0),
					)),
					..Default::default()
				},
				|ui| {
					let _ = view.show(ui, &mut state);
				},
			)
			.drop_without_applying_deltas();
		}
	}
	assert!(!view.voice_preview_requested);
	assert!(!view.camera_test_requested);
	let mut camera_host = Voice::default();
	view.camera_test_requested = true;
	camera_host.poll_camera_test(&state, &mut view, &ctx);
	assert!(!view.camera_test_requested && camera_host.camera_test.is_none());
	state.demo = false;
	view.preview_settings("appearance");
	view.camera_test_requested = true;
	camera_host.poll_camera_test(&state, &mut view, &ctx);
	assert!(!view.camera_test_requested && camera_host.camera_test.is_none());
	state.demo = true;
	view.preview_settings("voice");
	let legacy: local_store::AppPreferences =
		serde_json::from_str(r#"{"voice_noise_suppression":true}"#).unwrap();
	let mut preferences = crate::app_settings::Settings {
		current: legacy,
		..Default::default()
	};
	preferences.apply(&mut view);
	assert_eq!(
		view.voice_processing.effective().suppression,
		model::voice_settings::NoiseSuppression::RnNoise
	);
	// Preferences from before the setting follow the channel bitrate.
	assert_eq!(
		view.voice_microphone_quality,
		model::voice_settings::MicrophoneQuality::Channel
	);
	view.voice_processing.custom.sensitivity_db = Some(-63);
	view.voice_microphone_quality = model::voice_settings::MicrophoneQuality::Maximum;
	preferences.observe(&view);
	let saved = serde_json::to_string(&preferences.current).unwrap();
	let restored: local_store::AppPreferences = serde_json::from_str(&saved).unwrap();
	assert_eq!(restored.voice_processing, Some(view.voice_processing));
	assert_eq!(
		restored.voice_microphone_quality,
		model::voice_settings::MicrophoneQuality::Maximum
	);
	assert!(restored.is_valid());
	let mut voice = Voice::default();
	view.voice_preview_requested = true;
	voice.poll_mic_preview(&state, &mut view, &ctx);
	assert!(!view.voice_preview_requested && voice.mic_preview.is_none());
	state.demo = false;
	view.preview_settings("appearance");
	view.voice_preview_requested = true;
	voice.poll_mic_preview(&state, &mut view, &ctx);
	assert!(!view.voice_preview_requested && voice.mic_preview.is_none());
	println!(
		"Mic/camera preview debug check passed: settings render, opening settings never starts capture, demo and closed-page guards stop requests. No audio devices opened."
	);
}

/// Offline cue selection check; no Discord connection or audio devices are opened.
#[cfg(any(test, all(debug_assertions, feature = "demo")))]
pub fn debug_call_cues_check() {
	let participant = |id| voice::Participant {
		user: Id(id),
		muted: false,
		deafened: false,
		server_muted: false,
		server_deafened: false,
		video: false,
		streaming: false,
		suppressed: false,
		request_to_speak: false,
	};
	let owner = participant(1);
	let peer = participant(2);
	let mut cues = CallCues::default();
	assert_eq!(cues.poll(false, true, owner.user, &[owner, peer]), None);
	assert_eq!(
		cues.poll(true, true, owner.user, &[owner, peer]),
		Some(Sound::UserJoin)
	);
	let mut muted_peer = peer;
	muted_peer.muted = true;
	assert_eq!(
		cues.poll(true, true, owner.user, &[muted_peer, owner]),
		None
	);
	// Device reopening and rekeying do not announce this same call again.
	assert_eq!(cues.poll(false, true, owner.user, &[owner, peer]), None);
	assert_eq!(cues.poll(true, true, owner.user, &[owner, peer]), None);
	// Compare identities rather than counts; departures can themselves trigger rekeying.
	let replacement = participant(3);
	assert_eq!(
		cues.poll(false, true, owner.user, &[owner, replacement]),
		Some(Sound::UserLeave)
	);
	assert_eq!(
		cues.poll(true, true, owner.user, &[owner, replacement]),
		None
	);
	assert_eq!(cues.poll(false, false, owner.user, &[]), None);
	assert_eq!(cues.poll(true, true, owner.user, &[owner]), None);
	// A remote join is audible even while it rekeys media, and only once.
	assert_eq!(
		cues.poll(false, true, owner.user, &[owner, peer]),
		Some(Sound::UserJoin)
	);
	assert_eq!(cues.poll(true, true, owner.user, &[peer, owner]), None);
	assert_eq!(
		cues.poll(true, true, owner.user, &[owner, muted_peer]),
		None
	);
	assert_eq!(
		cues.poll(true, true, owner.user, &[owner]),
		Some(Sound::UserLeave)
	);
	assert_eq!(cues.poll(true, true, owner.user, &[owner]), None);
	// Another participant going live is announced once; the local share cues itself.
	let mut streaming_peer = peer;
	streaming_peer.streaming = true;
	let mut streaming_owner = owner;
	streaming_owner.streaming = true;
	assert_eq!(
		cues.poll(true, true, owner.user, &[owner, peer]),
		Some(Sound::UserJoin)
	);
	assert_eq!(
		cues.poll(true, true, owner.user, &[streaming_owner, peer]),
		None
	);
	assert_eq!(
		cues.poll(true, true, owner.user, &[owner, streaming_peer]),
		Some(Sound::ScreenShareOn)
	);
	assert_eq!(
		cues.poll(true, true, owner.user, &[owner, streaming_peer]),
		None
	);
	assert_eq!(cues.poll(true, true, owner.user, &[owner, peer]), None);
	// Streams already live when this device joins or resynchronises are not announced.
	assert_eq!(cues.poll(true, false, owner.user, &[]), None);
	assert_eq!(
		cues.poll(true, true, owner.user, &[owner, streaming_peer]),
		None
	);
	assert_eq!(
		CallCues::default().poll(true, true, owner.user, &[owner, streaming_peer]),
		Some(Sound::UserJoin)
	);
	// Joining an existing call, answering, joining a non-Stage guild channel or rejoining all
	// play the local join cue.
	assert_eq!(
		CallCues::default().poll(true, true, owner.user, &[owner]),
		Some(Sound::UserJoin)
	);
	// A new outgoing private call suppresses only its local join cue; remote membership stays
	// audible.
	let mut outgoing = CallCues::default();
	assert_eq!(
		outgoing.poll_with_policy(false, true, owner.user, &[owner], true, false),
		None
	);
	assert_eq!(
		outgoing.poll_with_policy(true, true, owner.user, &[owner], true, false),
		None
	);
	assert_eq!(
		outgoing.poll_with_policy(true, true, owner.user, &[owner, peer], true, false),
		Some(Sound::UserJoin)
	);
	assert_eq!(
		outgoing.poll_with_policy(true, true, owner.user, &[owner], true, false),
		Some(Sound::UserLeave)
	);
	// A peer that answers while devices are still opening is announced once the call is ready.
	let mut early_answer = CallCues::default();
	assert_eq!(
		early_answer.poll_with_policy(false, true, owner.user, &[owner, peer], true, false),
		None
	);
	assert_eq!(
		early_answer.poll_with_policy(true, true, owner.user, &[owner, peer], true, false),
		Some(Sound::UserJoin)
	);
	assert_eq!(
		early_answer.poll_with_policy(true, true, owner.user, &[owner, peer], true, false),
		None
	);
	// A gateway outage before the first ready poll keeps that early answer pending.
	let mut offline_answer = CallCues::default();
	assert_eq!(
		offline_answer.poll_with_policy(true, false, owner.user, &[owner, peer], true, false),
		None
	);
	assert_eq!(
		offline_answer.poll_with_policy(true, true, owner.user, &[owner, peer], true, false),
		Some(Sound::UserJoin)
	);
	assert_eq!(
		offline_answer.poll_with_policy(true, true, owner.user, &[owner, peer], true, false),
		None
	);
	// Stage suppresses local and membership cues, including an early answer.
	// Muting moves a person to the end of the list, which in a crowd is past the tracked size.
	let mut crowd: Vec<_> = (100..350)
		.map(|user| voice::Participant {
			user: Id(user),
			..peer
		})
		.collect();
	let mut crowded = CallCues::default();
	assert_eq!(
		crowded.poll(true, true, owner.user, &crowd),
		Some(Sound::UserJoin)
	);
	crowd.rotate_left(1);
	assert_eq!(crowded.poll(true, true, owner.user, &crowd), None);
	let mut stage = CallCues::default();
	assert_eq!(
		stage.poll_with_policy(true, true, owner.user, &[owner], true, true),
		None
	);
	assert_eq!(
		stage.poll_with_policy(true, true, owner.user, &[owner, peer], true, true),
		None
	);
	let mut stage_early = CallCues::default();
	assert_eq!(
		stage_early.poll_with_policy(false, true, owner.user, &[owner, peer], true, true),
		None
	);
	assert_eq!(
		stage_early.poll_with_policy(true, true, owner.user, &[owner, peer], true, true),
		None
	);
	println!(
		"Call cue debug check passed: local/remote joins, departures, remote streams, rekeying, reconnect and call-state suppression. No audio devices opened."
	);
}

/// A service takeover is informational and only belongs to the current local call.
pub fn takeover_notice(state: &State, event: &Event) -> Option<&'static str> {
	let Event::Voice(voice::Event::TakenOver { channel, request }) = event else {
		return None;
	};
	state
		.voice
		.active
		.as_ref()
		.is_some_and(|call| call.channel == *channel && call.request == *request)
		.then_some("voice-call-moved-to-another-client")
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn call_cues_track_joins_and_departures_without_reconnect_noise() {
		debug_call_cues_check();
	}

	#[test]
	fn optimization_remote_video_reuses_the_latest_frame_buffer() {
		let mut pictures = Vec::new();
		let frame = |data: &'static [u8], width| discord_voice::RemoteFrame {
			encoded_total: 0,
			presentation: None,
			user: 7,
			picture: platform::video::Picture {
				width,
				height: 2,
				layout: platform::video::Layout::I420,
				color: platform::video::Color::WEBRTC,
				rotation: 0,
				data,
			},
		};
		const TWO: [u8; 6] = [16, 16, 16, 16, 128, 128];
		assert!(store_remote_frame(&mut pictures, frame(&TWO, 2)));
		let planes = pictures[0].1.data.as_ptr();
		pictures[0].2 = false;
		assert!(store_remote_frame(&mut pictures, frame(&TWO, 2)));
		assert_eq!(pictures[0].1.data.as_ptr(), planes);
		assert!(pictures[0].2);
		// A smaller picture keeps the allocation; invalid planes are rejected.
		assert!(store_remote_frame(
			&mut pictures,
			frame(&[16, 16, 128, 128], 1)
		));
		assert_eq!(pictures[0].1.data.as_ptr(), planes);
		assert_eq!((pictures[0].1.width, pictures[0].1.data.len()), (1, 4));
		assert!(!store_remote_frame(&mut pictures, frame(&[16], 1)));
	}

	#[test]
	#[allow(clippy::field_reassign_with_default)] // MessagingUi has private fields in another crate.
	fn camera_discovery_updates_selection_without_starting_capture_and_demo_does_not_scan() {
		let mut voice = Voice::default();
		let mut ui = ui::MessagingUi::default();
		ui.voice_refresh_cameras = true;
		let ctx = egui::Context::default();
		voice.poll_camera_devices(true, &mut ui, &ctx);
		assert!(voice.camera_scan.is_none() && !ui.voice_refresh_cameras);
		let (send, receive) = mpsc::sync_channel(1);
		voice.camera_scan = Some(receive);
		ui.voice_camera_devices_loading = true;
		ui.voice_camera_device = Some("dshow:second".into());
		send.send(Ok(vec![
			("dshow:first".into(), "First camera".into()),
			("dshow:second".into(), "Second camera".into()),
		]))
		.unwrap();
		voice.poll_camera_devices(false, &mut ui, &ctx);
		assert_eq!(ui.voice_cameras.len(), 2);
		assert_eq!(ui.voice_camera_device.as_deref(), Some("dshow:second"));
		assert!(!ui.voice_camera_devices_loading);
		assert!(voice.camera.is_none() && voice.camera_scan.is_none());
		let (send, receive) = mpsc::sync_channel(1);
		voice.camera_scan = Some(receive);
		send.send(Ok(vec![])).unwrap();
		voice.poll_camera_devices(true, &mut ui, &ctx);
		assert_eq!(
			ui.voice_cameras.len(),
			2,
			"Demo must not consume a real device scan"
		);
		assert!(voice.camera_scan.is_none());
	}
	#[test]
	fn local_camera_survives_peer_rekeys_but_requires_join_and_permission() {
		for mut state in [
			test_support::call_demo_state(),
			test_support::voice_demo_state(),
		] {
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
			for phase in [
				Phase::Waiting,
				Phase::Securing,
				Phase::OpeningAudio,
				Phase::Connected,
				Phase::Waiting,
			] {
				state.voice.active.as_mut().unwrap().phase = phase;
				assert!(
					camera_preview_allowed(&state),
					"phase={phase:?}, channel={:?}, can_call={}, permission={:?}",
					state.voice.active.as_ref().unwrap().channel,
					state.can_call(state.voice.active.as_ref().unwrap().channel),
					state.permission(
						state.voice.active.as_ref().unwrap().channel,
						model::permissions::STREAM
					)
				);
			}
			let channel = state.voice.active.as_ref().unwrap().channel;
			state.voice.active.as_mut().unwrap().camera = true;
			state.apply(client_core::Envelope {
				generation: state.generation,
				event: Event::Disconnected,
			});
			assert!(!state.gateway_connected);
			assert!(state.voice.active.as_ref().unwrap().camera);
			assert!(state.has_camera_access(channel));
			assert!(!state.can_camera(channel));
			assert!(camera_preview_allowed(&state));
			state.apply(client_core::Envelope {
				generation: state.generation,
				event: Event::Resumed,
			});
			assert!(state.gateway_connected);
			assert!(state.can_camera(channel));
			assert!(camera_preview_allowed(&state));
			state.voice.active.as_mut().unwrap().connected_at = None;
			for phase in [
				Phase::Connecting,
				Phase::Securing,
				Phase::OpeningAudio,
				Phase::Failed,
			] {
				state.voice.active.as_mut().unwrap().phase = phase;
				assert!(!camera_preview_allowed(&state));
			}
			state.voice.active.as_mut().unwrap().phase = Phase::Waiting;
			state.demo = true;
			assert!(!camera_preview_allowed(&state));
			state.demo = false;
			state.auth = client_core::auth::AuthState::Expired;
			assert!(!camera_preview_allowed(&state));
			state.auth = client_core::auth::AuthState::Authenticated;
			if state.voice.active.as_ref().unwrap().guild.is_some() {
				let mut revoked_role =
					state.permissions.guilds[&Id(10)].roles.as_ref().unwrap()[0].clone();
				revoked_role.bits &= !model::permissions::STREAM;
				state.apply(client_core::Envelope {
					generation: state.generation,
					event: Event::Permissions(client_core::permissions::Event::Role {
						guild: Id(10),
						role: revoked_role,
					}),
				});
				assert!(!state.has_camera_access(channel));
				assert!(!camera_preview_allowed(&state));
			}
			state.voice.active = None;
			assert!(!camera_preview_allowed(&state));
		}
	}

	#[test]
	fn audio_opening_has_a_deadline_that_clears_on_readiness_or_security_pause() {
		let now = Instant::now();
		let mut deadline = None;
		assert_eq!(device_wait(&mut deadline, false, now), Ok(None));
		assert_eq!(
			device_wait(&mut deadline, true, now),
			Ok(Some(DEVICE_OPEN_TIMEOUT))
		);
		assert_eq!(
			device_wait(&mut deadline, true, now + Duration::from_secs(19)),
			Ok(Some(Duration::from_secs(1)))
		);
		assert!(device_wait(&mut deadline, true, now + DEVICE_OPEN_TIMEOUT).is_err());
		assert_eq!(
			device_wait(&mut deadline, false, now + DEVICE_OPEN_TIMEOUT),
			Ok(None)
		);
		assert!(deadline.is_none());
		assert_eq!(
			device_wait(&mut deadline, true, now + DEVICE_OPEN_TIMEOUT),
			Ok(Some(DEVICE_OPEN_TIMEOUT))
		);
	}
	#[test]
	fn microphone_requires_speak_and_focused_push_to_talk_without_vad() {
		use model::permissions as p;
		let mut state = test_support::demo_state();
		let bits = p::VIEW_CHANNEL | p::CONNECT | p::SPEAK;
		state.permissions.guilds.insert(
			Id(10),
			p::Guild {
				id: Id(10),
				owner: Some(Id(999)),
				roles: Some(vec![p::Role {
					name: String::new(),
					color: 0,
					secondary_color: None,
					tertiary_color: None,
					position: 0,
					hoist: false,
					managed: false,
					id: Id(10),
					bits,
				}]),
				member: Some(p::Member {
					roles: vec![],
					timeout_until: None,
				}),
			},
		);
		state.permissions.channels.insert(
			Id(25),
			p::Channel {
				id: Id(25),
				guild: Id(10),
				overwrites: Some(vec![]),
			},
		);
		assert!(permission_mutes_microphone(&state, Id(25), false, false));
		assert!(permission_mutes_microphone(&state, Id(25), false, true));
		assert!(permission_mutes_microphone(&state, Id(25), true, false));
		assert!(!permission_mutes_microphone(&state, Id(25), true, true));
		state
			.permissions
			.guilds
			.get_mut(&Id(10))
			.unwrap()
			.roles
			.as_mut()
			.unwrap()[0]
			.bits |= p::USE_VAD;
		state.permissions.clear_cache();
		assert!(!permission_mutes_microphone(&state, Id(25), false, false));
		state
			.permissions
			.guilds
			.get_mut(&Id(10))
			.unwrap()
			.roles
			.as_mut()
			.unwrap()[0]
			.bits &= !p::SPEAK;
		state.permissions.clear_cache();
		assert!(permission_mutes_microphone(&state, Id(25), true, true));
		state.permissions.channels.remove(&Id(25));
		state.permissions.clear_cache();
		assert!(permission_mutes_microphone(&state, Id(25), true, true));
	}
	#[test]
	fn ptt_ring_requires_eligible_transmission_and_ready_microphone() {
		use model::permissions as p;
		let mut state = test_support::voice_demo_state();
		let mut ui = ui::MessagingUi::default();
		ui.voice_push_to_talk = true;
		ui.voice_ptt_active = true;
		let lit = |state: &State, ui: &ui::MessagingUi, ready: bool| {
			ptt_lights_local_ring(state, state.voice.active.as_ref().unwrap(), ui, ready)
		};
		// Held + eligible + ready audio lights even in silence; unready audio (the
		// replacement-device window) keeps it off.
		assert!(lit(&state, &ui, true));
		assert!(!lit(&state, &ui, false), "unready audio");
		// Releasing PTT ends the effective transmission.
		ui.voice_ptt_active = false;
		assert!(!lit(&state, &ui, true), "released");
		ui.voice_ptt_active = true;
		// Mute, deafen and server mute/deafen each keep it off.
		type GateSetter = fn(&mut voice::Call);
		let gates: [(&str, GateSetter); 4] = [
			("muted", |c| c.muted = true),
			("deafened", |c| c.deafened = true),
			("server_muted", |c| c.server_muted = true),
			("server_deafened", |c| c.server_deafened = true),
		];
		for (name, set) in gates {
			set(state.voice.active.as_mut().unwrap());
			assert!(!lit(&state, &ui, true), "{name}");
			let call = state.voice.active.as_mut().unwrap();
			call.muted = false;
			call.deafened = false;
			call.server_muted = false;
			call.server_deafened = false;
		}
		// Push-to-mute and an unavailable microphone keep it off.
		ui.voice_ptm_active = true;
		assert!(!lit(&state, &ui, true), "push-to-mute");
		ui.voice_ptm_active = false;
		ui.voice_microphone_unavailable = true;
		assert!(!lit(&state, &ui, true), "microphone unavailable");
		ui.voice_microphone_unavailable = false;
		// Losing SPEAK keeps it off even while PTT is held.
		state
			.permissions
			.guilds
			.get_mut(&Id(10))
			.unwrap()
			.roles
			.as_mut()
			.unwrap()[0]
			.bits &= !p::SPEAK;
		state.permissions.clear_cache();
		assert!(
			!state.can_speak(Id(25)),
			"fixture precondition: SPEAK removed"
		);
		assert!(!lit(&state, &ui, true), "no SPEAK");
		state
			.permissions
			.guilds
			.get_mut(&Id(10))
			.unwrap()
			.roles
			.as_mut()
			.unwrap()[0]
			.bits |= p::SPEAK;
		state.permissions.clear_cache();
		// A non-connected/waiting phase keeps it off.
		state.voice.active.as_mut().unwrap().phase = Phase::Securing;
		assert!(!lit(&state, &ui, true), "securing");
		state.voice.active.as_mut().unwrap().phase = Phase::Connected;
		// Switching away from PTT must not retain a stale held ring.
		ui.voice_push_to_talk = false;
		assert!(!lit(&state, &ui, true), "mode off, stale held");
	}
	#[test]
	fn ptt_ring_demo_poll_lights_on_hold_and_clears_on_release() {
		// The offline demo has no transport (live = None), so the presentation runs through
		// poll with audio_ready = state.demo. voice_speaking is rebuilt every poll, so this
		// also proves the ring does not stick after release or a mode switch.
		let runtime = Runtime::new().unwrap();
		let mut state = test_support::voice_demo_state();
		state.demo = true;
		let own = state.user.as_ref().unwrap().id;
		let mut manager = Voice::default();
		let mut ui = ui::MessagingUi::default();
		let ctx = egui::Context::default();
		let lit = |manager: &mut Voice, state: &mut State, ui: &mut ui::MessagingUi| {
			manager.poll(&runtime, state, ui, &ctx);
			ui.voice_speaking.contains(&own)
		};
		ui.voice_push_to_talk = true;
		ui.voice_ptt_active = true;
		assert!(lit(&mut manager, &mut state, &mut ui), "held lights");
		ui.voice_ptt_active = false;
		assert!(!lit(&mut manager, &mut state, &mut ui), "release clears");
		ui.voice_ptt_active = true;
		ui.voice_push_to_talk = false;
		assert!(
			!lit(&mut manager, &mut state, &mut ui),
			"mode switch clears"
		);
	}
	#[test]
	fn ptt_ring_poll_wires_readiness_and_keeps_voice_activity_and_remotes() {
		// The audio worker stays behind its ready=false gate: no device is enumerated or
		// opened, so is_ready() is false throughout. The transport is a pending task and the
		// speakers watch stands in for the audio-energy snapshot, so every case is offline
		// and deterministic. The full gate matrix (including a ready microphone) is covered by
		// ptt_ring_requires_eligible_transmission_and_ready_microphone.
		let runtime = Runtime::new().unwrap();
		let mut state = test_support::voice_demo_state();
		state.demo = false;
		state.gateway_connected = true;
		let own = state.user.as_ref().unwrap().id;
		let generation = state.generation;
		let request = state.voice.active.as_ref().unwrap().request;
		let (capture, _captured) = mpsc::sync_channel(8);
		let (_playback, playback) = discord_voice::playback_channel();
		let audio = Audio::start(Devices::default(), capture, playback, |_| {}).unwrap();
		let task = runtime.spawn(std::future::pending::<()>());
		let (controls, _control_events) = watch::channel(Controls::default());
		let (_notices, events) = mpsc::sync_channel(8);
		let (speaking_tx, speakers) = watch::channel([0; 64]);
		let (_latency, latency) = watch::channel(ui::VoiceLatency::default());
		let (camera_frames, _camera_frames) = mpsc::sync_channel(1);
		let stream_audio = std::array::from_fn(|_| mpsc::sync_channel(8).0);
		let mut manager = Voice::default();
		manager.live = Some(Live {
			generation,
			channel: Id(25),
			request,
			user: own,
			peer: None,
			stage: false,
			new_private_call: false,
			ring_pending: false,
			cues: CallCues::default(),
			session: Zeroizing::new("synthetic-session".into()),
			negotiation_revision: 0,
			moved: None,
			closed: None,
			server_changed: None,
			negotiation: None,
			media_ready: true,
			waiting_for_peer: false,
			identity: discord_voice::Identity::generate(),
			audio,
			controls,
			events,
			failure: Arc::new(OnceLock::new()),
			speakers,
			latency,
			task,
			devices: Devices::default(),
			device_deadline: None,
			camera_frames,
			camera_negotiated: false,
			camera_clock: Instant::now(),
			remote_video: Arc::new(std::sync::Mutex::new(Vec::new())),
			stream_audio,
		});
		let mut ui = ui::MessagingUi::default();
		let ctx = egui::Context::default();
		let lit = |manager: &mut Voice, state: &mut State, ui: &mut ui::MessagingUi| {
			manager.poll(&runtime, state, ui, &ctx);
			ui.voice_speaking.contains(&own)
		};
		// The audio worker never opened a device, so is_ready() is false: this stands in for
		// the replacement-device window, where the call stays Connected but capture is
		// blocked. Holding PTT must not light the ring until audio is ready again.
		ui.voice_push_to_talk = true;
		ui.voice_ptt_active = true;
		assert!(!lit(&mut manager, &mut state, &mut ui), "unready audio");
		// Voice Activity audio energy still lights the local ring without PTT, and a
		// remote speaker is reported unchanged.
		let mut snapshot = [0; 64];
		snapshot[0] = own.0;
		snapshot[1] = 2;
		speaking_tx.send_replace(snapshot);
		assert!(
			!lit(&mut manager, &mut state, &mut ui),
			"stale local PTT activity"
		);
		assert!(ui.voice_speaking.contains(&Id(2)), "remote unchanged");
		ui.voice_push_to_talk = false;
		assert!(lit(&mut manager, &mut state, &mut ui), "voice activity");
		assert!(ui.voice_speaking.contains(&Id(2)), "remote unchanged");
		// A remote speaker keeps its ring even when the local user is muted.
		state.voice.active.as_mut().unwrap().muted = true;
		assert!(!lit(&mut manager, &mut state, &mut ui), "local muted");
		assert!(
			ui.voice_speaking.contains(&Id(2)),
			"remote survives local mute"
		);
	}
	#[test]
	fn group_negotiation_uses_the_voice_roster_and_preserves_one_to_one_peer_pinning() {
		for kind in [1, 3] {
			let mut state = test_support::demo_state();
			state.demo = false;
			let channel = state.channels.iter_mut().find(|c| c.id == Id(22)).unwrap();
			channel.kind = kind;
			let peer = channel.recipients[0].id;
			if kind == 3 {
				let mut other = channel.recipients[0].clone();
				other.id = Id(999);
				channel.recipients.push(other);
			}
			state.start_call(Id(22), true).unwrap();
			let mut manager = Voice::default();
			manager.begin(&state, true).unwrap();
			let pending = manager.pending.as_ref().unwrap();
			assert_eq!(pending.guild, None);
			assert_eq!(pending.peer, (kind == 1).then_some(peer));
			assert!(pending.ring);
			assert!(manager.live.is_none());
		}
	}
	#[test]
	fn guild_negotiation_has_no_dm_peer_or_ringing_and_opens_no_devices() {
		let mut state = test_support::demo_state();
		state.demo = false;
		let command = state.start_call(Id(25), true).unwrap();
		assert!(matches!(
			command,
			Command::Voice(voice::Command::Join { ring: false, .. })
		));
		let mut manager = Voice::default();
		manager.begin(&state, true).unwrap();
		let pending = manager.pending.as_ref().unwrap();
		assert_eq!(pending.guild, Some(Id(10)));
		assert_eq!(pending.peer, None);
		assert!(!pending.ring);
		assert!(manager.live.is_none());
		state.leave_call();
		manager.hang_up(&state);
		assert!(manager.pending.is_none());
		assert!(
			!manager.leave_cue,
			"a call that never connected ends silently"
		);
	}
	#[test]
	fn suppressed_local_join_does_not_mirror_the_leave_cue() {
		let runtime = Runtime::new().unwrap();
		let mut state = test_support::demo_state();
		state.demo = false;
		state.gateway_connected = true;
		state.start_call(Id(25), false).unwrap();
		let request = state.voice.active.as_ref().unwrap().request;
		let attach = |manager: &mut Voice, state: &State| {
			manager.begin(state, false).unwrap();
			let pending = manager.pending.take().unwrap();
			let mut live = established_live(&runtime, pending, request);
			live.cues.joined = true;
			live.cues.local_join_cued = false;
			manager.live = Some(live);
		};
		let mut hangup = Voice::default();
		attach(&mut hangup, &state);
		hangup.hang_up(&state);
		assert!(!hangup.leave_cue);
		let mut rejoin = Voice::default();
		attach(&mut rejoin, &state);
		assert!(
			rejoin
				.fail_or_rejoin(&mut state, "Synthetic media failure")
				.is_none()
		);
		assert!(!rejoin.leave_cue);
		assert!(!rejoin.rejoin.as_ref().unwrap().local_join_cued);
		let _ = rejoin.fail_or_rejoin(&mut state, discord_voice::DISCONNECTED_BY_DISCORD);
		assert!(rejoin.rejoin.is_none());
		assert!(!rejoin.leave_cue);
		// A Stage call's suppressed join must survive a followed move: the move still
		// retries, but the timeout does not invent a matching leave cue.
		let mut moved = Voice::default();
		attach(&mut moved, &state);
		moved.live.as_mut().unwrap().stage = true;
		moved.live.as_mut().unwrap().moved = Some(Instant::now());
		assert!(moved.follow_move(&state));
		assert!(moved.pending.is_some());
		assert!(
			moved
				.fail_or_rejoin(&mut state, "Synthetic media failure")
				.is_none()
		);
		assert!(!moved.leave_cue);
		assert!(!moved.rejoin.as_ref().unwrap().local_join_cued);
		let _ = moved.fail_or_rejoin(&mut state, discord_voice::DISCONNECTED_BY_DISCORD);
		assert!(moved.rejoin.is_none());
		assert!(!moved.leave_cue);
	}
	#[test]
	fn a_departure_that_arrives_during_backoff_still_confirms_the_rejoin() {
		let mut state = test_support::demo_state();
		state.demo = false;
		state.start_call(Id(25), false).unwrap();
		let request = state.voice.active.as_ref().unwrap().request;
		state.reconnect_call(request, 1, "Voice socket failed; rejoin the call");
		let mut manager = Voice::default();
		// The attempt's five seconds ran out before Discord answered, so the next attempt is
		// already waiting when the confirmation finally arrives.
		manager.rejoin = Some(Rejoin {
			generation: state.generation,
			channel: Id(25),
			attempt: 2,
			at: Some(Instant::now() + REJOIN_DELAYS[1]),
			recovered: None,
			camera: false,
			departed: false,
			departure_confirmed: false,
			local_join_cued: true,
		});
		let mut stale = Event::Voice(voice::Event::Departed {
			channel: Id(25),
			request: request + 1,
		});
		assert!(manager.observe(&mut state, &mut stale).is_none());
		assert!(!manager.rejoin.as_ref().unwrap().departure_confirmed);
		let mut event = Event::Voice(voice::Event::Departed {
			channel: Id(25),
			request,
		});
		assert!(manager.observe(&mut state, &mut event).is_none());
		let rejoin = manager.rejoin.as_ref().unwrap();
		assert!(
			rejoin.departed && rejoin.departure_confirmed,
			"a late confirmation still counts, so the next attempt joins instead of leaving again"
		);
		assert!(
			rejoin.at.is_some_and(|at| at <= Instant::now()),
			"the wait is cut short so the join happens on the next frame"
		);
	}
	#[test]
	fn a_stored_departure_for_another_request_does_not_skip_leaving() {
		let mut state = test_support::demo_state();
		state.demo = false;
		state.gateway_connected = true;
		state.start_call(Id(25), false).unwrap();
		let request = state.voice.active.as_ref().unwrap().request;
		state.reconnect_call(request, 1, "Synthetic transport loss");
		state.voice.departed = Some((Id(25), request + 1));
		let mut manager = Voice::default();
		manager.rejoin = Some(Rejoin {
			generation: state.generation,
			channel: Id(25),
			attempt: 1,
			at: Some(Instant::now()),
			recovered: None,
			camera: false,
			departed: false,
			departure_confirmed: false,
			local_join_cued: true,
		});
		let command = manager.poll_rejoin(
			&mut state,
			&ui::MessagingUi::default(),
			&egui::Context::default(),
		);
		assert!(
			matches!(command, Some(Command::Voice(voice::Command::Leave { channel: Id(25), request: left })) if left == request)
		);
		assert!(!manager.rejoin.as_ref().unwrap().departure_confirmed);
	}

	#[test]
	fn a_failed_rejoin_leaves_the_channel_and_plays_the_leave_cue() {
		let mut state = test_support::demo_state();
		state.demo = false;
		state.start_call(Id(25), false).unwrap();
		let request = state.voice.active.as_ref().unwrap().request;
		state.reconnect_call(request, 3, "Voice socket failed; rejoin the call");
		let mut manager = Voice::default();
		manager.rejoin = Some(Rejoin {
			generation: state.generation,
			channel: Id(25),
			attempt: 3,
			at: None,
			recovered: None,
			camera: false,
			departed: true,
			departure_confirmed: true,
			local_join_cued: true,
		});
		assert!(!manager.leave_cue);
		let command = manager.fail_or_rejoin(&mut state, "Rejoin failed");
		assert!(matches!(
			command,
			Some(Command::Voice(voice::Command::Leave { channel: Id(25), request: left })) if left == request
		));
		assert!(manager.leave_cue && manager.rejoin.is_none());
		let call = state.voice.active.as_ref().unwrap();
		assert_eq!(call.phase, Phase::Failed);
		assert!(call.reconnecting.is_none());
	}
	#[test]
	fn an_exhausted_rejoin_that_had_connected_still_plays_the_leave_cue() {
		let mut state = test_support::demo_state();
		state.demo = false;
		state.start_call(Id(25), false).unwrap();
		let request = state.voice.active.as_ref().unwrap().request;
		// The last attempt reached Waiting (clearing `reconnecting`) before devices failed.
		state.apply_voice(voice::Event::Progress {
			channel: Id(25),
			request,
			phase: Phase::Waiting,
		});
		assert!(state.voice.active.as_ref().unwrap().reconnecting.is_none());
		let mut manager = Voice::default();
		manager.rejoin = Some(Rejoin {
			generation: state.generation,
			channel: Id(25),
			attempt: voice::MAX_REJOIN_ATTEMPTS,
			at: None,
			recovered: None,
			camera: false,
			departed: true,
			departure_confirmed: true,
			local_join_cued: true,
		});
		assert!(matches!(
			manager.fail_or_rejoin(&mut state, "Audio devices stopped"),
			Some(Command::Voice(voice::Command::Leave { channel: Id(25), request: left })) if left == request
		));
		assert!(manager.leave_cue && manager.rejoin.is_none());
		assert_eq!(state.voice.active.as_ref().unwrap().phase, Phase::Failed);
	}
	#[test]
	fn a_gateway_outage_during_rejoin_asks_again_without_spending_an_attempt() {
		let runtime = tokio::runtime::Builder::new_current_thread()
			.enable_all()
			.build()
			.unwrap();
		let mut state = test_support::demo_state();
		state.demo = false;
		state.gateway_connected = true;
		state.start_call(Id(25), false).unwrap();
		let request = state.voice.active.as_ref().unwrap().request;
		state.reconnect_call(request, 1, "Voice socket failed; rejoin the call");
		let mut manager = Voice::default();
		manager.rejoin = Some(Rejoin {
			generation: state.generation,
			channel: Id(25),
			attempt: 1,
			at: Some(Instant::now()),
			recovered: None,
			camera: false,
			departed: true,
			departure_confirmed: true,
			local_join_cued: true,
		});
		let mut ui = ui::MessagingUi::default();
		let context = egui::Context::default();
		let is_join = |command: &Option<Command>| {
			matches!(
				command,
				Some(Command::Voice(voice::Command::Join {
					channel: Id(25),
					ring: false,
					..
				}))
			)
		};
		assert!(is_join(&manager.poll_rejoin(&mut state, &ui, &context)));
		manager.begin(&state, false).unwrap();
		// The gateway drops before Discord answers the join: that answer is lost.
		state.gateway_connected = false;
		assert!(
			manager
				.poll(&runtime, &mut state, &mut ui, &context)
				.is_none()
		);
		assert!(manager.pending.is_none());
		let rejoin = manager.rejoin.as_ref().unwrap();
		assert!(rejoin.attempt == 1 && rejoin.at.is_some());
		// Nothing is sent while offline.
		assert!(
			manager
				.poll(&runtime, &mut state, &mut ui, &context)
				.is_none()
		);
		// Back online, the same attempt asks again.
		state.gateway_connected = true;
		assert!(is_join(
			&manager.poll(&runtime, &mut state, &mut ui, &context)
		));
		assert_eq!(
			state
				.voice
				.active
				.as_ref()
				.unwrap()
				.reconnecting
				.map(|r| r.0),
			Some(1)
		);
		// An attempt that fails while the gateway looked connected asks the app to check it.
		manager.begin(&state, false).unwrap();
		assert!(!manager.gateway_check);
		assert!(
			manager
				.fail_or_rejoin(&mut state, "Rejoin timed out")
				.is_none()
		);
		assert!(manager.gateway_check && manager.rejoin.as_ref().unwrap().attempt == 2);
	}
	#[test]
	fn a_rejoin_budget_renews_only_after_uninterrupted_health() {
		let mut state = test_support::demo_state();
		state.demo = false;
		state.start_call(Id(25), false).unwrap();
		let request = state.voice.active.as_ref().unwrap().request;
		let mut manager = Voice::default();
		let stable_since = Instant::now() - REJOIN_STABLE - Duration::from_secs(1);
		manager.rejoin = Some(Rejoin {
			generation: state.generation,
			channel: Id(25),
			attempt: 2,
			at: None,
			recovered: Some(stable_since),
			camera: false,
			departed: true,
			departure_confirmed: true,
			local_join_cued: true,
		});
		let ui = ui::MessagingUi::default();
		let context = egui::Context::default();
		// A later socket resume interrupts the recovered call: the timer restarts.
		state.apply_voice(voice::Event::Progress {
			channel: Id(25),
			request,
			phase: Phase::Securing,
		});
		assert!(manager.poll_rejoin(&mut state, &ui, &context).is_none());
		let rejoin = manager
			.rejoin
			.as_ref()
			.expect("budget kept while unhealthy");
		assert!(rejoin.recovered.is_none() && rejoin.attempt == 2);
		// Healthy again: counting starts now, not from the first recovery.
		state.apply_voice(voice::Event::Progress {
			channel: Id(25),
			request,
			phase: Phase::Connected,
		});
		assert!(manager.poll_rejoin(&mut state, &ui, &context).is_none());
		assert!(manager.rejoin.as_ref().unwrap().recovered.is_some());
		manager.rejoin.as_mut().unwrap().recovered = Some(stable_since);
		assert!(manager.poll_rejoin(&mut state, &ui, &context).is_none());
		assert!(
			manager.rejoin.is_none(),
			"stable long enough renews the budget"
		);
	}
	#[test]
	fn invalidation_leaves_service_but_never_sends_old_account_commands() {
		let runtime = tokio::runtime::Builder::new_current_thread()
			.enable_all()
			.build()
			.unwrap();
		let mut state = test_support::demo_state();
		state.demo = false;
		state.start_call(Id(25), false).unwrap();
		let mut manager = Voice::default();
		manager.begin(&state, false).unwrap();
		state.disconnect_voice("Discord gateway connection lost; rejoin after reconnecting");
		let mut ui = ui::MessagingUi::default();
		let context = egui::Context::default();
		assert!(matches!(
			manager.poll(&runtime, &mut state, &mut ui, &context),
			Some(Command::Voice(voice::Command::AbandonSession {
				channel: Id(25),
				..
			}))
		));
		assert!(manager.pending.is_none());
		state.leave_call();
		state.start_call(Id(25), false).unwrap();
		manager.begin(&state, false).unwrap();
		state.generation += 1;
		assert!(
			manager
				.poll(&runtime, &mut state, &mut ui, &context)
				.is_none()
		);
		assert!(manager.pending.is_none());
	}
	#[test]
	fn takeover_notice_is_only_for_the_current_call_request() {
		let mut state = test_support::demo_state();
		state.demo = false;
		state.start_call(Id(22), false).unwrap();
		let request = state.voice.active.as_ref().unwrap().request;
		let event = |channel, request| Event::Voice(voice::Event::TakenOver { channel, request });
		assert!(takeover_notice(&state, &event(Id(23), request)).is_none());
		assert!(takeover_notice(&state, &event(Id(22), request + 1)).is_none());
		assert_eq!(
			takeover_notice(&state, &event(Id(22), request)),
			Some("voice-call-moved-to-another-client")
		);
		state.apply_voice(voice::Event::TakenOver {
			channel: Id(22),
			request,
		});
		assert!(takeover_notice(&state, &event(Id(22), request)).is_none());
	}
	#[test]
	fn takeover_stops_local_negotiation_without_sending_a_service_hangup() {
		let runtime = Runtime::new().unwrap();
		let mut state = test_support::demo_state();
		state.demo = false;
		state.start_call(Id(22), false).unwrap();
		let request = state.voice.active.as_ref().unwrap().request;
		let mut manager = Voice::default();
		manager.begin(&state, false).unwrap();
		let mut stale = Event::Voice(voice::Event::TakenOver {
			channel: Id(22),
			request: request + 1,
		});
		assert!(manager.observe(&mut state, &mut stale).is_none());
		assert!(manager.pending.is_some());
		let mut event = Event::Voice(voice::Event::TakenOver {
			channel: Id(22),
			request,
		});
		assert!(manager.observe(&mut state, &mut event).is_none());
		assert!(manager.pending.is_none());
		let Event::Voice(event) = event else {
			unreachable!()
		};
		state.apply_voice(event);
		let mut ui = ui::MessagingUi::default();
		let context = egui::Context::default();
		assert!(
			manager
				.poll(&runtime, &mut state, &mut ui, &context)
				.is_none()
		);
		assert!(state.start_call(Id(22), false).is_some());
		assert!(manager.begin(&state, false).is_ok());
	}
	#[test]
	fn confirmation_failure_abandons_only_the_current_unconfirmed_candidate() {
		let mut state = test_support::demo_state();
		state.demo = false;
		state.gateway_connected = true;
		state.start_call(Id(22), false).unwrap();
		let request = state.voice.active.as_ref().unwrap().request;
		let mut manager = Voice::default();
		manager.begin(&state, false).unwrap();
		let pending = manager.pending.as_mut().unwrap();
		pending.session = Some(Secret::new("synthetic-session".into()).unwrap());
		pending.server = Some((
			Secret::new("synthetic-token".into()).unwrap(),
			"synthetic.discord.media".into(),
		));
		pending.negotiation_revision = Some(2);
		let started = pending.started;
		let failure = |channel, attempt, revision| {
			Event::Voice(voice::Event::SessionConfirmationFailed {
				channel,
				request: attempt,
				revision,
				message: "Call confirmation was not sent; the voice queue is full",
			})
		};
		state.voice.active.as_mut().unwrap().phase = Phase::Securing;
		for (channel, attempt, revision) in [
			(Id(22), request, 1),
			(Id(23), request, 2),
			(Id(22), request + 1, 2),
		] {
			assert!(
				manager
					.observe(&mut state, &mut failure(channel, attempt, revision))
					.is_none()
			);
			assert_eq!(manager.pending.as_ref().unwrap().started, started);
		}
		for phase in [
			Phase::Connected,
			Phase::Waiting,
			Phase::Ringing,
			Phase::OpeningAudio,
			Phase::Failed,
		] {
			state.voice.active.as_mut().unwrap().phase = phase;
			assert!(
				manager
					.observe(&mut state, &mut failure(Id(22), request, 2))
					.is_none()
			);
		}
		for phase in [
			Phase::Connecting,
			Phase::ConnectingTransport,
			Phase::Discovering,
			Phase::Securing,
		] {
			state.voice.active.as_mut().unwrap().phase = phase;
			assert!(
				manager
					.observe(&mut state, &mut failure(Id(22), request, 2))
					.is_some()
			);
		}
		manager.pending.as_mut().unwrap().generation += 1;
		assert!(
			manager
				.observe(&mut state, &mut failure(Id(22), request, 2))
				.is_none()
		);
		manager.pending.as_mut().unwrap().generation = state.generation;
		manager.pending.as_mut().unwrap().failed_candidate = true;
		assert!(
			manager
				.observe(&mut state, &mut failure(Id(22), request, 2))
				.is_none()
		);
		manager.pending.as_mut().unwrap().failed_candidate = false;
		manager.pending.as_mut().unwrap().started = Instant::now() - Duration::from_secs(31);
		assert!(
			manager
				.observe(&mut state, &mut failure(Id(22), request, 2))
				.is_none()
		);
		manager.pending.as_mut().unwrap().started = started;
		let auth = state.auth;
		// Core cannot fail a candidate merely from its channel/request: revision lives in Desktop.
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: failure(Id(22), request, 1),
		});
		assert_eq!(state.voice.active.as_ref().unwrap().phase, Phase::Securing);
		let error = manager
			.observe(&mut state, &mut failure(Id(22), request, 2))
			.unwrap();
		assert!(
			matches!(manager.fail(&mut state, error), Some(Command::Voice(voice::Command::AbandonSession { channel: Id(22), request: attempt })) if attempt == request)
		);
		assert_eq!(state.auth, auth);
		assert!(state.gateway_connected);
		assert_eq!(state.voice.active.as_ref().unwrap().phase, Phase::Failed);
		assert!(manager.pending.is_none() && manager.live.is_none());
		assert!(
			manager
				.observe(&mut state, &mut failure(Id(22), request, 2))
				.is_none()
		);
	}

	#[test]
	fn confirmation_failure_stops_live_unconfirmed_transport_and_audio_worker() {
		// The audio worker stays behind its initial ready=false gate throughout this test:
		// it never enumerates/opens devices. The transport is only a pending local task.
		let runtime = Runtime::new().unwrap();
		let mut state = test_support::demo_state();
		state.demo = false;
		state.gateway_connected = true;
		state.start_call(Id(22), false).unwrap();
		state.voice.active.as_mut().unwrap().phase = Phase::Securing;
		let request = state.voice.active.as_ref().unwrap().request;
		let auth = state.auth;
		let mut manager = Voice::default();
		manager.begin(&state, false).unwrap();
		let mut pending = manager.pending.take().unwrap();
		pending.session = Some(Secret::new("synthetic-session".into()).unwrap());
		pending.server = Some((
			Secret::new("synthetic-token".into()).unwrap(),
			"synthetic.discord.media".into(),
		));
		pending.negotiation_revision = Some(2);
		let (capture, _captured) = mpsc::sync_channel(8);
		let (_playback, playback) = discord_voice::playback_channel();
		let (device_event, device_events) = mpsc::sync_channel(1);
		let audio = Audio::start(Devices::default(), capture, playback, move |event| {
			let _ = device_event.try_send(event);
		})
		.unwrap();
		assert!(!audio.is_ready());
		let gate = audio.gate.clone();
		assert!(!gate.ready.load(std::sync::atomic::Ordering::Acquire));
		struct OnDrop(Option<tokio::sync::oneshot::Sender<()>>);
		impl Drop for OnDrop {
			fn drop(&mut self) {
				let _ = self.0.take().unwrap().send(());
			}
		}
		let (started, running) = tokio::sync::oneshot::channel();
		let (stopped, finished) = tokio::sync::oneshot::channel();
		let task = runtime.spawn(async move {
			let _on_drop = OnDrop(Some(stopped));
			let _ = started.send(());
			std::future::pending::<()>().await;
		});
		runtime.block_on(async {
			tokio::time::timeout(Duration::from_secs(2), running)
				.await
				.unwrap()
				.unwrap();
		});
		let transport = task.abort_handle();
		let (controls, _control_events) = watch::channel(Controls::default());
		let (_notices, events) = mpsc::sync_channel(8);
		let (_speaking, speakers) = watch::channel([0; 64]);
		let (_latency, latency) = watch::channel(ui::VoiceLatency::default());
		let (camera_frames, _camera_frames) = mpsc::sync_channel(1);
		let stream_audio = std::array::from_fn(|_| mpsc::sync_channel(8).0);
		manager.live = Some(Live {
			generation: pending.generation,
			channel: pending.channel,
			request,
			user: pending.user,
			peer: pending.peer,
			stage: false,
			new_private_call: false,
			ring_pending: false,
			cues: CallCues::default(),
			session: Zeroizing::new("synthetic-session".into()),
			negotiation_revision: 2,
			moved: None,
			closed: None,
			server_changed: None,
			negotiation: Some(pending),
			media_ready: false,
			waiting_for_peer: false,
			identity: discord_voice::Identity::generate(),
			audio,
			controls,
			events,
			failure: Arc::new(OnceLock::new()),
			speakers,
			latency,
			task,
			devices: Devices::default(),
			device_deadline: None,
			camera_frames,
			camera_negotiated: false,
			camera_clock: Instant::now(),
			remote_video: Arc::new(std::sync::Mutex::new(Vec::new())),
			stream_audio,
		});
		let failure = |revision| {
			Event::Voice(voice::Event::SessionConfirmationFailed {
				channel: Id(22),
				request,
				revision,
				message: "Call confirmation was not sent; the voice queue is full",
			})
		};
		assert!(manager.observe(&mut state, &mut failure(1)).is_none());
		assert!(manager.pending.is_none() && manager.live.is_some());
		assert!(!transport.is_finished());
		assert!(!manager.live.as_ref().unwrap().audio.is_stopped());
		let error = manager.observe(&mut state, &mut failure(2)).unwrap();
		assert!(matches!(
			manager.fail(&mut state, error),
			Some(Command::Voice(voice::Command::AbandonSession {
				channel: Id(22), request: attempt
			})) if attempt == request
		));
		assert!(manager.pending.is_none() && manager.live.is_none());
		runtime.block_on(async {
			tokio::time::timeout(Duration::from_secs(2), finished)
				.await
				.unwrap()
				.unwrap();
		});
		manager
			.retiring
			.take()
			.unwrap()
			.recv_timeout(Duration::from_secs(2))
			.unwrap();
		assert!(!gate.ready.load(std::sync::atomic::Ordering::Acquire));
		assert!(device_events.try_recv().is_err());
		assert_eq!(state.auth, auth);
		assert!(state.gateway_connected);
		assert_eq!(state.voice.active.as_ref().unwrap().phase, Phase::Failed);
	}

	/// An established call whose media is already running, with no transport behind it.
	fn established_live(runtime: &Runtime, pending: Pending, request: u64) -> Live {
		let (capture, _) = mpsc::sync_channel(8);
		let (_, playback) = discord_voice::playback_channel();
		let audio = Audio::start(Devices::default(), capture, playback, |_| {}).unwrap();
		let (controls, _) = watch::channel(Controls::default());
		let (_, events) = mpsc::sync_channel(8);
		let (_, speakers) = watch::channel([0; 64]);
		let (_, latency) = watch::channel(ui::VoiceLatency::default());
		let (camera_frames, _) = mpsc::sync_channel(1);
		Live {
			generation: pending.generation,
			channel: pending.channel,
			request,
			user: pending.user,
			peer: pending.peer,
			stage: false,
			new_private_call: false,
			ring_pending: false,
			cues: CallCues::default(),
			session: Zeroizing::new("synthetic-session".into()),
			negotiation_revision: 2,
			moved: None,
			closed: None,
			server_changed: None,
			negotiation: None,
			media_ready: true,
			waiting_for_peer: false,
			identity: discord_voice::Identity::generate(),
			audio,
			controls,
			events,
			failure: Arc::new(OnceLock::new()),
			speakers,
			latency,
			task: runtime.spawn(std::future::pending::<()>()),
			devices: Devices::default(),
			device_deadline: None,
			camera_frames,
			camera_negotiated: false,
			camera_clock: Instant::now(),
			remote_video: Arc::new(std::sync::Mutex::new(Vec::new())),
			stream_audio: std::array::from_fn(|_| mpsc::sync_channel(8).0),
		}
	}

	#[test]
	fn a_move_reported_after_its_new_voice_server_is_followed() {
		let runtime = Runtime::new().unwrap();
		let mut state = test_support::demo_state();
		state.demo = false;
		state.gateway_connected = true;
		state.start_call(Id(25), false).unwrap();
		let request = state.voice.active.as_ref().unwrap().request;
		let server = |channel, token: &str, endpoint: Option<&str>| {
			Event::Voice(voice::Event::Server {
				request,
				channel,
				negotiation_revision: Some(3),
				token: Some(Secret::new(token.into()).unwrap()),
				endpoint: endpoint.map(str::to_owned),
			})
		};
		let moved = Some("moved.discord.media");
		let mut manager = Voice::default();
		manager.begin(&state, false).unwrap();
		let pending = manager.pending.take().unwrap();
		manager.live = Some(established_live(&runtime, pending, request));
		// An admin move (unverified order): the gateway still labels the new server with the
		// old channel, and the move follows.
		assert!(
			manager
				.observe(&mut state, &mut server(Id(25), "moved", moved))
				.is_none()
		);
		assert!(manager.live.is_some(), "the call waits for the move");
		let mut event = Event::Voice(voice::Event::Moved {
			from: Id(25),
			channel: Id(37),
			request,
		});
		assert!(manager.observe(&mut state, &mut event).is_none());
		let Event::Voice(event) = event else {
			unreachable!()
		};
		state.apply_voice(event);
		assert_eq!(state.voice.active.as_ref().unwrap().channel, Id(37));
		// The gateway names the server again for the new channel, and media follows the move.
		assert!(
			manager
				.observe(&mut state, &mut server(Id(37), "moved", moved))
				.is_none()
		);
		assert!(manager.live.is_none());
		let pending = manager
			.pending
			.as_ref()
			.expect("media restarts for the move");
		assert_eq!(pending.channel, Id(37));
		assert!(pending.session.is_some());
		assert!(pending.server.as_ref().is_some_and(|(token, endpoint)| {
			token.expose() == "moved" && endpoint == "moved.discord.media"
		}));
		// Right after a rejoin recovered the call, Discord closing the old socket for a move
		// still waits for the move instead of giving up, even when the gateway has nothing to
		// show yet (it holds back a server named for the move's channel).
		let pending = manager.pending.take().unwrap();
		manager.live = Some(established_live(&runtime, pending, request));
		state.voice.active.as_mut().unwrap().phase = Phase::Connected;
		manager.rejoin = Some(Rejoin {
			generation: state.generation,
			channel: Id(37),
			attempt: 1,
			at: None,
			recovered: Some(Instant::now()),
			camera: false,
			departed: false,
			departure_confirmed: false,
			local_join_cued: true,
		});
		let live = manager.live.as_ref().unwrap();
		live.failure
			.set(discord_voice::DISCONNECTED_BY_DISCORD)
			.unwrap();
		let mut ui = ui::MessagingUi::default();
		let ctx = egui::Context::default();
		assert!(manager.poll(&runtime, &mut state, &mut ui, &ctx).is_none());
		assert!(manager.live.is_some() && manager.rejoin.is_some());
		manager.rejoin = None;
		// Without a move, the new server ends the call once the grace has passed.
		let live = manager.live.take().unwrap();
		let pending = Pending {
			generation: live.generation,
			channel: live.channel,
			request,
			ring: false,
			user: live.user,
			peer: live.peer,
			guild: Some(Id(10)),
			session: None,
			negotiation_revision: None,
			server: None,
			started: Instant::now(),
			failed_candidate: false,
			failure: None,
			followed_move: false,
			local_join_cued: false,
		};
		manager.live = Some(established_live(&runtime, pending, request));
		assert!(
			manager
				.observe(&mut state, &mut server(Id(37), "next", moved))
				.is_none()
		);
		let _ = manager.poll(&runtime, &mut state, &mut ui, &ctx);
		assert!(manager.live.is_some(), "still within the grace");
		manager.live.as_mut().unwrap().server_changed = Instant::now().checked_sub(MOVE_GRACE);
		let _ = manager.poll(&runtime, &mut state, &mut ui, &ctx);
		assert!(manager.live.is_none());
		assert_eq!(state.voice.active.as_ref().unwrap().phase, Phase::Failed);
		// A null endpoint drops the old server, which no move can follow: it ends at once.
		let mut state = test_support::demo_state();
		state.demo = false;
		state.gateway_connected = true;
		state.start_call(Id(25), false).unwrap();
		let request = state.voice.active.as_ref().unwrap().request;
		// A new manager: the old one may still be closing the previous call's audio devices.
		let mut manager = Voice::default();
		manager.begin(&state, false).unwrap();
		let pending = manager.pending.take().unwrap();
		manager.live = Some(established_live(&runtime, pending, request));
		let mut dropped = Event::Voice(voice::Event::Server {
			request,
			channel: Id(25),
			negotiation_revision: Some(4),
			token: Some(Secret::new("next".into()).unwrap()),
			endpoint: None,
		});
		assert_eq!(
			manager.observe(&mut state, &mut dropped),
			Some(SERVER_CHANGED)
		);
	}

	#[test]
	fn observe_retires_an_invalidated_candidates_card_error_before_a_later_failure() {
		let mut state = test_support::demo_state();
		state.demo = false;
		state.gateway_connected = true;
		state.start_call(Id(22), false).unwrap();
		let request = state.voice.active.as_ref().unwrap().request;
		let mut manager = Voice::default();
		manager.begin(&state, false).unwrap();
		let reason = "SOCKS5 UDP ASSOCIATE rejected by the proxy";
		let pending = manager.pending.as_mut().unwrap();
		pending.session = Some(Secret::new("synthetic-session".into()).unwrap());
		pending.server = Some((
			Secret::new("synthetic-token".into()).unwrap(),
			"synthetic.discord.media".into(),
		));
		pending.negotiation_revision = Some(1);
		pending.failure = Some(reason);
		state.voice.active.as_mut().unwrap().phase = Phase::Securing;
		state.voice.active.as_mut().unwrap().error = Some(reason);
		// A changed candidate invalidates the parked one: observe retires the card
		// error immediately, before any later event in the same batch can fail the
		// call and get_or_insert would keep the stale reason on the terminal card.
		let mut changed = Event::Voice(voice::Event::Server {
			request,
			channel: Id(22),
			negotiation_revision: Some(2),
			token: Some(Secret::new("renewed-token".into()).unwrap()),
			endpoint: Some("renewed.discord.media".into()),
		});
		assert!(manager.observe(&mut state, &mut changed).is_none());
		assert_eq!(manager.pending.as_ref().unwrap().failure, None);
		assert_eq!(state.voice.active.as_ref().unwrap().error, None);
		// A gateway resync between candidates passes through observe too; it must
		// not fail anything or resurrect the retired reason.
		let mut resync = Event::Resync;
		assert!(manager.observe(&mut state, &mut resync).is_none());
		// The confirmation report a resync produces (voice signaling offline) can
		// arrive before the next poll: the call fails, and the card reports that
		// reason instead of the retired SOCKS one.
		let message = "Call confirmation was not sent; voice signaling is disconnected";
		let mut report = Event::Voice(voice::Event::SessionConfirmationFailed {
			channel: Id(22),
			request,
			revision: 2,
			message,
		});
		assert_eq!(manager.observe(&mut state, &mut report), Some(message));
		assert!(manager.fail_or_rejoin(&mut state, message).is_some());
		let call = state.voice.active.as_ref().unwrap();
		assert_eq!(call.phase, Phase::Failed);
		assert_eq!(call.error, Some(message));
	}
	#[test]
	fn rejoin_scheduling_retires_the_failed_candidates_card_error() {
		let mut state = test_support::demo_state();
		state.demo = false;
		state.gateway_connected = true;
		state.start_call(Id(22), false).unwrap();
		let mut manager = Voice::default();
		manager.begin(&state, false).unwrap();
		let reason = "SOCKS5 UDP ASSOCIATE rejected by the proxy";
		let pending = manager.pending.as_mut().unwrap();
		pending.session = Some(Secret::new("synthetic-session".into()).unwrap());
		pending.server = Some((
			Secret::new("synthetic-token".into()).unwrap(),
			"synthetic.discord.media".into(),
		));
		pending.negotiation_revision = Some(1);
		pending.failure = Some(reason);
		state.voice.active.as_mut().unwrap().phase = Phase::Securing;
		state.voice.active.as_mut().unwrap().error = Some(reason);
		// The joined call's media dropped and its replacement candidate parked with
		// the SOCKS failure on the card; scheduling the next rejoin retires that
		// candidate, and the card error it owned goes with it.
		manager.rejoin = Some(Rejoin {
			generation: state.generation,
			channel: Id(22),
			attempt: 1,
			at: None,
			recovered: None,
			camera: false,
			departed: false,
			departure_confirmed: false,
		});
		assert!(manager.fail_or_rejoin(&mut state, reason).is_none());
		let call = state.voice.active.as_ref().unwrap();
		assert_eq!(call.error, None);
		assert_eq!(manager.rejoin.as_ref().unwrap().attempt, 2);
		assert_eq!(call.reconnecting, Some((2, reason)));
		// Once the attempts are spent the fresh terminal reason fills the retired slot
		// instead of the stale SOCKS one, because the Failed event only inserts into it.
		manager.rejoin.as_mut().unwrap().attempt = voice::MAX_REJOIN_ATTEMPTS;
		assert!(
			manager
				.fail_or_rejoin(&mut state, JOIN_TIMEOUT_MESSAGE)
				.is_some()
		);
		let call = state.voice.active.as_ref().unwrap();
		assert_eq!(call.phase, Phase::Failed);
		assert_eq!(call.error, Some(JOIN_TIMEOUT_MESSAGE));
	}
	#[test]
	fn takeover_join_reconciles_both_credential_orders_and_rejects_stale_transport_readiness() {
		for server_first in [false, true] {
			let mut state = test_support::demo_state();
			state.demo = false;
			state.start_call(Id(22), true).unwrap();
			let request = state.voice.active.as_ref().unwrap().request;
			let mut manager = Voice::default();
			manager.begin(&state, true).unwrap();
			let started = manager.pending.as_ref().unwrap().started;
			let session = |id: &str, revision| {
				Event::Voice(voice::Event::State {
					request: Some(request),
					guild: None,
					member: None,
					server_muted: false,
					server_deafened: false,
					channel: Some(Id(22)),
					user: Id(1),
					session: Some(Secret::new(id.into()).unwrap()),
					negotiation_revision: Some(revision),
					muted: false,
					deafened: false,
					video: false,
					streaming: false,
					suppressed: false,
					request_to_speak: false,
				})
			};
			let server = || {
				Event::Voice(voice::Event::Server {
					channel: Id(22),
					request,
					token: Some(Secret::new("synthetic-token".into()).unwrap()),
					endpoint: Some("synthetic.discord.media".into()),
					negotiation_revision: Some(1),
				})
			};
			if server_first {
				assert!(manager.observe(&mut state, &mut server()).is_none());
			}
			assert!(
				manager
					.observe(&mut state, &mut session("existing-client", 1))
					.is_none()
			);
			if !server_first {
				assert!(manager.observe(&mut state, &mut server()).is_none());
			}
			// An attempted but unconfirmed old candidate failed; duplicates must not retry it.
			manager.pending.as_mut().unwrap().failed_candidate = true;
			assert!(
				manager
					.observe(&mut state, &mut session("existing-client", 1))
					.is_none()
			);
			assert!(manager.pending.as_ref().unwrap().failed_candidate);
			assert!(manager.observe(&mut state, &mut server()).is_none());
			assert!(manager.pending.as_ref().unwrap().failed_candidate);
			assert!(manager.pending.as_ref().unwrap().changed(
				match &session("local-candidate", 2) {
					Event::Voice(event) => event,
					_ => unreachable!(),
				}
			));
			assert!(
				manager
					.observe(&mut state, &mut session("local-candidate", 2))
					.is_none()
			);
			let pending = manager.pending.as_ref().unwrap();
			assert!(!pending.failed_candidate);
			assert_eq!(pending.started, started); // Candidate replacement does not extend the 30s attempt.
			assert_eq!(
				pending.session.as_ref().unwrap().expose(),
				"local-candidate"
			);
			assert!(pending.confirm_transport(1).is_none());
			assert!(
				matches!(pending.confirm_transport(2), Some(Command::Voice(voice::Command::ConfirmSession { channel:Id(22), request: r, revision:2 })) if r == request)
			);
			for (channel, attempt, candidate, expected) in [
				(Id(22), request, 1, false),
				(Id(22), request + 1, 2, false),
				(Id(23), request, 2, false),
				(Id(22), request, 2, true),
			] {
				let confirmed = pending.accepts_confirmation(channel, attempt, candidate);
				assert_eq!(confirmed, expected);
				assert_eq!(negotiated_media(confirmed, true), expected);
				assert!(!negotiated_media(confirmed, false));
				for phase in [Phase::Waiting, Phase::Connected] {
					assert_eq!(
						negotiated_phase(confirmed, phase),
						if expected { phase } else { Phase::Securing }
					);
				}
			}
			// Confirmation belongs to a running transport, never a merely pending candidate.
			assert!(
				manager
					.observe(
						&mut state,
						&mut Event::Voice(voice::Event::SessionConfirmed {
							channel: Id(22),
							request,
							revision: 1
						})
					)
					.is_none()
			);
			assert!(manager.pending.is_some() && manager.live.is_none());
			// With closing devices, complete replacement credentials must not open another worker.
			let (closing, receive) = mpsc::channel();
			manager.retiring = Some(receive);
			let runtime = Runtime::new().unwrap();
			let mut view = ui::MessagingUi::default();
			let ctx = egui::Context::default();
			assert!(
				manager
					.poll(&runtime, &mut state, &mut view, &ctx)
					.is_none()
			);
			assert!(
				manager.pending.is_some() && manager.live.is_none() && manager.retiring.is_some()
			);
			manager.pending.as_mut().unwrap().started = Instant::now() - Duration::from_secs(31);
			assert!(
				manager
					.pending
					.as_ref()
					.unwrap()
					.confirm_transport(2)
					.is_none()
			);
			assert!(
				matches!(manager.poll(&runtime, &mut state, &mut view, &ctx), Some(Command::Voice(voice::Command::AbandonSession { channel:Id(22), request:r })) if r == request)
			);
			assert!(manager.pending.is_none() && manager.live.is_none());
			drop(closing);
			manager.stop();
		}
	}
	#[test]
	fn unconfirmed_startup_failure_abandons_locally_and_established_failure_keeps_hangup() {
		let mut state = test_support::demo_state();
		state.demo = false;
		state.start_call(Id(22), false).unwrap();
		let request = state.voice.active.as_ref().unwrap().request;
		let mut manager = Voice::default();
		manager.begin(&state, false).unwrap();
		assert!(
			matches!(manager.give_up_rejoin(&mut state, "Synthetic startup failure", false), Some(Command::Voice(voice::Command::AbandonSession { channel:Id(22), request:r })) if r == request)
		);
		assert!(manager.pending.is_none() && manager.live.is_none());
		assert!(
			matches!(end_negotiation(Id(22), request, true), voice::Command::Leave { channel:Id(22), request:r } if r == request)
		);
	}
	#[test]
	fn negotiation_requires_matching_request_owner_and_session_without_opening_devices() {
		let mut state = test_support::demo_state();
		state.demo = false;
		state.start_call(Id(22), true).unwrap();
		let request = state.voice.active.as_ref().unwrap().request;
		let mut manager = Voice::default();
		manager.begin(&state, true).unwrap();
		let mut stale = Event::Voice(voice::Event::Server {
			channel: Id(22),
			request: request + 1,
			token: Some(Secret::new("synthetic-token".into()).unwrap()),
			endpoint: Some("synthetic.discord.media".into()),
			negotiation_revision: Some(1),
		});
		assert!(manager.observe(&mut state, &mut stale).is_none());
		assert!(manager.pending.as_ref().unwrap().server.is_none());
		let mut server = Event::Voice(voice::Event::Server {
			channel: Id(22),
			request,
			token: Some(Secret::new("synthetic-token".into()).unwrap()),
			endpoint: Some("synthetic.discord.media".into()),
			negotiation_revision: Some(1),
		});
		assert!(manager.observe(&mut state, &mut server).is_none());
		assert!(manager.pending.as_ref().unwrap().server.is_some());
		let session = |user, id: &str| {
			Event::Voice(voice::Event::State {
				request: Some(request),
				guild: None,
				member: None,
				server_muted: false,
				server_deafened: false,
				channel: Some(Id(22)),
				user: Id(user),
				session: Some(Secret::new(id.into()).unwrap()),
				negotiation_revision: Some(if id == "changed-session" { 2 } else { 1 }),
				muted: false,
				deafened: false,
				video: false,
				streaming: false,
				suppressed: false,
				request_to_speak: false,
			})
		};
		assert!(
			manager
				.observe(&mut state, &mut session(2, "other-session"))
				.is_none()
		);
		assert!(manager.pending.as_ref().unwrap().session.is_none());
		assert!(
			manager
				.observe(&mut state, &mut session(1, "synthetic-session"))
				.is_none()
		);
		assert!(
			manager
				.observe(&mut state, &mut session(1, "changed-session"))
				.is_none()
		);
		assert_eq!(
			manager
				.pending
				.as_ref()
				.unwrap()
				.session
				.as_ref()
				.unwrap()
				.expose(),
			"changed-session"
		);
		assert_eq!(
			manager.pending.as_ref().unwrap().negotiation_revision,
			Some(2)
		);
		assert!(manager.live.is_none());
		manager.stop();
		assert!(manager.pending.is_none());
	}

	#[test]
	fn stage_suppressed_listener_keeps_microphone_muted() {
		let mut state = test_support::voice_demo_state();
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
		{
			let call = state.voice.active.as_mut().unwrap();
			call.channel = Id(38);
			call.muted = false;
			call.server_muted = false;
			call.deafened = false;
			call.server_deafened = false;
			call.suppressed = true;
		}
		let ui = ui::MessagingUi::default();
		assert!(microphone_muted(
			&state,
			state.voice.active.as_ref().unwrap(),
			&ui
		));
		// Pending speaker invitation keeps microphone muted until accepted.
		{
			let call = state.voice.active.as_mut().unwrap();
			call.suppressed = false;
			call.request_to_speak = true;
		}
		assert!(microphone_muted(
			&state,
			state.voice.active.as_ref().unwrap(),
			&ui
		));
		state.voice.active.as_mut().unwrap().request_to_speak = false;
		assert!(!microphone_muted(
			&state,
			state.voice.active.as_ref().unwrap(),
			&ui
		));

		// Stage call cues suppress initial join and membership join/leave sounds while keeping
		// screen-share cues active.
		let mut cues = CallCues::default();
		let owner = voice::Participant {
			user: Id(1),
			muted: false,
			deafened: false,
			server_muted: false,
			server_deafened: false,
			video: false,
			streaming: false,
			suppressed: true,
			request_to_speak: false,
		};
		let mut peer = voice::Participant {
			user: Id(2),
			suppressed: false,
			..owner
		};
		assert_eq!(
			cues.poll_with_policy(true, true, Id(1), &[owner], true, true),
			None
		);
		assert_eq!(
			cues.poll_with_policy(true, true, Id(1), &[owner, peer], true, true),
			None
		);
		peer.streaming = true;
		assert_eq!(
			cues.poll_with_policy(true, true, Id(1), &[owner, peer], true, true),
			Some(Sound::ScreenShareOn)
		);
		assert_eq!(
			cues.poll_with_policy(true, true, Id(1), &[owner], true, true),
			None
		);
	}

	#[test]
	fn stage_transport_only_media_ready_hides_privacy_code_and_reaches_connected_phase() {
		let runtime = Runtime::new().unwrap();
		let mut state = test_support::demo_state();
		state.demo = false;
		state.gateway_connected = true;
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
		assert!(state.is_stage_channel(Id(38)));
		assert!(!state.is_stage_channel(Id(25)));
		state.start_call(Id(38), false).unwrap();
		let request = state.voice.active.as_ref().unwrap().request;
		let mut manager = Voice::default();
		manager.begin(&state, false).unwrap();
		let pending = manager.pending.take().unwrap();
		let (notice_tx, events) = mpsc::sync_channel(8);
		let mut live = established_live(&runtime, pending, request);
		live.stage = true;
		manager.begin(&state, false).unwrap();
		live.negotiation = manager.pending.take();
		live.media_ready = false;
		live.waiting_for_peer = true;
		live.events = events;
		manager.live = Some(live);
		let mut ui = ui::MessagingUi::default();
		ui.voice_privacy_code = Some("stale-code".into());
		let ctx = egui::Context::default();
		notice_tx.send(Notice::MediaReady(None)).unwrap();
		assert!(manager.poll(&runtime, &mut state, &mut ui, &ctx).is_none());
		let live = manager.live.as_ref().unwrap();
		assert!(live.media_ready);
		assert!(!live.waiting_for_peer);
		assert_eq!(ui.voice_privacy_code, None);
		assert!(
			!live
				.audio
				.gate
				.ready
				.load(std::sync::atomic::Ordering::Acquire)
		);
		assert_eq!(
			device_open_phase(live.media_ready, live.waiting_for_peer),
			Phase::OpeningAudio
		);
		assert!(media_connected(
			true,
			true,
			live.media_ready,
			live.waiting_for_peer
		));
		assert!(!media_connected(
			false,
			true,
			live.media_ready,
			live.waiting_for_peer
		));
		assert!(!media_connected(
			true,
			false,
			live.media_ready,
			live.waiting_for_peer
		));
		assert_eq!(device_open_phase(true, true), Phase::Waiting);
		assert!(!media_connected(true, true, true, true));

		// Moving from a Stage channel to a regular guild voice channel must retire the
		// stage-permitted transport immediately and clear any cached privacy code.
		ui.voice_privacy_code = Some("stale-code".into());
		let mut moved = Event::Voice(voice::Event::Moved {
			from: Id(38),
			channel: Id(25),
			request,
		});
		assert!(manager.observe(&state, &mut moved).is_none());
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: moved,
		});
		assert!(manager.live.is_none());
		assert_eq!(manager.pending.as_ref().map(|p| p.channel), Some(Id(25)));
		assert!(manager.poll(&runtime, &mut state, &mut ui, &ctx).is_none());
		assert_eq!(ui.voice_privacy_code, None);

		// Moving from a regular guild voice channel into a Stage channel also restarts
		// media across the security boundary and clears any prior privacy code.
		let pending = manager.pending.take().unwrap();
		let mut regular_live = established_live(&runtime, pending, request);
		regular_live.stage = false;
		manager.live = Some(regular_live);
		ui.voice_privacy_code = Some("dave-code".into());
		let mut moved_to_stage = Event::Voice(voice::Event::Moved {
			from: Id(25),
			channel: Id(38),
			request,
		});
		assert!(manager.observe(&state, &mut moved_to_stage).is_none());
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: moved_to_stage,
		});
		assert!(manager.live.is_none());
		assert_eq!(manager.pending.as_ref().map(|p| p.channel), Some(Id(38)));
		assert!(manager.poll(&runtime, &mut state, &mut ui, &ctx).is_none());
		assert_eq!(ui.voice_privacy_code, None);

		// Camera preview stays allowed for a Stage speaker during an in-place Stage
		// transport-only resume (ConnectingTransport with connected_at and no active
		// rejoin), while remaining blocked for suppressed audience, initial connect,
		// active rejoin, and non-Stage transport connect.
		{
			let active = state.voice.active.as_mut().unwrap();
			active.channel = Id(38);
			active.phase = Phase::ConnectingTransport;
			active.connected_at = Some(Instant::now());
			active.reconnecting = None;
			active.suppressed = true;
		}
		assert!(!camera_preview_allowed(&state));
		state.voice.active.as_mut().unwrap().suppressed = false;
		assert!(camera_preview_allowed(&state));
		state.voice.active.as_mut().unwrap().connected_at = None;
		assert!(!camera_preview_allowed(&state));
		{
			let active = state.voice.active.as_mut().unwrap();
			active.connected_at = Some(Instant::now());
			active.reconnecting = Some((1, "Reconnecting"));
		}
		assert!(!camera_preview_allowed(&state));
		{
			let active = state.voice.active.as_mut().unwrap();
			active.reconnecting = None;
			active.channel = Id(25);
		}
		assert!(!camera_preview_allowed(&state));
		manager.pending.as_mut().unwrap().channel = Id(25);

		// A non-Stage call must fail closed if transport-only readiness ever arrives.
		let pending = manager.pending.take().unwrap();
		let (notice_tx, events) = mpsc::sync_channel(8);
		let mut live = established_live(&runtime, pending, request);
		live.stage = false;
		live.media_ready = false;
		live.events = events;
		manager.live = Some(live);
		notice_tx.send(Notice::MediaReady(None)).unwrap();
		let _ = manager.poll(&runtime, &mut state, &mut ui, &ctx);
		assert_eq!(
			state.voice.active.as_ref().and_then(|c| c.error),
			Some("Required DAVE version 1 encryption was not negotiated")
		);
		assert!(manager.live.is_none());
		assert_eq!(ui.voice_privacy_code, None);
		// A followed move waits for the destination kind, and rejoins for fresh
		// credentials instead of failing when Discord never re-names the server.
		manager.rejoin = None;
		manager.retiring = None;
		state.voice.active.as_mut().unwrap().phase = Phase::Connected;
		state.voice.active.as_mut().unwrap().channel = Id(99);
		manager.pending = Some(Pending {
			generation: state.generation,
			channel: Id(99),
			request,
			ring: false,
			user: Id(1),
			peer: None,
			guild: Some(Id(10)),
			session: Some(Secret::new("synthetic-session".into()).unwrap()),
			negotiation_revision: Some(3),
			server: Some((
				Secret::new("synthetic-token".into()).unwrap(),
				"voice.discord.media".into(),
			)),
			started: Instant::now(),
			failed_candidate: false,
			followed_move: true,
			local_join_cued: true,
		});
		let _ = manager.poll(&runtime, &mut state, &mut ui, &ctx);
		assert!(manager.pending.is_some() && manager.live.is_none());
		assert_eq!(
			state.voice.active.as_ref().unwrap().phase,
			Phase::ConnectingTransport
		);
		let pending = manager.pending.as_mut().unwrap();
		pending.channel = Id(25);
		pending.started = Instant::now()
			.checked_sub(MOVE_WINDOW + Duration::from_secs(1))
			.unwrap();
		state.voice.active.as_mut().unwrap().channel = Id(25);
		let _ = manager.poll(&runtime, &mut state, &mut ui, &ctx);
		assert!(manager.rejoin.is_some());
		manager.stop();
	}
}
