use client_core::auth::Failure;
use discord_protocol::activity_sessions::{self, Observation};
use discord_protocol::rpc::Activity;
use model::{OwnPresence, PresenceStatus};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::Message;

/// Local game, app and listening activities, linked Spotify playback, custom status, and last attempted values.
/// Five seconds between attempts is stricter than the documented 5 updates/20 seconds.
pub(super) struct Pending {
	current: Vec<Activity>,
	spotify: Option<discord_protocol::spotify::Activity>,
	sent_spotify: Option<Option<discord_protocol::spotify::Activity>>,
	own_presence: OwnPresence,
	sent_presence: Option<OwnPresence>,
	idle_since: Option<u64>,
	afk: bool,
	afk_since: Option<u64>,
	sent_afk: Option<bool>,
	sent: Option<Vec<Activity>>,
	next_send: Instant,
	pub observation: Observation,
}
impl Default for Pending {
	fn default() -> Self {
		Self {
			current: Vec::new(),
			spotify: None,
			sent_spotify: None,
			own_presence: OwnPresence::default(),
			sent_presence: None,
			idle_since: None,
			afk: false,
			afk_since: None,
			sent_afk: None,
			sent: None,
			next_send: Instant::now(),
			observation: Observation::Unconfirmed,
		}
	}
}
impl Pending {
	pub fn update_presence(&mut self, presence: &OwnPresence) -> Result<(), Failure> {
		if !presence.valid() {
			return Err(Failure::Protocol);
		}
		if self.own_presence.status != presence.status {
			self.idle_since = (presence.status == PresenceStatus::Idle).then(now_ms);
		}
		if self.own_presence != *presence {
			self.own_presence = presence.clone();
			self.observation = Observation::Unconfirmed;
		}
		Ok(())
	}
	/// System inactivity (unofficial/unverified, mirrors the official client): Online shows as
	/// idle while the saved status stays untouched.
	pub fn update_afk(&mut self, afk: bool) {
		if self.afk != afk {
			self.afk = afk;
			self.afk_since = afk.then(now_ms);
			self.observation = Observation::Unconfirmed;
		}
	}
	/// Reidentifying must retain Invisible; activity publication still waits for READY.
	pub fn identify_presence(&self) -> serde_json::Value {
		let status = self.own_presence.status;
		if self.afk {
			let status = if status == PresenceStatus::Online {
				PresenceStatus::Idle
			} else {
				status
			};
			return serde_json::json!({"since":self.afk_since,"activities":[],"status":status.wire(),"afk":true});
		}
		serde_json::json!({"since":self.idle_since,"activities":[],"status":status.wire(),"afk":false})
	}
	pub fn update(&mut self, activity: &[Activity]) -> Result<(), Failure> {
		if !client_core::presence::local_order_valid(activity.iter().map(|row| row.kind)) {
			return Err(Failure::Protocol);
		}
		for activity in activity {
			activity.validate().map_err(|_| Failure::Protocol)?;
		}
		if self.current != activity {
			activity.clone_into(&mut self.current);
			self.observation = Observation::Unconfirmed;
		}
		Ok(())
	}
	pub fn reconnect(&mut self) {
		self.sent = None;
		self.sent_spotify = None;
		self.sent_presence = None;
		self.sent_afk = None;
		self.observation = Observation::Unconfirmed;
	}
	pub fn update_spotify(
		&mut self,
		activity: &Option<discord_protocol::spotify::Activity>,
	) -> Result<(), Failure> {
		if let Some(activity) = activity {
			activity.validate().map_err(|_| Failure::Protocol)?;
		}
		self.spotify.clone_from(activity);
		Ok(())
	}
	pub fn observe(&mut self, bytes: &[u8], session: &str) {
		if self.sent.as_ref() != Some(&self.current)
			|| self.sent_presence.as_ref() != Some(&self.own_presence)
			|| self.sent_afk != Some(self.afk)
			|| self.own_presence.status == PresenceStatus::Invisible
		{
			self.observation = Observation::Unconfirmed;
			return;
		}
		self.observation = self
			.current
			.first()
			.map_or(Observation::Unconfirmed, |current| {
				activity_sessions::observe(bytes, session, current)
					.unwrap_or(Observation::Unconfirmed)
			});
	}
	pub fn deadline(&self) -> Option<Instant> {
		(self.sent.as_ref() != Some(&self.current)
			|| self.sent_spotify.as_ref() != Some(&self.spotify)
			|| self.sent_presence.as_ref() != Some(&self.own_presence)
			|| self.sent_afk != Some(self.afk))
		.then_some(self.next_send)
	}
	pub fn packet(&mut self, now: Instant) -> Option<Message> {
		if self.deadline().is_none_or(|deadline| now < deadline) {
			return None;
		}
		let mut payload = self.identify_presence();
		if self.own_presence.status != PresenceStatus::Invisible {
			let mut activities: Vec<_> = self
				.current
				.iter()
				.map(|activity| serde_json::json!(activity))
				.collect();
			if let Some(spotify) = &self.spotify
				&& !self.current.iter().any(|item| item.kind == 2)
			{
				activities.push(serde_json::json!(spotify));
			}
			let primary = usize::from(!self.current.is_empty());
			let mut secondary = activities.len() - primary;
			if !self.own_presence.custom_status.is_empty() {
				activities.push(
					serde_json::json!({"name":"Custom Status","type":4,"state":self.own_presence.custom_status}),
				);
			}
			payload["activities"] = serde_json::json!(activities);
			// Drop listening first, then the last apps, preserving the primary row and custom status.
			while secondary > 0 && serde_json::json!({"op":3,"d":&payload}).to_string().len() > 4096
			{
				secondary -= 1;
				payload["activities"]
					.as_array_mut()
					.expect("activity array")
					.remove(primary + secondary);
			}
		}
		if self.sent.as_ref() != Some(&self.current)
			|| self.sent_presence.as_ref() != Some(&self.own_presence)
			|| self.sent_afk != Some(self.afk)
		{
			self.observation = Observation::Unconfirmed;
		}
		self.sent = Some(self.current.clone());
		self.sent_spotify = Some(self.spotify.clone());
		self.sent_presence = Some(self.own_presence.clone());
		self.sent_afk = Some(self.afk);
		// Charge attempts too: a failed write may have reached Discord.
		self.next_send = now + Duration::from_secs(5);
		Some(Message::Text(
			serde_json::json!({"op": 3, "d": payload})
				.to_string()
				.into(),
		))
	}
}

fn now_ms() -> u64 {
	SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.unwrap_or_default()
		.as_millis()
		.min(u64::MAX as u128) as u64
}

#[cfg(debug_assertions)]
pub fn debug_spotify_check() {
	use serde_json::{Value, json};
	let now_ms = 1_800_000_000_000_u64;
	let wire = json!({
		"is_playing":true,"device":{"is_private_session":false},
		"progress_ms":30_000,"currently_playing_type":"track",
		"item":{"id":"0123456789abcdefghijkl","type":"track","is_local":false,
			"name":"Synthetic track","duration_ms":180_000,
			"artists":[{"name":"Synthetic artist"}],
			"album":{"name":"Synthetic album","images":[{"url":
				"https://i.scdn.co/image/ab67616d0000b2730123456789abcdef01234567"}]}}
	});
	let decode = |wire: &Value| {
		discord_protocol::spotify::decode_playback(
			&serde_json::to_vec(wire).unwrap(),
			model::Id(1),
			now_ms,
		)
	};
	let spotify = decode(&wire).unwrap().unwrap();
	assert!(spotify.display().valid());
	assert!(spotify.display().image.is_some());
	assert_eq!(spotify.timestamps.end, Some(now_ms + 150_000));
	for (pointer, value) in [
		("/is_playing", json!(false)),
		("/device/is_private_session", json!(true)),
		("/device", Value::Null),
		("/item/is_local", json!(true)),
		("/currently_playing_type", json!("ad")),
		("/item/id", json!("../invalid")),
		("/progress_ms", json!(180_000)),
	] {
		let mut hidden = wire.clone();
		*hidden.pointer_mut(pointer).unwrap() = value;
		assert!(decode(&hidden).unwrap().is_none(), "{pointer}");
	}
	assert!(
		discord_protocol::spotify::decode_playback(
			&vec![b' '; discord_protocol::spotify::MAX_PLAYBACK_BYTES + 1],
			model::Id(1),
			now_ms,
		)
		.is_err()
	);
	let mut pending = Pending::default();
	let game = discord_protocol::rpc::ActivityFields::default()
		.into_activity(model::Id(42), "Synthetic game".into())
		.unwrap();
	pending.update(&[game]).unwrap();
	let mut presence = OwnPresence {
		custom_status: "Synthetic status".into(),
		..Default::default()
	};
	pending.update_presence(&presence).unwrap();
	pending.update_spotify(&Some(spotify.clone())).unwrap();
	let now = Instant::now();
	let packet =
		|message: Message| serde_json::from_str::<Value>(message.to_text().unwrap()).unwrap();
	let sent = packet(pending.packet(now).unwrap());
	assert_eq!(sent["d"]["activities"].as_array().unwrap().len(), 3);
	assert_eq!(sent["d"]["activities"][1]["sync_id"], spotify.sync_id);
	assert_eq!(sent["d"]["activities"][1]["party"]["id"], "spotify:1");
	assert_eq!(sent["d"]["activities"][1]["flags"], 48);
	assert_eq!(sent["d"]["activities"][2]["type"], 4);
	pending.update_spotify(&None).unwrap();
	assert!(pending.packet(now + Duration::from_secs(4)).is_none());
	let cleared = packet(pending.packet(now + Duration::from_secs(5)).unwrap());
	assert_eq!(cleared["d"]["activities"].as_array().unwrap().len(), 2);
	assert_eq!(cleared["d"]["activities"][0]["name"], "Synthetic game");
	pending.update_spotify(&Some(spotify)).unwrap();
	presence.status = PresenceStatus::Invisible;
	pending.update_presence(&presence).unwrap();
	assert_eq!(
		packet(pending.packet(now + Duration::from_secs(10)).unwrap())["d"]["activities"],
		json!([])
	);
	presence.status = PresenceStatus::Online;
	pending.update_presence(&presence).unwrap();
	pending.reconnect();
	assert!(pending.packet(now + Duration::from_secs(14)).is_none());
	assert_eq!(
		packet(pending.packet(now + Duration::from_secs(15)).unwrap())["d"]["activities"]
			.as_array()
			.unwrap()
			.len(),
		3
	);
	println!(
		"Spotify playback decoding, privacy, publication, clearing and reconnect passed (offline)."
	);
}

#[cfg(test)]
mod tests {
	use super::*;
	use discord_protocol::rpc::{ActivityFields, Assets, Timestamps};
	use model::Id;

	fn game(name: &str) -> Activity {
		ActivityFields {
			details: Some("Ranked match".into()),
			state: Some("Round 2".into()),
			timestamps: Some(Timestamps {
				start: Some(1_700_000_000),
				end: None,
			}),
			assets: Some(Assets {
				large_image: Some("123".into()),
				..Default::default()
			}),
			..Default::default()
		}
		.into_activity(Id(42), name.into())
		.unwrap()
	}

	#[test]
	fn local_music_survives_game_clear_and_yields_to_packet_budget() {
		let mut pending = Pending::default();
		let mut music = game("Music");
		music.kind = 2;
		music.application_id = Id(43);
		let mut playing = game("Game");
		let now = Instant::now();
		let packet = |pending: &mut Pending, seconds| {
			let message = pending.packet(now + Duration::from_secs(seconds)).unwrap();
			let text = message.to_text().unwrap();
			assert!(text.len() <= 4096);
			serde_json::from_str::<serde_json::Value>(text).unwrap()["d"]["activities"].clone()
		};
		pending.update(&[playing.clone(), music.clone()]).unwrap();
		let rows = packet(&mut pending, 0);
		assert_eq!(rows[0]["type"], 0);
		assert_eq!(rows[1]["type"], 2);
		pending.update(std::slice::from_ref(&music)).unwrap();
		assert_eq!(packet(&mut pending, 5), serde_json::json!([music]));
		for row in [&mut playing, &mut music] {
			row.assets = Some(Assets {
				large_image: Some("a".repeat(1000)),
				small_image: Some("b".repeat(1000)),
				..Default::default()
			});
		}
		pending.update(&[playing.clone(), music]).unwrap();
		assert_eq!(packet(&mut pending, 10), serde_json::json!([playing]));
	}

	#[test]
	fn several_apps_stay_ordered_bounded_and_drop_from_the_end() {
		let app = |id: u64, artwork: usize| {
			let mut app = game(&format!("App {id}"));
			app.application_id = Id(id);
			app.assets = Some(Assets {
				large_image: Some("a".repeat(artwork)),
				..Default::default()
			});
			app
		};
		let mut music = app(50, 3);
		music.kind = 2;
		let mut pending = Pending::default();
		pending
			.update_presence(&OwnPresence {
				custom_status: "Busy".into(),
				..Default::default()
			})
			.unwrap();
		let now = Instant::now();
		let names = |pending: &mut Pending, seconds| {
			let message = pending.packet(now + Duration::from_secs(seconds)).unwrap();
			let text = message.to_text().unwrap();
			assert!(text.len() <= 4096);
			serde_json::from_str::<serde_json::Value>(text).unwrap()["d"]["activities"]
				.as_array()
				.unwrap()
				.iter()
				.map(|row| row["name"].as_str().unwrap().to_owned())
				.collect::<Vec<_>>()
		};
		let mut rows: Vec<_> = (1..=5).map(|id| app(id, 3)).collect();
		rows.push(music.clone());
		pending.update(&rows).unwrap();
		assert_eq!(
			names(&mut pending, 0),
			[
				"App 1",
				"App 2",
				"App 3",
				"App 4",
				"App 5",
				"App 50",
				"Custom Status"
			]
		);
		// A change to a secondary row alone is published, and unconfirms the shared list.
		pending.observation = Observation::ServerListed;
		rows[1].details = Some("Next map".into());
		pending.update(&rows).unwrap();
		assert_eq!(pending.observation, Observation::Unconfirmed);
		assert!(pending.deadline().is_some());
		// Too many apps, a second listening row, or an app after it never reach the wire.
		let apps: Vec<_> = (1..=6).map(|id| app(id, 3)).collect();
		assert_eq!(pending.update(&apps), Err(Failure::Protocol));
		for invalid in [[music.clone(), music.clone()], [music.clone(), app(1, 3)]] {
			assert_eq!(pending.update(&invalid), Err(Failure::Protocol));
		}
		pending
			.update(&[
				app(1, 1000),
				app(2, 1000),
				app(3, 1000),
				app(4, 1000),
				music,
			])
			.unwrap();
		assert_eq!(
			names(&mut pending, 5),
			["App 1", "App 2", "App 3", "Custom Status"]
		);
	}

	#[test]
	fn combined_custom_activity_keeps_gateway_payload_within_four_kib() {
		let mut pending = Pending::default();
		let mut custom = game("Synthetic");
		custom.details = Some("d".repeat(128));
		custom.state = Some("s".repeat(128));
		custom.assets = Some(Assets {
			large_image: Some("a".repeat(1000)),
			small_image: Some("b".repeat(1000)),
			..Default::default()
		});
		pending.update(&[custom]).unwrap();
		let wire = serde_json::json!({
            "is_playing":true,"device":{"is_private_session":false},"progress_ms":1000,
            "currently_playing_type":"track","item":{"id":"0123456789abcdefghijkl","type":"track","is_local":false,
            "name":"\u{1f680}".repeat(128),"duration_ms":180000,"artists":[{"name":"\u{1f680}".repeat(128)}],
            "album":{"name":"\u{1f680}".repeat(128),"images":[{"url":"https://i.scdn.co/image/ab67616d0000b2730123456789abcdef01234567"}]}}});
		let spotify = discord_protocol::spotify::decode_playback(
			&serde_json::to_vec(&wire).unwrap(),
			Id(1),
			1_800_000_000_000,
		)
		.unwrap();
		pending.update_spotify(&spotify).unwrap();
		let packet = pending.packet(Instant::now()).unwrap();
		assert!(packet.to_text().unwrap().len() <= 4096);
		assert!(packet.to_text().unwrap().contains("Synthetic"));
		assert!(!packet.to_text().unwrap().contains("sync_id"));
		assert!(pending.deadline().is_none());
	}

	#[test]
	fn own_presence_preserves_games_clears_and_restores_after_invisible() {
		let mut pending = Pending::default();
		let now = Instant::now();
		let packet = |frame: Message| -> serde_json::Value {
			serde_json::from_str(frame.to_text().unwrap()).unwrap()
		};
		let mut own = OwnPresence {
			status: PresenceStatus::Idle,
			custom_status: "Taking a break".into(),
			expires_at_ms: None,
			status_expires_at_ms: None,
		};
		pending.update_presence(&own).unwrap();
		pending.update(&[game("osu!")]).unwrap();
		let first = packet(pending.packet(now).unwrap());
		assert_eq!(first["d"]["status"], "idle");
		assert!(first["d"]["since"].as_u64().is_some_and(|since| since > 0));
		assert_eq!(first["d"]["activities"][0]["name"], "osu!");
		assert_eq!(
			first["d"]["activities"][1],
			serde_json::json!({"type":4,"name":"Custom Status","state":"Taking a break"})
		);
		pending.update(&[game("Minecraft")]).unwrap();
		let next = packet(pending.packet(now + Duration::from_secs(5)).unwrap());
		assert_eq!(first["d"]["since"], next["d"]["since"]);
		own.status = PresenceStatus::Invisible;
		pending.update_presence(&own).unwrap();
		assert_eq!(pending.identify_presence()["status"], "invisible");
		assert!(pending.packet(now + Duration::from_secs(9)).is_none());
		let hidden = packet(pending.packet(now + Duration::from_secs(10)).unwrap());
		assert_eq!(hidden["d"]["activities"], serde_json::json!([]));
		assert_eq!(hidden["d"]["since"], serde_json::Value::Null);
		pending.reconnect();
		assert_eq!(pending.identify_presence()["status"], "invisible");
		assert!(pending.packet(now + Duration::from_secs(14)).is_none());
		pending.packet(now + Duration::from_secs(15)).unwrap();
		own.status = PresenceStatus::DoNotDisturb;
		pending.update_presence(&own).unwrap();
		let restored = packet(pending.packet(now + Duration::from_secs(20)).unwrap());
		assert_eq!(restored["d"]["status"], "dnd");
		assert_eq!(restored["d"]["activities"][0]["name"], "Minecraft");
		assert_eq!(restored["d"]["activities"][1]["state"], "Taking a break");
		let invalid = OwnPresence {
			custom_status: "x".repeat(129),
			..own.clone()
		};
		assert_eq!(pending.update_presence(&invalid), Err(Failure::Protocol));
		assert!(pending.deadline().is_none());
		own.custom_status.clear();
		pending.update_presence(&own).unwrap();
		let cleared = packet(pending.packet(now + Duration::from_secs(25)).unwrap());
		assert_eq!(cleared["d"]["activities"].as_array().unwrap().len(), 1);
		assert_eq!(cleared["d"]["activities"][0]["name"], "Minecraft");
		own.custom_status = "Still here".into();
		pending.update_presence(&own).unwrap();
		pending.update(&[]).unwrap();
		let custom_only = packet(pending.packet(now + Duration::from_secs(30)).unwrap());
		assert_eq!(
			custom_only["d"]["activities"],
			serde_json::json!([{"type":4,"name":"Custom Status","state":"Still here"}])
		);
		// System inactivity shows Online as idle without touching the chosen status.
		own.status = PresenceStatus::Online;
		pending.update_presence(&own).unwrap();
		pending.packet(now + Duration::from_secs(35)).unwrap();
		pending.update_afk(true);
		let afk = packet(pending.packet(now + Duration::from_secs(40)).unwrap());
		assert_eq!(afk["d"]["status"], "idle");
		assert_eq!(afk["d"]["afk"], true);
		assert!(afk["d"]["since"].as_u64().is_some_and(|since| since > 0));
		pending.update_afk(true);
		assert!(pending.deadline().is_none());
		pending.update(&[game("osu!")]).unwrap();
		let again = packet(pending.packet(now + Duration::from_secs(45)).unwrap());
		assert_eq!(afk["d"]["since"], again["d"]["since"]);
		pending.update_afk(false);
		let back = packet(pending.packet(now + Duration::from_secs(50)).unwrap());
		assert_eq!(back["d"]["status"], "online");
		assert_eq!(back["d"]["afk"], false);
		own.status = PresenceStatus::DoNotDisturb;
		pending.update_presence(&own).unwrap();
		pending.update_afk(true);
		let dnd = packet(pending.packet(now + Duration::from_secs(55)).unwrap());
		assert_eq!(dnd["d"]["status"], "dnd");
		assert_eq!(dnd["d"]["afk"], true);
	}

	#[test]
	fn server_observations_do_not_confirm_unsent_changed_or_cleared_games() {
		let mut pending = Pending::default();
		let listed = br#"[{"session_id":"all","activities":[{"application_id":"42","type":0}]}]"#;
		pending.update(&[game("osu!")]).unwrap();
		pending.observe(listed, "own");
		assert_eq!(pending.observation, Observation::Unconfirmed);
		pending.packet(Instant::now()).unwrap();
		pending.observe(listed, "own");
		assert_eq!(pending.observation, Observation::ServerListed);
		let mut changed = game("osu!");
		changed.details = Some("Next map".into());
		pending.update(&[changed]).unwrap();
		pending.observe(listed, "own");
		assert_eq!(pending.observation, Observation::Unconfirmed);
		pending.update(&[]).unwrap();
		pending.observe(listed, "own");
		assert_eq!(pending.observation, Observation::Unconfirmed);
	}

	#[test]
	fn unverified_game_is_published_like_discord_and_confirmed_by_name() {
		// A user-added game has no application: Discord's client sends only name, type and start.
		let added = ActivityFields {
			timestamps: Some(Timestamps {
				start: Some(1_700_000_000_000),
				end: None,
			}),
			..Default::default()
		}
		.into_activity(Id(0), "My synthetic game".into())
		.unwrap();
		let mut pending = Pending::default();
		pending
			.update_presence(&OwnPresence {
				custom_status: "Synthetic status".into(),
				..Default::default()
			})
			.unwrap();
		pending.update(&[added]).unwrap();
		let sent: serde_json::Value =
			serde_json::from_str(pending.packet(Instant::now()).unwrap().to_text().unwrap())
				.unwrap();
		assert_eq!(sent["op"], 3);
		assert_eq!(
			sent["d"]["activities"],
			serde_json::json!([
				{"name":"My synthetic game","type":0,"timestamps":{"start":1_700_000_000_000_u64}},
				{"name":"Custom Status","type":4,"state":"Synthetic status"}
			])
		);
		// Discord lists it back without an application id; that still confirms the game.
		pending.observe(
			br#"[{"session_id":"all","activities":[{"name":"My synthetic game","type":0,"created_at":1},{"name":"Custom Status","type":4}]}]"#,
			"own",
		);
		assert_eq!(pending.observation, Observation::ServerListed);
		pending.observe(
			br#"[{"session_id":"own","activities":[{"name":"My synthetic game","type":0}]}]"#,
			"own",
		);
		assert_eq!(pending.observation, Observation::ServerReceived);
	}

	#[test]
	fn activity_coalesces_clears_reconnects_and_bounds_utf8() {
		let mut pending = Pending::default();
		let now = Instant::now();
		let packet = |frame: Message| -> serde_json::Value {
			serde_json::from_str(frame.to_text().unwrap()).unwrap()
		};
		pending.update(&[game("osu!")]).unwrap();
		assert_eq!(
			packet(pending.packet(now).unwrap()),
			serde_json::json!({"op":3,"d":{
				"since":null,"activities":[{"name":"osu!","type":0,"application_id":"42",
					"details":"Ranked match","state":"Round 2","timestamps":{"start":1_700_000_000_000_u64},
					"assets":{"large_image":"123"}}],"status":"online","afk":false
			}})
		);
		assert!(pending.deadline().is_none());
		pending.update(&[game("Intermediate")]).unwrap();
		pending.update(&[]).unwrap();
		assert!(pending.packet(now + Duration::from_millis(4999)).is_none());
		assert_eq!(
			packet(pending.packet(now + Duration::from_secs(5)).unwrap())["d"]["activities"],
			serde_json::json!([])
		);
		assert!(pending.deadline().is_none());
		pending.reconnect();
		assert!(pending.packet(now + Duration::from_secs(9)).is_none());
		assert_eq!(
			packet(pending.packet(now + Duration::from_secs(10)).unwrap())["d"]["activities"],
			serde_json::json!([])
		);
		for name in [
			"x".repeat(129),
			"é".repeat(129),
			"game\n".into(),
			"\0".into(),
			" ".into(),
		] {
			let mut activity = game("Valid");
			activity.name = name;
			assert_eq!(pending.update(&[activity]), Err(Failure::Protocol));
		}
		pending.update(&[game(&"é".repeat(128))]).unwrap();
		assert!(pending.packet(now + Duration::from_secs(14)).is_none());
		assert!(pending.packet(now + Duration::from_secs(15)).is_some());
		assert!(pending.deadline().is_none());
		let mut changed = game(&"é".repeat(128));
		changed.details = Some("Next match".into());
		pending.update(std::slice::from_ref(&changed)).unwrap();
		changed.state = Some("x".repeat(129));
		assert_eq!(pending.update(&[changed]), Err(Failure::Protocol));
		assert_eq!(
			packet(pending.packet(now + Duration::from_secs(20)).unwrap())["d"]["activities"][0]["details"],
			"Next match"
		);
	}
}
