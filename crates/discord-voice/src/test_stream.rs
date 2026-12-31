//! Device-free Go Live sender/viewer integration; no Discord connection or capture device.
use super::*;
use crate::screen::{AudioChunk, EncodedFrame, Settings, SourceId, Video};
use crate::video_receive::is_keyframe;
use client_core::voice::Secret;
use model::Id;
use std::sync::atomic::AtomicU64;
use tokio::net::{TcpListener, TcpStream};

type TestSocket = WebSocketStream<TcpStream>;

async fn event(ws: &mut TestSocket, value: Value) {
	ws.send(Message::Text(value.to_string().into()))
		.await
		.unwrap();
}

async fn message(ws: &mut TestSocket) -> Message {
	loop {
		let message = ws.next().await.unwrap().unwrap();
		if let Message::Text(text) = &message {
			let value: Value = serde_json::from_str(text).unwrap();
			if value["op"] == 3 {
				event(ws, json!({"op":6,"d":{"t":value["d"]["t"]}})).await;
				continue;
			}
		}
		return message;
	}
}

async fn connect(
	listener: &TcpListener,
	delivery: &crate::test_mls::Delivery,
	user: u64,
	drop_first_probe: bool,
) -> (TestSocket, UdpSocket, SocketAddr, Vec<u8>, bool) {
	let (tcp, _) = listener.accept().await.unwrap();
	let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
	let identify = message(&mut ws).await;
	let identify: Value = serde_json::from_str(identify.to_text().unwrap()).unwrap();
	assert_eq!(identify["op"], 0);
	assert_eq!(identify["d"]["user_id"], user.to_string());
	assert_eq!(identify["d"]["server_id"], "4");
	assert_eq!(identify["d"]["max_dave_protocol_version"], 1);
	let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
	event(&mut ws, json!({"op":8,"d":{"heartbeat_interval":5000}})).await;
	event(&mut ws, json!({"op":2,"d":{"ssrc":40+user,"ip":"127.0.0.1","port":udp.local_addr().unwrap().port(),"modes":[MODE],"streams":[{"ssrc":50+user}]}})).await;
	let mut probe = [0; 74];
	let (length, client) = udp.recv_from(&mut probe).await.unwrap();
	assert_eq!(length, 74);
	if drop_first_probe {
		// A valid-looking reply for an older SSRC must never select this transport.
		let mut stale = probe;
		stale[..4].copy_from_slice(&[0, 2, 0, 70]);
		stale[7] ^= 1;
		stale[8..17].copy_from_slice(b"127.0.0.1");
		stale[72..].copy_from_slice(&client.port().to_be_bytes());
		udp.send_to(&stale, client).await.unwrap();
		let first_probe = probe;
		let (retry_len, retry_client) = udp.recv_from(&mut probe).await.unwrap();
		assert_eq!(retry_len, first_probe.len());
		assert_eq!(retry_client, client);
		assert_eq!(probe, first_probe);
	}
	probe[..4].copy_from_slice(&[0, 2, 0, 70]);
	probe[8..17].copy_from_slice(b"127.0.0.1");
	probe[72..].copy_from_slice(&client.port().to_be_bytes());
	udp.send_to(&probe, client).await.unwrap();
	let selected = message(&mut ws).await;
	let selected: Value = serde_json::from_str(selected.to_text().unwrap()).unwrap();
	assert_eq!(selected["op"], 1);
	assert_eq!(selected["d"]["codecs"][0]["payload_type"], 120);
	let codecs = selected["d"]["codecs"].as_array().unwrap();
	let h264 = codecs.iter().find(|codec| codec["name"] == "H264").unwrap();
	assert_eq!(h264["payload_type"], 101);
	ws.send(Message::Binary(
		[&[0, 1, 25], delivery.external.as_slice()].concat().into(),
	))
	.await
	.unwrap();
	event(&mut ws, json!({"op":11,"d":{"user_ids":["1","2"]}})).await;
	event(&mut ws, json!({"op":4,"d":{"mode":MODE,"secret_key":vec![7;32],"dave_protocol_version":1,"video_codec":"H264"}})).await;
	let mut soundshare = false;
	let package = loop {
		match message(&mut ws).await {
			Message::Binary(package) => break package.to_vec(),
			Message::Text(text) => {
				let value: Value = serde_json::from_str(&text).unwrap();
				assert_eq!(value["op"], 5);
				soundshare |= value["d"]["speaking"] == 2;
			}
			other => panic!("Unexpected negotiation frame: {other:?}"),
		}
	};
	assert_eq!(package[0], 26);
	(ws, udp, client, package, soundshare)
}

fn credentials(user: u64) -> VoiceConnection {
	credentials_for(user, false)
}

fn credentials_for(user: u64, stage: bool) -> VoiceConnection {
	VoiceConnection {
		channel: Id(3),
		guild: Some(Id(4)),
		stage,
		user: Id(user),
		peer: (!stage).then_some(Id(3 - user)),
		session: Secret::new("synthetic-session".into()).unwrap(),
		token: Secret::new("synthetic-token".into()).unwrap(),
		endpoint: "voice.discord.media".into(),
		request: 1,
	}
}

#[tokio::test]
async fn local_stream_sender_and_viewer_deliver_audio_and_video() {
	timeout(Duration::from_secs(15), exchange(false))
		.await
		.expect("Synthetic Go Live exchange timed out");
}

#[tokio::test]
async fn established_streams_bound_missing_rekey_execution_and_welcome() {
	timeout(Duration::from_secs(45), exchange(true))
		.await
		.expect("Stream rekey must time out while signaling remains healthy");
}

async fn exchange(rekey_timeout: bool) {
	let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
	let url = format!("ws://{}", listener.local_addr().unwrap());
	let (frames_tx, frames) = tokio::sync::mpsc::channel(3);
	let (audio_tx, audio) = tokio::sync::mpsc::channel(4);
	let ready = Arc::new(AtomicBool::new(false));
	let keyframe = Arc::new(AtomicBool::new(true));
	let epoch = Arc::new(AtomicU64::new(0));
	let settings = Settings {
		source: SourceId::Display(1),
		width: 320,
		height: 240,
		fps: 30,
		cursor: false,
		va_scaling: Default::default(),
		audio: true,
		audio_filter: Default::default(),
	};
	let state = Arc::<crate::screen::CaptureState>::default();
	let (replace_tx, replacement) = tokio::sync::mpsc::channel(1);
	let (resume_tx, resume_frames) = tokio::sync::mpsc::channel(1);
	let video = Video {
		prepared_audio: None,
		state: state.clone(),
		replacement,
		settings,
		max_bitrate: 1_000_000,
		frames,
		ready: ready.clone(),
		keyframe: keyframe.clone(),
		bitrate: Arc::new(std::sync::atomic::AtomicU32::new(1_000_000)),
		audio: Some(audio),
		audio_epoch: epoch.clone(),
	};
	let sender_url = url.clone();
	let mut sender = tokio::spawn(async move {
		run_stream_inner(
			credentials(1),
			Identity::generate(),
			Some(video),
			None,
			None,
			|_| Ok(()),
			sender_url,
			true,
		)
		.await
	});
	let delivery = crate::test_mls::Delivery::new();
	let (mut send_ws, send_udp, send_addr, _, mut soundshare) =
		connect(&listener, &delivery, 1, !rekey_timeout).await;
	let (playback_tx, playback_rx) = std::sync::mpsc::sync_channel(8);
	let (picture_tx, picture_rx) = std::sync::mpsc::sync_channel(1);
	let sink: VideoSink = Arc::new(move |frame| {
		let picture = frame.picture;
		let _ = picture_tx.try_send((
			frame.user,
			picture.width,
			picture.height,
			picture.data.len(),
		));
	});
	let mut viewer = tokio::spawn(async move {
		run_stream_inner(
			credentials(2),
			Identity::generate(),
			None,
			Some(sink),
			Some(playback_tx),
			|_| Ok(()),
			url,
			true,
		)
		.await
	});
	let (mut view_ws, view_udp, view_addr, package, _) =
		connect(&listener, &delivery, 2, !rekey_timeout).await;
	// An external MLS Add needs only the existing group ID and epoch; both clients
	// negotiate their actual commit/welcome rather than receiving precomputed media keys.
	let mut group = Dave::new(1, Some(2), 3).unwrap();
	group
		.session
		.set_external_sender(&delivery.external)
		.unwrap();
	let proposal = delivery.add_proposal(&group, &package);
	send_ws
		.send(Message::Binary(
			[&[0, 2, 27], proposal.as_slice()].concat().into(),
		))
		.await
		.unwrap();
	let committed = message(&mut send_ws).await.into_data();
	let (commit, welcome) = crate::test_mls::Delivery::split(&committed);
	send_ws
		.send(Message::Binary(
			[&[0, 3, 29, 0, 0], commit.as_slice()].concat().into(),
		))
		.await
		.unwrap();
	view_ws
		.send(Message::Binary(
			[&[0, 3, 30, 0, 0], welcome.as_slice()].concat().into(),
		))
		.await
		.unwrap();
	loop {
		let announcement = message(&mut send_ws).await;
		let mut value: Value = serde_json::from_str(announcement.to_text().unwrap()).unwrap();
		if value["op"] == 5 {
			assert_eq!(value["d"]["speaking"], 2);
			soundshare = true;
		} else {
			assert_eq!(value["op"], 12);
			assert_eq!(value["d"]["streams"][0]["max_bitrate"], 1_000_000);
			assert!(
				soundshare,
				"Soundshare must be announced before media capture starts"
			);
			assert_eq!(value["d"]["audio_ssrc"], 41);
			assert_eq!(value["d"]["video_ssrc"], 51);
			value["d"]["user_id"] = json!("1");
			event(&mut view_ws, value).await;
			break;
		}
	}
	// Fence the viewer's SSRC mapping before forwarding UDP; arrival order of the
	// independent WebSocket and UDP transports is not otherwise guaranteed.
	let receiver = message(&mut view_ws).await;
	let receiver: Value = serde_json::from_str(receiver.to_text().unwrap()).unwrap();
	assert_eq!(
		receiver,
		json!({"op":12,"d":{"audio_ssrc":42,"video_ssrc":0,"rtx_ssrc":0,"streams":[]}})
	);
	let subscription = message(&mut view_ws).await;
	let subscription: Value = serde_json::from_str(subscription.to_text().unwrap()).unwrap();
	assert_eq!(subscription, json!({"op":15,"d":{"any":100}}));
	view_ws
		.send(Message::Ping(b"mapped".to_vec().into()))
		.await
		.unwrap();
	assert!(
		matches!(message(&mut view_ws).await, Message::Pong(data) if data.as_ref() == b"mapped")
	);
	// An SFU probe has authenticated transport timing, but no valid DAVE media.
	// Exercise the actual UDP -> extension -> feedback path without admitting it
	// to media reconstruction or the primary source's reception report.
	let probe_header = [0x90, 96, 0, 1, 0, 0, 0, 0, 0, 0, 0, 51, 0xbe, 0xde, 0, 1];
	let probe = {
		use chacha20poly1305::{
			KeyInit, XChaCha20Poly1305, XNonce,
			aead::{Aead, Payload},
		};
		let nonce = [0x74; 24];
		let mut wire = probe_header.to_vec();
		let mut actual_nonce = [0; 24];
		actual_nonce[..4].copy_from_slice(&nonce[..4]);
		wire.extend(
			XChaCha20Poly1305::new((&[7; 32]).into())
				.encrypt(
					XNonce::from_slice(&actual_nonce),
					Payload {
						msg: &[0x51, 0xff, 0xfe, 0, 0xde, 0xad],
						aad: &probe_header,
					},
				)
				.unwrap(),
		);
		wire.extend_from_slice(&nonce[..4]);
		wire
	};
	view_udp.send_to(&probe, view_addr).await.unwrap();
	// Sender-only sessions must keep receiving authenticated RTCP feedback after
	// discovery. An unrelated media SSRC must not force our encoder's keyframe.
	assert!(ready.load(Ordering::Acquire));
	keyframe.store(false, Ordering::Release);
	let mut feedback = Encryption::new(&[7; 32]);
	for (media, expected, deadline) in [(52, false, 40), (51, true, 1000)] {
		let (header, body) = pli(42, media);
		send_udp
			.send_to(&feedback.seal_rtcp(&header, &body).unwrap(), send_addr)
			.await
			.unwrap();
		let requested = timeout(Duration::from_millis(deadline), async {
			let mut poll = tokio::time::interval(Duration::from_millis(2));
			while !keyframe.load(Ordering::Acquire) {
				poll.tick().await;
			}
		})
		.await;
		assert_eq!(requested.is_ok(), expected, "PLI media SSRC {media}");
	}
	// A receive-only stream must maintain UDP even without outgoing media or
	// keyframe requests. Echo native pong packets before verifying media below.
	let mut ping = [0; MAX_PACKET + 1];
	let mut ping_sequence = 0u32;
	let mut reception_reports = 0;
	let mut transport_reports = 0;
	timeout(Duration::from_secs(8), async {
		while ping_sequence < 2 || transport_reports == 0 {
			tokio::select! {
				result = view_udp.recv_from(&mut ping) => {
					let (length, address) = result.unwrap();
					assert_eq!(address, view_addr);
					if length != 8 {
						let control=Encryption::new(&[7;32]).open_rtcp(&ping[..length]).expect("Authenticated viewer control");
						if control[1]==201 {
							reception_reports+=1;
							assert_eq!(&control[..4], &[0x80,201,0,1]);
							assert_eq!(&control[4..8], &42u32.to_be_bytes());
						}
						if control[..2]==[0x8f,205] {
							transport_reports+=1;
							assert_eq!(&control[4..8], &42u32.to_be_bytes());
							assert_eq!(&control[8..16], &[0,0,0,0,0xff,0xfe,0,1]);
							assert_eq!(&control[20..22], &[0xd0,0]);
							assert!(length<=1200);
						}
						continue;
					}
					assert_eq!(&ping[..4], &[0x13, 0x37, 0xca, 0xfe]);
					ping_sequence += 1;
					assert_eq!(&ping[4..8], &ping_sequence.to_le_bytes());
					ping[..4].copy_from_slice(&[0x13, 0x37, 0xf0, 0x0d]);
					view_udp.send_to(&ping[..8], view_addr).await.unwrap();
				}
				_ = message(&mut send_ws) => {},
				_ = message(&mut view_ws) => {},
			}
		}
	})
	.await
	.expect("Idle viewer stopped maintaining UDP");
	assert!(
		reception_reports > 0,
		"viewer sent no authenticated reception reports"
	);
	let mut encoder = openh264::encoder::Encoder::with_api_config(
		openh264::OpenH264API::from_source(),
		openh264::encoder::EncoderConfig::new(),
	)
	.unwrap();
	let source = openh264::formats::YUVBuffer::new(320, 240);
	let mut encoded = Vec::new();
	encoder.encode(&source).unwrap().write_vec(&mut encoded);
	assert!(is_keyframe(&encoded));
	let mut tick = tokio::time::interval(Duration::from_millis(20));
	tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
	let transport = Encryption::new(&[7; 32]);
	let mut packet = [0; MAX_PACKET + 1];
	let mut timestamp = 0;
	let mut heard = false;
	let mut picture = None;
	let mut audio_packets = 0;
	let mut video_packets = 0;
	let mut previous_audio: Option<(u16, u32)> = None;
	let mut last_sent_video = 0;
	let mut last_video = (0, 0, false);
	loop {
		tokio::select! {
			_ = tick.tick() => {
				assert!(ready.load(Ordering::Acquire));
				let samples = (0..STREAM_AUDIO_FRAME).map(|i| ((i/2) as f32 * if i%2 == 0 {0.06} else {0.1}).sin() * 0.3).collect();
				let _ = audio_tx.try_send(AudioChunk { samples, epoch: epoch.load(Ordering::Acquire) });
				if frames_tx.try_send(EncodedFrame { data: encoded.clone(), timestamp, keyframe: true, settings: Some(settings) }).is_ok() {
					last_sent_video = timestamp;
				}
				timestamp += 1800;
				while let Ok(frame) = playback_rx.try_recv() { heard |= frame.samples.iter().any(|sample| sample.abs() > 0.01); }
				if let Ok(frame) = picture_rx.try_recv() { picture = Some(frame); }
				if heard && picture.is_some() && audio_packets >= 3 { break; }
			}
			result = send_udp.recv_from(&mut packet) => {
				let (length, address) = result.unwrap();
				assert_eq!(address, send_addr);
				if length == 8 {
					assert_eq!(&packet[..4], &[0x13, 0x37, 0xca, 0xfe]);
					continue;
				}
				let rtp = transport.open(&packet[..length]).expect("Authenticated RTP");
				match rtp.payload_type {
					120 => {
						assert_eq!(rtp.ssrc, 41);
						assert_eq!(packet[0] & 0x10, 0x10);
						assert_eq!(&packet[12..16], &[0xbe, 0xde, 0, 1]);
						if let Some((sequence, timestamp)) = previous_audio {
							assert_eq!(rtp.sequence, sequence.wrapping_add(1));
							let elapsed = rtp.timestamp.wrapping_sub(timestamp);
							assert!(elapsed > 0 && elapsed.is_multiple_of(960));
						}
						previous_audio = Some((rtp.sequence, rtp.timestamp));
						audio_packets += 1;
					}
					101 => {
						assert_eq!(rtp.ssrc, 51);
						last_video = (rtp.sequence, rtp.timestamp, rtp.marker);
						video_packets += 1;
					}
					other => panic!("Unexpected RTP payload type: {other}"),
				}
				view_udp.send_to(&packet[..length], view_addr).await.unwrap();
			}
			_ = message(&mut send_ws) => {},
			_ = message(&mut view_ws) => {},
		}
	}
	assert!(audio_packets > 0 && video_packets > 0);
	assert_eq!(picture.unwrap(), (1, 320, 240, 320 * 240 * 3 / 2));
	if !rekey_timeout {
		let next_video = || async {
			let mut packet = [0; MAX_PACKET + 1];
			loop {
				let (length, address) = send_udp.recv_from(&mut packet).await.unwrap();
				assert_eq!(address, send_addr);
				if length == 8 {
					continue;
				}
				let rtp = transport
					.open(&packet[..length])
					.expect("Authenticated RTP");
				if rtp.payload_type == 101 {
					assert_eq!(rtp.ssrc, 51);
					return (rtp.sequence, rtp.timestamp, rtp.marker);
				}
			}
		};
		while (last_video.1, last_video.2) != (last_sent_video, true) {
			last_video = next_video().await;
		}
		let settings = Settings {
			source: SourceId::Window(2),
			width: 160,
			height: 120,
			fps: 15,
			..settings
		};
		keyframe.store(false, Ordering::Release);
		frames_tx
			.send(EncodedFrame {
				data: vec![0xff],
				timestamp,
				keyframe: false,
				settings: Some(settings),
			})
			.await
			.unwrap();
		let mut poll = tokio::time::interval(Duration::from_millis(2));
		while !keyframe.load(Ordering::Acquire) {
			poll.tick().await;
		}
		// A WebSocket pong fences signaling for the rejected prediction.
		send_ws
			.send(Message::Ping(b"quality".to_vec().into()))
			.await
			.unwrap();
		assert!(
			matches!(message(&mut send_ws).await, Message::Pong(data) if data.as_ref() == b"quality")
		);

		let mut encoder = openh264::encoder::Encoder::new().unwrap();
		let picture = openh264::formats::YUVBuffer::new(160, 120);
		let mut data = Vec::new();
		encoder.encode(&picture).unwrap().write_vec(&mut data);
		assert!(is_keyframe(&data));
		frames_tx
			.send(EncodedFrame {
				data,
				timestamp: timestamp + 6000,
				keyframe: true,
				settings: Some(settings),
			})
			.await
			.unwrap();
		let announcement = message(&mut send_ws).await;
		let announcement: Value = serde_json::from_str(announcement.to_text().unwrap()).unwrap();
		assert_eq!(announcement["op"], 12);
		assert_eq!(announcement["d"]["audio_ssrc"], 41);
		assert_eq!(announcement["d"]["video_ssrc"], 51);
		let stream = &announcement["d"]["streams"][0];
		assert_eq!(stream["max_framerate"], 15);
		assert_eq!(
			stream["max_resolution"],
			json!({"type":"fixed","width":160,"height":120})
		);
		let (sequence, new_timestamp, mut marker) = next_video().await;
		assert_eq!(sequence, last_video.0.wrapping_add(1));
		assert_eq!(new_timestamp, timestamp + 6000);
		while !marker {
			marker = next_video().await.2;
		}

		// The native producer closing on pause must not end the stream. Close
		// the old audio path, then admit only a synthetic image until promotion.
		state.paused.store(true, Ordering::Release);
		ready.store(false, Ordering::Release);
		drop(frames_tx);
		let silence = message(&mut send_ws).await;
		let silence: Value = serde_json::from_str(silence.to_text().unwrap()).unwrap();
		assert_eq!(silence["op"], 5);
		assert_eq!(silence["d"]["speaking"], 0);
		let announcement = message(&mut send_ws).await;
		let announcement: Value = serde_json::from_str(announcement.to_text().unwrap()).unwrap();
		assert_eq!(announcement["op"], 12);
		assert!(audio_tx.is_closed());
		let (_, hidden, mut marker) = next_video().await;
		assert!(hidden > new_timestamp);
		while !marker {
			marker = next_video().await.2;
		}
		let resumed = Arc::new(AtomicBool::new(false));
		let next = Video {
			prepared_audio: None,
			state: Arc::default(),
			replacement: tokio::sync::mpsc::channel(1).1,
			settings: Settings {
				audio: false,
				..settings
			},
			max_bitrate: 1_000_000,
			frames: resume_frames,
			ready: resumed.clone(),
			keyframe: Arc::new(AtomicBool::new(true)),
			bitrate: Arc::new(std::sync::atomic::AtomicU32::new(1_000_000)),
			audio: None,
			audio_epoch: Arc::default(),
		};
		assert!(replace_tx.try_send((next, None)).is_ok());
		let announcement = message(&mut send_ws).await;
		let announcement: Value = serde_json::from_str(announcement.to_text().unwrap()).unwrap();
		assert_eq!(announcement["op"], 12);
		while !resumed.load(Ordering::Acquire) {
			poll.tick().await;
		}
		assert!(!ready.load(Ordering::Acquire));
		encoder.force_intra_frame();
		let mut data = Vec::new();
		encoder.encode(&picture).unwrap().write_vec(&mut data);
		resume_tx
			.send(EncodedFrame {
				data,
				timestamp: 0,
				keyframe: true,
				settings: None,
			})
			.await
			.unwrap();
		assert!(next_video().await.1 > hidden);
	} else {
		// Both have cleared their initial negotiation deadline. Keep acknowledging
		// heartbeats, but withhold the sender's Execute and viewer's new Welcome.
		event(
			&mut send_ws,
			json!({"op":21,"d":{"protocol_version":1,"transition_id":7}}),
		)
		.await;
		event(
			&mut view_ws,
			json!({"op":24,"d":{"protocol_version":1,"epoch":1}}),
		)
		.await;
		let prepared = message(&mut send_ws).await;
		let prepared: Value = serde_json::from_str(prepared.to_text().unwrap()).unwrap();
		assert_eq!(prepared, json!({"op":23,"d":{"transition_id":7}}));
		// A due opcode 15 refresh (or other JSON) can be queued ahead of the binary key package.
		loop {
			let package = message(&mut view_ws).await;
			if !matches!(package, Message::Text(_)) {
				assert_eq!(package.into_data()[0], 26);
				break;
			}
		}
		let mut sender_done = false;
		let mut viewer_done = false;
		while !sender_done || !viewer_done {
			tokio::select! {
				result = &mut sender, if !sender_done => {
					assert_eq!(result.unwrap(), Err("Discord DAVE transition execution timed out; no audio was enabled"));
					sender_done = true;
				},
				result = &mut viewer, if !viewer_done => {
					assert_eq!(result.unwrap(), Err("Discord DAVE group negotiation timed out; no accepted commit or welcome was received"));
					viewer_done = true;
				},
				frame = send_ws.next(), if !sender_done => {
					if let Some(Ok(Message::Text(text))) = frame {
						let value: Value = serde_json::from_str(&text).unwrap();
						assert_eq!(value["op"], 3);
						event(&mut send_ws, json!({"op":6,"d":{"t":value["d"]["t"]}})).await;
					}
				},
				frame = view_ws.next(), if !viewer_done => {
					if let Some(Ok(Message::Text(text))) = frame {
						let value: Value = serde_json::from_str(&text).unwrap();
						assert_eq!(value["op"], 3);
						event(&mut view_ws, json!({"op":6,"d":{"t":value["d"]["t"]}})).await;
					}
				},
			}
		}
		assert!(!ready.load(Ordering::Acquire));
		return;
	}
	send_ws.close(None).await.unwrap();
	view_ws.close(None).await.unwrap();
	assert_eq!(
		sender.await.unwrap(),
		Err("Discord stream connection closed")
	);
	assert_eq!(
		viewer.await.unwrap(),
		Err("Discord stream connection closed")
	);
}

async fn connect_transport_only(
	listener: &TcpListener,
	user: u64,
	dave_version: u64,
) -> (TestSocket, UdpSocket, SocketAddr) {
	let (tcp, _) = listener.accept().await.unwrap();
	let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
	let identify = message(&mut ws).await;
	let identify: Value = serde_json::from_str(identify.to_text().unwrap()).unwrap();
	assert_eq!(identify["op"], 0);
	assert_eq!(identify["d"]["user_id"], user.to_string());
	assert_eq!(identify["d"]["max_dave_protocol_version"], 1);
	let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
	event(&mut ws, json!({"op":8,"d":{"heartbeat_interval":5000}})).await;
	event(
		&mut ws,
		json!({"op":2,"d":{"ssrc":40+user,"ip":"127.0.0.1","port":udp.local_addr().unwrap().port(),"modes":[MODE],"streams":[{"ssrc":50+user}]}}),
	)
	.await;
	let mut probe = [0; 74];
	let (length, client) = udp.recv_from(&mut probe).await.unwrap();
	assert_eq!(length, 74);
	probe[..4].copy_from_slice(&[0, 2, 0, 70]);
	probe[8..17].copy_from_slice(b"127.0.0.1");
	probe[72..].copy_from_slice(&client.port().to_be_bytes());
	udp.send_to(&probe, client).await.unwrap();
	let selected = message(&mut ws).await;
	let selected: Value = serde_json::from_str(selected.to_text().unwrap()).unwrap();
	assert_eq!(selected["op"], 1);
	event(&mut ws, json!({"op":11,"d":{"user_ids":["200"]}})).await;
	event(&mut ws, json!({"op":13,"d":{"user_id":"200"}})).await;
	let audience: Vec<String> = (1..=crate::crypto::MAX_MEMBERS + 16)
		.map(|id| id.to_string())
		.collect();
	event(&mut ws, json!({"op":11,"d":{"user_ids":audience}})).await;
	event(
		&mut ws,
		json!({"op":4,"d":{"mode":MODE,"secret_key":vec![7;32],"dave_protocol_version":dave_version,"video_codec":"H264"}}),
	)
	.await;
	(ws, udp, client)
}

#[tokio::test]
async fn local_stage_stream_sender_and_viewer_deliver_audio_and_video_without_dave() {
	timeout(Duration::from_secs(15), async {
		let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
		let url = format!("ws://{}", listener.local_addr().unwrap());
		let (frames_tx, frames) = tokio::sync::mpsc::channel(3);
		let (audio_tx, audio) = tokio::sync::mpsc::channel(4);
		let ready = Arc::new(AtomicBool::new(false));
		let keyframe = Arc::new(AtomicBool::new(true));
		let epoch = Arc::new(AtomicU64::new(0));
		let settings = Settings {
			source: SourceId::Display(1),
			width: 320,
			height: 240,
			fps: 30,
			cursor: false,
			va_scaling: Default::default(),
			audio: true,
			audio_filter: Default::default(),
		};
		let video = Video {
			prepared_audio: None,
			state: Arc::default(),
			replacement: tokio::sync::mpsc::channel(1).1,
			settings,
			max_bitrate: 1_000_000,
			frames,
			ready: ready.clone(),
			keyframe: keyframe.clone(),
			bitrate: Arc::new(std::sync::atomic::AtomicU32::new(1_000_000)),
			audio: Some(audio),
			audio_epoch: epoch.clone(),
		};
		let (sender_ready_tx, mut sender_ready_rx) = tokio::sync::mpsc::channel(4);
		let sender_url = url.clone();
		let sender = tokio::spawn(async move {
			run_stream_inner(
				credentials_for(1, true),
				Identity::generate(),
				Some(video),
				None,
				None,
				move |status| {
					if let Status::Ready { privacy_code } = status {
						let _ = sender_ready_tx.try_send(privacy_code);
					}
					Ok(())
				},
				sender_url,
				true,
			)
			.await
		});
		let (mut send_ws, send_udp, send_addr) = timeout(
			Duration::from_secs(5),
			connect_transport_only(&listener, 1, 0),
		)
		.await
		.expect("Stage sender handshake timed out");
		let (playback_tx, playback_rx) = std::sync::mpsc::sync_channel(8);
		let (picture_tx, picture_rx) = std::sync::mpsc::sync_channel(1);
		let (viewer_ready_tx, mut viewer_ready_rx) = tokio::sync::mpsc::channel(4);
		let sink: VideoSink = Arc::new(move |frame| {
			let picture = frame.picture;
			let _ = picture_tx.try_send((
				frame.user,
				picture.width,
				picture.height,
				picture.data.len(),
			));
		});
		let viewer = tokio::spawn(async move {
			run_stream_inner(
				credentials_for(2, true),
				Identity::generate(),
				None,
				Some(sink),
				Some(playback_tx),
				move |status| {
					if let Status::Ready { privacy_code } = status {
						let _ = viewer_ready_tx.try_send(privacy_code);
					}
					Ok(())
				},
				url,
				true,
			)
			.await
		});
		let (mut view_ws, view_udp, view_addr) = timeout(
			Duration::from_secs(5),
			connect_transport_only(&listener, 2, 0),
		)
		.await
		.expect("Stage viewer handshake timed out");
		let mut soundshare = false;
		timeout(Duration::from_secs(5), async {
			loop {
				let announcement = message(&mut send_ws).await;
				assert!(!matches!(announcement, Message::Binary(_)), "Stage stream sender must not send Op 26");
				let mut value: Value = serde_json::from_str(announcement.to_text().unwrap()).unwrap();
				if value["op"] == 5 {
					soundshare = true;
				} else {
					assert_eq!(value["op"], 12);
					assert!(soundshare);
					value["d"]["user_id"] = json!("1");
					event(&mut view_ws, value).await;
					break;
				}
			}
			let receiver = message(&mut view_ws).await;
			assert!(!matches!(receiver, Message::Binary(_)), "Stage stream viewer must not send Op 26");
			let subscription = message(&mut view_ws).await;
			assert!(!matches!(subscription, Message::Binary(_)));
			view_ws.send(Message::Ping(b"mapped".to_vec().into())).await.unwrap();
			assert!(matches!(message(&mut view_ws).await, Message::Pong(data) if data.as_ref() == b"mapped"));
			assert_eq!(viewer_ready_rx.recv().await, Some(None));
		})
		.await
		.expect("Stage stream signaling fence timed out");
		let mut encoder = openh264::encoder::Encoder::with_api_config(
			openh264::OpenH264API::from_source(),
			openh264::encoder::EncoderConfig::new(),
		)
		.unwrap();
		let source = openh264::formats::YUVBuffer::new(320, 240);
		let mut encoded = Vec::new();
		encoder.encode(&source).unwrap().write_vec(&mut encoded);
		assert!(is_keyframe(&encoded));
		let mut tick = tokio::time::interval(Duration::from_millis(20));
		tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
		let transport = Encryption::new(&[7; 32]);
		let mut packet = [0; MAX_PACKET + 1];
		let mut timestamp = 0;
		let mut heard = false;
		let mut picture = None;
		let mut audio_packets = 0u32;
		let mut video_packets = 0u32;
		timeout(Duration::from_secs(12), async {
			loop {
				tokio::select! {
					_ = tick.tick() => {
						let samples = (0..STREAM_AUDIO_FRAME).map(|i| ((i/2) as f32 * if i%2 == 0 {0.06} else {0.1}).sin() * 0.3).collect();
						let _ = audio_tx.try_send(AudioChunk { samples, epoch: epoch.load(Ordering::Acquire) });
						let _ = frames_tx.try_send(EncodedFrame { data: encoded.clone(), timestamp, keyframe: true, settings: Some(settings) });
						timestamp += 1800;
						while let Ok(frame) = playback_rx.try_recv() {
							heard |= frame.samples.iter().any(|sample| sample.abs() > 0.01);
						}
						if let Ok(frame) = picture_rx.try_recv() {
							picture = Some(frame);
						}
						if heard && picture.is_some() { break; }
					}
					result = send_udp.recv_from(&mut packet) => {
						let (length, address) = result.unwrap();
						assert_eq!(address, send_addr);
						if length == 8 { continue; }
						let rtp = transport.open(&packet[..length]).expect("Authenticated Stage stream RTP");
						match rtp.payload_type {
							120 => audio_packets += 1,
							101 => video_packets += 1,
							_ => {}
						}
						view_udp.send_to(&packet[..length], view_addr).await.unwrap();
					}
					_ = message(&mut send_ws) => {}
					_ = message(&mut view_ws) => {}
				}
			}
		})
		.await
		.unwrap_or_else(|_| panic!("Stage media loop timed out: heard={heard}, picture={picture:?}, audio={audio_packets}, video={video_packets}"));
		assert!(audio_packets > 0 && video_packets > 0);
		assert_eq!(picture.unwrap(), (1, 320, 240, 320 * 240 * 3 / 2));
		assert_eq!(
			timeout(Duration::from_secs(5), sender_ready_rx.recv())
				.await
				.expect("Stage sender Ready timed out"),
			Some(None)
		);
		send_ws.close(None).await.unwrap();
		view_ws.close(None).await.unwrap();
		assert_eq!(sender.await.unwrap(), Err("Discord stream connection closed"));
		assert_eq!(viewer.await.unwrap(), Err("Discord stream connection closed"));
	})
	.await
	.expect("Stage transport-only Go Live exchange timed out");
}

#[tokio::test]
async fn non_stage_stream_still_rejects_dave_version_zero() {
	let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
	let url = format!("ws://{}", listener.local_addr().unwrap());
	let viewer = tokio::spawn(async move {
		run_stream_inner(
			{
				let mut credentials = credentials_for(2, false);
				credentials.peer = None;
				credentials
			},
			Identity::generate(),
			None,
			None,
			None,
			|_| Ok(()),
			url,
			true,
		)
		.await
	});
	let _ws = timeout(Duration::from_secs(5), async {
	let (tcp, _) = listener.accept().await.unwrap();
	let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
	let _identify = message(&mut ws).await;
	let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
	event(&mut ws, json!({"op":8,"d":{"heartbeat_interval":5000}})).await;
	event(
		&mut ws,
		json!({"op":2,"d":{"ssrc":42,"ip":"127.0.0.1","port":udp.local_addr().unwrap().port(),"modes":[MODE]}}),
	)
	.await;
	let mut probe = [0; 74];
	let (length, client) = udp.recv_from(&mut probe).await.unwrap();
	assert_eq!(length, 74);
	probe[..4].copy_from_slice(&[0, 2, 0, 70]);
	probe[8..17].copy_from_slice(b"127.0.0.1");
	probe[72..].copy_from_slice(&client.port().to_be_bytes());
	udp.send_to(&probe, client).await.unwrap();
	let _selected = message(&mut ws).await;
	event(
		&mut ws,
		json!({"op":4,"d":{"mode":MODE,"secret_key":vec![7;32],"dave_protocol_version":0,"video_codec":"H264"}}),
	)
	.await;
	ws
	})
	.await
	.expect("negative-test handshake timed out");
	assert_eq!(
		timeout(Duration::from_secs(5), viewer)
			.await
			.unwrap()
			.unwrap(),
		Err("Discord did not negotiate encrypted stream media")
	);

	// Stage transport-only stream sessions must still fail closed on unexpected DAVE frames.
	let stage_url = format!("ws://{}", listener.local_addr().unwrap());
	let stage_viewer = tokio::spawn(async move {
		run_stream_inner(
			credentials_for(2, true),
			Identity::generate(),
			None,
			None,
			None,
			|_| Ok(()),
			stage_url,
			true,
		)
		.await
	});
	let (mut stage_ws, _udp, _addr) = timeout(
		Duration::from_secs(5),
		connect_transport_only(&listener, 2, 0),
	)
	.await
	.expect("Stage viewer handshake timed out");
	stage_ws
		.send(Message::Binary(vec![0, 1, 25, 0].into()))
		.await
		.unwrap();
	assert_eq!(
		timeout(Duration::from_secs(5), stage_viewer)
			.await
			.unwrap()
			.unwrap(),
		Err("Unexpected stream DAVE signaling in transport-only Stage session")
	);
}

#[tokio::test]
async fn stage_stream_fails_closed_on_overflow_cipher_mismatch_downgrade_and_self_disconnect() {
	let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
	// 1. Pre-Op-4 participant overflow must still fail closed when Op 4 selects DAVE v1.
	{
		let url = format!("ws://{}", listener.local_addr().unwrap());
		let viewer = tokio::spawn(async move {
			run_stream_inner(
				credentials_for(2, true),
				Identity::generate(),
				None,
				None,
				None,
				|_| Ok(()),
				url,
				true,
			)
			.await
		});
		let _ws = timeout(Duration::from_secs(5), async {
		let (tcp, _) = listener.accept().await.unwrap();
		let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
		let _identify = message(&mut ws).await;
		let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
		event(&mut ws, json!({"op":8,"d":{"heartbeat_interval":5000}})).await;
		event(
			&mut ws,
			json!({"op":2,"d":{"ssrc":42,"ip":"127.0.0.1","port":udp.local_addr().unwrap().port(),"modes":[MODE]}}),
		)
		.await;
		let mut probe = [0; 74];
		let (length, client) = udp.recv_from(&mut probe).await.unwrap();
		assert_eq!(length, 74);
		probe[..4].copy_from_slice(&[0, 2, 0, 70]);
		probe[8..17].copy_from_slice(b"127.0.0.1");
		probe[72..].copy_from_slice(&client.port().to_be_bytes());
		udp.send_to(&probe, client).await.unwrap();
		let _selected = message(&mut ws).await;
		let audience: Vec<String> = (1..=crate::crypto::MAX_MEMBERS + 16).map(|id| id.to_string()).collect();
		event(&mut ws, json!({"op":11,"d":{"user_ids":audience}})).await;
		event(&mut ws, json!({"op":11,"d":{"user_ids":["99"]}})).await;
		event(
			&mut ws,
			json!({"op":4,"d":{"mode":MODE,"secret_key":vec![7;32],"dave_protocol_version":1,"video_codec":"H264"}}),
		)
		.await;
		ws
		})
		.await
		.expect("negative-test handshake timed out");
		assert_eq!(
			timeout(Duration::from_secs(5), viewer)
				.await
				.unwrap()
				.unwrap(),
			Err("Too many stream participants")
		);
	}
	// 2. Stage streams must still reject non-MODE transport ciphers.
	{
		let url = format!("ws://{}", listener.local_addr().unwrap());
		let viewer = tokio::spawn(async move {
			run_stream_inner(
				credentials_for(2, true),
				Identity::generate(),
				None,
				None,
				None,
				|_| Ok(()),
				url,
				true,
			)
			.await
		});
		let _ws = timeout(Duration::from_secs(5), async {
		let (tcp, _) = listener.accept().await.unwrap();
		let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
		let _identify = message(&mut ws).await;
		let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
		event(&mut ws, json!({"op":8,"d":{"heartbeat_interval":5000}})).await;
		event(
			&mut ws,
			json!({"op":2,"d":{"ssrc":42,"ip":"127.0.0.1","port":udp.local_addr().unwrap().port(),"modes":[MODE]}}),
		)
		.await;
		let mut probe = [0; 74];
		let (length, client) = udp.recv_from(&mut probe).await.unwrap();
		assert_eq!(length, 74);
		probe[..4].copy_from_slice(&[0, 2, 0, 70]);
		probe[8..17].copy_from_slice(b"127.0.0.1");
		probe[72..].copy_from_slice(&client.port().to_be_bytes());
		udp.send_to(&probe, client).await.unwrap();
		let _selected = message(&mut ws).await;
		event(
			&mut ws,
			json!({"op":4,"d":{"mode":"aead_aes256_gcm_rtpsize","secret_key":vec![7;32],"dave_protocol_version":0,"video_codec":"H264"}}),
		)
		.await;
		ws
		})
		.await
		.expect("negative-test handshake timed out");
		assert_eq!(
			timeout(Duration::from_secs(5), viewer)
				.await
				.unwrap()
				.unwrap(),
			Err("Discord did not negotiate encrypted stream media")
		);
	}
	// 3. Stage streams negotiating DAVE v1 must reject a mid-stream Op 21 downgrade.
	{
		let url = format!("ws://{}", listener.local_addr().unwrap());
		let viewer = tokio::spawn(async move {
			run_stream_inner(
				credentials_for(2, true),
				Identity::generate(),
				None,
				None,
				None,
				|_| Ok(()),
				url,
				true,
			)
			.await
		});
		let mut ws = timeout(Duration::from_secs(5), async {
		let (tcp, _) = listener.accept().await.unwrap();
		let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
		let _identify = message(&mut ws).await;
		let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
		event(&mut ws, json!({"op":8,"d":{"heartbeat_interval":5000}})).await;
		event(
			&mut ws,
			json!({"op":2,"d":{"ssrc":42,"ip":"127.0.0.1","port":udp.local_addr().unwrap().port(),"modes":[MODE]}}),
		)
		.await;
		let mut probe = [0; 74];
		let (length, client) = udp.recv_from(&mut probe).await.unwrap();
		assert_eq!(length, 74);
		probe[..4].copy_from_slice(&[0, 2, 0, 70]);
		probe[8..17].copy_from_slice(b"127.0.0.1");
		probe[72..].copy_from_slice(&client.port().to_be_bytes());
		udp.send_to(&probe, client).await.unwrap();
		let _selected = message(&mut ws).await;
		event(
			&mut ws,
			json!({"op":4,"d":{"mode":MODE,"secret_key":vec![7;32],"dave_protocol_version":1,"video_codec":"H264"}}),
		)
		.await;
		ws
		})
		.await
		.expect("negative-test handshake timed out");
		let _key_package = timeout(Duration::from_secs(5), message(&mut ws))
			.await
			.expect("stream key package timed out");
		event(
			&mut ws,
			json!({"op":21,"d":{"protocol_version":0,"transition_id":1}}),
		)
		.await;
		assert_eq!(
			timeout(Duration::from_secs(5), viewer)
				.await
				.unwrap()
				.unwrap(),
			Err("Discord requested a stream encryption downgrade")
		);
	}
	// 4. Transport-only Stage stream Op 13 removes remote streamer cleanly and fails on self.
	{
		let url = format!("ws://{}", listener.local_addr().unwrap());
		let (picture_tx, picture_rx) = std::sync::mpsc::sync_channel(4);
		let sink: VideoSink = Arc::new(move |frame| {
			let _ = picture_tx.try_send(frame.user);
		});
		let viewer = tokio::spawn(async move {
			run_stream_inner(
				credentials_for(2, true),
				Identity::generate(),
				None,
				Some(sink),
				None,
				|_| Ok(()),
				url,
				true,
			)
			.await
		});
		let (mut ws, udp, view_addr) = timeout(
			Duration::from_secs(5),
			connect_transport_only(&listener, 2, 0),
		)
		.await
		.expect("Stage viewer handshake timed out");
		event(
			&mut ws,
			json!({"op":12,"d":{"user_id":"1","audio_ssrc":42,"video_ssrc":43,"rtx_ssrc":44,"streams":[{"type":"video","ssrc":43,"rtx_ssrc":44}]}}),
		)
		.await;
		timeout(Duration::from_secs(5), async {
			ws.send(Message::Ping(b"mapped".to_vec().into()))
				.await
				.unwrap();
			loop {
				if matches!(message(&mut ws).await, Message::Pong(data) if data.as_ref() == b"mapped")
				{
					break;
				}
			}
		})
		.await
		.expect("source announcement fence timed out");
		let mut encoder = openh264::encoder::Encoder::with_api_config(
			openh264::OpenH264API::from_source(),
			openh264::encoder::EncoderConfig::new(),
		)
		.unwrap();
		let source = openh264::formats::YUVBuffer::new(320, 240);
		let mut encoded = Vec::new();
		encoder.encode(&source).unwrap().write_vec(&mut encoded);
		assert!(is_keyframe(&encoded));
		let mut transport = Encryption::new(&[7; 32]);
		let mut sequence = 0u16;
		timeout(Duration::from_secs(5), async {
			let mut tick = tokio::time::interval(Duration::from_millis(20));
			tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
			let mut timestamp = 1800;
			loop {
				// Resend until the viewer has bound the source and established its
				// presentation clock; a one-shot keyframe can race that handshake.
				for packet in
					crate::video::packetize(&encoded, &mut sequence, timestamp, 43).unwrap()
				{
					let sealed = transport.seal(&packet.header, &packet.payload).unwrap();
					udp.send_to(&sealed, view_addr).await.unwrap();
				}
				timestamp += 3000;
				tick.tick().await;
				if let Ok(picture) = picture_rx.try_recv() {
					assert_eq!(picture, 1);
					break;
				}
			}
		})
		.await
		.expect("removed streamer keyframe timed out");
		event(&mut ws, json!({"op":13,"d":{"user_id":"1"}})).await;
		timeout(Duration::from_secs(5), async {
			ws.send(Message::Ping(b"after-leave".to_vec().into()))
				.await
				.unwrap();
			loop {
				if matches!(message(&mut ws).await, Message::Pong(data) if data.as_ref() == b"after-leave")
				{
					break;
				}
			}
		})
		.await
		.expect("remote-removal fence timed out");
		// Pictures decoded from keyframes sent before Op 13 cannot be retracted
		// once the sink has queued them, so drain until the channel stays empty
		// before probing post-removal delivery.
		timeout(Duration::from_secs(5), async {
			let mut quiet_polls = 0;
			loop {
				match picture_rx.try_recv() {
					Ok(_) => quiet_polls = 0,
					Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
					Err(std::sync::mpsc::TryRecvError::Empty) => {
						quiet_polls += 1;
						if quiet_polls >= 4 {
							break;
						}
						tokio::time::sleep(Duration::from_millis(50)).await;
					}
				}
			}
		})
		.await
		.expect("pre-removal pictures did not settle");
		let mut probe_timestamp = 3600;
		for _ in 0..5 {
			for packet in
				crate::video::packetize(&encoded, &mut sequence, probe_timestamp, 43).unwrap()
			{
				let sealed = transport.seal(&packet.header, &packet.payload).unwrap();
				udp.send_to(&sealed, view_addr).await.unwrap();
			}
			probe_timestamp += 3000;
			tokio::time::sleep(Duration::from_millis(20)).await;
		}
		let post_removal = timeout(Duration::from_millis(500), async {
			loop {
				if picture_rx.try_recv().is_ok() {
					return;
				}
				tokio::time::sleep(Duration::from_millis(10)).await;
			}
		})
		.await;
		assert!(
			post_removal.is_err(),
			"picture from removed streamer reached the sink"
		);
		event(&mut ws, json!({"op":13,"d":{"user_id":"2"}})).await;
		assert_eq!(
			timeout(Duration::from_secs(5), viewer)
				.await
				.unwrap()
				.unwrap(),
			Err(crate::transport::DISCONNECTED_BY_DISCORD)
		);
		assert!(picture_rx.try_recv().is_err());
	}
}
