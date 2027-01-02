//! Offline UI pass timings for an account in many servers; no window, GPU, network or account.
//! Build with `cargo test --release --locked -p ui --test large_account --no-run`,
//! then run the ignored test in the produced executable with `--nocapture`.
use client_core::{Envelope, Event, State};
use model::{Channel, Guild, Id, permissions as p};
use std::time::{Duration, Instant};

const GUILDS: u64 = 100;
const CATEGORIES: u64 = 10;
const CHANNELS: u64 = 200;
const DIRECT: u64 = 300;
const PASSES: usize = 200;

fn guild_id(index: u64) -> Id {
	Id(1_000_000 * (index + 1))
}

fn channel_id(guild: u64, index: u64) -> Id {
	Id(guild_id(guild).0 + 1 + index)
}

fn channel(id: Id, guild: Option<Id>, kind: u8, name: String) -> Channel {
	Channel {
		user_limit: None,
		bitrate: None,
		topic: None,
		slowmode: 0,
		id,
		guild,
		parent_id: None,
		kind,
		position: (id.0 % 1_000_000) as i32,
		name,
		recipients: vec![],
		last_message: Some(Id(1_500_000_000_000_000_000 + id.0)),
		obfuscated: false,
		member_list_id: None,
		tags: None,
		message_count: None,
		icon: None,
		owner: None,
	}
}

fn large_state() -> State {
	let base = test_support::demo_state();
	let user = base.user.clone().unwrap();
	let mut guilds = base.guilds.clone();
	let mut channels = base.channels.clone();
	for index in 0..GUILDS {
		let guild = guild_id(index);
		guilds.push(Guild {
			id: guild,
			name: format!("Synthetic server {index}"),
			..guilds[0].clone()
		});
		for slot in 0..CHANNELS {
			let id = channel_id(index, slot);
			let kind = match slot {
				0..CATEGORIES => 4,
				_ if slot % 8 == 0 => 2,
				_ => 0,
			};
			let mut entry = channel(id, Some(guild), kind, format!("synthetic-{slot}"));
			if kind != 4 {
				entry.parent_id = Some(channel_id(index, slot % CATEGORIES));
			}
			channels.push(entry);
		}
	}
	for index in 0..DIRECT {
		let mut entry = channel(
			Id(900_000_000 + index),
			None,
			1,
			format!("Synthetic friend {index}"),
		);
		let mut author = test_support::message(1, entry.id).author;
		author.id = Id(910_000_000 + index);
		author.name.clone_from(&entry.name);
		entry.recipients = vec![author];
		channels.push(entry);
	}
	let mut state = State {
		demo: true,
		..State::default()
	};
	let read: Vec<_> = channels
		.iter()
		.filter_map(|c| Some((c.id, Some(Id(c.last_message?.0 - c.id.0 % 2)), 0)))
		.collect();
	state.apply(Envelope {
		generation: state.generation,
		event: Event::Ready {
			permissions: p::Snapshot::default(),
			user,
			guilds,
			channels,
		},
	});
	assert!(state.channels.len() as u64 >= GUILDS * CHANNELS);
	state
		.permissions
		.replace(test_support::permission_snapshot(&state))
		.unwrap();
	state.apply(Envelope {
		generation: state.generation,
		event: Event::ReadState(client_core::read_state::Event::Snapshot {
			partial: false,
			entries: Some(read),
			version: Some(1),
		}),
	});
	state
}

fn report(name: &str, mut samples: Vec<Duration>) {
	samples.sort();
	println!(
		"{name}: median {:.3} ms, p95 {:.3} ms",
		samples[samples.len() / 2].as_secs_f64() * 1000.0,
		samples[samples.len() * 95 / 100].as_secs_f64() * 1000.0
	);
}

#[test]
#[ignore = "release UI pass workload; synthetic 100-server account, no window or network"]
fn large_account_passes() {
	let start = Instant::now();
	let mut state = large_state();
	println!("state prepared in {:?}", start.elapsed());
	let ctx = egui::Context::default();
	ui::fonts::install(&ctx);
	ui::emoji::install(&ctx);
	ui::icons::install(&ctx);
	ui::design::apply(&ctx);
	let mut messaging = ui::MessagingUi::default();
	let mut clock = 0.0;
	// Rising across the scenarios: a repeated message ID is not a new message.
	let mut serial = 0;
	let mut pass = |state: &mut State, background: bool| {
		if background {
			serial += 1;
			state.apply(Envelope {
				generation: state.generation,
				event: Event::Message(test_support::message(
					1_600_000_000_000_000_000 + serial,
					channel_id(serial % GUILDS, 11),
				)),
			});
		}
		clock += 1.0 / 60.0;
		let input = egui::RawInput {
			time: Some(clock),
			screen_rect: Some(egui::Rect::from_min_size(
				egui::Pos2::ZERO,
				egui::vec2(1120.0, 760.0),
			)),
			..Default::default()
		};
		let started = Instant::now();
		let output = ctx.run_ui(input, |ui| {
			messaging.show(ui, state);
		});
		let pass = started.elapsed();
		let started = Instant::now();
		let primitives = ctx.tessellate(output.shapes.clone(), output.pixels_per_point);
		let tessellated = started.elapsed();
		std::hint::black_box(primitives);
		output.drop_without_applying_deltas();
		(pass, tessellated)
	};
	for (name, selected) in [
		("server channel", channel_id(GUILDS - 1, 11)),
		("direct message", Id(900_000_000)),
	] {
		state.select(selected);
		test_support::load_page(&mut state, None);
		for _ in 0..60 {
			pass(&mut state, false);
		}
		for (label, background) in [("settled", false), ("background messages", true)] {
			let (passes, tessellation): (Vec<_>, Vec<_>) =
				(0..PASSES).map(|_| pass(&mut state, background)).unzip();
			report(&format!("{name}, {label}, ui pass"), passes);
			report(&format!("{name}, {label}, tessellation"), tessellation);
		}
	}
}
