use crate::{
	Controls, Frame, Status,
	activity::{Announcement, Speaking},
	crypto::{Dave, Encryption, Identity, MAX_MEMBERS, MAX_PACKET, MAX_SIGNAL, MODE},
	diagnostics::{Signal, Video},
	video_codec::Codec,
	video_receive::{
		DecoderQueue, Encoded, Receivers, VideoSink, offer, pli, remove as remove_decoder,
		retain_sources, spawn_decoder,
	},
};
use client_core::voice::VoiceConnection;
use futures_util::{SinkExt, StreamExt};
use opus2::{Application, Bitrate, Channels, Encoder, SoftClip};
use serde_json::{Value, json};
use std::{
	net::{IpAddr, SocketAddr},
	sync::{
		Arc,
		atomic::{AtomicBool, Ordering},
		mpsc::{Receiver, SyncSender},
	},
	time::Duration,
};
use tokio::{
	net::UdpSocket,
	sync::watch,
	time::{Instant, MissedTickBehavior, timeout},
};
use tokio_tungstenite::{
	WebSocketStream,
	tungstenite::{Message, protocol::WebSocketConfig},
};
use zeroize::Zeroizing;
type Socket = WebSocketStream<wreq::Upgraded>;
/// Time a sole member gives the roster announcement before waiting for a peer.
const PEER_GRACE: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, PartialEq, Eq)]
enum MediaSecurity {
	Negotiating,
	Dave,
	StageTransportOnly,
}
impl MediaSecurity {
	fn is_transport_only(self) -> bool {
		self == Self::StageTransportOnly
	}
}

fn negotiation_timeout(
	hello: bool,
	transport: bool,
	key: bool,
	dave: &Dave,
	resuming: bool,
) -> &'static str {
	if resuming {
		"Discord voice resume acknowledgement timed out; rejoin the call"
	} else if !hello {
		"Discord voice Hello timed out; rejoin the call"
	} else if !transport {
		"Discord voice Ready timed out; rejoin the call"
	} else if !key {
		"Discord voice protocol selection timed out; no transport key was received"
	} else if dave.session.is_ready() && dave.transitioning() {
		"Discord DAVE transition execution timed out; no audio was enabled"
	} else {
		"Discord DAVE group negotiation timed out; no accepted commit or welcome was received"
	}
}

fn endpoint(raw: &str) -> Result<String, &'static str> {
	let raw = raw.trim();
	if raw.is_empty()
		|| raw.len() > 256
		|| raw
			.bytes()
			.any(|byte| byte.is_ascii_control() || byte.is_ascii_whitespace())
		|| raw.contains('@')
		|| raw.contains('?')
		|| raw.contains('#')
		|| raw.contains('\\')
	{
		return Err("Invalid Discord voice endpoint");
	}
	// Preserve routing paths when adding the protocol version. Validate the parsed
	// host rather than treating every slash as an invalid authority.
	let address = if raw.contains("://") {
		raw.to_owned()
	} else if raw.starts_with("//") {
		format!("wss:{raw}")
	} else {
		format!("wss://{raw}")
	};
	let mut url = url::Url::parse(&address).map_err(|_| "Invalid Discord voice endpoint")?;
	let host = url.host_str().ok_or("Missing Discord voice host")?;
	if url.scheme() != "wss"
		|| !host.ends_with(".discord.media")
		|| url.username() != ""
		|| url.password().is_some()
	{
		return Err("Voice endpoint is outside Discord media");
	}
	url.set_query(Some("v=8"));
	Ok(url.into())
}
fn public_ip(ip: IpAddr) -> bool {
	match ip {
		IpAddr::V4(ip) => {
			!ip.is_private()
				&& !ip.is_loopback()
				&& !ip.is_link_local()
				&& !ip.is_broadcast()
				&& !ip.is_multicast()
				&& !ip.is_unspecified()
				&& !ip.is_documentation()
				&& ip.octets()[0] != 0
				&& ip.octets()[0] < 240
				&& !(ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1]))
		}
		IpAddr::V6(ip) => {
			!ip.is_loopback()
				&& !ip.is_unspecified()
				&& !ip.is_multicast()
				&& !ip.is_unique_local()
				&& !ip.is_unicast_link_local()
				&& ip.to_ipv4_mapped().is_none()
				&& !(ip.segments()[0] == 0x2001 && ip.segments()[1] == 0xdb8)
		}
	}
}
async fn send(ws: &mut Socket, message: Message) -> Result<(), &'static str> {
	timeout(Duration::from_secs(5), ws.send(message))
		.await
		.map_err(|_| "Voice signaling write timed out")?
		.map_err(|_| "Voice signaling disconnected")
}
async fn json_send(ws: &mut Socket, value: Value) -> Result<(), &'static str> {
	send(ws, Message::Text(value.to_string().into())).await
}
/// Media datagrams are lossy by design. A full send buffer, a network roam or a stray
/// ICMP unreachable (which Windows reports on the next send of a connected socket) drops
/// one packet; only a path that keeps failing for `UDP_OUTAGE` ends the call.
/// Never wait for socket capacity here: that would stall audio, signaling and feedback.
const UDP_OUTAGE: Duration = Duration::from_secs(10);
#[derive(Default)]
struct UdpFailures(Option<Instant>);
impl UdpFailures {
	fn send(
		&mut self,
		socket: &UdpSocket,
		data: &[u8],
		outage: &'static str,
	) -> Result<(), &'static str> {
		self.try_send(socket, data, outage).map(|_| ())
	}
	/// Like `send`, but reports whether the datagram left; a dropped one is still tolerated
	/// until the outage window expires.
	fn try_send(
		&mut self,
		socket: &UdpSocket,
		data: &[u8],
		outage: &'static str,
	) -> Result<bool, &'static str> {
		if socket.try_send(data).is_ok() {
			self.0 = None;
			return Ok(true);
		}
		let now = Instant::now();
		if now.duration_since(*self.0.get_or_insert(now)) >= UDP_OUTAGE {
			return Err(outage);
		}
		Ok(false)
	}
}
/// Receive errors that describe one lost or rejected datagram rather than a dead socket.
fn transient_receive(error: &std::io::Error) -> bool {
	// WSAEMSGSIZE: Windows fails an oversized datagram instead of truncating it.
	const WSAEMSGSIZE: i32 = 10040;
	matches!(
		error.kind(),
		std::io::ErrorKind::ConnectionReset
			| std::io::ErrorKind::ConnectionRefused
			| std::io::ErrorKind::Interrupted
	) || (cfg!(windows) && error.raw_os_error() == Some(WSAEMSGSIZE))
}
// Native voice UDP ping: signaling heartbeats alone do not maintain an idle
// media path (notably a receive-only stream or a muted call).
fn udp_keepalive(
	socket: &UdpSocket,
	failures: &mut UdpFailures,
	sequence: &mut u32,
) -> Result<(), &'static str> {
	*sequence = sequence.wrapping_add(1);
	let mut packet = [0x13, 0x37, 0xca, 0xfe, 0, 0, 0, 0];
	packet[4..].copy_from_slice(&sequence.to_le_bytes());
	failures.send(socket, &packet, "Voice UDP keepalive failed")
}
fn number(data: &Value, key: &str) -> Result<u64, &'static str> {
	data[key].as_u64().ok_or("Malformed voice signaling field")
}
fn id(data: &Value, key: &str) -> Result<u64, &'static str> {
	data[key]
		.as_str()
		.and_then(|v| v.parse().ok())
		.filter(|v| *v != 0)
		.ok_or("Malformed voice participant")
}
fn transition(data: &Value) -> Result<u16, &'static str> {
	u16::try_from(number(data, "transition_id")?).map_err(|_| "Invalid voice transition")
}
/// Restarts the camera prediction chain for a DAVE transition, group change or resume,
/// and asks the encoder for an IDR right away. The request bypasses the feedback
/// throttle: an IDR requested just before may have been discarded by the restart.
/// The throttle is also cleared, not armed: while the call is resuming or securing,
/// pictures (including that IDR) are dropped before the chain sees them, so the first
/// predicted picture rejected once sending resumes must be able to ask again at once.
fn restart_camera(
	video: &mut crate::camera_video::Sender,
	keyframe_at: &mut Instant,
	request_keyframe: impl FnOnce(),
) {
	video.restart();
	request_keyframe();
	*keyframe_at = Instant::now();
}
fn h264_negotiated(data: &Value) -> bool {
	data["video_codec"]
		.as_str()
		.is_some_and(|codec| codec.eq_ignore_ascii_case("H264"))
}
/// Unofficial Go Live codec signaling; payload assignments are chosen by this client.
/// H.264 and, when available, AV1 can be sent; H.265 remains receive-only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct OfferedCodecs {
	encode: [bool; 3],
	decode: [bool; 3],
}
impl OfferedCodecs {
	fn from_codecs(codecs: &[Value]) -> Self {
		let mut offered = Self::default();
		for value in codecs {
			let Some(codec) = value["name"].as_str().and_then(Codec::from_name) else {
				continue;
			};
			let index = codec_index(codec);
			offered.encode[index] = value["encode"].as_bool().unwrap_or(false);
			offered.decode[index] = value["decode"].as_bool().unwrap_or(false);
		}
		offered
	}

	fn contains(self, codec: Codec, sending: bool) -> bool {
		let index = codec_index(codec);
		// A server that lists only audio still accepts H.264, the mandatory video codec.
		let offered = if sending {
			self.encode[index]
		} else {
			self.decode[index]
		};
		offered || codec == Codec::H264
	}

	fn withdraw_av1(&mut self) {
		self.encode[codec_index(Codec::Av1)] = false;
	}
}

const fn codec_index(codec: Codec) -> usize {
	match codec {
		Codec::H264 => 0,
		Codec::H265 => 1,
		Codec::Av1 => 2,
	}
}

fn sending_codec(requested: Codec, av1_encode: bool) -> Codec {
	if requested == Codec::Av1 && av1_encode {
		Codec::Av1
	} else {
		Codec::H264
	}
}

fn stream_codecs(sending: Option<Codec>, receiving: bool, hevc: bool, av1: bool) -> Vec<Value> {
	let receiving_only = sending.is_none();
	let receive_av1 = receiving_only && receiving && av1;
	let receive_hevc = receiving_only && receiving && hevc;
	let sending_av1 = sending == Some(Codec::Av1);
	let mut codecs = vec![json!({"name":"opus","type":"audio","priority":1000,"payload_type":120})];
	if sending_av1 {
		codecs.push(json!({"name":"AV1","type":"video","priority":1000,"payload_type":105,"rtx_payload_type":106,"encode":true,"decode":false}));
	} else if receive_av1 {
		codecs.push(json!({"name":"AV1","type":"video","priority":1000,"payload_type":105,"rtx_payload_type":106,"encode":false,"decode":true}));
	}
	if receive_hevc {
		codecs.push(json!({"name":"H265","type":"video","priority":if receive_av1 {2000}else{1000},"payload_type":103,"rtx_payload_type":104,"encode":false,"decode":true}));
	}
	let priority = match sending {
		Some(Codec::Av1) => 2000,
		Some(Codec::H264 | Codec::H265) => 1000,
		None if receive_av1 => 3000,
		None if receive_hevc => 2000,
		None => 1000,
	};
	let encode = matches!(sending, Some(Codec::H264 | Codec::Av1));
	let decode = receiving_only && receiving;
	codecs.push(json!({"name":"H264","type":"video","priority":priority,"payload_type":101,"rtx_payload_type":102,"encode":encode,"decode":decode}));
	codecs
}

fn stream_codec(data: &Value, offered: &OfferedCodecs, sending: bool) -> Option<Codec> {
	let codec = Codec::from_name(data["video_codec"].as_str()?)?;
	offered.contains(codec, sending).then_some(codec)
}

fn negotiated_sender_codec(current: Codec, offered: Option<Codec>) -> (Codec, bool) {
	let next = offered.unwrap_or(current);
	(next, next != current)
}

fn can_send_frame(frame: Codec, keyframe: bool, sending: Codec, awaiting_keyframe: bool) -> bool {
	frame == sending && (!awaiting_keyframe || keyframe)
}
fn switch_send_codec(
	video: Option<&crate::screen::Video>,
	current: &mut Codec,
	next: Codec,
	awaiting_keyframe: &mut bool,
	outgoing: &mut crate::video::Pacer,
	history: &mut crate::video::History,
	outgoing_keyframe: &mut bool,
) -> bool {
	if *current == next {
		return false;
	}
	*current = next;
	if let Some(video) = video {
		video.codec.store(next.payload(), Ordering::Release);
		video.keyframe.store(true, Ordering::Release);
	}
	*awaiting_keyframe = true;
	outgoing.clear();
	history.clear();
	*outgoing_keyframe = false;
	true
}

fn invalid_av1_input(data: &[u8]) -> bool {
	let mut remaining = data;
	let mut first = true;
	let mut temporal_delimiter = false;
	while !remaining.is_empty() {
		let Some(&header) = remaining.first() else {
			return true;
		};
		let kind = (header >> 3) & 15;
		if kind == 5 {
			return true;
		}
		if kind == 2 {
			if temporal_delimiter || !first {
				return true;
			}
			temporal_delimiter = true;
		}
		let header_len = 1 + usize::from(header & 4 != 0);
		let Some(after_header) = remaining.get(header_len..) else {
			return true;
		};
		if header & 2 == 0 {
			return false;
		}
		let Some((length, leb_len)) = crate::video_av1::leb(after_header) else {
			return true;
		};
		let Some(end) = header_len
			.checked_add(leb_len)
			.and_then(|end| end.checked_add(length))
		else {
			return true;
		};
		let Some(next) = remaining.get(end..) else {
			return true;
		};
		remaining = next;
		first = false;
	}
	false
}

fn av1_withdrawal_payload(codecs: &[Value]) -> Value {
	let mut codecs = codecs.to_vec();
	for codec in &mut codecs {
		if codec["name"].as_str() == Some("AV1") {
			codec["encode"] = Value::Bool(false);
		}
	}
	json!({"op":14,"d":{"codecs":codecs}})
}
fn av1_withdrawal_deadline_for(send_codec: Codec, now: Instant) -> Option<Instant> {
	(send_codec == Codec::Av1).then(|| now + Duration::from_secs(5))
}

/// Route authenticated video using our advertised receive payload assignments, not
/// the session's outgoing codec. Return a user only when that source changed format.
pub(super) fn stream_video_packet(
	receivers: &mut Receivers,
	metrics: &mut crate::diagnostics::Metrics,
	hevc: bool,
	av1: bool,
	mut rtp: crate::crypto::Rtp,
) -> Option<(crate::crypto::Rtp, Option<u64>)> {
	let (codec, rtx) = match rtp.payload_type {
		101 => (Codec::H264, false),
		102 => (Codec::H264, true),
		103 if hevc => (Codec::H265, false),
		104 if hevc => (Codec::H265, true),
		105 if av1 => (Codec::Av1, false),
		106 if av1 => (Codec::Av1, true),
		_ => {
			metrics.video(Video::PayloadRejected, 1);
			return None;
		}
	};
	if rtx {
		metrics.video(Video::Rtx, 1);
		let (media, sequence) = receivers.restore_rtx(rtp.ssrc, &mut rtp.payload)?;
		rtp.ssrc = media;
		rtp.sequence = sequence;
		rtp.payload_type = codec.payload();
	}
	metrics.video(Video::Packets, 1);
	metrics.video(
		match codec {
			Codec::H265 => Video::H265Packets,
			Codec::Av1 => Video::Av1Packets,
			Codec::H264 => Video::H264Packets,
		},
		1,
	);
	// Padding advances sequence ordering without selecting a format or retiring video.
	let changed = if rtp.payload.is_empty() {
		None
	} else {
		receivers
			.select_codec(rtp.ssrc, rtp.sequence, codec, rtx)
			.ok()?
	};
	if changed.is_some() {
		metrics.video(Video::CodecSwitches, 1);
	}
	Some((rtp, changed))
}
/// Signaling messages accepted each second. Discord introduces everyone already in a call with
/// a few messages each, all at once.
const MAX_SIGNALS: u16 = 4 * MAX_MEMBERS as u16;
/// Bind every video SSRC of a client announcement (opcode 12) to its user; zero clears them.
/// Sources past the bounded budget stay undecoded instead of ending a large call.
pub(super) fn announce_video(
	receivers: &mut Receivers,
	decoder: &DecoderQueue,
	user: u64,
	data: &Value,
) -> Result<(), &'static str> {
	let ssrc = |value: &Value| value.as_u64().and_then(|v| u32::try_from(v).ok());
	let streams = data
		.get("streams")
		.map(|value| value.as_array().ok_or("Invalid video stream announcement"))
		.transpose()?;
	let primary = data
		.get("video_ssrc")
		.map(|value| ssrc(value).ok_or("Invalid video SSRC"))
		.transpose()?;
	let mut sources = Vec::with_capacity(5);
	if let Some(primary) = primary.filter(|value| *value != 0) {
		sources.push((primary, ssrc(&data["rtx_ssrc"])));
	}
	for stream in streams.into_iter().flatten().take(4) {
		if (stream.get("type").is_none() || stream["type"] == "video")
			&& let Some(value) = ssrc(&stream["ssrc"]).filter(|v| *v != 0)
		{
			sources.push((value, ssrc(&stream["rtx_ssrc"])));
		}
	}
	if streams.is_some() {
		// A present list is the current snapshot; absent lists are partial updates.
		let keep: Vec<_> = sources.iter().map(|(ssrc, _)| *ssrc).collect();
		receivers.retain_user_sources(user, &keep);
	} else if primary == Some(0) {
		receivers.remove(user);
	}
	for (ssrc, rtx) in sources {
		match receivers.announce(user, ssrc) {
			Ok(()) => {}
			Err(crate::video_receive::VIDEO_SOURCE_BUDGET_EXCEEDED) => continue,
			Err(error) => return Err(error),
		}
		if let Some(rtx) = rtx {
			receivers.announce_rtx(ssrc, rtx)?;
		}
	}
	retain_sources(decoder, receivers);
	Ok(())
}
/// Announce a speaker unless the bounded source list is full: excess people stay unheard
/// instead of ending a large call.
fn announce_speaker(
	mixer: &mut crate::mixer::Mixer,
	user: u64,
	ssrc: u32,
) -> Result<(), &'static str> {
	match mixer.announce(user, ssrc) {
		Err(crate::mixer::SOURCE_BUDGET_EXCEEDED) => Ok(()),
		result => result,
	}
}
fn announce_stream_speaker(
	mixer: &mut crate::stream_audio_receive::Audio,
	user: u64,
	ssrc: u32,
) -> Result<(), &'static str> {
	match mixer.announce(user, ssrc) {
		Err(crate::stream_audio_receive::SOURCE_BUDGET_EXCEEDED) => Ok(()),
		result => result,
	}
}
fn discovery_probe(ssrc: u32) -> [u8; 74] {
	let mut probe = [0; 74];
	probe[..4].copy_from_slice(&[0, 1, 0, 70]);
	probe[4..8].copy_from_slice(&ssrc.to_be_bytes());
	probe
}

fn discovery(packet: &[u8], ssrc: u32) -> Result<(IpAddr, u16), &'static str> {
	if packet.len() != 74 || packet[..4] != [0, 2, 0, 70] || packet[4..8] != ssrc.to_be_bytes() {
		return Err("Invalid voice UDP discovery reply");
	}
	let end = packet[8..72]
		.iter()
		.position(|b| *b == 0)
		.ok_or("Invalid voice discovery address")?;
	let address = std::str::from_utf8(&packet[8..8 + end])
		.map_err(|_| "Invalid voice discovery address")?
		.parse()
		.map_err(|_| "Invalid voice discovery address")?;
	let port = u16::from_be_bytes([packet[72], packet[73]]);
	if port == 0 {
		return Err("Invalid voice discovery port");
	}
	Ok((address, port))
}

/// Drop the control sender or abort this future to stop the socket, UDP, codecs and ephemeral keys.
/// PCM queues must contain at most eight 20ms mono48k frames each. No audio device opens here.
#[allow(clippy::too_many_arguments)] // Every media input of one call.
pub async fn run(
	credentials: VoiceConnection,
	capture: Receiver<Frame>,
	playback: SyncSender<crate::PlaybackFrame>,
	controls: watch::Receiver<Controls>,
	camera: Option<Receiver<crate::camera_video::Frame>>,
	remote_video: Option<VideoSink>,
	stream_audio: Option<Receiver<crate::PlaybackFrame>>,
	emit: impl Fn(Status) -> Result<(), ()> + Send + 'static,
) -> Result<(), &'static str> {
	run_with_identity(
		credentials,
		capture,
		playback,
		controls,
		camera,
		remote_video,
		[stream_audio, None],
		emit,
		Identity::generate(),
	)
	.await
}
/// Run voice media using a call-scoped identity shared with active Go Live streams.
#[allow(clippy::too_many_arguments)] // Every media input of one call plus its identity.
pub async fn run_with_identity(
	credentials: VoiceConnection,
	capture: Receiver<Frame>,
	playback: SyncSender<crate::PlaybackFrame>,
	controls: watch::Receiver<Controls>,
	camera: Option<Receiver<crate::camera_video::Frame>>,
	remote_video: Option<VideoSink>,
	stream_audio: crate::stream_playout::Sources,
	emit: impl Fn(Status) -> Result<(), ()> + Send + 'static,
	identity: Arc<Identity>,
) -> Result<(), &'static str> {
	let url = endpoint(&credentials.endpoint)?;
	crate::timer::isolated("serein-voice", move || {
		run_inner(
			credentials,
			capture,
			playback,
			controls,
			camera,
			remote_video,
			stream_audio,
			emit,
			identity,
			url,
			false,
		)
	})
	.await
}
#[allow(clippy::too_many_arguments)] // Public media inputs plus the loopback-only test endpoint.
async fn run_inner(
	credentials: VoiceConnection,
	capture: Receiver<Frame>,
	playback: SyncSender<crate::PlaybackFrame>,
	mut controls: watch::Receiver<Controls>,
	camera: Option<Receiver<crate::camera_video::Frame>>,
	remote_video: Option<VideoSink>,
	stream_audio: crate::stream_playout::Sources,
	emit: impl Fn(Status) -> Result<(), ()>,
	identity: Arc<Identity>,
	url: String,
	local_test: bool,
) -> Result<(), &'static str> {
	let video_capable = camera.is_some() || remote_video.is_some();
	let (decoder, lost) = match remote_video.map(spawn_decoder).transpose()? {
		Some((decoder, lost)) => (Some(decoder), Some(lost)),
		None => (None, None),
	};
	let mut receivers = Receivers::default();
	let mut watch = VideoWatch::new();
	let mut metrics = crate::diagnostics::Metrics::new(crate::diagnostics::Scope::Transport);
	emit(Status::Connecting).map_err(|_| "Call interface closed")?;
	let config = WebSocketConfig::default()
		.max_message_size(Some(MAX_SIGNAL))
		.max_frame_size(Some(MAX_SIGNAL))
		.write_buffer_size(0)
		.max_write_buffer_size(MAX_SIGNAL * 2);
	let mut ws = timeout(
		Duration::from_secs(15),
		client_core::fingerprint::websocket(&url, config),
	)
	.await
	.map_err(|_| "Voice connection timed out")?
	.map_err(|_| "Voice TLS connection failed")?;
	// Only voice-scoped credentials go to this validated endpoint; no account Authorization header.
	json_send(&mut ws,json!({"op":0,"d":{"server_id":credentials.guild.unwrap_or(credentials.channel).to_string(),"user_id":credentials.user.to_string(),"session_id":credentials.session.expose(),"token":credentials.token.expose(),"video":video_capable,"streams":if camera.is_some(){vec![json!({"type":"video","rid":"100","quality":100})]}else{vec![]},"max_dave_protocol_version":1}})).await?;
	let mut dave = Dave::with_identity(
		credentials.user.0,
		credentials.peer.map(|peer| peer.0),
		credentials.channel.0,
		identity,
	)?;
	let mut encryption: Option<Encryption> = None;
	let stage_allowed =
		credentials.stage && credentials.guild.is_some() && credentials.peer.is_none();
	let mut security = MediaSecurity::Negotiating;
	let mut stage_participant_overflow = false;
	// The roster message normally follows the session key within milliseconds; only after
	// this grace does a sole member conclude nobody else is in the call.
	let mut secured_at: Option<Instant> = None;
	let mut udp: Option<UdpSocket> = None;
	let mut next_udp_ping = Instant::now();
	let mut udp_ping_sequence = 0;
	let mut udp_failures = UdpFailures::default();
	let mut discovering = false;
	let mut discovery_deadline = Instant::now();
	let mut next_discovery_probe = Instant::now();
	let mut ssrc = 0u32;
	let mut video = crate::camera_video::Sender::default();
	// Earliest moment the camera may be asked for another keyframe.
	let mut camera_keyframe_at = Instant::now();
	// Receiving cameras acknowledge what arrived, as watched streams do. Without reception
	// reports and transport-wide feedback, a sender's congestion control sees no evidence
	// of available bandwidth for this receiver.
	let mut next_receive_report = Instant::now();
	let mut next_transport_feedback = Instant::now();
	let mut transport_feedback =
		crate::transport_feedback::TransportFeedback::new(Instant::now().into_std());
	let mut receive_reports = crate::video_feedback::ReceiveReports::new(Instant::now().into_std());
	let mut video_tick = tokio::time::interval(Duration::from_millis(2));
	video_tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
	let mut mixer = crate::mixer::Mixer::default();
	let mut stream_playout = crate::stream_playout::Bridges::default();
	let mut output = crate::limiter::Output::default();
	let mut seq_ack: i64 = -1;
	let mut heartbeat_ms: Option<u64> = None;
	let mut heartbeat_at = Instant::now();
	let mut awaiting_ack = None;
	let mut heartbeat_nonce = 0u64;
	let mut missed_acks = 0u8;
	// Set when the signaling socket died or went silent; the next loop turn resumes it.
	let mut reconnect: Option<&'static str> = None;
	let mut deadline = Some(Instant::now() + Duration::from_secs(90));
	let mut ready_announced = false;
	let mut waiting_announced = false;
	let mut resuming = false;
	let mut resume_attempts = 0u8;
	let mut heard = false;
	let mut speaking = Speaking::default();
	// Capture stays mono. The default follows the channel bitrate with VBR and in-band FEC,
	// as Discord's client does; Maximum sends dual-mono stereo at 510 kb/s CBR (1,275-byte
	// 20 ms packets, about 528 kb/s on the wire with RTP/DAVE/transport overhead).
	let mut encoder = Encoder::new(48_000, Channels::Stereo, Application::Audio)
		.map_err(|_| "Opus encoder initialization failed")?;
	let mut microphone = {
		let control = *controls.borrow();
		crate::microphone::Encoding::new(control.microphone, control.channel_bitrate)
	};
	microphone.apply(&mut encoder)?;
	// Capture is 32-bit float; the source carries at least 24 significant bits.
	encoder
		.set_lsb_depth(24)
		.map_err(|_| "Opus LSB depth configuration failed")?;
	encoder
		.set_complexity(10)
		.map_err(|_| "Opus complexity configuration failed")?;
	encoder
		.set_max_bandwidth(opus2::Bandwidth::Fullband)
		.map_err(|_| "Opus bandwidth configuration failed")?;
	encoder
		.set_dtx(false)
		.map_err(|_| "Opus DTX configuration failed")?;
	let mut random = [0; 6];
	getrandom::fill(&mut random).map_err(|_| "Voice random initialization failed")?;
	let mut sequence = u16::from_be_bytes([random[0], random[1]]);
	let mut timestamp = u32::from_be_bytes(random[2..].try_into().unwrap());
	let mut packet = [0u8; MAX_PACKET + 1];
	let mut encoded = [0u8; 1275];
	let mut stereo = [0.0f32; 1_920];
	let mut soft_clip = SoftClip::new(Channels::Stereo);
	let mut tick = tokio::time::interval(Duration::from_millis(20));
	tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
	let mut signal_window = Instant::now();
	let mut signal_count = 0u16;
	let mut capture_pacer = crate::capture::CapturePacer::default();
	let mut capture_at = Instant::now();
	let mut capture_enabled = false;
	let mut capture_reset = true;
	let mut local_activity = 0;
	let mut last_speakers = [0; 64];
	let mut speakers_at = Instant::now();
	loop {
		if let Some(reason) = reconnect.take() {
			if encryption.is_none() || resume_attempts >= 2 {
				return Err(reason);
			}
			restart_camera(
				&mut video,
				&mut camera_keyframe_at,
				crate::camera::request_keyframe,
			);
			video.announced = false;
			resume_attempts += 1;
			resuming = true;
			ready_announced = false;
			waiting_announced = false;
			capture_reset = true;
			emit(Status::Latency(None)).map_err(|_| "Call interface closed")?;
			emit(if security.is_transport_only() {
				Status::Connecting
			} else {
				Status::Securing
			})
			.map_err(|_| "Call interface closed")?;
			deadline = Some(Instant::now() + Duration::from_secs(30));
			heartbeat_ms = None;
			awaiting_ack = None;
			missed_acks = 0;
			let config = WebSocketConfig::default()
				.max_message_size(Some(MAX_SIGNAL))
				.max_frame_size(Some(MAX_SIGNAL))
				.write_buffer_size(0)
				.max_write_buffer_size(MAX_SIGNAL * 2);
			let replacement = timeout(
				Duration::from_secs(15),
				client_core::fingerprint::websocket(&url, config),
			)
			.await
			.map_err(|_| "Voice resume timed out; rejoin the call")?
			.map_err(|_| "Voice resume failed; rejoin the call")?;
			ws = replacement;
			json_send(&mut ws,json!({"op":7,"d":{"server_id":credentials.guild.unwrap_or(credentials.channel).to_string(),"session_id":credentials.session.expose(),"token":credentials.token.expose(),"seq_ack":seq_ack}})).await?;
		}
		tokio::select! {
				   changed=controls.changed()=>{ if changed.is_err(){return Ok(());} },
				   _=video_tick.tick(), if !video.is_empty()=>{
					   let generation=controls.borrow().camera;
					   if (!security.is_transport_only() && !dave.ready) || encryption.is_none() || resuming || generation==0 || generation!=video.generation {video.clear();}
					   else if let Some(socket)=&udp {
						   // Three packets per tick keep a 720p keyframe to a fraction of a second.
						   for _ in 0..3 {
							   let Some(packet)=video.next() else {break;};
							   // A dropped datagram leaves later predicted pictures without their
							   // reference: discard the rest and restart from a keyframe.
							   if !udp_failures.try_send(socket,&packet,"Camera UDP send failed")? {
								   metrics.video(Video::CameraSendDrops,1);
								   video.restart();
								   let now=Instant::now();
								   if now>=camera_keyframe_at {
									   crate::camera::request_keyframe();
									   camera_keyframe_at=now+Duration::from_millis(300);
								   }
								   break;
							   }
						   }
					   }
				   },
				   _=tick.tick()=>{
					   let now=Instant::now();
					   if deadline.is_some_and(|d|now>=d) {return Err(negotiation_timeout(heartbeat_ms.is_some(),udp.is_some(),encryption.is_some(),&dave,resuming));}
					   if discovering && now>=discovery_deadline {return Err("Discord voice UDP discovery timed out; check the network firewall");}
					   if discovering && now>=next_discovery_probe && let Some(socket)=&udp {
						   udp_failures.try_send(socket,&discovery_probe(ssrc),"Voice UDP discovery failed")?;
						   next_discovery_probe=now+Duration::from_secs(1);
					   }
					   if !discovering && now>=next_udp_ping && let Some(socket)=&udp {
						   udp_keepalive(socket,&mut udp_failures,&mut udp_ping_sequence)?;
						   next_udp_ping=now+Duration::from_secs(5);
					   }
					   if let Some(interval)=heartbeat_ms && now>=heartbeat_at {
						   // A delayed wake can find the acknowledgement still unread; only a second
						   // silent interval marks the socket as zombied, and Discord expects a resume.
						   if awaiting_ack.is_some() {
							   missed_acks+=1;
							   if missed_acks>=2 {reconnect=Some("Discord voice heartbeat was not acknowledged; rejoin the call");continue;}
						   }
						   heartbeat_nonce=heartbeat_nonce.wrapping_add(1);
						   let sent_at=Instant::now();
						   json_send(&mut ws,json!({"op":3,"d":{"t":heartbeat_nonce,"seq_ack":seq_ack}})).await?;
						   awaiting_ack=Some((heartbeat_nonce,sent_at));heartbeat_at=now+Duration::from_millis(interval);
					   }
					   let transport_only=security.is_transport_only();
					   if !transport_only && secured_at.is_some_and(|at| now>=at+PEER_GRACE) && !discovering && !resuming && dave.should_wait_for_peer() {dave.enter_sole_member_waiting()?;}
					   let enabled=(transport_only || dave.ready) && encryption.is_some() && !discovering && !resuming;
					   let waiting=!transport_only && dave.waiting && encryption.is_some() && !discovering && !resuming;
					   if (!enabled && ready_announced) || (!waiting && waiting_announced) {ready_announced=false;waiting_announced=false;emit(if transport_only {Status::Connecting} else {Status::Securing}).map_err(|_|"Call interface closed")?;}
					   if waiting && !waiting_announced {deadline=None;waiting_announced=true;emit(Status::WaitingForPeer).map_err(|_|"Call interface closed")?;}
					   if !waiting {waiting_announced=false;}
					   if enabled && !ready_announced {
						   deadline=None;ready_announced=true;
						   let privacy_code=(!transport_only).then(||dave.session.voice_privacy_code().unwrap_or_default().into());
						   emit(Status::Ready{privacy_code}).map_err(|_|"Call interface closed")?;
					   }
					   if enabled && let Some(decoder)=&decoder {
						   receive_video(&mut receivers,decoder,(!transport_only).then_some(&mut dave),&mut metrics,None)?;
					   }
					   if enabled && let Some(crypto)=encryption.as_mut() && let Some(socket)=&udp {
						   for (header,body) in receivers.nacks(ssrc,now.into_std()) {
							   udp_failures.send(socket,&crypto.seal_rtcp(&header,&body)?,"Voice NACK send failed")?;
							   metrics.video(Video::NacksSent,1);
						   }
						   if decoder.is_some() && now>=next_receive_report {
							   receive_reports.retain(|source| receivers.has_source(source));
							   let (header,body)=receive_reports.report(ssrc,now.into_std());
							   udp_failures.send(socket,&crypto.seal_rtcp(&header,&body)?,"Voice reception report failed")?;
							   metrics.video(Video::ReceiverReportsSent,1);
							   next_receive_report=now+Duration::from_secs(1);
						   }
						   if decoder.is_some() && now>=next_transport_feedback {
							   // Bound feedback rate, datagram size and work per tick.
							   for _ in 0..2 {
								   let Some(report)=transport_feedback.report(ssrc,now.into_std()) else {break;};
								   udp_failures.send(socket,&crypto.seal_rtcp(&report.header,&report.body)?,"Voice transport feedback failed")?;
								   metrics.video(Video::TwccSent,1);
								   metrics.video(Video::TwccReported,report.received);
								   metrics.video(Video::TwccMissing,report.missing);
							   }
							   metrics.video(Video::TwccDiscarded,transport_feedback.take_discarded());
							   next_transport_feedback=now+Duration::from_millis(100);
						   }
					   }
					   watch.tick(&mut metrics,&mut receivers,decoder.as_ref(),now);
					   // Lost or stalled pictures stay frozen until the sender refreshes; ask twice a second at most.
					   if enabled && let Some(lost)=&lost && let Some(crypto)=encryption.as_mut() && let Some(socket)=&udp {
						   receivers.absorb(lost);
						   let requests=receivers.take_keyframe_requests(now.into_std());
						   metrics.video(Video::PliSent,requests.len() as u64);
						   for media in requests {let (header,body)=pli(ssrc,media);udp_failures.send(socket,&crypto.seal_rtcp(&header,&body)?,"Voice RTCP send failed")?;}
					   }
					   let control=*controls.borrow();
					   let wanted=crate::microphone::Encoding::new(control.microphone,control.channel_bitrate);
					   if wanted!=microphone {wanted.apply(&mut encoder)?;microphone=wanted;}
					   let camera_enabled=enabled && video.available() && control.camera!=0;
					   let camera_changed=video.generation!=control.camera;
					   if !camera_enabled || camera_changed {video.restart();}
					   // A new camera generation may run at another frame rate: withdraw the old
					   // announcement so the next picture announces the current one.
					   if video.announced && (!camera_enabled || camera_changed) {
						   json_send(&mut ws,video.announcement(ssrc,false,control.camera_rate)).await?;
						   video.announced=false;
					   }
					   video.generation=control.camera;
					   // Pictures predict from their predecessor: any frame dropped here breaks
					   // the chain, and the camera is asked for a keyframe to restart it.
					   // Bounded per tick, so a producer that keeps refilling the channel cannot
					   // starve audio, reception or signaling.
					   for _ in 0..crate::camera_video::MAX_QUEUED_FRAMES {
						   let Some(camera)=&camera else {break;};
						   let Ok(frame)=camera.try_recv() else {break;};
						   if !camera_enabled || frame.generation!=control.camera
							   || frame.data.len()>crate::camera_video::MAX_FRAME_BYTES {continue;}
						   if !video.accepts(&frame) {
							   if now>=camera_keyframe_at {
								   crate::camera::request_keyframe();
								   camera_keyframe_at=now+Duration::from_millis(300);
							   }
							   continue;
						   }
						   if !video.announced {
							   json_send(&mut ws,video.announcement(ssrc,true,control.camera_rate)).await?;
							   video.announced=true;
						   }
						   let normalized=crate::video_sps::normalize(&frame.data)?;
						   if transport_only {
							   video.packetize(&normalized,frame.timestamp,encryption.as_mut().ok_or("Missing camera transport key")?)?;
						   } else {
							   let encrypted=dave.session.encrypt(davey::MediaType::VIDEO,davey::Codec::H264,&normalized).map_err(|_|"DAVE camera encryption failed")?;
							   video.packetize(&encrypted,frame.timestamp,encryption.as_mut().ok_or("Missing camera transport key")?)?;
						   }
					   }
					   // Preserve ordinary callback batches. Only a real stall (four packet
					   // intervals) discards queued speech; mute/security gates always flush.
					   // Ready can synchronously enqueue the first frame after a delayed tick.
					   let resumed_capture = enabled && (!capture_enabled || capture_reset);
					   let stalled = !resumed_capture && now.duration_since(capture_at) >= Duration::from_millis(80);
					   capture_at = now;
					   capture_enabled = enabled;
					   capture_reset = false;
					   let latest=if waiting {
						   capture_pacer.preview(&capture)
					   } else {
						   capture_pacer.next(&capture,enabled && !control.muted && !control.deafened,stalled)
					   };
					   local_activity=if (enabled || waiting) && !control.muted && !control.deafened && !stalled {
						   crate::activity::hold_at(latest.as_ref().map_or(0.0, |frame| frame.iter().filter(|s| s.is_finite()).map(|s| s*s).sum()),local_activity,control.activity_threshold_db)
					   } else {0};
					   let active=enabled && !control.muted && !control.deafened && latest.is_some();
					   // Other participants keep the last speaking notification, so it follows detected
					   // activity or held Push to Talk, not the presence of frames: an open microphone or
					   // the gate's release margin keeps frames coming in silence.
					   match speaking.tick(active,local_activity,control.push_to_talk) {
						   Some(Announcement::Start) => json_send(&mut ws,json!({"op":5,"d":{"speaking":1,"delay":0,"ssrc":ssrc}})).await?,
						   Some(Announcement::Stop) => json_send(&mut ws,json!({"op":5,"d":{"speaking":0,"delay":0,"ssrc":ssrc}})).await?,
						   None => {}
					   }
					   if enabled && (active || speaking.tail()) {
						   let start = metrics.start();
						   let data=if active {
							   let frame=latest.unwrap();
							   for (sample, pair) in frame.iter().zip(stereo.as_chunks_mut::<2>().0) {
								   let sample = if sample.is_finite() {sample.clamp(-1.0,1.0)} else {0.0};
								   pair[0] = sample;
								   pair[1] = sample;
							   }
							   soft_clip.apply(&mut stereo);
							   let length=encoder.encode_float(&stereo,&mut encoded).map_err(|_|"Opus encoding failed")?;
								   if transport_only {
									   encoded[..length].to_vec()
								   } else {
									   dave.session.encrypt_opus(&encoded[..length]).map_err(|_|"DAVE audio encryption failed")?.into_owned()
								   }
							   } else {davey::OPUS_SILENCE_PACKET.to_vec()};
						   let mut header=[0;12];header[0]=0x80;header[1]=120;header[2..4].copy_from_slice(&sequence.to_be_bytes());header[4..8].copy_from_slice(&timestamp.to_be_bytes());header[8..12].copy_from_slice(&ssrc.to_be_bytes());
						   let wire=encryption.as_mut().ok_or("Missing voice transport key")?.seal(&header,&data)?;
						   metrics.finish(crate::diagnostics::Stage::Encode, start);
						   if let Some(socket)=&udp {udp_failures.send(socket,&wire,"Voice UDP send failed")?;}
						   sequence=sequence.wrapping_add(1);
						   if speaking.sent(active) {json_send(&mut ws,json!({"op":5,"d":{"speaking":0,"delay":0,"ssrc":ssrc}})).await?;}
					   }
					   timestamp=timestamp.wrapping_add(960);
					   let mut drops = 0;
					   if enabled && !control.deafened {
						   if stalled {mixer.clear();output.reset();}
						   let start = metrics.start();
						   let (frame,remote_audio)=mixer.pop_with_volumes(&control.user_volumes);
		let extra=stream_playout.frames(&stream_audio,control.stream_volume,stalled);
		// Speaker volume precedes the limiter so boosting it cannot clip on the device.
		let frame=output.process(crate::PlaybackFrame::mix(frame,extra),control.output_volume);
						   metrics.finish(crate::diagnostics::Stage::Mix, start);
						   if let Some(frame)=frame {drops = u64::from(playback.try_send(frame).is_err());}
						   if !heard && remote_audio {heard=true;emit(Status::RemoteAudio).map_err(|_|"Call interface closed")?;}
					   } else {mixer.clear();output.reset();stream_playout.clear(&stream_audio);}
					   let [bridge_drops,bridge_underruns]=stream_playout.take_stats();
					   metrics.stream_audio([0,0,0,0,0,0,0,0,bridge_drops,bridge_underruns]);
					   metrics.poll(false, drops, stalled, 0);
					   if now >= speakers_at {
						   let mut users=[0;64];
						   users[0]=if local_activity>0 {credentials.user.0} else {0};
						   for (slot,user) in users[1..].iter_mut().zip(mixer.speaking()) {*slot=user;}
						   if users != last_speakers {
							   emit(Status::Speaking(Box::new(users))).map_err(|_|"Call interface closed")?;
							   last_speakers=users;
						   }
						   speakers_at=now+Duration::from_millis(100);
					   }
				   },
				   result=async {match &udp {Some(socket)=>socket.recv(&mut packet).await,None=>std::future::pending().await}}=>{
					   let length=match result {Ok(length)=>length,Err(error) if transient_receive(&error)=>continue,Err(_)=>return Err("Voice UDP receive failed")};
					   if length>MAX_PACKET {continue;}
					   if discovering {
						   let (address,port)=discovery(&packet[..length],ssrc)?;
						   json_send(&mut ws,json!({"op":1,"d":{"protocol":"udp","data":{"address":address.to_string(),"port":port,"mode":MODE},"codecs":if video_capable{vec![json!({"name":"opus","type":"audio","priority":1000,"payload_type":120}),json!({"name":"H264","type":"video","priority":1000,"payload_type":101,"rtx_payload_type":102,"encode":camera.is_some(),"decode":decoder.is_some()})]}else{vec![json!({"name":"opus","type":"audio","priority":1000,"payload_type":120})]}}})).await?;
						   discovering=false;continue;
					   }
					   let Some(crypto)=&encryption else{continue;};
					   // RTCP updates reception-report timing. A receiver that lost camera pictures
					   // (PLI) or packets (NACK, no RTX here) stays frozen until the next keyframe,
					   // so request one at most twice a second.
					   if let Some(control)=crypto.open_rtcp(&packet[..length]) {
						   let now=Instant::now();
						   let _=receive_reports.sender_reports(&control,now.into_std());
						   if video.announced && let Some(feedback)=crate::crypto::Encryption::parse_feedback(&control,video.ssrc()) && (feedback.keyframe || !feedback.nacks.is_empty()) && now>=camera_keyframe_at {
							   crate::camera::request_keyframe();
							   camera_keyframe_at=now+Duration::from_millis(500);
						   }
						   continue;
					   }
					   let start = metrics.start();
					   let Some(mut rtp)=crypto.open(&packet[..length]) else{metrics.video(Video::OpenFailed,1);continue;};
					   let transport_only=security.is_transport_only();
					   let media_ready=transport_only || dave.ready;
					   if media_ready && decoder.is_some() && let Some(sequence)=rtp.transport_sequence {
						   transport_feedback.receive(sequence,Instant::now().into_std());
						   metrics.video(Video::TwccReceived,1);
					   }
					   // Count video and RTX datagrams before restoration, which drops unknown RTX.
					   if rtp.payload_type==101 || rtp.payload_type==102 {metrics.video(Video::RtpBytes,length as u64);}
					   if rtp.payload_type==102 {metrics.video(Video::Rtx,1);let Some((media,sequence))=receivers.restore_rtx(rtp.ssrc,&mut rtp.payload) else{continue;};rtp.ssrc=media;rtp.sequence=sequence;rtp.payload_type=101;}
					   if rtp.payload_type==101 {
						   metrics.video(Video::Packets,1);
						   let Some(decoder)=&decoder else{continue;};
						   if !media_ready {metrics.video(Video::NotReady,1);continue;}
						   if receivers.has_source(rtp.ssrc) {receive_reports.receive(rtp.ssrc,rtp.sequence,rtp.timestamp,Instant::now().into_std());}
							   let first=receivers.push_timed(rtp.ssrc,rtp.sequence,rtp.timestamp,rtp.marker,rtp.rotation,&rtp.payload);
							   receive_video(&mut receivers,decoder,(!transport_only).then_some(&mut dave),&mut metrics,first)?;
						   continue;
					   }
					   if rtp.payload_type!=120 {continue;}
					   let (source,seq,frame)=(rtp.ssrc,rtp.sequence,rtp.payload);
					   let Some(user)=mixer.user(source) else{continue;};
					   if !media_ready || (!transport_only && !dave.contains(user)) || controls.borrow().deafened {continue;}
					   let opus=if transport_only {
						   frame
					   } else {
						   let Ok(opus)=dave.session.decrypt(user,davey::MediaType::AUDIO,&frame) else{continue;};
						   opus
					   };
					   mixer.push(source,seq,opus);
					   metrics.finish(crate::diagnostics::Stage::Receive, start);
				   },
				   event=ws.next()=>{
					   let event=match event {
						   // A server crash preserves the voice session. Other close codes remain terminal.
						   Some(Ok(message)) if !matches!(&message, Message::Close(Some(frame)) if u16::from(frame.code)==4015)=>message,
						   _=>{reconnect=Some("Voice socket failed; rejoin the call");continue;}
					   };
					   if signal_window.elapsed()>Duration::from_secs(1){signal_window=Instant::now();signal_count=0;}
					   signal_count+=1;if signal_count>MAX_SIGNALS{return Err("Voice signaling exceeded the bounded processing rate");}
					   match event {
						   Message::Text(text)=>{
							   let mut event:Value=serde_json::from_str(&text).map_err(|_|"Invalid voice JSON")?;
							   if let Some(seq)=event["seq"].as_i64(){seq_ack=seq;}
							   let op=number(&event,"op")?;let data=&mut event["d"];
							   metrics.signal(Signal::Text,1);
							   metrics.signal(signal_of(op),1);
							   match op {
								   8=>{
									   let interval=data["heartbeat_interval"].as_f64().filter(|v|v.is_finite() && *v>=100.0 && *v<=120_000.0).ok_or("Invalid voice heartbeat interval")? as u64;
									   if !(100..=120000).contains(&interval) || heartbeat_ms.is_some(){return Err("Invalid voice heartbeat negotiation");}
									   heartbeat_ms=Some(interval.min(5000));heartbeat_at=Instant::now();
								   },
								   6=>if let Some((sent_nonce,sent_at))=awaiting_ack
									   && acknowledges(Some(sent_nonce),missed_acks,data["t"].as_u64()) {
									   // A late ACK can restore liveness, but its send timestamp was replaced.
									   if data["t"].as_u64()==Some(sent_nonce) {
										   emit(Status::Latency(Some(sent_at.elapsed()))).map_err(|_|"Call interface closed")?;
									   }
									   awaiting_ack=None;missed_acks=0;
									   // A healthy resumed socket renews the consecutive resume budget.
									   if !resuming {resume_attempts=0;}
								   },
								   2=>{
									   if udp.is_some(){return Err("Unexpected voice transport replacement; rejoin the call");}
									   ssrc=u32::try_from(number(data,"ssrc")?).map_err(|_|"Invalid voice SSRC")?;
									   video.configure(data,ssrc);
									   // Video-capable clients announce their audio SSRC even with the camera off.
										if camera.is_some() {json_send(&mut ws,video.announcement(ssrc,false,Default::default())).await?;}
									   let address:IpAddr=data["ip"].as_str().ok_or("Missing voice server address")?.parse().map_err(|_|"Invalid voice server address")?;
									   if !public_ip(address) && !(cfg!(test) && local_test && address.is_loopback()){return Err("Voice server advertised a nonpublic address");}
									   let port=u16::try_from(number(data,"port")?).ok().filter(|p|*p>0).ok_or("Invalid voice server port")?;
									   if !data["modes"].as_array().is_some_and(|m|m.iter().any(|m|m.as_str()==Some(MODE))){return Err("Required voice transport encryption is unavailable");}
									   let socket=UdpSocket::bind(if address.is_ipv4(){"0.0.0.0:0"}else{"[::]:0"}).await.map_err(|_|"Could not bind voice UDP socket")?;
									   socket.connect(SocketAddr::new(address,port)).await.map_err(|_|"Could not connect voice UDP socket")?;
									   socket.send(&discovery_probe(ssrc)).await.map_err(|_|"Voice UDP discovery failed")?;
									   let now=Instant::now();
									   udp=Some(socket);discovering=true;discovery_deadline=now+Duration::from_secs(8);next_discovery_probe=now+Duration::from_secs(1);
									   emit(Status::Discovering).map_err(|_|"Call interface closed")?;
								   },
								   4=>{
									   if encryption.is_some() || udp.is_none() || discovering {return Err("Unexpected voice session description");}
									   if data["mode"].as_str()!=Some(MODE){return Err(if stage_allowed {"Required voice transport encryption was not negotiated"} else {"Required DAVE version 1 encryption was not negotiated"});}
									   security=match data["dave_protocol_version"].as_u64() {
										   Some(1)=>{
											   if stage_participant_overflow {return Err(client_core::voice::CALL_FULL);}
											   MediaSecurity::Dave
										   },
										   Some(0) if stage_allowed=>MediaSecurity::StageTransportOnly,
										   _=>return Err("Required DAVE version 1 encryption was not negotiated"),
									   };
									   let values=data["secret_key"].take();let values=values.as_array().ok_or("Missing voice transport key")?;
									   if values.len()!=32{return Err("Invalid voice transport key");}
									   let mut key=Zeroizing::new([0;32]);for (out,v) in key.iter_mut().zip(values){*out=v.as_u64().and_then(|v|u8::try_from(v).ok()).ok_or("Invalid voice transport key")?;}
									   encryption=Some(Encryption::new(&key));secured_at=Some(Instant::now());
									   // Register the audio SSRC without opening a microphone or sending media.
									   json_send(&mut ws,json!({"op":5,"d":{"speaking":0,"delay":0,"ssrc":ssrc}})).await?;
									   video.negotiated=h264_negotiated(data);
									   if camera.is_some(){emit(Status::CameraAvailable(video.available())).map_err(|_|"Call interface closed")?;}
									   if !security.is_transport_only() {
										   send(&mut ws,Message::Binary(dave.key_package()?.into())).await?;
									   }
									   emit(Status::TransportReady).map_err(|_|"Call interface closed")?;
									   if !security.is_transport_only() {
										   emit(Status::Securing).map_err(|_|"Call interface closed")?;
									   }
								   },
								   5=>{
									   let user=id(data,"user_id")?;
									   let allow_unlisted=security.is_transport_only() || (stage_allowed && (stage_participant_overflow || security==MediaSecurity::Negotiating));
									   if user!=credentials.user.0 && (allow_unlisted || dave.contains(user)) {let value=u32::try_from(number(data,"ssrc")?).map_err(|_|"Invalid voice SSRC")?;if value!=0 {announce_speaker(&mut mixer,user,value)?;}}
								   },
								   11=>{
									   if security.is_transport_only()
										   || (stage_allowed
											   && security==MediaSecurity::Negotiating
											   && stage_participant_overflow)
									   {
										   continue;
									   }
									   let ids=data["user_ids"].as_array().ok_or("Missing voice participants")?;
									   if ids.len()>MAX_MEMBERS {
										   if stage_allowed && security==MediaSecurity::Negotiating {
											   stage_participant_overflow=true;
											   continue;
										   }
										   return Err(client_core::voice::CALL_FULL);
									   }
									   let ids=ids.iter().map(|v|v.as_str().and_then(|v|v.parse::<u64>().ok()).filter(|v|*v!=0).ok_or("Malformed voice participant")).collect::<Result<Vec<_>,_>>()?;
									   let was_ready=dave.ready;
									   let connected=match dave.connect(&ids) {
										   Ok(changed)=>changed,
										   Err(client_core::voice::CALL_FULL) if stage_allowed && security==MediaSecurity::Negotiating=>{
											   stage_participant_overflow=true;
											   continue;
										   },
										   Err(error)=>return Err(error),
									   };
									   if connected {
										   if was_ready {
											   dave.ready=true;
										   } else {
											   restart_camera(&mut video,&mut camera_keyframe_at,crate::camera::request_keyframe);
											   deadline=Some(Instant::now()+Duration::from_secs(90));
											   capture_reset=true;
											   mixer.clear();
										   }
									   }
								   },
								   13=>{
									   let user=id(data,"user_id")?;mixer.remove(user);receivers.remove(user);if let Some(decoder)=decoder.as_ref(){remove_decoder(decoder,user);}
									   if security.is_transport_only() {
										   if user==credentials.user.0 {return Err(DISCONNECTED_BY_DISCORD);}
										   continue;
									   }
									   let was_group_member=dave.is_group_member(user);
									   let was_ready=dave.ready;
									   if dave.disconnect(user)? {
										   if security==MediaSecurity::Negotiating {
											   continue;
										   }
										   if dave.alone() {
											   restart_camera(&mut video,&mut camera_keyframe_at,crate::camera::request_keyframe);
											   capture_reset=true;
											   mixer.clear();
											   dave.enter_sole_member_waiting()?;
											   deadline=None;
											   waiting_announced=true;
											   ready_announced=false;
											   emit(Status::WaitingForPeer).map_err(|_|"Call interface closed")?;
										   } else if was_ready {
											   // The remaining members still share the current epoch until the removal commit.
											   dave.ready=true;
											   deadline=None;
										   } else if was_group_member {
											   restart_camera(&mut video,&mut camera_keyframe_at,crate::camera::request_keyframe);
											   deadline=Some(Instant::now()+Duration::from_secs(30));
											   capture_reset=true;
											   mixer.clear();
										   }
									   }
								   },
								   21=>{
									   if security.is_transport_only() {return Err("Unexpected DAVE signaling in transport-only Stage session");}
									   restart_camera(&mut video,&mut camera_keyframe_at,crate::camera::request_keyframe);
									   if number(data,"protocol_version")?!=1 {return Err("Discord requested a voice encryption downgrade; call stopped");}
									   capture_reset=true;
									   let id = transition(data)?;
									   dave.prepare_protocol(id)?;
									   if id == 0 {
										   if dave.session.is_ready(){
											   dave.execute(0)?;
										   } else if dave.alone(){
											   dave.enter_sole_member_waiting()?;
											   deadline=None;
											   waiting_announced=true;
											   ready_announced=false;
											   emit(Status::WaitingForPeer).map_err(|_|"Call interface closed")?;
										   } else {
											   dave.pending_protocol=None;dave.ready=false;
										   }
									   } else {
										   json_send(&mut ws,json!({"op":23,"d":{"transition_id":id}})).await?;
									   }
								   },
								   22=>{
									   if security.is_transport_only() {return Err("Unexpected DAVE signaling in transport-only Stage session");}
									   restart_camera(&mut video,&mut camera_keyframe_at,crate::camera::request_keyframe);dave.execute(transition(data)?)?;
									   // The privacy code switches with the outgoing key at execute, not prepare.
									   ready_announced=false;
								   },
								   24=>{
									   if security.is_transport_only() {return Err("Unexpected DAVE signaling in transport-only Stage session");}
									   restart_camera(&mut video,&mut camera_keyframe_at,crate::camera::request_keyframe);
									   if number(data,"protocol_version")?!=1 {return Err("Unsupported DAVE protocol version; call stopped");}
									   if number(data,"epoch")?==1 {capture_reset=true;dave.reinitialize()?;deadline=Some(Instant::now()+Duration::from_secs(30));send(&mut ws,Message::Binary(dave.key_package()?.into())).await?;}
								   },
								   9=>{
									   if !resuming{return Err("Unexpected voice resumption");}
										if camera.is_some(){json_send(&mut ws,video.announcement(ssrc,false,Default::default())).await?;}
									   json_send(&mut ws,json!({"op":5,"d":{"speaking":0,"delay":0,"ssrc":ssrc}})).await?;
									   speaking=Speaking::default();
									   resuming=false;
								   },
								   12=>{
									   let user=id(data,"user_id")?;
									   let allow_unlisted=security.is_transport_only() || (stage_allowed && (stage_participant_overflow || security==MediaSecurity::Negotiating));
									   if user!=credentials.user.0 && (allow_unlisted || dave.contains(user)) {
										   if let Some(value)=data["audio_ssrc"].as_u64().and_then(|v|u32::try_from(v).ok()).filter(|v|*v!=0) {announce_speaker(&mut mixer,user,value)?;}
										   if let Some(decoder) = decoder.as_ref() {announce_video(&mut receivers,decoder,user,data)?;}
									   }
								   },
								   14..=20=>{},
								   _=>return Err("Unsupported voice signaling opcode; call stopped"),
							   }
						   },
						   Message::Binary(bytes)=>{
							   if security.is_transport_only() {return Err("Unexpected DAVE signaling in transport-only Stage session");}
							   if bytes.len()<3 {return Err("Truncated DAVE signaling");}
							   seq_ack=i64::from(u16::from_be_bytes([bytes[0],bytes[1]]));
							   let opcode=bytes[2];let data=&bytes[3..];

							   match opcode {
								   25=>dave.session.set_external_sender(data).map_err(|_|"DAVE external sender validation failed")?,
								   27=>{
									   if let Some(response)=dave.proposals(data)? {send(&mut ws,Message::Binary(response.into())).await?;}
								   },
								   29|30=>{
									   let mut ignored_commit=false;
									   match dave.group_changed(opcode,data){
										   Ok(Some(id))=>{restart_camera(&mut video,&mut camera_keyframe_at,crate::camera::request_keyframe);ready_announced=false;waiting_announced=false;if id!=0 {json_send(&mut ws,json!({"op":23,"d":{"transition_id":id}})).await?;}},Ok(None)=>{ignored_commit=true;},
										   Err(_)=>{
											   if data.len()<2 {return Err("Truncated DAVE transition");}
											   let id=u16::from_be_bytes([data[0],data[1]]);
											   json_send(&mut ws,json!({"op":31,"d":{"transition_id":id}})).await?;
											   dave.reset()?;send(&mut ws,Message::Binary(dave.key_package()?.into())).await?;
											   capture_reset=true;mixer.clear();
											   deadline=Some(Instant::now()+Duration::from_secs(30));
											   emit(Status::Securing).map_err(|_|"Call interface closed")?;
										   }
									   }
									   // An ignored commit leaves negotiation and media state unchanged.
									   // A live call only re-announces Ready with the new privacy code.
									   if ignored_commit {} else if dave.ready {
										   deadline=None;
									   } else {
										   capture_reset=true;mixer.clear();
										   deadline=Some(Instant::now()+Duration::from_secs(30));
										   emit(Status::Securing).map_err(|_|"Call interface closed")?;
									   }
								   },
								   _=>return Err("Unsupported DAVE opcode; call stopped"),
							   }
						   },
						   Message::Ping(data)=>send(&mut ws,Message::Pong(data)).await?,
						   // Kicked, rate limited, or call terminated: Discord says not to reconnect.
						   Message::Close(Some(frame)) if matches!(u16::from(frame.code),4014|4021|4022)=>return Err(DISCONNECTED_BY_DISCORD),
						   Message::Close(_)=>return Err("Discord voice connection closed; rejoin the call"),
						   Message::Pong(_)=>{},
						   _=>return Err("Unsupported voice websocket frame"),
					   }
				   }
			   }
	}
}

struct StreamReady(Arc<AtomicBool>);
impl StreamReady {
	fn new(ready: Arc<AtomicBool>) -> Self {
		ready.store(false, Ordering::Release);
		Self(ready)
	}
	fn set(&self, value: bool) {
		self.0.store(value, Ordering::Release);
	}
}
impl Drop for StreamReady {
	fn drop(&mut self) {
		self.set(false);
	}
}
const STREAM_AUDIO_FRAME: usize = 1920;
// 100 ms stereo PCM, reserved once (38,400 bytes); trim before extending.
const STREAM_AUDIO_PENDING: usize = STREAM_AUDIO_FRAME * 5;

struct StreamAudio {
	encoder: Encoder,
	pending: Vec<f32>,
	epoch: u64,
	speaking: bool,
	last_tick: Instant,
}
impl StreamAudio {
	fn clear(&mut self) {
		self.pending.clear();
		self.speaking = false;
	}
	fn next(
		&mut self,
		source: &mut tokio::sync::mpsc::Receiver<crate::screen::AudioChunk>,
		epoch: u64,
		secure: bool,
		now: Instant,
	) -> Option<[f32; STREAM_AUDIO_FRAME]> {
		let enabled = secure && now.duration_since(self.last_tick) < Duration::from_millis(100);
		self.last_tick = now;
		if !enabled || self.epoch != epoch {
			self.clear();
			self.epoch = epoch;
		}
		// Snapshot the queue length: a busy capture producer cannot starve signaling.
		for _ in 0..source.len().min(source.max_capacity()) {
			let Ok(chunk) = source.try_recv() else { break };
			if chunk.epoch != epoch {
				continue;
			}
			let chunk = chunk.samples;
			if !enabled
				|| chunk.is_empty()
				|| chunk.len() > crate::screen::MAX_AUDIO_SAMPLES
				|| !chunk.len().is_multiple_of(2)
				|| !chunk.iter().all(|sample| sample.is_finite())
			{
				continue;
			}
			let chunk = &chunk[chunk.len().saturating_sub(STREAM_AUDIO_PENDING)..];
			let excess = (self.pending.len() + chunk.len()).saturating_sub(STREAM_AUDIO_PENDING);
			self.pending.drain(..excess);
			self.pending
				.extend(chunk.iter().map(|sample| sample.clamp(-1.0, 1.0)));
		}
		if self.pending.len() < STREAM_AUDIO_FRAME {
			return None;
		}
		let frame = std::array::from_fn(|i| self.pending[i]);
		self.pending.drain(..STREAM_AUDIO_FRAME);
		Some(frame)
	}
}

fn soundshare_announcement(
	audio: &mut Option<StreamAudio>,
	ssrc: u32,
	epoch: u64,
) -> Option<Value> {
	let audio = audio.as_mut()?;
	audio.epoch = epoch;
	audio.speaking = true;
	Some(json!({"op":5,"d":{"speaking":2,"delay":0,"ssrc":ssrc}}))
}

pub use crate::crypto::DISCONNECTED_BY_DISCORD;

/// Whether a heartbeat acknowledgement names the latest outstanding nonce or one of the
/// `missed` heartbeats sent before it; a late acknowledgement still proves liveness.
/// Others are stale duplicates of an already answered heartbeat and are ignored.
fn acknowledges(awaiting: Option<u64>, missed: u8, nonce: Option<u64>) -> bool {
	awaiting
		.zip(nonce)
		.is_some_and(|(latest, nonce)| latest.wrapping_sub(nonce) <= u64::from(missed))
}

/// Maps a voice signaling opcode to its diagnostics slot. Opcodes without a dedicated slot
/// are counted together; no signaling contents are recorded.
fn signal_of(op: u64) -> Signal {
	match op {
		2 => Signal::Ready,
		4 => Signal::Session,
		11 => Signal::Clients,
		12 => Signal::Sender,
		21 => Signal::PrepareTransition,
		22 => Signal::ExecuteTransition,
		24 => Signal::PrepareEpoch,
		_ => Signal::Other,
	}
}

/// Video stops that no loss explains still need a keyframe request, so recovery cannot depend
/// on the depacketizer noticing a gap. Ask again after this long without a decoded picture.
const VIDEO_STALL: Duration = Duration::from_secs(1);
/// Discord stops forwarding video when a viewer's sink wants lapse, so refresh them while
/// watching, and sooner while video is stalled.
const SINK_WANTS_INTERVAL: Duration = Duration::from_secs(5);
const SINK_WANTS_STALLED_INTERVAL: Duration = Duration::from_secs(1);

/// Validate a complete picture before either immediate camera decoding or watched-video
/// pacing. DAVE (when negotiated) and prediction-chain gates apply before plaintext enters
/// the bounded queue.
fn decrypt_video(
	receivers: &mut Receivers,
	dave: Option<&mut Dave>,
	metrics: &mut crate::diagnostics::Metrics,
	received: &crate::video_receive::Received,
) -> Option<Encoded> {
	let (user, codec) = (received.user, received.codec);
	let start = metrics.start();
	let data = if let Some(dave) = dave {
		if !dave.contains(user) {
			metrics.video(Video::NotReady, 1);
			return None;
		}
		let Ok(data) = dave
			.session
			.decrypt(user, davey::MediaType::VIDEO, &received.data)
		else {
			receivers.require_keyframe(user);
			metrics.video(Video::DecryptFailed, 1);
			return None;
		};
		data
	} else {
		received.data.clone()
	};
	metrics.video(Video::EncodedBytes, data.len() as u64);
	metrics.video(
		match codec {
			Codec::H265 => Video::H265Frames,
			Codec::Av1 => Video::Av1Frames,
			Codec::H264 => Video::H264Frames,
		},
		1,
	);
	let keyframe = codec.is_keyframe(&data);
	if keyframe {
		metrics.video(Video::Keyframes, 1);
		metrics.video(
			Video::KeyframesWithoutParams,
			u64::from(!codec.has_parameter_sets(&data)),
		);
	}
	if !receivers.accept(user, keyframe) {
		metrics.video(Video::Gated, 1);
		return None;
	}
	metrics.finish(crate::diagnostics::Stage::VideoReceive, start);
	Some(Encoded {
		codec,
		user,
		data,
		keyframe,
		rotation: received.rotation,
	})
}

/// A repair can release several access units; cameras retain immediate delivery.
fn receive_video(
	receivers: &mut Receivers,
	decoder: &DecoderQueue,
	mut dave: Option<&mut Dave>,
	metrics: &mut crate::diagnostics::Metrics,
	mut first: Option<crate::video_receive::Received>,
) -> Result<(), &'static str> {
	while let Some(received) = first.take().or_else(|| receivers.pop_timed()) {
		let user = received.user;
		let Some(frame) = decrypt_video(receivers, dave.as_deref_mut(), metrics, &received) else {
			continue;
		};
		if !offer(decoder, frame)? {
			receivers.require_keyframe(user);
			metrics.video(Video::QueueFull, 1);
		}
	}
	Ok(())
}

fn receive_stream_video(
	receivers: &mut Receivers,
	playout: &mut crate::video_playout::Playout,
	sync: &mut crate::stream_sync::Sync,
	mut dave: Option<&mut Dave>,
	metrics: &mut crate::diagnostics::Metrics,
	mut first: Option<crate::video_receive::Received>,
) {
	while let Some(received) = first.take().or_else(|| receivers.pop_timed()) {
		let Some(frame) = decrypt_video(receivers, dave.as_deref_mut(), metrics, &received) else {
			continue;
		};
		let timed = crate::video_playout::Timed {
			frame,
			source: received.source,
		};
		let now = std::time::Instant::now();
		let deadline = sync.deadline(
			received.user,
			received.source,
			90_000,
			received.timestamp,
			now,
		);
		let Some(presentation) = sync.presentation(received.user, deadline) else {
			receivers.require_keyframe(received.user);
			continue;
		};
		let result = playout.push_presented(timed, now, presentation);
		if let Err(user) = result {
			receivers.require_keyframe(user);
		}
	}
}

/// Folds remote video state into the diagnostics report once per tick.
struct VideoWatch {
	last_picture_at: Instant,
	pictures: u64,
	errors: u64,
	stale: u64,
}

impl VideoWatch {
	fn new() -> Self {
		Self {
			last_picture_at: Instant::now(),
			pictures: 0,
			errors: 0,
			stale: 0,
		}
	}

	/// Returns true while video is stalled: a source is announced but no picture arrived
	/// recently. Every announced sender is asked for a keyframe for as long as that holds.
	fn tick(
		&mut self,
		metrics: &mut crate::diagnostics::Metrics,
		receivers: &mut Receivers,
		decoder: Option<&DecoderQueue>,
		now: Instant,
	) -> bool {
		let stats = receivers.take_stats();
		metrics.video(Video::UnknownSsrc, stats.unknown_ssrc);
		metrics.video(Video::Incomplete, stats.incomplete);
		metrics.video(Video::Complete, stats.complete);
		metrics.video(Video::RepairedPackets, stats.repaired);
		metrics.video(Video::RepairExpired, stats.repair_expired);
		metrics.video(Video::RepairLate, stats.repair_late);
		metrics.video_max(Video::RepairResponseMs, stats.repair_response_ms);
		metrics.video_max(Video::RepairBudgetMs, stats.repair_budget_ms);
		metrics.video(Video::PaddingPackets, stats.padding_packets);
		metrics.video(Video::AwaitingTicks, u64::from(receivers.awaiting()));
		let Some(decoder) = decoder else { return false };
		metrics.decoder_counts(
			decoder.counters.hardware.load(Ordering::Relaxed),
			decoder.counters.software.load(Ordering::Relaxed),
		);
		metrics.video_sizes(&decoder.counters.sizes);
		metrics.video_max(
			Video::DecodeQueueMs,
			decoder.counters.queue_ms.swap(0, Ordering::Relaxed),
		);
		let stale = decoder.counters.stale.load(Ordering::Relaxed);
		metrics.video(Video::StaleFrames, stale.wrapping_sub(self.stale));
		self.stale = stale;
		let pictures = decoder
			.counters
			.pictures
			.load(std::sync::atomic::Ordering::Relaxed);
		if pictures != self.pictures {
			metrics.video(Video::Pictures, pictures.wrapping_sub(self.pictures));
			self.pictures = pictures;
			self.last_picture_at = now;
		}
		let errors = decoder
			.counters
			.errors
			.load(std::sync::atomic::Ordering::Relaxed);
		metrics.video(Video::DecoderErrors, errors.wrapping_sub(self.errors));
		self.errors = errors;
		let gap = now.saturating_duration_since(self.last_picture_at);
		if self.pictures > 0 {
			metrics.video_max(
				Video::PictureGapMs,
				gap.as_millis().min(u128::from(u64::MAX)) as u64,
			);
		}
		// A clean stop leaves nothing marked lost, so only elapsed time can reveal it.
		let stalled = receivers.has_sources() && gap >= VIDEO_STALL;
		if stalled {
			receivers.request_all_keyframes();
			metrics.video(Video::StallTicks, 1);
		}
		stalled
	}
}

fn invalidate_stream(video: &mut Option<crate::screen::Video>, audio: &mut Option<StreamAudio>) {
	if let Some(audio) = audio {
		audio.clear();
	}
	if let Some(video) = video {
		video.ready.store(false, Ordering::Release);
		video.audio_epoch.fetch_add(1, Ordering::AcqRel);
		video.keyframe.store(true, Ordering::Release);
		for _ in 0..video.frames.len() {
			let _ = video.frames.try_recv();
		}
		if let Some(source) = &mut video.audio {
			for _ in 0..source.len() {
				let _ = source.try_recv();
			}
		}
	}
}

fn screen_video_announcement(
	video: &crate::screen::Video,
	audio: u32,
	ssrc: u32,
	rtx: u32,
) -> Value {
	json!({
		"op": 12,
		"d": {
			"audio_ssrc": audio, "video_ssrc": ssrc, "rtx_ssrc": rtx,
			"streams": [{
				"type": "video", "rid": "100", "ssrc": ssrc, "active": true, "quality": 100,
				"rtx_ssrc": rtx, "max_bitrate": video.max_bitrate, "max_framerate": video.settings.fps,
				"max_resolution": {"type": "fixed", "width": video.settings.width, "height": video.settings.height}
			}]
		}
	})
}

/// Send one unofficial Discord Go Live H.264 stream on its own voice gateway.
///
/// `credentials.guild` is the stream RTC server ID and `credentials.channel` is
/// its RTC channel ID. Discord has not documented the stream MLS group mapping;
/// the `rtc_server_id - 1` mapping is public implementation evidence only.
pub async fn run_stream(
	credentials: VoiceConnection,
	identity: Arc<Identity>,
	video: crate::screen::Video,
	emit: impl Fn(Status) -> Result<(), ()> + Send + 'static,
) -> Result<(), &'static str> {
	let url = endpoint(&credentials.endpoint)?;
	crate::timer::isolated("serein-stream", move || {
		run_stream_inner(
			credentials,
			identity,
			Some(video),
			None,
			None,
			emit,
			url,
			false,
		)
	})
	.await
}
/// Watch another participant's Go Live stream on its own voice gateway; decoded frames
/// reach `sink` from a dedicated thread. Same unofficial identifiers as `run_stream`.
pub async fn watch_stream(
	credentials: VoiceConnection,
	identity: Arc<Identity>,
	sink: VideoSink,
	audio: Option<SyncSender<crate::PlaybackFrame>>,
	emit: impl Fn(Status) -> Result<(), ()> + Send + 'static,
) -> Result<(), &'static str> {
	let url = endpoint(&credentials.endpoint)?;
	crate::timer::isolated("serein-watch", move || {
		run_stream_inner(
			credentials,
			identity,
			None,
			Some(sink),
			audio,
			emit,
			url,
			false,
		)
	})
	.await
}
#[allow(clippy::too_many_arguments)] // Media inputs plus the loopback-only test endpoint.
async fn run_stream_inner(
	credentials: VoiceConnection,
	identity: Arc<Identity>,
	mut video: Option<crate::screen::Video>,
	sink: Option<VideoSink>,
	audio: Option<SyncSender<crate::PlaybackFrame>>,
	emit: impl Fn(Status) -> Result<(), ()>,
	url: String,
	local_test: bool,
) -> Result<(), &'static str> {
	let (decoder, lost) = match sink.map(spawn_decoder).transpose()? {
		Some((decoder, lost)) => (Some(decoder), Some(lost)),
		None => (None, None),
	};
	let receive_codecs = decoder.is_some();
	let requested_codec = video
		.as_ref()
		.map_or(Codec::H264, |video| video.requested_codec);
	let probe_av1_encoder = video.is_some() && requested_codec == Codec::Av1;
	let [hevc, av1, av1_encode] = if receive_codecs || probe_av1_encoder {
		tokio::task::spawn_blocking(move || {
			let av1_encode = probe_av1_encoder && crate::screen::av1_encode_probe();
			[
				receive_codecs && Codec::available_h265(),
				receive_codecs && Codec::available_av1(),
				av1_encode,
			]
		})
		.await
		.unwrap_or([false; 3])
	} else {
		[false; 3]
	};
	#[cfg(test)]
	// The fake-Discord loopback sets this per-video field to exercise AV1 without VA-API.
	let av1_encode = av1_encode
		|| video
			.as_ref()
			.is_some_and(|video| video.codec.load(Ordering::Acquire) == Codec::Av1.payload());
	let sending_offer = video
		.as_ref()
		.map(|_| sending_codec(requested_codec, av1_encode));
	let mut receivers = Receivers::default();
	let mut metrics = crate::diagnostics::Metrics::new(if video.is_some() {
		crate::diagnostics::Scope::StreamSend
	} else {
		crate::diagnostics::Scope::StreamReceive
	});
	let mut next_keyframe = Instant::now();
	let mut mixer = crate::stream_audio_receive::Audio::default();
	let mut sync = crate::stream_sync::Sync::default();
	let mut next_sink_wants = Instant::now();
	let mut next_receive_report = Instant::now();
	let mut next_transport_feedback = Instant::now();
	let mut transport_feedback =
		crate::transport_feedback::TransportFeedback::new(Instant::now().into_std());
	let mut receive_reports = crate::video_feedback::ReceiveReports::new(Instant::now().into_std());
	let mut watch = VideoWatch::new();
	let mut receive_tick = Instant::now();
	// Shared system audio: 20 ms stereo Opus frames on the stream's own audio SSRC.
	let mut share_audio = match video.as_ref().and_then(|video| video.audio.as_ref()) {
		Some(_) => {
			let mut encoder = Encoder::new(48_000, Channels::Stereo, Application::Audio)
				.map_err(|_| "Stream audio encoder initialization failed")?;
			encoder
				.set_bitrate(Bitrate::Bits(128_000))
				.map_err(|_| "Stream audio bitrate configuration failed")?;
			Some(StreamAudio {
				encoder,
				pending: Vec::with_capacity(STREAM_AUDIO_PENDING),
				epoch: 0,
				speaking: false,
				last_tick: Instant::now(),
			})
		}
		None => None,
	};
	// Audio has its own RTP sequence space; the video SSRC keeps `sequence`.
	let mut audio_encoded = [0u8; 1275];
	getrandom::fill(&mut audio_encoded[..2]).map_err(|_| "Stream random initialization failed")?;
	let mut audio_sequence = u16::from_be_bytes([audio_encoded[0], audio_encoded[1]]);
	let mut audio_timestamp = 0u32;
	let stream_server = credentials
		.guild
		.ok_or("Stream is missing its RTC server")?
		.0;
	let group = stream_server
		.checked_sub(1)
		.filter(|id| *id != 0)
		.ok_or("Unsupported Discord stream media-session identifier")?;
	let _ready = video
		.as_ref()
		.map(|video| StreamReady::new(video.ready.clone()));
	emit(Status::Connecting).map_err(|_| "Stream interface closed")?;
	let config = WebSocketConfig::default()
		.max_message_size(Some(MAX_SIGNAL))
		.max_frame_size(Some(MAX_SIGNAL))
		.write_buffer_size(0)
		.max_write_buffer_size(MAX_SIGNAL * 2);
	let mut ws = timeout(
		Duration::from_secs(15),
		client_core::fingerprint::websocket(&url, config),
	)
	.await
	.map_err(|_| "Stream connection timed out")?
	.map_err(|_| "Stream TLS connection failed")?;
	json_send(
		&mut ws,
		json!({"op":0,"d":{
			"server_id":stream_server.to_string(),"user_id":credentials.user.to_string(),
			"session_id":credentials.session.expose(),"token":credentials.token.expose(),
			"video":true,"streams":if video.is_some(){vec![json!({"type":"video","rid":"100","quality":100})]}else{vec![]},
			"max_dave_protocol_version":1
		}}),
	)
	.await?;
	let mut dave = Dave::with_identity(
		credentials.user.0,
		credentials.peer.map(|id| id.0),
		group,
		identity,
	)?;
	let mut encryption: Option<Encryption> = None;
	let stage_allowed =
		credentials.stage && credentials.guild.is_some() && credentials.peer.is_none();
	let mut security = MediaSecurity::Negotiating;
	let mut stage_participant_overflow = false;
	let mut secured_at: Option<Instant> = None;
	let mut udp: Option<UdpSocket> = None;
	let mut next_udp_ping = Instant::now();
	let mut udp_ping_sequence = 0;
	let mut udp_failures = UdpFailures::default();
	let mut discovering = false;
	let mut discovery_deadline = Instant::now();
	let mut next_discovery_probe = Instant::now();
	let mut discovery_probe = [0; 74];
	let mut audio_ssrc = 0u32;
	let mut video_ssrc = 0u32;
	let mut rtx_ssrc = 0u32;
	let mut random = [0; 4];
	getrandom::fill(&mut random).map_err(|_| "Stream random initialization failed")?;
	let mut sequence = u16::from_be_bytes([random[0], random[1]]);
	let mut rtx_sequence = u16::from_be_bytes([random[2], random[3]]);
	let mut history = crate::video::History::default();
	let mut rate = crate::video::Rate::new(
		video.as_ref().map_or(250_000, |video| video.max_bitrate),
		Instant::now(),
	);
	let mut heartbeat_ms = None;
	let mut heartbeat_at = Instant::now();
	let mut heartbeat_nonce = 0u64;
	let mut missed_acks = 0u8;
	let mut awaiting_ack = None;
	let mut seq_ack = -1i64;
	let mut deadline = Some(Instant::now() + Duration::from_secs(90));
	let mut announced = false;
	let mut waiting_announced = false;
	let mut awaiting_keyframe = true;
	let mut send_codec = Codec::H264;
	let mut offered_codecs: Option<Vec<Value>> = None;
	let mut offered_snapshot: Option<OfferedCodecs> = None;
	let mut av1_withdrawal_deadline: Option<Instant> = None;
	let mut outgoing = crate::video::Pacer::new();
	let mut playout = crate::video_playout::Playout::default();
	let mut outgoing_keyframe = false;
	let mut outgoing_dropped = false;
	let mut signal_window = Instant::now();
	let mut signal_count = 0u16;
	let mut packet = [0u8; MAX_PACKET + 1];
	let mut tick = tokio::time::interval(Duration::from_millis(20));
	tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
	loop {
		// A transition must discard the rest of an access unit encrypted with the old
		// epoch before any further packet is sent, including between paced batches.
		let transport_only = security.is_transport_only();
		let dave_ready =
			transport_only || (dave.ready && !dave.transitioning() && dave.session.is_ready());
		if !announced
			|| !dave_ready
			|| video
				.as_ref()
				.is_none_or(|video| !video.ready.load(Ordering::Acquire))
		{
			outgoing.clear();
			history.clear();
			outgoing_keyframe = false;
		}
		if !announced || !dave_ready {
			mixer.clear();
			sync.clear();
			if playout.clear() {
				receivers.require_all_keyframes();
			}
		}
		if outgoing.stale(Instant::now()) {
			outgoing.clear();
			history.clear();
			outgoing_keyframe = false;
			awaiting_keyframe = true;
			if let Some(video) = &mut video {
				for _ in 0..video.frames.len() {
					let _ = video.frames.try_recv();
				}
				video.keyframe.store(true, Ordering::Release);
			}
		}
		if let Some(decoder) = &decoder {
			playout.set_decode_lead(Duration::from_micros(
				decoder.counters.decode_us.load(Ordering::Relaxed) + 3000,
			));
		}
		tokio::select! {
			_=tokio::time::sleep_until(outgoing.deadline), if !outgoing.is_empty() || history.has_pending()=>{
				let crypto=encryption.as_mut().ok_or("Missing stream transport key")?;
				let socket=udp.as_ref().ok_or("Missing stream UDP socket")?;
				let start=metrics.start();
				let now=Instant::now();
				if history.has_pending() && outgoing.allow_repair(now,rate.target)
					&& let Some(packet)=history.repair(rtx_ssrc,&mut rtx_sequence,now) {
					// The original DAVE ciphertext is reused; the transport nonce is always fresh.
					udp_failures.send(socket,&crypto.seal(&packet.header,&packet.payload)?,"Stream retransmission failed")?;
				}
				for packet in outgoing.next_batch(now,rate.target) {
					if !udp_failures.try_send(socket,&crypto.seal(&packet.header,&packet.payload)?,"Stream UDP send failed")? {outgoing_dropped=true;}
					if rtx_ssrc!=0 {history.remember(packet,now);}
				}
				metrics.finish(crate::diagnostics::Stage::VideoSend,start);
				if outgoing.is_empty() && outgoing_keyframe {
					if outgoing_dropped {
						if let Some(video)=&video {video.keyframe.store(true,Ordering::Release);}outgoing_dropped=false;outgoing_keyframe=false;
					} else {
						if awaiting_keyframe {
							let privacy_code = (!security.is_transport_only()).then(|| dave.session.voice_privacy_code().unwrap_or_default().into());
							emit(Status::Ready{privacy_code}).map_err(|_|"Stream interface closed")?;
						}
						awaiting_keyframe=false;
					}
				}
			},
			_=async { match playout.deadline() {
				Some(deadline)=>tokio::time::sleep_until(Instant::from_std(deadline)).await,
				None=>std::future::pending().await,
			}}=>{
				let transport_only=security.is_transport_only();
				if !announced || (!transport_only && (!dave.ready || dave.transitioning())) || encryption.is_none() {
					if playout.clear() {receivers.require_all_keyframes();}
					continue;
				}
				match playout.pop_timed(std::time::Instant::now()) {
					Ok(Some((frame,presentation))) => {
						let user=frame.user;
						if !transport_only && !dave.contains(user) {playout.clear();continue;}
						if !receivers.has_user(user) {playout.remove(user);continue;}
						if let Some(decoder)=&decoder && !crate::video_receive::offer_timed(decoder,frame,presentation)? {
							playout.clear();receivers.require_keyframe(user);metrics.video(Video::QueueFull,1);
						}
					},
					Err(user)=>receivers.require_keyframe(user),
					Ok(None)=>{},
				}
			},
			_=tick.tick()=>{
				let now=Instant::now();
				history.expire(now);
				if av1_withdrawal_deadline.is_some_and(|at| now >= at) {
					return Err("Discord did not switch the stream codec after AV1 failed");
				}
				if let Some(video) = video.as_ref()
					&& let Some(offered) = offered_snapshot.as_mut()
					&& offered.encode[codec_index(Codec::Av1)]
					&& video.av1_failed.load(Ordering::Acquire)
				{
					let codecs = offered_codecs
						.as_deref()
						.ok_or("Missing stream codec offer")?;
					json_send(&mut ws, av1_withdrawal_payload(codecs)).await?;
					video.av1_failed.store(false, Ordering::Release);
					offered.withdraw_av1();
					av1_withdrawal_deadline =
						av1_withdrawal_deadline_for(send_codec, Instant::now());
				}
				if deadline.is_some_and(|at| now>=at) {return Err(negotiation_timeout(heartbeat_ms.is_some(),udp.is_some(),encryption.is_some(),&dave,false));}
				if discovering && now>=discovery_deadline {return Err("Discord stream UDP discovery timed out");}
				if discovering && now>=next_discovery_probe && let Some(socket)=&udp {
					udp_failures.try_send(socket,&discovery_probe,"Stream UDP discovery failed")?;
					next_discovery_probe=now+Duration::from_secs(1);
				}
				if !discovering && now>=next_udp_ping && let Some(socket)=&udp {
					udp_keepalive(socket,&mut udp_failures,&mut udp_ping_sequence)?;
					next_udp_ping=now+Duration::from_secs(5);
				}
				if let Some(interval)=heartbeat_ms && now>=heartbeat_at {
					if awaiting_ack.is_some() {
						missed_acks+=1;
						if missed_acks>=2 {return Err("Discord stream heartbeat was not acknowledged");}
					}
					heartbeat_nonce=heartbeat_nonce.wrapping_add(1);
					json_send(&mut ws,json!({"op":3,"d":{"t":heartbeat_nonce,"seq_ack":seq_ack}})).await?;
					awaiting_ack=Some(heartbeat_nonce); heartbeat_at=now+Duration::from_millis(interval);
				}
				let transport_only=security.is_transport_only();
				if !transport_only && secured_at.is_some_and(|at| now>=at+PEER_GRACE) && !discovering && dave.should_wait_for_peer() {dave.enter_sole_member_waiting()?;}
				let waiting=!transport_only && dave.waiting && !dave.transitioning() && encryption.is_some() && !discovering;
				if waiting {deadline=None;}
				if waiting!=waiting_announced {
					emit(if waiting {Status::WaitingForPeer} else {Status::Securing}).map_err(|_|"Stream interface closed")?;
					waiting_announced=waiting;
				}
				let secure=(transport_only || (dave.ready && dave.session.is_ready() && !dave.transitioning())) && encryption.is_some() && !discovering;
				// A rekey can begin after initial readiness cleared the allocation deadline.
				if !secure && !waiting {deadline.get_or_insert(now+Duration::from_secs(30));}
				if secure && let Some(video)=&video && let Some(target)=rate.tick(now) {
					video.bitrate.store(target,Ordering::Release);
				}
				if secure && !announced {
					invalidate_stream(&mut video, &mut share_audio);
					if let Some(video)=&video {
						if let Some(event)=soundshare_announcement(&mut share_audio,audio_ssrc,video.audio_epoch.load(Ordering::Acquire)) {json_send(&mut ws,event).await?;}
						json_send(&mut ws,screen_video_announcement(video,audio_ssrc,video_ssrc,rtx_ssrc)).await?;
						awaiting_keyframe=true;video.keyframe.store(true, Ordering::Release); video.ready.store(true, Ordering::Release);
					} else {
						json_send(&mut ws,json!({"op":12,"d":{"audio_ssrc":audio_ssrc,"video_ssrc":0,"rtx_ssrc":0,"streams":[]}})).await?;
						metrics.signal(Signal::SubscribeSent,1);
						json_send(&mut ws,json!({"op":15,"d":{"any":100}})).await?;
						metrics.signal(Signal::SinkWantsSent,1);
						next_sink_wants=now+SINK_WANTS_INTERVAL;
						let privacy_code=(!transport_only).then(||dave.session.voice_privacy_code().unwrap_or_default().into());
						emit(Status::Ready{privacy_code}).map_err(|_|"Stream interface closed")?;
					}
					announced=true; deadline=None;
				}
				if !secure && announced {announced=false;awaiting_keyframe=true;invalidate_stream(&mut video, &mut share_audio);emit(if transport_only {Status::Connecting} else {Status::Securing}).map_err(|_|"Stream interface closed")?;}
				metrics.stream_state([
					encryption.is_some() && !discovering, dave.ready, dave.session.is_ready(),
					dave.transitioning(), waiting, announced,
					video.as_ref().is_some_and(|video|video.ready.load(Ordering::Acquire)),
					share_audio.is_some() || audio.is_some(),
				], video.as_ref().and_then(|video|video.audio.as_ref()).map_or(0,|source|source.len()));
				if let Some(audio)=&audio {
					if now.saturating_duration_since(receive_tick)>=Duration::from_millis(80) {
						mixer.clear();sync.clear();
						if playout.clear() {receivers.require_all_keyframes();}
					}
					receive_tick=now;
					if secure {
						let start=metrics.start();
						if let Some(frame)=mixer.pop_timed(&mut sync,now.into_std()) {
							if let Some(stamp)=&frame.presentation {
								metrics.video_max(Video::AvDeviceOffsetMs,stamp.deadline(now.into_std()).saturating_duration_since(stamp.at).as_millis() as u64);
							}
							let dropped=audio.try_send(frame).is_err();
							metrics.finish(crate::diagnostics::Stage::Mix,start);
							metrics.poll(false,u64::from(dropped),false,0);
						}
					} else {mixer.clear();sync.clear();}
				}
				if !secure { sync.clear(); }
				sync.retain(|user,source,rate| (transport_only || dave.contains(user)) && if rate==48_000 {
					mixer.user(source)==Some(user)
				} else { receivers.owner(source)==Some(user) });
				if secure && decoder.is_some() {
					receive_stream_video(&mut receivers,&mut playout,&mut sync,(!transport_only).then_some(&mut dave),&mut metrics,None);
				} else if playout.clear() { receivers.require_all_keyframes(); }
				let [decoded,concealed,errors,rebufferings,up,down,buffer,target]=mixer.take_stats();
				metrics.stream_audio([decoded,concealed,errors,rebufferings,up,down,buffer,target,0,0]);
				let timing=playout.take_stats();
				let av=sync.take_stats();
				metrics.video(Video::PlayoutRewinds,timing.rewinds);
				metrics.video(Video::PlayoutSourceChanges,timing.source_changes);
				metrics.video(Video::PlayoutExpired,timing.expired);
				metrics.video(Video::PlayoutPressure,timing.pressure);
				metrics.video(Video::PlayoutAhead,timing.ahead);
				metrics.video(Video::AvTimelineRebases,av.timeline_rebases);
				metrics.video(Video::AvAudioReports,av.audio_reports);
				metrics.video(Video::AvVideoReports,av.video_reports);
				metrics.video(Video::AvVideoSynced,av.video_synced);
				metrics.video_max(Video::AvOffsetMs,av.offset_ms);
				metrics.video(Video::PlayoutLate,timing.late);
				metrics.video(Video::PlayoutResets,timing.resets);
				metrics.video(Video::PlayoutDrops,timing.dropped);
				metrics.video_max(Video::PlayoutDepth,timing.depth);
				if secure && let Some(crypto)=encryption.as_mut() && let Some(socket)=&udp {
					for (header,body) in receivers.nacks(audio_ssrc,now.into_std()) {
						udp_failures.send(socket,&crypto.seal_rtcp(&header,&body)?,"Stream NACK send failed")?;
						metrics.video(Video::NacksSent,1);
					}
				}
				let stalled=watch.tick(&mut metrics,&mut receivers,decoder.as_ref(),now);
				// A viewer's subscription lapses silently and video stops with no loss to
				// observe; refresh the sink wants while watching, and sooner while stalled.
				if secure && announced && video.is_none() && now>=next_sink_wants {
					json_send(&mut ws,json!({"op":15,"d":{"any":100}})).await?;
					metrics.signal(Signal::SinkWantsSent,1);
					next_sink_wants=now+if stalled {SINK_WANTS_STALLED_INTERVAL} else {SINK_WANTS_INTERVAL};
				}
				if secure && announced && video.is_none() && now>=next_receive_report {
					receive_reports.retain(|source| receivers.has_source(source));
					let (header, body)=receive_reports.report(audio_ssrc,now.into_std());
					let crypto=encryption.as_mut().ok_or("Missing stream transport key")?;
					let socket=udp.as_ref().ok_or("Missing stream UDP socket")?;
					udp_failures.send(socket,&crypto.seal_rtcp(&header,&body)?,"Stream reception report failed")?;
					metrics.video(Video::ReceiverReportsSent,1);
					next_receive_report=now+Duration::from_secs(1);
				}
				if secure && announced && video.is_none() && now>=next_transport_feedback {
					let crypto=encryption.as_mut().ok_or("Missing stream transport key")?;
					let socket=udp.as_ref().ok_or("Missing stream UDP socket")?;
					// Bound feedback rate, datagram size and work per media-loop tick.
					for _ in 0..2 {
						let Some(report)=transport_feedback.report(audio_ssrc,now.into_std()) else {break;};
						udp_failures.send(socket,&crypto.seal_rtcp(&report.header,&report.body)?,"Stream transport feedback failed")?;
						metrics.video(Video::TwccSent,1);
						metrics.video(Video::TwccReported,report.received);
						metrics.video(Video::TwccMissing,report.missing);
					}
					metrics.video(Video::TwccDiscarded,transport_feedback.take_discarded());
					next_transport_feedback=now+Duration::from_millis(100);
				}
				if secure && let Some(lost)=&lost && let Some(crypto)=encryption.as_mut() && let Some(socket)=&udp {
					receivers.absorb(lost);
					let requests=receivers.take_keyframe_requests(now.into_std());
					metrics.video(Video::PliSent,requests.len() as u64);
					for media in requests {let (header,body)=pli(audio_ssrc,media);udp_failures.send(socket,&crypto.seal_rtcp(&header,&body)?,"Stream RTCP send failed")?;}
				}
				if let Some(shared)=&mut share_audio
					&& let Some(video)=video.as_mut()
					&& let Some(source)=video.audio.as_mut()
					&& let Some(frame)=shared.next(source,video.audio_epoch.load(Ordering::Acquire),secure && video.ready.load(Ordering::Acquire),Instant::now()) {
					if !shared.speaking {
						shared.encoder.reset_state().map_err(|_|"Stream audio encoder reset failed")?;
						json_send(&mut ws,json!({"op":5,"d":{"speaking":2,"delay":0,"ssrc":audio_ssrc}})).await?;
						shared.speaking=true;
					}
					let start=metrics.start();
					let length=shared.encoder.encode_float(&frame,&mut audio_encoded).map_err(|_|"Stream audio encoding failed")?;
					let data=if transport_only {
						audio_encoded[..length].to_vec()
					} else {
						dave.session.encrypt_opus(&audio_encoded[..length]).map_err(|_|"DAVE stream audio encryption failed")?.into_owned()
					};
					let mut header=[0;12];header[0]=0x80;header[1]=120;header[2..4].copy_from_slice(&audio_sequence.to_be_bytes());header[4..8].copy_from_slice(&audio_timestamp.to_be_bytes());header[8..12].copy_from_slice(&audio_ssrc.to_be_bytes());
					let crypto=encryption.as_mut().ok_or("Missing stream transport key")?;
					let socket=udp.as_ref().ok_or("Missing stream UDP socket")?;
					udp_failures.send(socket,&crypto.seal_soundshare(&header,&data)?,"Stream audio UDP send failed")?;
					metrics.finish(crate::diagnostics::Stage::Encode,start);
					audio_sequence=audio_sequence.wrapping_add(1);
				}
				audio_timestamp=audio_timestamp.wrapping_add(960);
				metrics.poll(false,0,false,0);
			},
			frame=async {match video.as_mut() {Some(video)=>video.frames.recv().await,None=>std::future::pending().await}}, if outgoing.is_empty()=>{
				let Some(frame)=frame else {return Ok(());};
				if frame.data.len()>2*1024*1024 {return Err("Encoded stream frame exceeds the sharing limit");}
				let transport_only=security.is_transport_only();
				let secure=announced && (transport_only || (dave.ready && dave.session.is_ready() && !dave.transitioning())) && encryption.is_some() && !discovering && video.as_ref().is_some_and(|video|video.ready.load(Ordering::Acquire));
				if !secure {awaiting_keyframe=true;invalidate_stream(&mut video, &mut share_audio);continue;}
				if let Some(video)=&mut video && let Some(settings)=frame.settings && settings!=video.settings {
					// Keep the same socket, RTP clock and encryption session. Only a keyframe can
					// start the new picture size, and repairs for the old size are now obsolete.
					if !frame.keyframe {video.keyframe.store(true,Ordering::Release);continue;}
					history.clear();
					video.settings=settings;
					video.max_bitrate=crate::screen::maximum_bitrate(settings);
					rate.set_maximum(video.max_bitrate);
					video.bitrate.store(rate.target,Ordering::Release);
					json_send(&mut ws,screen_video_announcement(video,audio_ssrc,video_ssrc,rtx_ssrc)).await?;
				}
				if !can_send_frame(frame.codec, frame.keyframe, send_codec, awaiting_keyframe) {continue;}
				let start=metrics.start();
				let packets = match frame.codec {
					Codec::H264 => {
						let normalized=crate::video_sps::normalize(&frame.data)?;
						if transport_only {
							crate::video::packetize(&normalized,&mut sequence,frame.timestamp,video_ssrc)?
						} else {
							let encrypted=dave.session.encrypt(davey::MediaType::VIDEO,davey::Codec::H264,&normalized).map_err(|_|"DAVE H264 encryption failed")?;
							crate::video::packetize(&encrypted,&mut sequence,frame.timestamp,video_ssrc)?
						}
					}
					Codec::Av1 => {
						let filtered=crate::video_av1::strip_dave_obus(&frame.data).ok_or("Malformed AV1 screen temporal unit")?;
						let info=crate::video_av1::inspect(&filtered).ok_or("Malformed AV1 screen temporal unit")?;
						if info.keyframe!=frame.keyframe || (frame.keyframe && !info.sequence) || invalid_av1_input(&frame.data) {
							return Err("AV1 screen frames must be metadata-free temporal units with sequence headers on keyframes");
						}
						let encrypted=dave.session.encrypt(davey::MediaType::VIDEO,davey::Codec::AV1,&filtered).map_err(|_|"DAVE AV1 encryption failed")?;
						crate::video::packetize_av1(&encrypted,frame.keyframe,&mut sequence,frame.timestamp,video_ssrc,Codec::Av1.payload())?
					}
					Codec::H265 => return Err("H.265 stream sending is unavailable"),
				};
				outgoing.queue(packets,Instant::now());outgoing_dropped=false;
				outgoing_keyframe=frame.keyframe;
				metrics.finish(crate::diagnostics::Stage::VideoSend,start);
			},
			result=async {match &udp {Some(socket)=>socket.recv(&mut packet).await,_=>std::future::pending().await}}=>{
				let length=match result {Ok(length)=>length,Err(error) if transient_receive(&error)=>continue,Err(_)=>return Err("Stream UDP receive failed")};
				let received_at=Instant::now().into_std();
				if discovering {
					let (address,port)=discovery(&packet[..length],audio_ssrc)?;
					let codecs=stream_codecs(sending_offer,decoder.is_some(),hevc,av1);
					offered_snapshot=Some(OfferedCodecs::from_codecs(&codecs));
					offered_codecs=Some(codecs.clone());
					json_send(&mut ws,json!({"op":1,"d":{"protocol":"udp","data":{"address":address.to_string(),"port":port,"mode":MODE},"codecs":codecs}})).await?;
					discovering=false;
					continue;
				}
				if length>MAX_PACKET {continue;}
				let Some(crypto)=&encryption else {continue;};
				let transport_only=security.is_transport_only();
				if let Some(video)=&video && let Some(feedback)=crypto.feedback(&packet[..length],video_ssrc) {
					if announced && (transport_only || (dave.ready && !dave.transitioning())) && video.ready.load(Ordering::Acquire) {
						let now=Instant::now();
						rate.observe(feedback.loss,feedback.bitrate);
						let missing=if rtx_ssrc!=0 {history.request(&feedback.nacks,now)} else {!feedback.nacks.is_empty()};
						if (feedback.keyframe || missing) && now>=next_keyframe {
							video.keyframe.store(true,Ordering::Release);
							next_keyframe=now+Duration::from_millis(500);
						}
					}
					continue;
				}
				if video.is_none() && let Some(control)=crypto.open_rtcp(&packet[..length]) {
					let now=Instant::now().into_std();
					for report in receive_reports.sender_reports(&control,now) {sync.sender_report(report,now);}
					continue;
				}
				let Some(rtp)=crypto.open(&packet[..length]) else {metrics.video(Video::OpenFailed,1);continue;};
				if !transport_only && !dave.ready {if rtp.payload_type!=120 {metrics.video(Video::NotReady,1);}continue;}
				if video.is_none() && announced && (transport_only || !dave.transitioning()) {
					if let Some(sequence)=rtp.transport_sequence {
						transport_feedback.receive(sequence,received_at);
						metrics.video(Video::TwccReceived,1);
					}
					if rtp.payload_type==96 {
						metrics.video(Video::ProbePackets,1);
						metrics.video(Video::ProbeBytes,length as u64);
					} else if rtp.payload_type!=120 {
						metrics.video(Video::RtpBytes,length as u64);
					}
				}
				if rtp.payload_type==96 {continue;} // Authenticated network probes never reach media decoding.
				if rtp.payload_type==120 {
					if audio.is_none() {continue;}
					let Some(user)=mixer.user(rtp.ssrc) else {continue;};
					if !transport_only && !dave.contains(user) {continue;}
					let start=metrics.start();
					let opus=if transport_only {
						rtp.payload
					} else {
						let Ok(opus)=dave.session.decrypt(user,davey::MediaType::AUDIO,&rtp.payload) else {metrics.poll(false,1,false,0);continue;};
						opus
					};
					metrics.finish(crate::diagnostics::Stage::Receive,start);
					mixer.push(rtp.ssrc,rtp.sequence,rtp.timestamp,opus,&mut sync,Instant::now().into_std());
					continue;
				}
				if decoder.is_none() {continue;}
				let Some((rtp,changed))=stream_video_packet(&mut receivers,&mut metrics,hevc,av1,rtp) else{continue;};
				if let Some(user)=changed {playout.remove(user);if let Some(decoder)=decoder.as_ref(){remove_decoder(decoder,user);}}
				if video.is_none() && receivers.has_source(rtp.ssrc) {receive_reports.receive(rtp.ssrc,rtp.sequence,rtp.timestamp,Instant::now().into_std());}
				let first=receivers.push_timed(rtp.ssrc,rtp.sequence,rtp.timestamp,rtp.marker,rtp.rotation,&rtp.payload);
				receive_stream_video(&mut receivers,&mut playout,&mut sync,(!transport_only).then_some(&mut dave),&mut metrics,first);
			},
			event=ws.next()=>{
				let Some(Ok(event))=event else {return Err("Discord stream socket failed");};
				if signal_window.elapsed()>Duration::from_secs(1){signal_window=Instant::now();signal_count=0;}
				signal_count+=1;if signal_count>MAX_SIGNALS{return Err("Stream signaling exceeded the bounded processing rate");}
				match event {
					Message::Text(text)=>{
						let mut event:Value=serde_json::from_str(&text).map_err(|_|"Invalid stream JSON")?;
						if let Some(seq)=event["seq"].as_i64(){seq_ack=seq;}
						let op=number(&event,"op")?;
						let data=&mut event["d"];
						metrics.signal(Signal::Text,1);
						metrics.signal(signal_of(op),1);
						match op {
							8=>{let interval=data["heartbeat_interval"].as_f64().filter(|v|v.is_finite()&&*v>=100.&&*v<=120000.).ok_or("Invalid stream heartbeat")? as u64; heartbeat_ms=Some(interval.min(5000));heartbeat_at=Instant::now();},
							6=>if acknowledges(awaiting_ack,missed_acks,data["t"].as_u64()) {awaiting_ack=None;missed_acks=0;},
							2=>{
								if udp.is_some(){return Err("Unexpected stream transport replacement");}
								audio_ssrc=u32::try_from(number(data,"ssrc")?).ok().filter(|ssrc|*ssrc!=0).ok_or("Invalid stream SSRC")?;
								if video.is_some() {
									let stream=data["streams"].as_array().and_then(|v|v.first()).ok_or("Discord did not assign a stream SSRC")?;
									video_ssrc=u32::try_from(number(stream,"ssrc")?).map_err(|_|"Invalid stream video SSRC")?;
									rtx_ssrc=stream.get("rtx_ssrc").map(|value|value.as_u64().and_then(|value|u32::try_from(value).ok()).ok_or("Invalid stream retransmission SSRC")).transpose()?.unwrap_or(0);
									if video_ssrc==0 || video_ssrc==audio_ssrc || (rtx_ssrc!=0 && (rtx_ssrc==video_ssrc || rtx_ssrc==audio_ssrc)) {return Err("Invalid stream video SSRC assignment");}
								}
								let address:IpAddr=data["ip"].as_str().ok_or("Missing stream server address")?.parse().map_err(|_|"Invalid stream server address")?;
								if !public_ip(address) && !(cfg!(test) && local_test && address.is_loopback()){return Err("Stream server advertised a nonpublic address");}
								let port=u16::try_from(number(data,"port")?).ok().filter(|port|*port>0).ok_or("Invalid stream server port")?;
								if !data["modes"].as_array().is_some_and(|m|m.iter().any(|mode|mode.as_str()==Some(MODE))){return Err("Required stream transport encryption is unavailable");}
								let socket=UdpSocket::bind(if address.is_ipv4(){"0.0.0.0:0"}else{"[::]:0"}).await.map_err(|_|"Could not bind stream UDP socket")?;
								socket.connect(SocketAddr::new(address,port)).await.map_err(|_|"Could not connect stream UDP socket")?;
								discovery_probe[..4].copy_from_slice(&[0,1,0,70]);
								discovery_probe[4..8].copy_from_slice(&audio_ssrc.to_be_bytes());
								socket.send(&discovery_probe).await.map_err(|_|"Stream UDP discovery failed")?;
								let now=Instant::now();
								udp=Some(socket);discovering=true;discovery_deadline=now+Duration::from_secs(8);next_discovery_probe=now+Duration::from_secs(1);emit(Status::Discovering).map_err(|_|"Stream interface closed")?;
							},
							4=>{
								if encryption.is_some()||udp.is_none()||discovering{return Err("Unexpected stream session description");}
								if data["mode"].as_str()!=Some(MODE){return Err("Discord did not negotiate encrypted stream media");}
								match data["dave_protocol_version"].as_u64() {
									Some(1)=>{
										if stage_participant_overflow {return Err("Too many stream participants");}
										security=MediaSecurity::Dave;
									},
									Some(0) if stage_allowed=>security=MediaSecurity::StageTransportOnly,
									_=>return Err("Discord did not negotiate encrypted stream media"),
								};
								let offered=offered_snapshot.as_ref().ok_or("Missing stream codec offer")?;
								let codec=if video.is_some() {
									let next=stream_codec(data,offered,true).ok_or("Discord selected an unoffered outgoing stream codec")?;
									let (next,changed)=negotiated_sender_codec(send_codec,Some(next));
									if changed && switch_send_codec(video.as_ref(),&mut send_codec,next,&mut awaiting_keyframe,&mut outgoing,&mut history,&mut outgoing_keyframe) {
										av1_withdrawal_deadline=None;
										metrics.video(Video::CodecSwitches,1);
									}
									send_codec
								} else {
									stream_codec(data,offered,false).ok_or("Discord selected an unavailable stream codec")?
								};
								metrics.video(match codec {Codec::H265=>Video::SessionH265,Codec::Av1=>Video::SessionAv1,Codec::H264=>Video::SessionH264},1);
								let values=data["secret_key"].take();let values=values.as_array().ok_or("Missing stream transport key")?;if values.len()!=32{return Err("Invalid stream transport key");}
								let mut key=Zeroizing::new([0;32]);for(out,value)in key.iter_mut().zip(values){*out=value.as_u64().and_then(|value|u8::try_from(value).ok()).ok_or("Invalid stream transport key")?;}
								encryption=Some(Encryption::new(&key));secured_at=Some(Instant::now());
								if !security.is_transport_only() {
									send(&mut ws,Message::Binary(dave.key_package()?.into())).await?;metrics.signal(Signal::KeyPackageSent,1);
								}
								emit(Status::TransportReady).map_err(|_|"Stream interface closed")?;
								if !security.is_transport_only() {
									emit(Status::Securing).map_err(|_|"Stream interface closed")?;
								}
							},
							14=>{
								if encryption.is_none() {return Err("Stream codec update preceded session description");}
								if data.get("video_codec").is_some() {
									let offered=offered_snapshot.as_ref().ok_or("Missing stream codec offer")?;
									let codec=if video.is_some() {
										let candidate=stream_codec(data,offered,true);
										if candidate.is_none() {tracing::warn!(requested=?data["video_codec"].as_str().and_then(Codec::from_name),retained=?send_codec,"Discord selected an unoffered outgoing stream codec; retaining the current codec");}
										let (next,changed)=negotiated_sender_codec(send_codec,candidate);
										if changed && switch_send_codec(video.as_ref(),&mut send_codec,next,&mut awaiting_keyframe,&mut outgoing,&mut history,&mut outgoing_keyframe) {
											av1_withdrawal_deadline=None;
											metrics.video(Video::CodecSwitches,1);
										}
										send_codec
									} else {
										stream_codec(data,offered,false).ok_or("Discord selected an unavailable stream codec")?
									};
									metrics.video(match codec {Codec::H265=>Video::SessionH265,Codec::Av1=>Video::SessionAv1,Codec::H264=>Video::SessionH264},1);
								}
							},
							11=>{
								if security.is_transport_only()
									|| (stage_allowed
										&& security==MediaSecurity::Negotiating
										&& stage_participant_overflow)
								{
									continue;
								}
								let ids=data["user_ids"].as_array().ok_or("Missing stream participants")?;
								if ids.len()>MAX_MEMBERS {
									if stage_allowed && security==MediaSecurity::Negotiating {
										stage_participant_overflow=true;
										continue;
									}
									return Err("Too many stream participants");
								}
								let ids=ids.iter().map(|value|value.as_str().and_then(|value|value.parse().ok()).filter(|id|*id!=0).ok_or("Malformed stream participant")).collect::<Result<Vec<_>,_>>()?;
								let was_ready=dave.ready;
								let connected=match dave.connect(&ids) {
									Ok(changed)=>changed,
									Err(client_core::voice::CALL_FULL) if stage_allowed && security==MediaSecurity::Negotiating=>{
										stage_participant_overflow=true;
										continue;
									},
									Err(error)=>return Err(error),
								};
								if connected{if was_ready{dave.ready=true;}else{deadline=Some(Instant::now()+Duration::from_secs(90));announced=false;awaiting_keyframe=true;invalidate_stream(&mut video, &mut share_audio);}}
							},
							5=>{let user=id(data,"user_id")?;let allow_unlisted=security.is_transport_only() || (stage_allowed && (stage_participant_overflow || security==MediaSecurity::Negotiating));if user!=credentials.user.0 && audio.is_some() && (allow_unlisted || dave.contains(user)) {let value=u32::try_from(number(data,"ssrc")?).map_err(|_|"Invalid stream SSRC")?;if value!=0 {announce_stream_speaker(&mut mixer,user,value)?;}}},
							12=>{
								let user=id(data,"user_id")?;
								let allow_unlisted=security.is_transport_only() || (stage_allowed && (stage_participant_overflow || security==MediaSecurity::Negotiating));
								if user!=credentials.user.0 && (allow_unlisted || dave.contains(user)) {
									if let Some(decoder) = decoder.as_ref() {
										announce_video(&mut receivers,decoder,user,data)?;
										playout.retain_announced(|ssrc, owner| receivers.has_source_for(ssrc, owner));
										if !receivers.has_user(user) {playout.remove(user);}
									}
									if audio.is_some() && let Some(value)=data["audio_ssrc"].as_u64().and_then(|v|u32::try_from(v).ok()).filter(|v|*v!=0) {announce_stream_speaker(&mut mixer,user,value)?;}
								}
							},
							13=>{
								let user=id(data,"user_id")?;receivers.remove(user);playout.remove(user);if let Some(decoder)=decoder.as_ref(){remove_decoder(decoder,user);}mixer.remove(user);
								if security.is_transport_only() {
									if user==credentials.user.0 {return Err(DISCONNECTED_BY_DISCORD);}
									continue;
								}
								let was_group_member=dave.is_group_member(user);let was_ready=dave.ready;
								if dave.disconnect(user)? {
									if security==MediaSecurity::Negotiating {continue;}
									if dave.alone(){announced=false;awaiting_keyframe=true;invalidate_stream(&mut video, &mut share_audio);dave.enter_sole_member_waiting()?;deadline=None;}else if was_group_member{deadline=Some(Instant::now()+Duration::from_secs(30));announced=false;awaiting_keyframe=true;invalidate_stream(&mut video, &mut share_audio);}else if was_ready{dave.ready=true;deadline=None;}
								}
							},
							21=>{
								if security.is_transport_only() {return Err("Unexpected stream DAVE signaling in transport-only Stage session");}
								if number(data,"protocol_version")?!=1{return Err("Discord requested a stream encryption downgrade");}announced=false;awaiting_keyframe=true;invalidate_stream(&mut video, &mut share_audio);let id=transition(data)?;dave.prepare_protocol(id)?;if id==0{if dave.session.is_ready(){dave.execute(0)?;}else if dave.alone(){dave.enter_sole_member_waiting()?;deadline=None;}else{dave.pending_protocol=None;dave.ready=false;}}else{json_send(&mut ws,json!({"op":23,"d":{"transition_id":id}})).await?;}
							},
							22=>{
								if security.is_transport_only() {return Err("Unexpected stream DAVE signaling in transport-only Stage session");}
								dave.execute(transition(data)?)?;announced=false;
							},
							24=>{
								if security.is_transport_only() {return Err("Unexpected stream DAVE signaling in transport-only Stage session");}
								if number(data,"protocol_version")?!=1{return Err("Unsupported stream DAVE version");}
								if number(data,"epoch")?==1{announced=false;awaiting_keyframe=true;invalidate_stream(&mut video, &mut share_audio);dave.reinitialize()?;send(&mut ws,Message::Binary(dave.key_package()?.into())).await?;}
							},
							// Watching a stream receives signaling the sender never does; unknown
							// opcodes are ignored under the bounded rate above, never fatal.
							_=>{},
						}
					},
					Message::Binary(bytes)=>{
						if security.is_transport_only() {return Err("Unexpected stream DAVE signaling in transport-only Stage session");}
						if bytes.len()<3 {return Err("Truncated stream DAVE signaling");}
						seq_ack=i64::from(u16::from_be_bytes([bytes[0],bytes[1]]));metrics.signal(Signal::Binary,1);metrics.signal(match bytes[2]{25=>Signal::ExternalSender,27=>Signal::Proposals,29|30=>Signal::Commit,_=>Signal::Other},1);match bytes[2]{25=>dave.session.set_external_sender(&bytes[3..]).map_err(|_|"Stream DAVE external sender validation failed")?,27=>if let Some(response)=dave.proposals(&bytes[3..])?{send(&mut ws,Message::Binary(response.into())).await?;},29|30=>{match dave.group_changed(bytes[2],&bytes[3..]){Ok(Some(id))=>{announced=false;awaiting_keyframe=true;invalidate_stream(&mut video, &mut share_audio);if id!=0{json_send(&mut ws,json!({"op":23,"d":{"transition_id":id}})).await?;metrics.signal(Signal::TransitionReadySent,1);}},Ok(None)=>{},Err(_)=>{announced=false;awaiting_keyframe=true;invalidate_stream(&mut video, &mut share_audio);if bytes.len()<5{return Err("Truncated stream DAVE transition");}let id=u16::from_be_bytes([bytes[3],bytes[4]]);json_send(&mut ws,json!({"op":31,"d":{"transition_id":id}})).await?;dave.reset()?;send(&mut ws,Message::Binary(dave.key_package()?.into())).await?;metrics.signal(Signal::KeyPackageSent,1);}}},_=>return Err("Unsupported stream DAVE opcode")}
					},
					Message::Ping(data)=>send(&mut ws,Message::Pong(data)).await?, Message::Close(_)=>return Err("Discord stream connection closed"), _=>{}
				}
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::video_receive::Receivers;
	use opus2::Decoder;
	#[test]
	fn camera_transition_requests_a_keyframe_despite_the_feedback_throttle() {
		let frame = |sequence, keyframe| crate::camera_video::Frame {
			generation: 1,
			sequence,
			keyframe,
			timestamp: 0,
			data: Vec::new(),
		};
		let mut video = crate::camera_video::Sender::default();
		assert!(video.accepts(&frame(1, true)));
		assert!(video.accepts(&frame(2, false)));
		// Feedback just requested an IDR, so the throttle would block another one.
		let mut keyframe_at = Instant::now() + Duration::from_secs(60);
		let mut requests = 0;
		restart_camera(&mut video, &mut keyframe_at, || requests += 1);
		assert_eq!(requests, 1);
		// The throttle is cleared, so the first predicted picture rejected once sending
		// resumes (its IDR may have been dropped mid-resume) asks again immediately.
		assert!(keyframe_at <= Instant::now());
		// Predicted pictures already in flight are still dropped until the new IDR.
		assert!(!video.accepts(&frame(3, false)));
		assert!(video.accepts(&frame(4, true)));
	}
	#[test]
	fn sender_offer_prioritizes_av1_and_keeps_h264_fallback() {
		let codecs = stream_codecs(Some(sending_codec(Codec::Av1, true)), false, false, false);
		let video = codecs
			.iter()
			.filter(|codec| codec["type"] == "video")
			.collect::<Vec<_>>();
		assert_eq!(video.len(), 2);
		assert_eq!(video[0]["name"], "AV1");
		assert_eq!(video[0]["priority"], 1000);
		assert_eq!(video[0]["payload_type"], 105);
		assert_eq!(video[0]["rtx_payload_type"], 106);
		assert_eq!(video[0]["encode"], true);
		assert_eq!(video[0]["decode"], false);
		assert_eq!(video[1]["name"], "H264");
		assert_eq!(video[1]["priority"], 2000);
		assert_eq!(video[1]["encode"], true);

		let codecs = stream_codecs(Some(Codec::H264), false, true, true);
		let video = codecs
			.iter()
			.filter(|codec| codec["type"] == "video")
			.collect::<Vec<_>>();
		assert_eq!(video.len(), 1);
		assert_eq!(video[0]["name"], "H264");
		assert_eq!(video[0]["priority"], 1000);
		assert_eq!(video[0]["encode"], true);
		assert_eq!(video[0]["payload_type"], 101);
		assert_eq!(video[0]["rtx_payload_type"], 102);
		assert_eq!(video[0]["decode"], false);
	}
	#[test]
	fn failed_av1_encode_probe_offers_h264_only() {
		let requested = Codec::requested(Some("av1"));
		let codecs = stream_codecs(Some(sending_codec(requested, false)), false, false, false);
		let video = codecs
			.iter()
			.filter(|codec| codec["type"] == "video")
			.collect::<Vec<_>>();
		assert_eq!(video.len(), 1);
		assert_eq!(video[0]["name"], "H264");
		assert_eq!(video[0]["encode"], true);
		assert_eq!(
			sending_codec(Codec::requested(Some("h264")), true),
			Codec::H264
		);
	}

	#[test]
	fn av1_failure_with_h264_selected_has_no_withdrawal_deadline() {
		let now = Instant::now();
		assert_eq!(av1_withdrawal_deadline_for(Codec::H264, now), None);
		assert_eq!(
			av1_withdrawal_deadline_for(Codec::Av1, now),
			Some(now + Duration::from_secs(5))
		);
	}

	#[test]
	fn receiver_snapshot_contains_only_offered_decode_codecs() {
		let codecs = stream_codecs(None, true, true, true);
		let offered = OfferedCodecs::from_codecs(&codecs);
		let hevc = codecs.iter().find(|codec| codec["name"] == "H265").unwrap();
		let av1 = codecs.iter().find(|codec| codec["name"] == "AV1").unwrap();
		assert_eq!(hevc["encode"], false);
		assert_eq!(hevc["decode"], true);
		assert_eq!(av1["encode"], false);
		assert_eq!(av1["decode"], true);
		assert_eq!(
			stream_codec(&json!({"video_codec":"H265"}), &offered, false),
			Some(Codec::H265)
		);
		assert_eq!(
			stream_codec(&json!({"video_codec":"AV1X"}), &offered, false),
			Some(Codec::Av1)
		);
		assert_eq!(
			stream_codec(&json!({"video_codec":"H264"}), &offered, false),
			Some(Codec::H264)
		);
		assert_eq!(
			stream_codec(&json!({"video_codec":"H265"}), &offered, true),
			None
		);
		let codecs = stream_codecs(None, true, false, false);
		let offered = OfferedCodecs::from_codecs(&codecs);
		assert_eq!(
			stream_codec(&json!({"video_codec":"AV1"}), &offered, false),
			None
		);
	}

	#[test]
	fn sender_keeps_its_current_codec_when_discord_selects_an_unoffered_codec() {
		let codecs = stream_codecs(Some(Codec::Av1), false, false, false);
		let offered = OfferedCodecs::from_codecs(&codecs);
		let (current, changed) = negotiated_sender_codec(
			Codec::H264,
			stream_codec(&json!({"video_codec":"AV1"}), &offered, true),
		);
		assert_eq!(current, Codec::Av1);
		assert!(changed);

		let (current, changed) = negotiated_sender_codec(
			current,
			stream_codec(&json!({"video_codec":"H265"}), &offered, true),
		);
		assert_eq!(current, Codec::Av1);
		assert!(!changed);
	}

	#[test]
	fn sender_codec_switch_drops_old_frames_until_the_new_keyframe() {
		let codecs = stream_codecs(Some(Codec::Av1), false, false, false);
		let offered = OfferedCodecs::from_codecs(&codecs);
		let (sending, switched) = negotiated_sender_codec(
			Codec::H264,
			stream_codec(&json!({"video_codec":"AV1"}), &offered, true),
		);
		assert_eq!(sending, Codec::Av1);
		assert!(switched);
		assert!(!can_send_frame(Codec::H264, true, sending, switched));
		assert!(!can_send_frame(Codec::Av1, false, sending, switched));
		assert!(can_send_frame(Codec::Av1, true, sending, switched));
	}

	#[test]
	fn av1_withdrawal_disables_av1_encode_and_retains_h264() {
		let codecs = stream_codecs(Some(Codec::Av1), false, false, false);
		let payload = av1_withdrawal_payload(&codecs);
		assert_eq!(payload["op"], 14);
		let codecs = payload["d"]["codecs"].as_array().unwrap();
		let av1 = codecs.iter().find(|codec| codec["name"] == "AV1").unwrap();
		let h264 = codecs.iter().find(|codec| codec["name"] == "H264").unwrap();
		assert_eq!(av1["encode"], false);
		assert_eq!(av1["decode"], false);
		assert_eq!(h264["encode"], true);
		let offered = OfferedCodecs::from_codecs(codecs);
		assert_eq!(
			stream_codec(&json!({"video_codec":"AV1"}), &offered, true),
			None
		);
		assert_eq!(
			stream_codec(&json!({"video_codec":"H264"}), &offered, true),
			Some(Codec::H264)
		);
	}

	#[test]
	fn incoming_hevc_uses_its_payload_independently_of_h264_session_selection_and_other_sources() {
		let codecs = stream_codecs(None, true, true, true);
		let offered = OfferedCodecs::from_codecs(&codecs);
		assert_eq!(
			stream_codec(&json!({"video_codec":"H264"}), &offered, false),
			Some(Codec::H264)
		);
		let mut receivers = Receivers::default();
		receivers.announce(7, 700).unwrap();
		receivers.announce_rtx(700, 701).unwrap();
		receivers.announce(8, 800).unwrap();
		let mut metrics =
			crate::diagnostics::Metrics::new(crate::diagnostics::Scope::StreamReceive);
		let packet = |payload_type, ssrc, sequence, marker, payload: &[u8]| crate::crypto::Rtp {
			payload_type,
			ssrc,
			sequence,
			marker,
			timestamp: 900,
			transport_sequence: None,
			rotation: None,
			payload: payload.to_vec(),
		};
		let mut push = |receivers: &mut Receivers, rtp, hevc| {
			stream_video_packet(receivers, &mut metrics, hevc, false, rtp).map(|(rtp, changed)| {
				let frame = receivers.push_timed(
					rtp.ssrc,
					rtp.sequence,
					rtp.timestamp,
					rtp.marker,
					rtp.rotation,
					&rtp.payload,
				);
				(changed, frame)
			})
		};
		// Another source's partial H264 picture must survive HEVC traffic and switches.
		assert!(
			push(
				&mut receivers,
				packet(101, 800, 10, false, &[124, 0x85, 1]),
				true
			)
			.unwrap()
			.1
			.is_none()
		);
		// The first HEVC picture carries a turn; untagged pictures after a codec switch keep it.
		let mut turned = packet(103, 700, 100, true, &[38, 1, 7]);
		turned.rotation = Some(90);
		let (changed, frame) = push(&mut receivers, turned, true).unwrap();
		let frame = frame.unwrap();
		assert_eq!(
			(changed, frame.codec, frame.user, frame.data),
			(None, Codec::H265, 7, vec![0, 0, 0, 1, 38, 1, 7])
		);
		let frame = push(
			&mut receivers,
			packet(103, 700, 101, true, &[2, 1, 7]),
			true,
		)
		.unwrap()
		.1
		.unwrap();
		assert_eq!(frame.codec, Codec::H265);
		let (changed, frame) = push(
			&mut receivers,
			packet(101, 700, 102, true, &[0x65, 7]),
			true,
		)
		.unwrap();
		let frame = frame.unwrap();
		assert_eq!(
			(changed, frame.codec, frame.rotation),
			(Some(7), Codec::H264, 90)
		);
		let frame = push(
			&mut receivers,
			packet(101, 800, 11, true, &[124, 0x45, 2]),
			true,
		)
		.unwrap()
		.1
		.unwrap();
		assert_eq!(
			(frame.user, frame.codec, frame.data),
			(8, Codec::H264, vec![0, 0, 0, 1, 0x65, 1, 2])
		);
		// Late packets/RTX from the previous codec must not switch the source backwards.
		assert!(
			push(
				&mut receivers,
				packet(104, 701, 30, true, &[0, 99, 38, 1, 7]),
				true
			)
			.is_none()
		);
		assert!(
			push(
				&mut receivers,
				packet(103, 700, 101, true, &[38, 1, 7]),
				true
			)
			.is_none()
		);
		assert_eq!(
			push(
				&mut receivers,
				packet(101, 700, 103, true, &[0x41, 7]),
				true
			)
			.unwrap()
			.1
			.unwrap()
			.codec,
			Codec::H264
		);
		// An unoffered codec is rejected before touching source state.
		assert!(
			push(
				&mut receivers,
				packet(103, 700, 104, true, &[38, 1, 7]),
				false
			)
			.is_none()
		);
		assert_eq!(
			push(
				&mut receivers,
				packet(101, 700, 104, true, &[0x41, 7]),
				true
			)
			.unwrap()
			.1
			.unwrap()
			.codec,
			Codec::H264
		);
		// Padding may retain an old payload assignment while advancing sequence numbers.
		assert!(
			push(&mut receivers, packet(103, 700, 105, true, &[]), true)
				.unwrap()
				.1
				.is_none()
		);
		assert_eq!(
			push(
				&mut receivers,
				packet(101, 700, 106, true, &[0x41, 7]),
				true
			)
			.unwrap()
			.1
			.unwrap()
			.codec,
			Codec::H264
		);
	}

	#[test]
	fn receive_routes_encrypted_hevc_and_av1_rtx_after_h264_session_selection() {
		use crate::{
			crypto::{Dave, Encryption},
			test_mls::Delivery,
		};
		let codecs = stream_codecs(None, true, true, true);
		let offered = OfferedCodecs::from_codecs(&codecs);
		assert_eq!(
			stream_codec(&json!({"video_codec":"H264"}), &offered, false),
			Some(Codec::H264)
		);
		let delivery = Delivery::new();
		let mut alice = Dave::new(1, Some(2), 3).unwrap();
		let mut bob = Dave::new(2, Some(1), 3).unwrap();
		alice
			.session
			.set_external_sender(&delivery.external)
			.unwrap();
		bob.session.set_external_sender(&delivery.external).unwrap();
		let (commit, welcome) = delivery.add(&mut alice, &bob.key_package().unwrap());
		let mut committed = vec![0, 5];
		committed.extend(commit);
		let mut welcomed = vec![0, 5];
		welcomed.extend(welcome);
		alice.group_changed(29, &committed).unwrap().unwrap();
		bob.group_changed(30, &welcomed).unwrap().unwrap();
		alice.execute(5).unwrap();
		bob.execute(5).unwrap();
		let mut original = Vec::new();
		for kind in [32, 33, 34, 19] {
			original.extend([0, 0, 0, 1, kind << 1, 1]);
			original.extend(std::iter::repeat_n(7, if kind == 19 { 1024 } else { 8 }));
		}
		let encrypted = alice
			.session
			.encrypt(davey::MediaType::VIDEO, davey::Codec::H265, &original)
			.unwrap()
			.into_owned();
		let mut starts: Vec<_> = encrypted
			.windows(4)
			.enumerate()
			.filter_map(|(i, b)| (b == [0, 0, 0, 1]).then_some(i))
			.collect();
		starts.push(encrypted.len());
		assert_eq!(starts.len(), 5);
		let nals: Vec<_> = starts
			.windows(2)
			.map(|p| &encrypted[p[0] + 4..p[1]])
			.collect();
		let mut ap = vec![48 << 1, 1];
		for nal in &nals[..3] {
			ap.extend((nal.len() as u16).to_be_bytes());
			ap.extend_from_slice(nal);
		}
		let mut packets = vec![ap];
		let chunks: Vec<_> = nals[3][2..].chunks(117).collect();
		for (i, chunk) in chunks.iter().enumerate() {
			let mut fu = vec![
				49 << 1,
				1,
				19 | if i == 0 {
					0x80
				} else if i + 1 == chunks.len() {
					0x40
				} else {
					0
				},
			];
			fu.extend_from_slice(chunk);
			packets.push(fu);
		}
		let mut receivers = Receivers::default();
		receivers.announce(1, 700).unwrap();
		receivers.announce_rtx(700, 701).unwrap();
		let mut metrics =
			crate::diagnostics::Metrics::new(crate::diagnostics::Scope::StreamReceive);
		let mut sender = Encryption::new(&[7; 32]);
		let receiver = Encryption::new(&[7; 32]);
		let mut packet = |kind: u8, sequence: u16, ssrc: u32, marker: bool, payload: &[u8]| {
			let mut header = [0u8; 12];
			header[0] = 0x80;
			header[1] = kind | if marker { 0x80 } else { 0 };
			header[2..4].copy_from_slice(&sequence.to_be_bytes());
			header[4..8].copy_from_slice(&900u32.to_be_bytes());
			header[8..].copy_from_slice(&ssrc.to_be_bytes());
			receiver
				.open(&sender.seal(&header, payload).unwrap())
				.unwrap()
		};
		// Withhold one middle fragment, then restore it using the advertised HEVC RTX type.
		for (i, payload) in packets.iter().enumerate().filter(|(i, _)| *i != 3) {
			let rtp = packet(103, i as u16, 700, i + 1 == packets.len(), payload);
			let (rtp, changed) = crate::transport::stream_video_packet(
				&mut receivers,
				&mut metrics,
				true,
				false,
				rtp,
			)
			.unwrap();
			assert_eq!(changed, None);
			assert!(
				receivers
					.push(
						rtp.ssrc,
						rtp.sequence,
						rtp.timestamp,
						rtp.marker,
						&rtp.payload
					)
					.is_none()
			);
		}
		assert!(
			!receivers
				.nacks(99, std::time::Instant::now() + Duration::from_millis(20))
				.is_empty()
		);
		let mut repair = 3u16.to_be_bytes().to_vec();
		repair.extend_from_slice(&packets[3]);
		let rtp = packet(104, 99, 701, false, &repair);
		let (rtp, changed) =
			crate::transport::stream_video_packet(&mut receivers, &mut metrics, true, false, rtp)
				.unwrap();
		assert_eq!(changed, None);
		let (ssrc, seq) = (rtp.ssrc, rtp.sequence);
		let received = receivers
			.push_timed(ssrc, seq, rtp.timestamp, false, None, &rtp.payload)
			.unwrap();
		assert_eq!(received.codec, Codec::H265);
		assert_eq!(received.data, encrypted);
		let mut playout = crate::video_playout::Playout::default();
		let mut sync = crate::stream_sync::Sync::default();
		receive_stream_video(
			&mut receivers,
			&mut playout,
			&mut sync,
			Some(&mut bob),
			&mut metrics,
			Some(received),
		);
		let due = playout
			.deadline()
			.expect("HEVC picture reached the playback queue");
		let (frame, presentation) = playout
			.pop_timed(due + Duration::from_millis(1))
			.unwrap()
			.unwrap();
		assert_eq!(frame.codec, Codec::H265);
		assert_eq!(frame.data, original);
		assert!(frame.keyframe && presentation.is_some());
		assert!(Codec::H265.has_parameter_sets(&frame.data));
		assert!(receivers.accept(1, false));
		let stats = receivers.take_stats();
		assert_eq!(
			(stats.complete, stats.incomplete, stats.repaired),
			(1, 0, 1)
		);
		// Switching codecs discards a partially buffered picture and gates predictions.
		assert!(
			receivers
				.push(700, packets.len() as u16, 1800, false, &[98, 1, 0x81, 7])
				.is_none()
		);
		assert_eq!(
			receivers.select_codec(700, 50, Codec::H264, false),
			Ok(Some(1))
		);
		assert!(receivers.pop().is_none());
		assert!(!receivers.accept(1, false));
		assert!(receivers.push(700, 50, 2700, true, &[0x65, 7]).is_some());
		// AV1 has OBU framing, not Annex B. The final size-less OBU must survive
		// aggregation/fragmentation and RTX byte-for-byte for DAVE authentication.
		let mut original = vec![0x2a, 3, 7, 7, 7, 0x30, 0x10];
		original.extend(std::iter::repeat_n(7, 1024));
		let encrypted = alice
			.session
			.encrypt(davey::MediaType::VIDEO, davey::Codec::AV1, &original)
			.unwrap()
			.into_owned();
		let mut first = vec![0x60, 4, 0x28];
		first.extend_from_slice(&encrypted[2..5]);
		first.extend_from_slice(&encrypted[5..106]);
		let chunks: Vec<_> = encrypted[106..].chunks(117).collect();
		let mut packets = vec![first];
		for (i, chunk) in chunks.iter().enumerate() {
			let mut payload = vec![if i + 1 == chunks.len() { 0x90 } else { 0xd0 }];
			payload.extend_from_slice(chunk);
			packets.push(payload);
		}
		for (i, payload) in packets.iter().enumerate().filter(|(i, _)| *i != 2) {
			let rtp = packet(105, 100 + i as u16, 700, i + 1 == packets.len(), payload);
			let (rtp, _) =
				stream_video_packet(&mut receivers, &mut metrics, true, true, rtp).unwrap();
			assert!(
				receivers
					.push_timed(
						rtp.ssrc,
						rtp.sequence,
						rtp.timestamp,
						rtp.marker,
						None,
						&rtp.payload
					)
					.is_none()
			);
		}
		let mut repair = 102u16.to_be_bytes().to_vec();
		repair.extend_from_slice(&packets[2]);
		let rtp = packet(106, 200, 701, false, &repair);
		assert!(
			stream_video_packet(&mut Receivers::default(), &mut metrics, true, false, rtp)
				.is_none()
		);
		let rtp = packet(106, 201, 701, false, &repair);
		let (rtp, changed) =
			stream_video_packet(&mut receivers, &mut metrics, true, true, rtp).unwrap();
		assert_eq!(changed, None);
		let received = receivers
			.push_timed(
				rtp.ssrc,
				rtp.sequence,
				rtp.timestamp,
				rtp.marker,
				None,
				&rtp.payload,
			)
			.unwrap();
		assert_eq!(received.codec, Codec::Av1);
		assert_eq!(received.data, encrypted);
		receive_stream_video(
			&mut receivers,
			&mut playout,
			&mut sync,
			Some(&mut bob),
			&mut metrics,
			Some(received),
		);
		let due = playout.deadline().unwrap();
		let (frame, tag) = playout
			.pop_timed(due + Duration::from_millis(1))
			.unwrap()
			.unwrap();
		assert_eq!(frame.codec, Codec::Av1);
		assert_eq!(frame.data, original);
		assert!(frame.keyframe && tag.is_some());
		assert_eq!(receivers.take_stats().repaired, 1);
	}

	#[tokio::test]
	async fn keyframe_recovery_after_idle_targets_the_active_source_over_encrypted_udp() {
		let receiver = UdpSocket::bind("127.0.0.1:0").await.unwrap();
		let sender = UdpSocket::bind("127.0.0.1:0").await.unwrap();
		receiver
			.connect(sender.local_addr().unwrap())
			.await
			.unwrap();
		sender
			.connect(receiver.local_addr().unwrap())
			.await
			.unwrap();
		let mut cipher = Encryption::new(&[7; 32]);
		let mut receivers = Receivers::default();
		receivers.announce(7, 700).unwrap();
		receivers.announce(7, 710).unwrap();
		receivers.accept(7, true);
		let start = std::time::Instant::now();
		assert!(receivers.take_keyframe_requests(start).is_empty());
		assert!(receivers.push(710, 1, 900, true, &[0x65, 1]).is_some());
		// A later broken picture exposes a non-repairable stream loss without a sequence gap.
		assert!(receivers.push(710, 2, 1800, false, &[0x41, 2]).is_none());
		assert!(receivers.push(710, 3, 2700, true, &[0x41, 3]).is_some());
		assert!(!receivers.accept(7, false));
		let detected = start + Duration::from_millis(20);
		assert_eq!(receivers.take_keyframe_requests(detected), [710]);
		let (header, body) = pli(99, 710);
		receiver
			.send(&cipher.seal_rtcp(&header, &body).unwrap())
			.await
			.unwrap();
		let mut packet = [0; MAX_PACKET];
		let length = timeout(Duration::from_secs(1), sender.recv(&mut packet))
			.await
			.unwrap()
			.unwrap();
		assert!(cipher.feedback(&packet[..length], 710).unwrap().keyframe);
		assert!(!cipher.feedback(&packet[..length], 700).unwrap().keyframe);
		assert!(
			receivers
				.take_keyframe_requests(detected + Duration::from_millis(499))
				.is_empty()
		);
		assert!(receivers.push(710, 4, 3600, true, &[0x65, 4]).is_some());
		assert!(receivers.accept(7, true));
		assert!(
			receivers
				.take_keyframe_requests(detected + Duration::from_millis(500))
				.is_empty()
		);
	}

	#[tokio::test]
	async fn video_gap_requests_authenticated_repair_and_accepts_rtx_after_the_next_picture() {
		let receiver = UdpSocket::bind("127.0.0.1:0").await.unwrap();
		let sender = UdpSocket::bind("127.0.0.1:0").await.unwrap();
		receiver
			.connect(sender.local_addr().unwrap())
			.await
			.unwrap();
		sender
			.connect(receiver.local_addr().unwrap())
			.await
			.unwrap();
		let mut cipher = Encryption::new(&[7; 32]);
		let mut peer = Encryption::new(&[7; 32]);
		let mut receivers = Receivers::default();
		receivers.announce(7, 700).unwrap();
		receivers.announce_rtx(700, 701).unwrap();
		assert!(
			receivers
				.push(700, 1, 900, false, &[0x7c, 0x85, 1])
				.is_none()
		);
		assert!(receivers.push(700, 3, 1800, true, &[0x41, 3]).is_none());
		let now = std::time::Instant::now() + Duration::from_millis(20);
		let requests = receivers.nacks(99, now);
		assert_eq!(requests.len(), 1);
		let (header, body) = &requests[0];
		receiver
			.send(&cipher.seal_rtcp(header, body).unwrap())
			.await
			.unwrap();
		let mut packet = [0; MAX_PACKET];
		let length = timeout(Duration::from_secs(1), sender.recv(&mut packet))
			.await
			.unwrap()
			.unwrap();
		assert_eq!(peer.feedback(&packet[..length], 700).unwrap().nacks, [2]);
		assert!(
			Encryption::new(&[8; 32])
				.open_rtcp(&packet[..length])
				.is_none()
		);
		// RTX restores the original sequence and timestamp of the withheld final fragment.
		let mut header = [0x80, 0x80 | 102, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0];
		header[4..8].copy_from_slice(&900u32.to_be_bytes());
		header[8..].copy_from_slice(&701u32.to_be_bytes());
		sender
			.send(&peer.seal(&header, &[0, 2, 0x7c, 0x45, 2]).unwrap())
			.await
			.unwrap();
		let length = timeout(Duration::from_secs(1), receiver.recv(&mut packet))
			.await
			.unwrap()
			.unwrap();
		let mut rtp = cipher.open(&packet[..length]).unwrap();
		let (ssrc, sequence) = receivers.restore_rtx(rtp.ssrc, &mut rtp.payload).unwrap();
		assert_eq!(
			receivers.push(ssrc, sequence, rtp.timestamp, rtp.marker, &rtp.payload),
			Some((7, vec![0, 0, 0, 1, 0x65, 1, 2]))
		);
		assert!(receivers.accept(7, true));
		assert_eq!(receivers.pop(), Some((7, vec![0, 0, 0, 1, 0x41, 3])));
		assert!(receivers.accept(7, false));
		assert!(
			receivers
				.nacks(99, now + Duration::from_millis(40))
				.is_empty()
		);
	}

	#[tokio::test]
	async fn udp_send_errors_drop_datagrams_without_waiting_and_recover() {
		let receiver = UdpSocket::bind("127.0.0.1:0").await.unwrap();
		let sender = UdpSocket::bind("127.0.0.1:0").await.unwrap();
		sender
			.connect(receiver.local_addr().unwrap())
			.await
			.unwrap();
		sender.writable().await.unwrap();
		let mut failures = UdpFailures::default();
		// An oversized datagram gives a real socket error without needing a live outage.
		let invalid = vec![0; 65_536];
		assert!(failures.send(&sender, &invalid, "outage").is_ok());
		assert!(failures.0.is_some());
		failures.0 = Some(Instant::now() - UDP_OUTAGE);
		assert_eq!(failures.send(&sender, &invalid, "outage"), Err("outage"));
		assert!(failures.send(&sender, b"recovered", "outage").is_ok());
		assert!(failures.0.is_none());
		let mut packet = [0; 16];
		let length = timeout(Duration::from_secs(1), receiver.recv(&mut packet))
			.await
			.unwrap()
			.unwrap();
		assert_eq!(&packet[..length], b"recovered");
	}

	#[test]
	fn decoder_cleanup_announcement_preserves_streams_and_partial_updates() {
		let (decoder, _) = spawn_decoder(Arc::new(|_| {})).unwrap();
		let mut receivers = Receivers::default();
		let streams = json!({"video_ssrc": 0, "streams": [
			{"ssrc": 700, "rtx_ssrc": 701},
			{"ssrc": 710, "rtx_ssrc": 711}
		]});
		announce_video(&mut receivers, &decoder, 7, &streams).unwrap();
		assert!(receivers.has_sources());
		assert_eq!(
			receivers.push(700, 1, 90, true, &[0x65, 1]),
			Some((7, vec![0, 0, 0, 1, 0x65, 1]))
		);
		// An absent list is a partial update, so other sources stay bound.
		announce_video(
			&mut receivers,
			&decoder,
			7,
			&json!({"video_ssrc": 710, "rtx_ssrc": 711}),
		)
		.unwrap();
		assert!(receivers.push(700, 2, 180, true, &[0x65, 3]).is_some());
		assert_eq!(
			receivers.restore_rtx(711, &mut vec![0, 4, 0x65]),
			Some((710, 4))
		);
		assert_eq!(
			receivers.restore_rtx(701, &mut vec![0, 4, 0x65]),
			Some((700, 4))
		);
		assert!(
			receivers
				.push(710, 1, 90, false, &[0x7c, 0x85, 1])
				.is_none()
		);
		announce_video(
			&mut receivers,
			&decoder,
			7,
			&json!({"video_ssrc": 710, "streams": [{"ssrc": 710, "rtx_ssrc": 711}]}),
		)
		.unwrap();
		assert!(receivers.push(700, 3, 270, true, &[0x65, 4]).is_none());
		assert!(receivers.restore_rtx(701, &mut vec![0, 4, 0x65]).is_none());
		assert_eq!(
			receivers.push(710, 2, 90, true, &[0x7c, 0x45, 2]),
			Some((7, vec![0, 0, 0, 1, 0x65, 1, 2]))
		);
		assert_eq!(receivers.keyframe_requests().collect::<Vec<_>>(), vec![710]);
		announce_video(
			&mut receivers,
			&decoder,
			7,
			&json!({"video_ssrc": 720, "streams": []}),
		)
		.unwrap();
		assert!(receivers.push(710, 3, 180, true, &[0x65, 4]).is_none());
		assert_eq!(receivers.keyframe_requests().collect::<Vec<_>>(), vec![720]);
		announce_video(
			&mut receivers,
			&decoder,
			7,
			&json!({"video_ssrc": 0, "streams": []}),
		)
		.unwrap();
		assert!(!receivers.has_sources());
		assert!(receivers.push(710, 5, 270, true, &[0x65, 4]).is_none());
	}

	#[test]
	fn a_stall_asks_every_announced_sender_for_a_keyframe() {
		let mut metrics =
			crate::diagnostics::Metrics::new(crate::diagnostics::Scope::StreamReceive);
		let mut watch = VideoWatch::new();
		let mut receivers = Receivers::default();
		let (decoder, _lost) =
			crate::video_receive::spawn_decoder(std::sync::Arc::new(|_| {})).expect("decoder");
		let later = Instant::now() + VIDEO_STALL * 2;
		// No announced source yet: elapsed time alone must not manufacture a request.
		assert!(!watch.tick(&mut metrics, &mut receivers, Some(&decoder), later));
		assert!(!receivers.awaiting());
		// Without a decoder there is nothing to keep alive, so no request is made either.
		receivers.announce(9, 900).unwrap();
		assert!(!watch.tick(&mut metrics, &mut receivers, None, later));
		receivers.remove(9);
		receivers.announce(7, 700).unwrap();
		receivers.announce(8, 800).unwrap();
		// A delivered keyframe from each sender clears what announce owed.
		for ssrc in [700, 800] {
			assert!(receivers.push(ssrc, 1, 900, true, &[0x65, 1]).is_some());
		}
		assert!(receivers.accept(7, true) && receivers.accept(8, true));
		assert!(!receivers.awaiting());
		// Video stops with nothing marked lost; only the elapsed-time path can recover it.
		assert!(watch.tick(&mut metrics, &mut receivers, Some(&decoder), later));
		assert_eq!(
			receivers.keyframe_requests().collect::<Vec<_>>(),
			vec![700, 800]
		);
		// Nothing was lost, so predictions keep decoding while the keyframe is pending. A
		// sender slow to answer (seen with console streams) otherwise stays stalled: each
		// tick before its keyframe's picture appears gated the predictions after it.
		assert!(!receivers.awaiting());
		assert!(receivers.accept(7, false));
		assert!(watch.tick(&mut metrics, &mut receivers, Some(&decoder), later));
		assert!(receivers.accept(7, true) && receivers.accept(7, false));
		assert_eq!(receivers.keyframe_requests().collect::<Vec<_>>(), vec![800]);
		// A real loss still gates until the keyframe.
		receivers.require_keyframe(8);
		assert!(!receivers.accept(8, false));
		assert_eq!(receivers.keyframe_requests().collect::<Vec<_>>(), vec![800]);
	}

	async fn receive_media(socket: &UdpSocket, packet: &mut [u8]) -> (usize, SocketAddr) {
		loop {
			let received = socket.recv_from(packet).await.unwrap();
			if received.0 != 8 {
				return received;
			}
			assert_eq!(&packet[..4], &[0x13, 0x37, 0xca, 0xfe]);
		}
	}
	#[test]
	fn stream_audio_is_bounded_paced_and_cleared_on_rekey_or_stall() {
		let start = Instant::now();
		let mut shared = StreamAudio {
			encoder: Encoder::new(48_000, Channels::Stereo, Application::Audio).unwrap(),
			pending: Vec::with_capacity(STREAM_AUDIO_PENDING),
			epoch: 0,
			speaking: true,
			last_tick: start,
		};
		let (send, mut receive) = tokio::sync::mpsc::channel(16);
		let enqueue = |samples| {
			send.try_send(crate::screen::AudioChunk { samples, epoch: 0 })
				.unwrap()
		};
		// Preserve a batched callback in 20 ms frames instead of sending a burst.
		enqueue(
			[
				vec![0.25; STREAM_AUDIO_FRAME],
				vec![0.5; STREAM_AUDIO_FRAME],
			]
			.concat(),
		);
		assert_eq!(
			shared.next(&mut receive, 0, true, start).unwrap(),
			[0.25; STREAM_AUDIO_FRAME]
		);
		assert_eq!(
			shared
				.next(&mut receive, 0, true, start + Duration::from_millis(20))
				.unwrap(),
			[0.5; STREAM_AUDIO_FRAME]
		);
		assert!(
			shared
				.next(&mut receive, 0, true, start + Duration::from_millis(40))
				.is_none()
		);
		// Reject invalid PCM before it can reach Opus or grow the pending allocation.
		for chunk in [
			vec![0.0; 3],
			vec![f32::NAN; 2],
			vec![f32::INFINITY; 2],
			vec![0.0; crate::screen::MAX_AUDIO_SAMPLES + 2],
		] {
			enqueue(chunk);
		}
		assert!(
			shared
				.next(&mut receive, 0, true, start + Duration::from_millis(60))
				.is_none()
		);
		for _ in 0..16 {
			enqueue(vec![2.0; crate::screen::MAX_AUDIO_SAMPLES]);
		}
		assert_eq!(
			shared
				.next(&mut receive, 0, true, start + Duration::from_millis(80))
				.unwrap(),
			[1.0; STREAM_AUDIO_FRAME]
		);
		assert_eq!(
			shared.pending.len(),
			STREAM_AUDIO_PENDING - STREAM_AUDIO_FRAME
		);
		assert_eq!(shared.pending.capacity(), STREAM_AUDIO_PENDING);
		enqueue(vec![0.75; STREAM_AUDIO_FRAME]);
		assert!(
			shared
				.next(&mut receive, 0, true, start + Duration::from_millis(180))
				.is_none()
		);
		assert!(shared.pending.is_empty());
		assert!(receive.is_empty());
		assert!(!shared.speaking);
		let before_switch = start + Duration::from_millis(200);
		enqueue(vec![0.75; STREAM_AUDIO_FRAME / 2]);
		assert!(shared.next(&mut receive, 0, true, before_switch).is_none());
		enqueue(vec![0.5; STREAM_AUDIO_FRAME]);
		send.try_send(crate::screen::AudioChunk {
			samples: vec![-0.25; STREAM_AUDIO_FRAME],
			epoch: 1,
		})
		.unwrap();
		assert_eq!(
			shared
				.next(
					&mut receive,
					1,
					true,
					before_switch + Duration::from_millis(10)
				)
				.unwrap(),
			[-0.25; STREAM_AUDIO_FRAME],
		);
		enqueue(vec![0.75; STREAM_AUDIO_FRAME]);
		assert!(
			shared
				.next(&mut receive, 1, false, start + Duration::from_millis(220))
				.is_none()
		);
		assert!(receive.is_empty());
		// No tick is required between invalidation and the next secure epoch.
		shared
			.pending
			.extend_from_slice(&[0.75; STREAM_AUDIO_FRAME]);
		shared.speaking = true;
		enqueue(vec![0.75; STREAM_AUDIO_FRAME]);
		let (_, frames) = tokio::sync::mpsc::channel(3);
		let mut video = Some(crate::screen::Video {
			settings: crate::screen::Settings {
				source: crate::screen::SourceId::Display(1),
				width: 1280,
				height: 720,
				fps: 30,
				cursor: true,
				audio: true,
			},
			max_bitrate: 4_000_000,
			frames,
			ready: Arc::new(AtomicBool::new(true)),
			keyframe: Arc::new(AtomicBool::new(false)),
			codec: Arc::new(std::sync::atomic::AtomicU8::new(101)),
			av1_failed: Arc::new(AtomicBool::new(false)),
			requested_codec: Codec::H264,
			bitrate: Arc::new(std::sync::atomic::AtomicU32::new(4_000_000)),
			audio_epoch: Arc::new(std::sync::atomic::AtomicU64::new(0)),
			audio: Some(receive),
		});
		let mut shared = Some(shared);
		invalidate_stream(&mut video, &mut shared);
		let video = video.as_mut().unwrap();
		assert!(!video.ready.load(Ordering::Acquire));
		assert!(video.keyframe.load(Ordering::Acquire));
		let shared = shared.as_mut().unwrap();
		assert!(shared.pending.is_empty());
		assert!(!shared.speaking);
		assert!(video.audio.as_ref().unwrap().is_empty());
		let epoch = video.audio_epoch.load(Ordering::Acquire);
		assert_eq!(epoch, 1);
		// An in-flight capture can finish after the flush and readiness resumes.
		video.ready.store(true, Ordering::Release);
		enqueue(vec![0.75; STREAM_AUDIO_FRAME]);
		assert!(
			shared
				.next(
					video.audio.as_mut().unwrap(),
					epoch,
					true,
					start + Duration::from_millis(220)
				)
				.is_none()
		);
		send.try_send(crate::screen::AudioChunk {
			samples: vec![0.25; STREAM_AUDIO_FRAME],
			epoch,
		})
		.unwrap();
		assert_eq!(
			shared
				.next(
					video.audio.as_mut().unwrap(),
					epoch,
					true,
					start + Duration::from_millis(240)
				)
				.unwrap(),
			[0.25; STREAM_AUDIO_FRAME]
		);

		{
			let mut audio = Some(StreamAudio {
				encoder: Encoder::new(48_000, Channels::Stereo, Application::Audio).unwrap(),
				pending: Vec::with_capacity(STREAM_AUDIO_PENDING),
				epoch: 0,
				speaking: false,
				last_tick: Instant::now(),
			});
			let event = soundshare_announcement(&mut audio, 42, 0).unwrap();
			assert_eq!(
				event,
				json!({"op":5,"d":{"speaking":2,"delay":0,"ssrc":42}})
			);
			assert!(audio.unwrap().speaking);
		}
	}
	#[test]
	fn validated_endpoints_discovery_and_real_opus() {
		assert!(endpoint("voice-1.discord.media:443").is_ok());
		assert_eq!(
			endpoint("wss://voice-1.discord.media:443/").as_deref(),
			Ok("wss://voice-1.discord.media/?v=8")
		);
		assert_eq!(
			endpoint("rtc.discord.media:443/synthetic-room-path").as_deref(),
			Ok("wss://rtc.discord.media/synthetic-room-path?v=8")
		);
		assert_eq!(
			endpoint("//voice-1.discord.media:443/").as_deref(),
			Ok("wss://voice-1.discord.media/?v=8")
		);
		assert_eq!(
			endpoint("wss://voice-1.discord.media:8443/voice%2Fsession").as_deref(),
			Ok("wss://voice-1.discord.media:8443/voice%2Fsession?v=8")
		);
		for bad in [
			"",
			"127.0.0.1",
			"voice.discord.media.evil.test",
			"evil.test/voice.discord.media",
			"//voice.discord.media.evil.test/voice",
			"ws://voice.discord.media/voice",
			"https://voice.discord.media/voice",
			"voice.dis\ncord.media/voice",
			"voice.discord.media\\voice",
			"token@voice.discord.media",
			"voice.discord.media?token=x",
			"voice.discord.media/voice#fragment",
		] {
			assert!(endpoint(bad).is_err());
		}
		assert!(endpoint(&format!("voice.discord.media/{}", "a".repeat(256))).is_err());
		assert!(!public_ip("127.0.0.1".parse().unwrap()));
		assert!(!public_ip("192.168.1.1".parse().unwrap()));
		let mut reply = [0; 74];
		reply[..4].copy_from_slice(&[0, 2, 0, 70]);
		reply[4..8].copy_from_slice(&42u32.to_be_bytes());
		reply[8..17].copy_from_slice(b"127.0.0.1");
		reply[72..].copy_from_slice(&1234u16.to_be_bytes());
		assert_eq!(discovery(&reply, 42).unwrap().1, 1234);
		assert!(discovery(&reply, 43).is_err());
		let mut encoder = Encoder::new(48_000, Channels::Stereo, Application::Voip).unwrap();
		let mut decoder = Decoder::new(48_000, Channels::Mono).unwrap();
		let input = std::array::from_fn::<_, 1920, _>(|i| ((i / 2) as f32 * 0.06).sin() * 0.2);
		let mut encoded = [0; 1275];
		let length = encoder.encode_float(&input, &mut encoded).unwrap();
		let mut output = [0.0; 960];
		assert_eq!(
			decoder
				.decode_float(&encoded[..length], &mut output, false)
				.unwrap(),
			960
		);
		assert!(output.iter().any(|sample| sample.abs() > 0.01));

		{
			assert!(h264_negotiated(&json!({"video_codec":"H264"})));
			assert!(!h264_negotiated(&json!({"video_codec":"VP8"})));
			assert!(!h264_negotiated(
				&json!({"sdp":"a=rtpmap:101 H264/90000\\r\\n"})
			));
		}
	}
	#[tokio::test]
	async fn local_voice_websocket_udp_dave_and_opus_exchange() {
		local_voice_exchange(false, false, 4014).await;
	}
	#[tokio::test]
	async fn local_guild_voice_waiting_mixed_audio_and_resume() {
		for code in [4014, 4021] {
			local_voice_exchange(true, false, code).await;
		}
	}
	#[tokio::test]
	async fn local_stage_voice_negotiating_dave_v1_completes_e2ee() {
		local_voice_exchange(true, true, 4014).await;
	}
	async fn local_voice_exchange(guild: bool, stage: bool, terminal_code: u16) {
		use client_core::voice::Secret;
		use model::Id;
		use tokio::net::TcpListener;
		let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
		let address = listener.local_addr().unwrap();
		let mut routed =
			url::Url::parse(&endpoint("rtc.discord.media:443/synthetic-room-path").unwrap())
				.unwrap();
		// Redirect only the synthetic socket's authority to loopback. Keep the
		// production normalizer's path/query through both Identify and Resume.
		routed.set_scheme("ws").unwrap();
		routed.set_host(Some("127.0.0.1")).unwrap();
		routed.set_port(Some(address.port())).unwrap();
		let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
		let port = udp.local_addr().unwrap().port();
		let (done_tx, done_rx) = tokio::sync::oneshot::channel();
		let (captured_tx, mut captured_rx) = tokio::sync::oneshot::channel();
		let (waiting_tx, waiting_rx) = tokio::sync::oneshot::channel();
		let (heard_tx, heard_rx) = tokio::sync::oneshot::channel();
		let (resumed_tx, resumed_rx) = tokio::sync::oneshot::channel();
		let server = tokio::spawn(async move {
			#[allow(clippy::result_large_err)] // Tungstenite fixes this callback's error response type.
			let check_route = |request: &tokio_tungstenite::tungstenite::handshake::server::Request,
			                   response: tokio_tungstenite::tungstenite::handshake::server::Response| {
				assert_eq!(request.uri().path(), "/synthetic-room-path");
				assert_eq!(request.uri().query(), Some("v=8"));
				Ok(response)
			};
			let (tcp, _) = listener.accept().await.unwrap();
			let mut ws = tokio_tungstenite::accept_hdr_async(tcp, check_route)
				.await
				.unwrap();
			let identify = ws.next().await.unwrap().unwrap().into_text().unwrap();
			let identify: Value = serde_json::from_str(&identify).unwrap();
			assert_eq!(identify["op"], 0);
			assert_eq!(identify["d"]["server_id"], if guild { "30" } else { "3" });
			assert_eq!(identify["d"]["max_dave_protocol_version"], 1);
			assert_eq!(identify["d"]["video"], true);
			ws.send(Message::Text(
				json!({"op":8,"d":{"heartbeat_interval":5000}})
					.to_string()
					.into(),
			))
			.await
			.unwrap();
			ws.send(Message::Text(
				json!({"op":2,"d":{"ssrc":42,"ip":"127.0.0.1","port":port,"modes":[MODE]}})
					.to_string()
					.into(),
			))
			.await
			.unwrap();
			loop {
				let event: Value =
					serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap())
						.unwrap();
				if event["op"] == 3 {
					ws.send(Message::Text(
						json!({"op":6,"d":{"t":event["d"]["t"]}}).to_string().into(),
					))
					.await
					.unwrap();
					continue;
				}
				assert_eq!(event["op"], 12);
				assert_eq!(event["d"]["audio_ssrc"], 42);
				assert_eq!(event["d"]["video_ssrc"], 0);
				assert_eq!(event["d"]["streams"], json!([]));
				break;
			}
			let mut probe = [0; 4096];
			let (n, client) = udp.recv_from(&mut probe).await.unwrap();
			assert_eq!(n, 74);
			if guild && terminal_code == 4014 {
				let first_probe: [u8; 74] = probe[..n].try_into().unwrap();
				let (retry_len, retry_client) = udp.recv_from(&mut probe).await.unwrap();
				assert_eq!(retry_client, client);
				assert_eq!(&probe[..retry_len], &first_probe);
			}
			probe[..4].copy_from_slice(&[0, 2, 0, 70]);
			probe[8..17].copy_from_slice(b"127.0.0.1");
			probe[72..74].copy_from_slice(&client.port().to_be_bytes());
			udp.send_to(&probe[..74], client).await.unwrap();
			let delivery = crate::test_mls::Delivery::new();
			let mut bob = Dave::new(2, (!guild).then_some(1), 3).unwrap();
			bob.session.set_external_sender(&delivery.external).unwrap();
			let mut charlie = Dave::new(4, None, 3).unwrap();
			if guild {
				bob.connect(&[1, 2, 4]).unwrap();
				charlie
					.session
					.set_external_sender(&delivery.external)
					.unwrap();
				charlie.connect(&[1, 2, 4]).unwrap();
				let (commit, welcome) = delivery.add(&mut bob, &charlie.key_package().unwrap());
				bob.group_changed(29, &[&[0, 0], commit.as_slice()].concat())
					.unwrap()
					.unwrap();
				charlie
					.group_changed(30, &[&[0, 0], welcome.as_slice()].concat())
					.unwrap()
					.unwrap();
			}
			loop {
				let message = ws.next().await.unwrap().unwrap();
				let event: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
				if event["op"] == 3 {
					ws.send(Message::Text(
						json!({"op":6,"d":{"t":event["d"]["t"]}}).to_string().into(),
					))
					.await
					.unwrap();
					continue;
				}
				assert_eq!(event["op"], 1);
				assert_eq!(event["d"]["data"]["mode"], MODE);
				break;
			}
			let mut external = vec![0, 1, 25];
			external.extend(&delivery.external);
			ws.send(Message::Binary(external.into())).await.unwrap();
			ws.send(Message::Text(
				json!({"op":4,"d":{"mode":MODE,"secret_key":vec![7;32],"dave_protocol_version":1}})
					.to_string()
					.into(),
			))
			.await
			.unwrap();
			if !guild {
				// Discord announces the already connected DM peer to the joiner before any welcome.
				ws.send(Message::Text(
					json!({"op":11,"d":{"user_ids":["1","2"]}})
						.to_string()
						.into(),
				))
				.await
				.unwrap();
			}
			let mut audio_announced = false;
			let package = loop {
				match ws.next().await.unwrap().unwrap() {
					Message::Binary(bytes) => {
						assert!(audio_announced);
						break bytes;
					}
					Message::Text(text) => {
						let value: Value = serde_json::from_str(&text).unwrap();
						if value["op"] == 5 {
							assert_eq!(value["d"]["speaking"], 0);
							assert_eq!(value["d"]["ssrc"], 42);
							audio_announced = true;
							continue;
						}
						assert_eq!(value["op"], 3);
						ws.send(Message::Text(
							json!({"op":6,"d":{"t":value["d"]["t"]}}).to_string().into(),
						))
						.await
						.unwrap();
					}
					_ => panic!("unexpected test client frame"),
				}
			};
			assert_eq!(package[0], 26);
			if guild {
				ws.send(Message::Text(
					json!({"op":21,"d":{"protocol_version":1,"transition_id":0}})
						.to_string()
						.into(),
				))
				.await
				.unwrap();
				waiting_rx.await.unwrap();
				// Even queued synthetic capture cannot leave while the empty room lacks media keys.
				assert!(
					timeout(Duration::from_millis(80), receive_media(&udp, &mut probe))
						.await
						.is_err()
				);
				ws.send(Message::Text(
					json!({"op":11,"d":{"user_ids":["1","2","4"]}})
						.to_string()
						.into(),
				))
				.await
				.unwrap();
				let proposal = delivery.add_proposal(&bob, &package);
				charlie.proposals(&proposal).unwrap();
			}
			let (commit, welcome) = delivery.add(&mut bob, &package);
			let mut committed = vec![0, 0];
			committed.extend(commit);
			bob.group_changed(29, &committed).unwrap().unwrap();
			if guild {
				charlie.group_changed(29, &committed).unwrap().unwrap();
			}
			assert!(bob.ready);
			let mut welcome_frame = vec![0, 2, 30, 0, 0];
			welcome_frame.extend(welcome);
			ws.send(Message::Binary(welcome_frame.into()))
				.await
				.unwrap();
			// Exercise media readiness after a scheduling gap while the fixture
			// supplies continuous capture and fences signaling before UDP.
			std::thread::sleep(Duration::from_millis(100));
			ws.send(Message::Text(
				json!({"op":5,"seq":3,"d":{"user_id":"2","ssrc":43,"speaking":1}})
					.to_string()
					.into(),
			))
			.await
			.unwrap();
			if guild {
				ws.send(Message::Text(
					json!({"op":5,"seq":4,"d":{"user_id":"4","ssrc":44,"speaking":1}})
						.to_string()
						.into(),
				))
				.await
				.unwrap();
			}
			// Fence the SSRC announcements before UDP can race ahead of signaling. Speaking
			// notifications are collected from here on.
			let mut notifications = Vec::new();
			ws.send(Message::Ping(b"announced".to_vec().into()))
				.await
				.unwrap();
			loop {
				match ws.next().await.unwrap().unwrap() {
					Message::Pong(data) if data.as_ref() == b"announced" => break,
					Message::Text(text) => {
						let event: Value = serde_json::from_str(&text).unwrap();
						if event["op"] == 3 {
							ws.send(Message::Text(
								json!({"op":6,"d":{"t":event["d"]["t"]}}).to_string().into(),
							))
							.await
							.unwrap();
						} else {
							assert_eq!(event["op"], 5);
							notifications.push(event["d"]["speaking"].as_u64().unwrap());
						}
					}
					_ => panic!("unexpected test client frame before SSRC acknowledgement"),
				}
			}
			let (length, _) = receive_media(&udp, &mut probe).await;
			let mut transport = Encryption::new(&[7; 32]);
			let opened = transport.open(&probe[..length]).unwrap();
			let (ssrc, ciphertext) = (opened.ssrc, opened.payload);
			assert_eq!(ssrc, 42);
			let encoded = bob
				.session
				.decrypt(1, davey::MediaType::AUDIO, &ciphertext)
				.unwrap();
			// Guild calls here choose Maximum: upstream's stereo CBR wire format. DM calls use
			// the default, which follows the 64 kb/s DM bitrate with mono VBR packets.
			if guild {
				assert_eq!(
					opus2::packet::get_nb_channels(&encoded).unwrap(),
					Channels::Stereo
				);
				assert_eq!(encoded.len(), 1275);
			} else {
				assert_eq!(
					opus2::packet::get_nb_channels(&encoded).unwrap(),
					Channels::Mono
				);
				assert!(encoded.len() < 1275);
			}
			let mut decoder = Decoder::new(48_000, Channels::Mono).unwrap();
			let mut out = [0.0; 960];
			assert_eq!(
				decoder.decode_float(&encoded, &mut out, false).unwrap(),
				960
			);
			assert!(out.iter().any(|s| s.abs() > 0.01));
			captured_tx.send(()).unwrap();
			let mut encoder = Encoder::new(48_000, Channels::Mono, Application::Voip).unwrap();
			let mut encoded = [0; 1275];
			let length = encoder.encode_float(&out, &mut encoded).unwrap();
			let encrypted = bob.session.encrypt_opus(&encoded[..length]).unwrap();
			let header = [0x80, 120, 0, 1, 0, 0, 0, 1, 0, 0, 0, 43];
			let packet = transport.seal(&header, &encrypted).unwrap();
			udp.send_to(&packet, client).await.unwrap();
			if guild {
				let encrypted = charlie.session.encrypt_opus(&encoded[..length]).unwrap();
				let mut header = header;
				header[11] = 44;
				let packet = transport.seal(&header, &encrypted).unwrap();
				udp.send_to(&packet, client).await.unwrap();
			}
			// Capture turns silent above while its frames keep coming, like an open
			// microphone: the notification set by the voiced frames must clear without
			// frames stopping.
			timeout(Duration::from_secs(10), async {
				while !notifications.ends_with(&[1, 0]) {
					match ws.next().await.unwrap().unwrap() {
						Message::Text(text) => {
							let event: Value = serde_json::from_str(&text).unwrap();
							if event["op"] == 3 {
								ws.send(Message::Text(
									json!({"op":6,"d":{"t":event["d"]["t"]}}).to_string().into(),
								))
								.await
								.unwrap();
							} else {
								assert_eq!(event["op"], 5);
								notifications.push(event["d"]["speaking"].as_u64().unwrap());
							}
						}
						other => panic!(
							"unexpected test client frame while capture is silent: {other:?}"
						),
					}
				}
			})
			.await
			.expect("speaking was not cleared while the open microphone stayed silent");
			// Resume only after the client has actually played the initial remote audio.
			heard_rx.await.unwrap();
			if guild {
				ws.send(Message::Close(Some(
					tokio_tungstenite::tungstenite::protocol::CloseFrame {
						code: 4015.into(),
						reason: "synthetic server restart".into(),
					},
				)))
				.await
				.unwrap();
			}
			drop(ws);
			let (tcp, _) = listener.accept().await.unwrap();
			let mut ws = tokio_tungstenite::accept_hdr_async(tcp, check_route)
				.await
				.unwrap();
			let resume: Value =
				serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
			assert_eq!(resume["op"], 7);
			assert_eq!(resume["d"]["seq_ack"], if guild { 4 } else { 3 });
			assert_eq!(resume["d"]["server_id"], if guild { "30" } else { "3" });
			ws.send(Message::Text(
				json!({"op":8,"d":{"heartbeat_interval":5000}})
					.to_string()
					.into(),
			))
			.await
			.unwrap();
			ws.send(Message::Text(json!({"op":9,"d":null}).to_string().into()))
				.await
				.unwrap();
			resumed_rx.await.unwrap();
			// A new encrypted frame after resume reuses the live MLS group, never its old nonce.
			let encrypted = bob.session.encrypt_opus(&encoded[..length]).unwrap();
			let mut header = header;
			header[3] = 2;
			let packet = transport.seal(&header, &encrypted).unwrap();
			udp.send_to(&packet, client).await.unwrap();
			done_rx.await.unwrap();
			if guild {
				ws.send(Message::Close(Some(
					tokio_tungstenite::tungstenite::protocol::CloseFrame {
						code: terminal_code.into(),
						reason: "synthetic terminal disconnect".into(),
					},
				)))
				.await
				.unwrap();
				// A terminal disconnect must never attempt another connection.
				assert!(
					timeout(Duration::from_millis(100), listener.accept())
						.await
						.is_err()
				);
			}
		});
		let credentials = VoiceConnection {
			channel: Id(3),
			user: Id(1),
			peer: (!guild).then_some(Id(2)),
			guild: guild.then_some(Id(30)),
			stage,
			session: Secret::new("synthetic-session".into()).unwrap(),
			token: Secret::new("synthetic-token".into()).unwrap(),
			endpoint: "not-used-in-test".into(),
			request: 1,
		};
		let (capture_tx, capture) = std::sync::mpsc::sync_channel(8);
		capture_tx.try_send([0.25; 960]).unwrap();
		let (playback, playback_rx) = std::sync::mpsc::sync_channel(8);
		let (control_tx, control_rx) = watch::channel(Controls {
			microphone: if guild {
				model::voice_settings::MicrophoneQuality::Maximum
			} else {
				model::voice_settings::MicrophoneQuality::Channel
			},
			..Controls::default()
		});
		let (_camera_tx, camera_rx) = std::sync::mpsc::sync_channel(1);
		let (status_tx, mut status_rx) = tokio::sync::mpsc::channel(8);
		let (latency_tx, latency_rx) = std::sync::mpsc::sync_channel(8);
		let task = tokio::spawn(run_inner(
			credentials,
			capture,
			playback,
			control_rx,
			Some(camera_rx),
			None,
			[const { None }; client_core::voice::MAX_WATCHED_STREAMS],
			move |status| match status {
				Status::Latency(sample) => latency_tx.try_send(sample).map_err(|_| ()),
				status => status_tx.try_send(status).map_err(|_| ()),
			},
			Identity::generate(),
			routed.into(),
			true,
		));
		// Loaded macOS release runners took ~9 s for the guild case; 10 s was too tight.
		let pcm = timeout(Duration::from_secs(30), async {
			assert!(matches!(
				status_rx.recv().await.unwrap(),
				Status::Connecting
			));
			assert!(matches!(
				status_rx.recv().await.unwrap(),
				Status::Discovering
			));
			assert!(matches!(
				status_rx.recv().await.unwrap(),
				Status::CameraAvailable(false)
			));
			assert!(matches!(
				status_rx.recv().await.unwrap(),
				Status::TransportReady
			));
			assert!(matches!(status_rx.recv().await.unwrap(), Status::Securing));
			let mut ready = 0;
			let mut heard = false;
			let mut waiting = false;
			let mut captured = false;
			let mut resumed_pcm = None;
			let mut waiting_tx = Some(waiting_tx);
			let mut heard_tx = Some(heard_tx);
			let mut resumed_tx = Some(resumed_tx);
			let mut capture_tick = tokio::time::interval(Duration::from_millis(20));
			capture_tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
			loop {
				tokio::select! {
					status = status_rx.recv() => match status.unwrap() {
						Status::Ready { privacy_code } => {
							assert!(privacy_code.is_some());
							ready += 1;
							if ready == 2 {
								// Discard first-session playback before allowing the peer's new frame.
								for _ in 0..8 {
									if playback_rx.try_recv().is_err() { break; }
								}
								resumed_tx.take().unwrap().send(()).unwrap();
							}
						}
						Status::RemoteAudio => {
							heard = true;
							if let Some(sender) = heard_tx.take() { sender.send(()).unwrap(); }
						}
						Status::WaitingForPeer => {
							waiting = true;
							if let Some(sender) = waiting_tx.take() { sender.send(()).unwrap(); }
						}
						Status::Connecting | Status::Discovering | Status::Securing
						| Status::TransportReady | Status::Speaking(_) | Status::CameraAvailable(_) => {}
						Status::Latency(_) => unreachable!("latency uses its own queue"),
					},
					result = &mut captured_rx, if !captured => {
						result.unwrap();
						captured = true;
					},
					_ = capture_tick.tick(), if ready > 0 => {
						// A bounded continuous microphone whose frames arrive in pairs, so no
						// scheduling gap stops them: voiced until the first packet is captured,
						// then silent, like an open microphone.
						let voiced = std::array::from_fn(|i| (i as f32 * 0.06).sin() * 0.3);
						for _ in 0..2 {
							let frame = if captured { [0.0; 960] } else { voiced };
							match capture_tx.try_send(frame) {
								Ok(()) | Err(std::sync::mpsc::TrySendError::Full(_)) => {}
								Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {
									panic!("test capture stopped before peer receipt")
								}
							}
						}
						if ready == 2 {
							resumed_pcm = playback_rx.try_recv().ok();
						}
					}
				}
				if ready == 2
					&& heard
					&& captured
					&& let Some(pcm) = resumed_pcm.take()
				{
					assert_eq!(waiting, guild);
					break pcm;
				}
			}
		})
		.await
		.unwrap();
		assert!(pcm.samples.iter().any(|s| s.abs() > 0.01));
		// Latency samples ride heartbeat ACKs, which the audio exchange does
		// not synchronize with, so both expected samples may still be in
		// flight when the exchange completes above. Collect them with a
		// bounded wait instead of assuming they already arrived.
		let mut saw_sample = false;
		let mut saw_reset = false;
		let latency_deadline = tokio::time::Instant::now() + Duration::from_secs(10);
		while !(saw_sample && saw_reset) {
			match latency_rx.try_recv() {
				Ok(Some(_)) => saw_sample = true,
				Ok(None) => saw_reset = true,
				Err(std::sync::mpsc::TryRecvError::Empty) => {
					assert!(
						tokio::time::Instant::now() < latency_deadline,
						"no complete latency pair within 10 s (sample={saw_sample}, reset={saw_reset})"
					);
					tokio::time::sleep(Duration::from_millis(10)).await;
				}
				Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
			}
		}
		assert!(saw_sample, "expected a latency sample from heartbeat ACKs");
		assert!(saw_reset, "expected the resume latency reset");
		if guild {
			done_tx.send(()).unwrap();
			assert_eq!(
				timeout(Duration::from_secs(2), task)
					.await
					.unwrap()
					.unwrap(),
				Err(DISCONNECTED_BY_DISCORD)
			);
			drop(control_tx);
		} else {
			drop(control_tx);
			assert!(task.await.unwrap().is_ok());
			done_tx.send(()).unwrap();
		}
		server.await.unwrap();
	}

	#[tokio::test]
	async fn local_voice_peer_disconnect_enters_waiting_without_timeout() {
		use client_core::voice::Secret;
		use model::Id;
		use tokio::net::TcpListener;
		let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
		let address = listener.local_addr().unwrap();
		let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
		let port = udp.local_addr().unwrap().port();
		let (waiting_peer_tx, waiting_peer_rx) = tokio::sync::oneshot::channel();
		let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();

		let server = tokio::spawn(async move {
			let (tcp, _) = listener.accept().await.unwrap();
			let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
			let _identify = ws.next().await.unwrap().unwrap();
			ws.send(Message::Text(
				json!({"op":8,"d":{"heartbeat_interval":5000}})
					.to_string()
					.into(),
			))
			.await
			.unwrap();
			ws.send(Message::Text(
				json!({"op":2,"d":{"ssrc":42,"ip":"127.0.0.1","port":port,"modes":[MODE]}})
					.to_string()
					.into(),
			))
			.await
			.unwrap();
			loop {
				let event: Value =
					serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap())
						.unwrap();
				if event["op"] == 3 {
					ws.send(Message::Text(
						json!({"op":6,"d":{"t":event["d"]["t"]}}).to_string().into(),
					))
					.await
					.unwrap();
					continue;
				}
				break;
			}
			let mut probe = [0; 4096];
			let (n, client) = udp.recv_from(&mut probe).await.unwrap();
			assert_eq!(n, 74);
			probe[..4].copy_from_slice(&[0, 2, 0, 70]);
			probe[8..17].copy_from_slice(b"127.0.0.1");
			probe[72..74].copy_from_slice(&client.port().to_be_bytes());
			udp.send_to(&probe[..74], client).await.unwrap();

			let delivery = crate::test_mls::Delivery::new();
			let mut bob = Dave::new(2, Some(1), 3).unwrap();
			bob.session.set_external_sender(&delivery.external).unwrap();

			loop {
				let message = ws.next().await.unwrap().unwrap();
				let event: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
				if event["op"] == 3 {
					ws.send(Message::Text(
						json!({"op":6,"d":{"t":event["d"]["t"]}}).to_string().into(),
					))
					.await
					.unwrap();
					continue;
				}
				break;
			}
			let mut external = vec![0, 1, 25];
			external.extend(&delivery.external);
			ws.send(Message::Binary(external.into())).await.unwrap();
			ws.send(Message::Text(
				json!({"op":4,"d":{"mode":MODE,"secret_key":vec![7;32],"dave_protocol_version":1}})
					.to_string()
					.into(),
			))
			.await
			.unwrap();
			ws.send(Message::Text(
				json!({"op":11,"d":{"user_ids":["1","2"]}})
					.to_string()
					.into(),
			))
			.await
			.unwrap();

			let package = loop {
				match ws.next().await.unwrap().unwrap() {
					Message::Binary(bytes) => break bytes,
					Message::Text(text) => {
						let value: Value = serde_json::from_str(&text).unwrap();
						if value["op"] == 3 {
							ws.send(Message::Text(
								json!({"op":6,"d":{"t":value["d"]["t"]}}).to_string().into(),
							))
							.await
							.unwrap();
						}
					}
					_ => {}
				}
			};
			let (commit, welcome) = delivery.add(&mut bob, &package);
			let mut committed = vec![0, 0];
			committed.extend(commit);
			bob.group_changed(29, &committed).unwrap().unwrap();
			assert!(bob.ready);
			let mut welcome_frame = vec![0, 2, 30, 0, 0];
			welcome_frame.extend(welcome);
			ws.send(Message::Binary(welcome_frame.into()))
				.await
				.unwrap();

			// Wait until the client has reached Ready.
			ready_rx.await.unwrap();

			// Bob departs (leaves the DM call). Serein is now the sole member.
			ws.send(Message::Text(
				json!({"op":13,"d":{"user_id":"2"}}).to_string().into(),
			))
			.await
			.unwrap();

			// Wait until client transitions to WaitingForPeer.
			waiting_peer_rx.await.unwrap();

			// Also send an Opcode 11 and 13 for an unannounced / non-MLS participant (e.g. quick connect/disconnect)
			// to verify it does not trigger a negotiation timeout or crash.
			ws.send(Message::Text(
				json!({"op":13,"d":{"user_id":"999"}}).to_string().into(),
			))
			.await
			.unwrap();
		});

		let credentials = VoiceConnection {
			channel: Id(3),
			user: Id(1),
			peer: Some(Id(2)),
			guild: None,
			stage: false,
			session: Secret::new("synthetic-session".into()).unwrap(),
			token: Secret::new("synthetic-token".into()).unwrap(),
			endpoint: "not-used-in-test".into(),
			request: 1,
		};
		let (_capture_tx, capture) = std::sync::mpsc::sync_channel(8);
		let (playback, _playback_rx) = std::sync::mpsc::sync_channel(8);
		let (control_tx, control_rx) = watch::channel(Controls::default());
		let (_camera_tx, camera_rx) = std::sync::mpsc::sync_channel(1);
		let (status_tx, mut status_rx) = tokio::sync::mpsc::channel(8);
		let task = tokio::spawn(run_inner(
			credentials,
			capture,
			playback,
			control_rx,
			Some(camera_rx),
			None,
			[const { None }; client_core::voice::MAX_WATCHED_STREAMS],
			move |status| status_tx.try_send(status).map_err(|_| ()),
			Identity::generate(),
			format!("ws://{address}"),
			true,
		));

		let test = timeout(Duration::from_secs(5), async {
			let mut ready_sent = false;
			let mut ready_tx = Some(ready_tx);
			let mut waiting_peer_tx = Some(waiting_peer_tx);
			while let Some(status) = status_rx.recv().await {
				match status {
					Status::Ready { .. } => {
						if !ready_sent {
							ready_sent = true;
							ready_tx.take().unwrap().send(()).unwrap();
						}
					}
					Status::WaitingForPeer => {
						if let Some(tx) = waiting_peer_tx.take() {
							tx.send(()).unwrap();
							break;
						}
					}
					_ => {}
				}
			}
		});
		test.await.unwrap();
		drop(control_tx);
		let res = task.await.unwrap();
		assert!(res.is_ok());
		server.await.unwrap();
	}

	#[tokio::test]
	async fn local_stage_voice_transport_encryption_without_dave_exchanges_audio_and_resumes() {
		use client_core::voice::Secret;
		use model::Id;
		use tokio::net::TcpListener;
		let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
		let address = listener.local_addr().unwrap();
		let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
		let port = udp.local_addr().unwrap().port();
		let (captured_tx, mut captured_rx) = tokio::sync::oneshot::channel();
		let (fenced_tx, mut fenced_rx) = tokio::sync::oneshot::channel();
		let (heard_tx, heard_rx) = tokio::sync::oneshot::channel();
		let (resumed_tx, resumed_rx) = tokio::sync::oneshot::channel();
		let (done_tx, done_rx) = tokio::sync::oneshot::channel();
		let server = tokio::spawn(async move {
			let (tcp, _) = listener.accept().await.unwrap();
			let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
			let identify: Value =
				serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
			assert_eq!(identify["op"], 0);
			assert_eq!(identify["d"]["max_dave_protocol_version"], 1);
			ws.send(Message::Text(
				json!({"op":8,"d":{"heartbeat_interval":5000}})
					.to_string()
					.into(),
			))
			.await
			.unwrap();
			ws.send(Message::Text(
				json!({"op":2,"d":{"ssrc":42,"ip":"127.0.0.1","port":port,"modes":[MODE]}})
					.to_string()
					.into(),
			))
			.await
			.unwrap();
			let mut probe = [0; 4096];
			let (n, client) = udp.recv_from(&mut probe).await.unwrap();
			assert_eq!(n, 74);
			probe[..4].copy_from_slice(&[0, 2, 0, 70]);
			probe[8..17].copy_from_slice(b"127.0.0.1");
			probe[72..74].copy_from_slice(&client.port().to_be_bytes());
			udp.send_to(&probe[..74], client).await.unwrap();
			loop {
				let event: Value =
					serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap())
						.unwrap();
				if event["op"] == 3 {
					ws.send(Message::Text(
						json!({"op":6,"d":{"t":event["d"]["t"]}}).to_string().into(),
					))
					.await
					.unwrap();
					continue;
				}
				if event["op"] == 12 {
					continue;
				}
				assert_eq!(event["op"], 1);
				break;
			}
			// Large Stage audience announced before Session Description must not trip the DAVE member cap.
			// Pre-Op-4 peer departure leaving client alone must not crash before Op 4 selects transport-only.
			for msg in [
				json!({"op":11,"d":{"user_ids":["200"]}}),
				json!({"op":13,"d":{"user_id":"200"}}),
			] {
				ws.send(Message::Text(msg.to_string().into()))
					.await
					.unwrap();
			}
			let audience: Vec<String> = (1..=MAX_MEMBERS + 16).map(|id| id.to_string()).collect();
			ws.send(Message::Text(
				json!({"op":11,"seq":1,"d":{"user_ids":audience}})
					.to_string()
					.into(),
			))
			.await
			.unwrap();
			// Speaker SSRC announced before Op 4 after Stage audience overflow must be preserved.
			ws.send(Message::Text(
				json!({"op":5,"d":{"user_id":"2","ssrc":43,"speaking":1}})
					.to_string()
					.into(),
			))
			.await
			.unwrap();
			ws.send(Message::Text(
				json!({"op":4,"seq":2,"d":{"mode":MODE,"secret_key":vec![7;32],"dave_protocol_version":0}})
					.to_string()
					.into(),
			))
			.await
			.unwrap();
			let more_audience: Vec<String> =
				(1..=MAX_MEMBERS + 26).map(|id| id.to_string()).collect();
			ws.send(Message::Text(
				json!({"op":11,"seq":3,"d":{"user_ids":more_audience}})
					.to_string()
					.into(),
			))
			.await
			.unwrap();
			// Fence signaling with a Ping so any erroneously sent Op 26 KeyPackage arrives first.
			ws.send(Message::Ping(b"no-dave".to_vec().into()))
				.await
				.unwrap();
			let mut audio_announced = false;
			loop {
				match ws.next().await.unwrap().unwrap() {
					Message::Binary(_) => {
						panic!("Stage transport-only session must not send Op 26 KeyPackage")
					}
					Message::Pong(data) if data.as_ref() == b"no-dave" => break,
					Message::Text(text) => {
						let value: Value = serde_json::from_str(&text).unwrap();
						if value["op"] == 5 {
							assert_eq!(value["d"]["speaking"], 0);
							assert_eq!(value["d"]["ssrc"], 42);
							audio_announced = true;
						} else if value["op"] == 3 {
							ws.send(Message::Text(
								json!({"op":6,"d":{"t":value["d"]["t"]}}).to_string().into(),
							))
							.await
							.unwrap();
						}
					}
					other => panic!("unexpected Stage client frame: {other:?}"),
				}
			}
			assert!(audio_announced);
			fenced_tx.send(()).unwrap();
			// Zero audio_ssrc announcements from multiple listeners must not collide; speaker 2's pre-Op-4 SSRC 43 remains active.
			for msg in [
				json!({"op":12,"seq":4,"d":{"user_id":"3","audio_ssrc":0,"video_ssrc":0}}),
				json!({"op":12,"seq":5,"d":{"user_id":"4","audio_ssrc":0,"video_ssrc":0}}),
				json!({"op":13,"seq":7,"d":{"user_id":"99"}}),
			] {
				ws.send(Message::Text(msg.to_string().into()))
					.await
					.unwrap();
			}
			ws.send(Message::Ping(b"mapped".to_vec().into()))
				.await
				.unwrap();
			loop {
				if matches!(ws.next().await.unwrap().unwrap(), Message::Pong(data) if data.as_ref() == b"mapped")
				{
					break;
				}
			}
			let mut transport = Encryption::new(&[7; 32]);
			let mut encoder = Encoder::new(48_000, Channels::Mono, Application::Voip).unwrap();
			let input: Frame = std::array::from_fn(|i| (i as f32 * 0.05).sin() * 0.25);
			let mut encoded = [0; 1275];
			let length = encoder.encode_float(&input, &mut encoded).unwrap();
			let mut header = [0x80, 120, 0, 1, 0, 0, 3, 192, 0, 0, 0, 43];
			let packet = transport.seal(&header, &encoded[..length]).unwrap();
			udp.send_to(&packet, client).await.unwrap();
			let mut decoder = Decoder::new(48_000, Channels::Mono).unwrap();
			loop {
				let (n, _) = receive_media(&udp, &mut probe).await;
				let rtp = transport.open(&probe[..n]).unwrap();
				assert_eq!(rtp.ssrc, 42);
				if rtp.payload == davey::OPUS_SILENCE_PACKET {
					continue;
				}
				let mut pcm = [0.0; 960];
				assert_eq!(
					decoder.decode_float(&rtp.payload, &mut pcm, false).unwrap(),
					960
				);
				assert!(pcm.iter().any(|s| s.abs() > 0.01));
				captured_tx.send(()).unwrap();
				break;
			}
			heard_rx.await.unwrap();
			ws.send(Message::Close(Some(
				tokio_tungstenite::tungstenite::protocol::CloseFrame {
					code: 4015.into(),
					reason: "synthetic stage server restart".into(),
				},
			)))
			.await
			.unwrap();
			drop(ws);
			let (tcp, _) = listener.accept().await.unwrap();
			let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
			let resume: Value =
				serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
			assert_eq!(resume["op"], 7);
			assert_eq!(resume["d"]["seq_ack"], 7);
			ws.send(Message::Text(
				json!({"op":8,"d":{"heartbeat_interval":5000}})
					.to_string()
					.into(),
			))
			.await
			.unwrap();
			ws.send(Message::Text(json!({"op":9,"d":null}).to_string().into()))
				.await
				.unwrap();
			resumed_rx.await.unwrap();
			header[3] = 2;
			let packet = transport.seal(&header, &encoded[..length]).unwrap();
			udp.send_to(&packet, client).await.unwrap();
			done_rx.await.unwrap();
			ws.send(Message::Text(
				json!({"op":13,"d":{"user_id":"1"}}).to_string().into(),
			))
			.await
			.unwrap();
			while let Some(Ok(_)) = ws.next().await {}
		});
		let credentials = VoiceConnection {
			channel: Id(3),
			user: Id(1),
			peer: None,
			guild: Some(Id(30)),
			stage: true,
			session: Secret::new("synthetic-session".into()).unwrap(),
			token: Secret::new("synthetic-token".into()).unwrap(),
			endpoint: "not-used-in-test".into(),
			request: 1,
		};
		let (capture_tx, capture) = std::sync::mpsc::sync_channel(8);
		let (playback, playback_rx) = std::sync::mpsc::sync_channel(8);
		let (_control_tx, control_rx) = watch::channel(Controls::default());
		let (status_tx, mut status_rx) = tokio::sync::mpsc::channel(16);
		let task = tokio::spawn(run_inner(
			credentials,
			capture,
			playback,
			control_rx,
			None,
			None,
			[const { None }; client_core::voice::MAX_WATCHED_STREAMS],
			move |status| status_tx.try_send(status).map_err(|_| ()),
			Identity::generate(),
			format!("ws://{address}"),
			true,
		));
		let pcm = timeout(Duration::from_secs(15), async {
			let mut ready = 0;
			let mut fenced = false;
			let mut heard = false;
			let mut captured = false;
			let mut resumed_pcm = None;
			let mut heard_tx = Some(heard_tx);
			let mut resumed_tx = Some(resumed_tx);
			let mut capture_tick = tokio::time::interval(Duration::from_millis(20));
			capture_tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
			loop {
				tokio::select! {
					status = status_rx.recv() => match status.unwrap() {
						Status::Ready { privacy_code } => {
							assert_eq!(privacy_code, None);
							ready += 1;
							if ready == 2 {
								for _ in 0..8 {
									if playback_rx.try_recv().is_err() { break; }
								}
								resumed_tx.take().unwrap().send(()).unwrap();
							}
						}
						Status::WaitingForPeer => panic!("Stage transport-only session must not wait for DAVE peer"),
						Status::RemoteAudio => {
							heard = true;
							if let Some(sender) = heard_tx.take() { sender.send(()).unwrap(); }
						}
						_ => {}
					},
					result = &mut fenced_rx, if !fenced => {
						result.unwrap();
						fenced = true;
					},
					result = &mut captured_rx, if !captured => {
						result.unwrap();
						captured = true;
					},
					_ = capture_tick.tick(), if ready > 0 && fenced => {
						if !captured {
							let _ = capture_tx.try_send(std::array::from_fn(|i| (i as f32 * 0.06).sin() * 0.3));
						}
						if ready == 2 {
							resumed_pcm = playback_rx.try_recv().ok();
						}
					}
				}
				if ready == 2
					&& heard
					&& captured
					&& let Some(pcm) = resumed_pcm.take()
				{
					break pcm;
				}
			}
		})
		.await
		.unwrap();
		assert!(pcm.samples.iter().any(|s| s.abs() > 0.01));
		done_tx.send(()).unwrap();
		assert_eq!(
			timeout(Duration::from_secs(5), task)
				.await
				.unwrap()
				.unwrap(),
			Err(DISCONNECTED_BY_DISCORD)
		);
		server.await.unwrap();
	}

	#[tokio::test]
	async fn stage_and_non_stage_fail_closed_on_invalid_dave_negotiation() {
		use client_core::voice::Secret;
		use model::Id;
		use tokio::net::TcpListener;
		enum PostOp4 {
			None,
			DowngradeOp21,
			UnexpectedOp21,
			UnexpectedBinaryOp25,
		}
		for (stage, dm, overflow_batches, mode, op4_version, post_op4, expected) in [
			(
				false,
				false,
				0u8,
				MODE,
				0u64,
				PostOp4::None,
				"Required DAVE version 1 encryption was not negotiated",
			),
			(
				true,
				true,
				0,
				MODE,
				0,
				PostOp4::None,
				"Required DAVE version 1 encryption was not negotiated",
			),
			(
				true,
				false,
				0,
				"xsalsa20_poly1305",
				0,
				PostOp4::None,
				"Required voice transport encryption was not negotiated",
			),
			(
				true,
				false,
				0,
				MODE,
				2,
				PostOp4::None,
				"Required DAVE version 1 encryption was not negotiated",
			),
			(
				true,
				false,
				1,
				MODE,
				1,
				PostOp4::None,
				client_core::voice::CALL_FULL,
			),
			(
				true,
				false,
				2,
				MODE,
				1,
				PostOp4::None,
				client_core::voice::CALL_FULL,
			),
			(
				true,
				false,
				0,
				MODE,
				1,
				PostOp4::DowngradeOp21,
				"Discord requested a voice encryption downgrade; call stopped",
			),
			(
				true,
				false,
				0,
				MODE,
				0,
				PostOp4::UnexpectedOp21,
				"Unexpected DAVE signaling in transport-only Stage session",
			),
			(
				true,
				false,
				0,
				MODE,
				0,
				PostOp4::UnexpectedBinaryOp25,
				"Unexpected DAVE signaling in transport-only Stage session",
			),
			// 250 people in an ordinary channel join: only the later downgrade ends the call.
			(
				false,
				false,
				3,
				MODE,
				1,
				PostOp4::DowngradeOp21,
				"Discord requested a voice encryption downgrade; call stopped",
			),
		] {
			let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
			let address = listener.local_addr().unwrap();
			let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
			let port = udp.local_addr().unwrap().port();
			let server = tokio::spawn(async move {
				let (tcp, _) = listener.accept().await.unwrap();
				let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
				let _identify = ws.next().await.unwrap().unwrap();
				ws.send(Message::Text(
					json!({"op":8,"d":{"heartbeat_interval":5000}})
						.to_string()
						.into(),
				))
				.await
				.unwrap();
				ws.send(Message::Text(
					json!({"op":2,"d":{"ssrc":42,"ip":"127.0.0.1","port":port,"modes":[MODE]}})
						.to_string()
						.into(),
				))
				.await
				.unwrap();
				let mut probe = [0; 4096];
				let (n, client) = udp.recv_from(&mut probe).await.unwrap();
				assert_eq!(n, 74);
				probe[..4].copy_from_slice(&[0, 2, 0, 70]);
				probe[8..17].copy_from_slice(b"127.0.0.1");
				probe[72..74].copy_from_slice(&client.port().to_be_bytes());
				udp.send_to(&probe[..74], client).await.unwrap();
				loop {
					let event: Value =
						serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap())
							.unwrap();
					if event["op"] == 1 {
						break;
					}
				}
				if overflow_batches == 1 {
					let audience: Vec<String> =
						(1..=MAX_MEMBERS + 6).map(|id| id.to_string()).collect();
					ws.send(Message::Text(
						json!({"op":11,"d":{"user_ids":audience}})
							.to_string()
							.into(),
					))
					.await
					.unwrap();
				} else if overflow_batches == 2 {
					for range in [1..=40, 41..=MAX_MEMBERS + 6] {
						let batch: Vec<String> = range.map(|id| id.to_string()).collect();
						ws.send(Message::Text(
							json!({"op":11,"d":{"user_ids":batch}}).to_string().into(),
						))
						.await
						.unwrap();
					}
				} else if overflow_batches == 3 {
					// A busy server channel: far more people than Serein decodes at once, each
					// introduced with several messages in the same second.
					let crowd: Vec<String> = (1..=250).map(|id| id.to_string()).collect();
					ws.send(Message::Text(
						json!({"op":11,"d":{"user_ids":crowd}}).to_string().into(),
					))
					.await
					.unwrap();
					for user in 2..=250 {
						for message in [
							json!({"op":18,"d":{"user_id":user.to_string(),"flags":0}}),
							json!({"op":20,"d":{"user_id":user.to_string(),"platform":0}}),
							json!({"op":12,"d":{"user_id":user.to_string(),"audio_ssrc":user + 1000,"video_ssrc":user + 2000}}),
						] {
							ws.send(Message::Text(message.to_string().into()))
								.await
								.unwrap();
						}
					}
				}
				ws.send(Message::Text(
					json!({"op":4,"d":{"mode":mode,"secret_key":vec![7;32],"dave_protocol_version":op4_version}})
						.to_string()
						.into(),
				))
				.await
				.unwrap();
				match post_op4 {
					PostOp4::None => {}
					PostOp4::DowngradeOp21 | PostOp4::UnexpectedOp21 => {
						ws.send(Message::Text(
							json!({"op":21,"d":{"protocol_version":0,"transition_id":1}})
								.to_string()
								.into(),
						))
						.await
						.unwrap();
					}
					PostOp4::UnexpectedBinaryOp25 => {
						ws.send(Message::Binary(vec![0, 1, 25, 0].into()))
							.await
							.unwrap();
					}
				}
				while let Some(Ok(_)) = ws.next().await {}
			});
			let credentials = VoiceConnection {
				channel: Id(3),
				user: Id(1),
				peer: dm.then_some(Id(2)),
				guild: (!dm).then_some(Id(30)),
				stage,
				session: Secret::new("synthetic-session".into()).unwrap(),
				token: Secret::new("synthetic-token".into()).unwrap(),
				endpoint: "not-used-in-test".into(),
				request: 1,
			};
			let (_capture_tx, capture) = std::sync::mpsc::sync_channel(8);
			let (playback, _playback_rx) = std::sync::mpsc::sync_channel(8);
			let (_control_tx, control_rx) = watch::channel(Controls::default());
			let result = timeout(
				Duration::from_secs(5),
				run_inner(
					credentials,
					capture,
					playback,
					control_rx,
					None,
					None,
					[const { None }; client_core::voice::MAX_WATCHED_STREAMS],
					|_| Ok(()),
					Identity::generate(),
					format!("ws://{address}"),
					true,
				),
			)
			.await
			.unwrap();
			assert_eq!(
				result,
				Err(expected),
				"stage={stage} dm={dm} overflow={overflow_batches} mode={mode} v={op4_version}"
			);
			server.await.unwrap();
		}
	}
}

#[cfg(test)]
#[path = "test_stream.rs"]
mod test_stream;
