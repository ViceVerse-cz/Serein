use client_core::{Envelope, Event};
use model::Id;
use std::time::Instant;
mod soak;
/// Dispatch synthetic workloads; ACK mode isolates HTTP-result reduction from fixture preparation.
fn main() {
	if std::env::args().nth(1).as_deref() == Some("--soak") {
		let seconds = std::env::args()
			.nth(2)
			.map_or(Ok(60), |value| value.parse::<u64>())
			.expect("Soak seconds must be an integer from 1 to 3600");
		assert!(
			(1..=3600).contains(&seconds),
			"Soak seconds must be from 1 to 3600"
		);
		soak::run(std::time::Duration::from_secs(seconds));
		return;
	}
	if std::env::args().nth(1).as_deref() == Some("--navigation") {
		navigation(3, 0);
		hover_navigation();
		return;
	}
	if std::env::args().nth(1).as_deref() == Some("--wide-navigation") {
		navigation(9, 20_000);
		return;
	}
	if std::env::args().nth(1).as_deref() == Some("--wide-channels") {
		wide_channels();
		return;
	}
	if std::env::args().nth(1).as_deref() == Some("--ack-reconciliation") {
		ack_reconciliation();
		return;
	}
	if std::env::args().nth(1).as_deref() == Some("--startup-snapshot") {
		startup_snapshot();
		return;
	}
	let start = Instant::now();
	let mut state = test_support::demo_state();
	let mut samples = Vec::new();
	for cycle in 0..200_u64 {
		for id in 1..=500 {
			state.apply(Envelope {
				generation: state.generation,
				event: Event::Message(test_support::message(1000 + cycle * 500 + id, Id(20))),
			});
		}
		samples.push(state.timeline.bytes());
		assert!(state.timeline.len() <= 500);
		assert!(state.timeline.bytes() <= 4 * 1024 * 1024);
	}
	let tail = &samples[100..];
	println!(
		"Synthetic reducer replay: 100000 events in {:?}; retained timeline {}..{} estimated bytes, {} records. This is not process RSS, UI frame time, or live compatibility.",
		start.elapsed(),
		tail.iter().min().unwrap(),
		tail.iter().max().unwrap(),
		state.timeline.len()
	);
	state.logout();
	assert_eq!(state.timeline.bytes(), 0);
	assert!(!state.has_unsent());
}

fn wide_channels() {
	let mut state = test_support::demo_state();
	let target = state.channel(Id(20)).expect("demo conversation").clone();
	state.channels = (0..20_000_u64)
		.map(|index| {
			let mut channel = target.clone();
			channel.id = Id(100_000 + index);
			channel
		})
		.chain(std::iter::once(target.clone()))
		.collect();
	state.invalidate_navigation();
	let start = Instant::now();
	for id in 1..=10_000 {
		state.apply(Envelope {
			generation: state.generation,
			event: Event::Message(test_support::message(1_000_000 + id, Id(20))),
		});
	}
	println!(
		"Synthetic wide-channel reducer: 10000 messages into the last of 20001 channels in {:?}; {} retained records / {} estimated bytes. Excludes startup, RSS, UI and live compatibility.",
		start.elapsed(),
		state.timeline.len(),
		state.timeline.bytes()
	);
	assert_eq!(state.timeline.len(), 500);
	state.logout();
	assert_eq!(state.timeline.bytes(), 0);
}

/// Time the startup snapshot load path: decode the encoded copy, validate and
/// prepare it, and apply it to an empty Authenticating state. This is not a
/// first-paint measurement (no window, disk read or Gateway timing is involved).
/// One warmup round, then 20 measured rounds; the median is printed. Excludes
/// disk reads, Gateway connection time and UI frame rendering.
fn startup_snapshot() {
	use client_core::{State, startup_cache::StartupCache};
	let mut live = test_support::demo_state();
	live.demo = false;
	live.auth = client_core::auth::AuthState::Authenticated;
	live.gateway_connected = true;
	let guild_template = live.guilds.first().expect("demo guild").clone();
	live.guilds = (0..200_u64)
		.map(|index| {
			let mut guild = guild_template.clone();
			guild.id = Id(10_000 + index);
			guild
		})
		.collect();
	let channel_template = live
		.channels
		.iter()
		.find(|channel| channel.guild.is_some())
		.unwrap_or(&live.channels[0])
		.clone();
	live.channels = (0..20_000_u64)
		.map(|index| {
			let mut channel = channel_template.clone();
			channel.id = Id(100_000 + index);
			channel.guild = Some(Id(10_000 + index % 200));
			channel
		})
		.collect();
	live.invalidate_navigation();
	let account = live.user.as_ref().expect("demo user").id;
	let cache = live.startup_cache().expect("synthetic account snapshot");
	let estimated = cache.bytes();
	let encoded = serde_json::to_vec(&cache).expect("encode synthetic snapshot");
	drop(cache);
	drop(live);
	let mut samples = Vec::new();
	for round in 0..=20_u32 {
		let start = Instant::now();
		let decoded: StartupCache =
			serde_json::from_slice(&encoded).expect("decode synthetic snapshot");
		let prepared = decoded
			.prepare(account)
			.expect("synthetic snapshot is for its own account");
		let mut fresh = State {
			auth: client_core::auth::AuthState::Authenticating,
			..State::default()
		};
		fresh.apply_cached_startup(prepared);
		if round > 0 {
			samples.push(start.elapsed());
		}
		assert!(fresh.cached_startup && !fresh.gateway_connected);
		assert_eq!((fresh.guilds.len(), fresh.channels.len()), (200, 20_000));
		assert_eq!(fresh.user.as_ref().map(|user| user.id), Some(account));
	}
	samples.sort_unstable();
	println!(
		"Synthetic startup snapshot: 200 guilds / 20000 channels, encoded {} bytes, estimated decoded {} bytes, decode+prepare+apply median {:?} over {} rounds. Excludes disk reading, Gateway connection and UI frame time; this is not a whole-process startup measurement.",
		encoded.len(),
		estimated,
		samples[samples.len() / 2],
		samples.len()
	);
}

fn navigation(conversations: u64, padding: u64) {
	let mut state = test_support::demo_state();
	// Repeatedly visit conversations at the end of the slice so a scan crosses all padding.
	state.channels = (100_000..100_000 + padding)
		.chain(20..20 + conversations)
		.map(Id)
		.map(|id| model::Channel {
			user_limit: None,
			bitrate: None,
			topic: None,
			slowmode: 0,
			id,
			guild: None,
			parent_id: None,
			kind: 1,
			position: 0,
			name: format!("Synthetic conversation {id}"),
			recipients: vec![],
			last_message: None,
			member_list_id: None,
			tags: None,
			message_count: None,
			icon: None,
			owner: None,
		})
		.collect();
	state.invalidate_navigation();
	state.selected = None;
	state.timeline.clear();
	let mut samples = Vec::with_capacity(10_000);
	let mut hits = 0;
	let mut requests = 0;
	for step in 0..conversations + 10_000 {
		let channel = Id(20 + step % conversations);
		let started = Instant::now();
		let command = state.select(channel);
		let elapsed = started.elapsed();
		let Some(client_core::Command::History {
			channel: selected,
			before: None,
			after: None,
			request,
		}) = command
		else {
			// An untouched dormant window that ends at the latest message reopens as current.
			assert!(
				command.is_none(),
				"Navigation may only revalidate or reopen"
			);
			assert_eq!(state.freshness, model::Freshness::Fresh);
			assert_eq!(state.timeline.len(), 50);
			if step >= conversations {
				samples.push(elapsed);
				hits += 1;
			}
			continue;
		};
		assert_eq!(selected, channel);
		assert_eq!(state.freshness, model::Freshness::Loading);
		assert!(
			state
				.timeline
				.iter()
				.all(|message| message.channel == channel)
		);
		if step >= conversations {
			samples.push(elapsed);
			hits += usize::from(state.timeline.row_count() != 0);
			requests += 1;
		}
		state.apply(Envelope {
			generation: state.generation,
			event: Event::History {
				channel,
				request,
				older: false,
				messages: (1..=50)
					.map(|id| test_support::message(channel.0 * 1000 + id, channel))
					.collect(),
			},
		});
		assert_eq!(state.timeline.len(), 50);
		assert_eq!(state.freshness, model::Freshness::Fresh);
	}
	samples.sort_unstable();
	println!(
		"Synthetic navigation: 10000 selections across {conversations} 50-message conversations in {} channels; immediate previews {hits}/10000; revalidation requests {requests}; select median {:?}, p95 {:?}. Measures core selection only, not native display latency, RSS or Discord compatibility.",
		state.channels.len(),
		samples[5000],
		samples[9499],
	);
	println!(
		"Navigation retained: {} dormant windows; {} active plus dormant rows; {} estimated retained bytes (not RSS).",
		state.resident_window_count(),
		state.resident_history_rows(),
		state.resident_history_bytes()
	);
	state.logout();
	assert_eq!(state.timeline.row_count(), 0);
	assert!(!state.has_unsent());
}

/// First visits to conversations, each hovered for the dwell before its click, against a sweep
/// across rows that are never clicked. Counts requests and opens that need no wait.
fn hover_navigation() {
	use client_core::{Command, preload::CONVERSATION_DWELL};
	let mut state = test_support::demo_state();
	state.demo = false;
	state.auth = client_core::auth::AuthState::Authenticated;
	state.gateway_connected = true;
	state.selected = None;
	state.timeline.clear();
	state.channels = (100..140)
		.map(|id| model::Channel {
			user_limit: None,
			bitrate: None,
			topic: None,
			slowmode: 0,
			id: Id(id),
			guild: None,
			parent_id: None,
			kind: 1,
			position: 0,
			name: format!("Synthetic conversation {id}"),
			recipients: vec![],
			last_message: Some(Id(id * 1000 + 50)),
			member_list_id: None,
			tags: None,
			message_count: None,
			icon: None,
			owner: None,
		})
		.collect();
	state.invalidate_navigation();
	let preloaded = |command: Option<Command>| match command? {
		Command::Prefetch(command) => match *command {
			Command::History { request, .. } => Some(request),
			_ => None,
		},
		_ => None,
	};
	let page = |channel: Id, request| Event::History {
		channel,
		request,
		older: false,
		messages: (1..=50)
			.map(|id| test_support::message(channel.0 * 1000 + id, channel))
			.collect(),
	};
	let start = std::time::Instant::now();
	let (mut requests, mut instant) = (0, 0);
	for (index, channel) in (100..112).map(Id).enumerate() {
		let at = start + std::time::Duration::from_secs(index as u64);
		assert!(
			state
				.preload_conversation(Some(channel), None, at)
				.is_none()
		);
		if let Some(request) =
			preloaded(state.preload_conversation(Some(channel), None, at + CONVERSATION_DWELL))
		{
			requests += 1;
			state.apply(Envelope {
				generation: state.generation,
				event: page(channel, request),
			});
		}
		match state.select(channel) {
			None => {
				assert_eq!(state.selected, Some(channel));
				instant += 1;
			}
			Some(Command::History { request, .. }) => {
				requests += 1;
				state.apply(Envelope {
					generation: state.generation,
					event: page(channel, request),
				});
			}
			Some(_) => panic!("first visits only load history"),
		}
		assert_eq!(state.freshness, model::Freshness::Fresh);
	}
	assert_eq!((requests, instant), (12, 12));
	let later = start + std::time::Duration::from_secs(120);
	let mut sweep = 0;
	for (index, channel) in (112..140).map(Id).enumerate() {
		let at = later + std::time::Duration::from_millis(index as u64 * 200);
		state.preload_conversation(Some(channel), None, at);
		if let Some(request) =
			preloaded(state.preload_conversation(Some(channel), None, at + CONVERSATION_DWELL))
		{
			sweep += 1;
			state.apply(Envelope {
				generation: state.generation,
				event: page(channel, request),
			});
		}
	}
	println!(
		"Synthetic hover navigation: 12 first visits rested on for the dwell then clicked: {instant}/12 opened without waiting, {requests} history requests (a click-only first visit sends 1 each); a 28-row sweep without clicks sent {sweep} preloads (cap 12/min). Synthetic responses arrive before the click; excludes network latency and Discord compatibility."
	);
	println!(
		"Hover navigation retained: {} dormant windows; {} estimated retained bytes (not RSS).",
		state.resident_window_count(),
		state.resident_history_bytes()
	);
}

/// Time ACK reduction with all 4,096 activity slots occupied; exclude fixture construction.
fn ack_reconciliation() {
	use client_core::{Command, State, auth::AuthState, read_state};
	/// Populate the activity cap outside the timed reducer operation.
	fn full_ledger() -> State {
		let mut state = test_support::demo_state();
		state.auth = AuthState::Authenticated;
		state.gateway_connected = true;
		state.selected = None;
		state.timeline.clear();
		let template = state.channels[0].clone();
		state.channels = (0..1024_u64)
			.map(|index| model::Channel {
				id: Id(10_000 + index),
				guild: None,
				parent_id: None,
				kind: 1,
				last_message: Some(Id(1)),
				recipients: vec![],
				..template.clone()
			})
			.collect();
		state.invalidate_navigation();
		state
			.apply_read_state(read_state::Event::Snapshot {
				entries: Some(
					state
						.channels
						.iter()
						.map(|c| (c.id, Some(Id(1)), 0))
						.collect(),
				),
				version: None,
				partial: false,
			})
			.unwrap();
		for index in 0..1024_u64 {
			for offset in 1..=4 {
				let mut message =
					test_support::message(1_000_000 + index * 8 + offset, Id(10_000 + index));
				message.author.id = Id(999_999);
				state.apply(Envelope {
					generation: state.generation,
					event: Event::Message(message),
				});
			}
		}
		assert_eq!(state.unread_count(Id(10_000)), 4);
		assert_eq!(state.unread_count(Id(11_023)), 4);
		state
	}
	let mut partial = std::time::Duration::ZERO;
	let mut bulk = std::time::Duration::ZERO;
	for _ in 0..8 {
		let mut state = full_ledger();
		let Command::MarkRead {
			channel,
			message,
			request,
			..
		} = state
			.prepare_mark_left_channel_read(Id(10_000), Id(1_000_002))
			.unwrap()
		else {
			panic!("partial read")
		};
		let start = Instant::now();
		state
			.apply_read_state(read_state::Event::Result {
				channel,
				message,
				request,
				result: Ok(()),
			})
			.unwrap();
		partial += start.elapsed();
		assert_eq!(state.read_marker(channel), Some(Some(message)));
		let mut state = full_ledger();
		let Command::MarkAllRead { request, channels } = state.prepare_mark_all_read().unwrap()
		else {
			panic!("bulk read")
		};
		assert_eq!(channels.len(), 1024);
		let start = Instant::now();
		state
			.apply_read_state(read_state::Event::AllAck {
				request,
				acked: channels.len(),
				result: Ok(()),
			})
			.unwrap();
		bulk += start.elapsed();
		assert!(!state.can_mark_all_read());
	}
	println!(
		"Full-ledger ACK reducer: 8 partial reads in {partial:?}; 8 bulk reads of 1024 channels in {bulk:?}; 4096 observations before each ACK. Excludes setup, RSS, UI and live compatibility."
	);
}
