//! Explicit offline fixture; never loads a saved session or changes a real guild.
use client_core::{Command, Envelope, Event, State};
use model::{
	Id,
	server_settings::{Edit, Settings, Trait},
};

fn snapshot(state: &State, guild: Id) -> Settings {
	let server = state
		.guilds
		.iter()
		.find(|server| server.id == guild)
		.expect("fixture guild");
	let channel = text_channel(state, guild);
	Settings {
		guild,
		name: server.name.clone(),
		icon: server.icon.clone(),
		banner_color: Some(0x245ae8),
		traits: vec![
			Trait {
				label: "Games".into(),
				emoji: Some("🎮".into()),
			},
			Trait {
				label: "Community".into(),
				emoji: None,
			},
		],
		description: "A synthetic workspace for friends, games and conversation.".into(),
		online_count: Some(4),
		member_count: Some(9),
		system_channel_id: channel,
		rules_channel_id: channel.filter(|_| !plain()),
		updates_channel_id: channel.filter(|_| !plain()),
		default_message_notifications: 1,
		activity_feed: Some(true),
		verification_level: 1,
		explicit_content_filter: 2,
		features: ["COMMUNITY", model::server_settings::ACTIVITY_ENABLED]
			.into_iter()
			// `--demo-server-plain` shows an ordinary, unboosted server.
			.skip(usize::from(plain()))
			.map(str::to_owned)
			.chain((!plain()).then(|| "GUILD_TAGS".to_owned()))
			.collect(),
		boosts: if plain() { 1 } else { 9 },
		boost_tier: if plain() { 0 } else { 2 },
		progress_bar: !plain(),
		banner: (!plain()).then(|| "cccccccccccccccccccccccccccccccc".into()),
		visibility: Some(model::server_settings::PROFILE_PUBLIC),
		tag: if plain() { "" } else { "SRN" }.into(),
		tag_badge: 2,
		tag_primary: Some(0x5b7cff),
		tag_secondary: Some(0x1c2a8c),
		..Default::default()
	}
}

fn text_channel(state: &State, guild: Id) -> Option<Id> {
	state
		.channels
		.iter()
		.find(|channel| channel.guild == Some(guild) && channel.kind == 0)
		.map(|channel| channel.id)
}

fn plain() -> bool {
	std::env::args().any(|arg| arg == "--demo-server-plain")
}

pub fn execute(state: &State, guild: Id, request: u64, edit: Option<Box<Edit>>) -> Event {
	let mut value = state
		.server_settings
		.snapshot
		.as_ref()
		.filter(|value| value.guild == guild)
		.cloned()
		.unwrap_or_else(|| snapshot(state, guild));
	if let Some(edit) = edit {
		edit.apply(&mut value);
		if matches!(edit.icon, model::Patch::Value(_)) {
			value.icon = Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into());
		}
		for (art, saved) in [
			(&edit.banner, &mut value.banner),
			(&edit.splash, &mut value.splash),
		] {
			if matches!(art, model::Patch::Value(_)) {
				*saved = Some("dddddddddddddddddddddddddddddddd".into());
			}
		}
		for id in [&mut value.rules_channel_id, &mut value.updates_channel_id] {
			if *id == Some(model::server_settings::CREATE_CHANNEL) {
				*id = text_channel(state, guild);
			}
		}
	}
	assert!(value.valid(), "synthetic server settings remain valid");
	Event::ServerSettings(client_core::server_settings::Event {
		guild,
		request,
		result: Ok(Box::new(value)),
		refreshed: None,
	})
}

pub fn execute_admin(
	state: &State,
	guild: Id,
	request: u64,
	action: model::server_admin::Action,
) -> Event {
	use model::server_admin::{
		Action, Emoji, Emojis, Member, Result as Outcome, Sticker, Stickers,
	};
	assert!(
		action.valid(),
		"synthetic admin action must satisfy wire bounds"
	);
	let owner = state.user.as_ref().expect("fixture user");
	let result = match action {
		Action::AuditLog(query) => execute_audit_log(state, guild, query),
		Action::Invites(action) => execute_invites(state, guild, action),
		Action::Integrations(action) => execute_integrations(state, guild, action),
		Action::Roles(action) => execute_roles(state, guild, action),
		Action::Tools(action) => Outcome::Tools(execute_tools(state, guild, action)),
		Action::LoadEmojis
		| Action::CreateEmoji { .. }
		| Action::RenameEmoji { .. }
		| Action::DeleteEmoji { .. } => {
			let mut page = state.server_admin.emojis.clone().unwrap_or_else(|| Emojis {
				items: vec![Emoji {
					emoji: model::CustomEmoji {
						id: Id(9001),
						name: "serein".into(),
						animated: false,
						available: true,
						managed: false,
						roles: Some(Vec::new()),
					},
					uploader: Some(owner.clone()),
				}],
				static_limit: Some(50),
				animated_limit: Some(50),
			});
			match action {
				Action::CreateEmoji { name, image } => {
					let id = Id(page
						.items
						.iter()
						.map(|row| row.emoji.id.0)
						.max()
						.unwrap_or(9000)
						+ 1);
					page.items.push(Emoji {
						emoji: model::CustomEmoji {
							id,
							name,
							animated: image.starts_with("data:image/gif"),
							available: true,
							managed: false,
							roles: Some(Vec::new()),
						},
						uploader: Some(owner.clone()),
					});
				}
				Action::RenameEmoji { id, name } => {
					if let Some(row) = page.items.iter_mut().find(|row| row.emoji.id == id) {
						row.emoji.name = name;
					}
				}
				Action::DeleteEmoji { id } => page.items.retain(|row| row.emoji.id != id),
				_ => {}
			}
			Outcome::Emojis(page)
		}
		Action::LoadStickers
		| Action::CreateSticker { .. }
		| Action::EditSticker { .. }
		| Action::DeleteSticker { .. } => {
			let mut page = state
				.server_admin
				.stickers
				.clone()
				.unwrap_or_else(|| Stickers {
					items: [
						(9101, "Wave", "hello,wave"),
						(9102, "Smile", "smile,happy"),
						(9103, "Celebrate", "party,celebrate"),
					]
					.into_iter()
					.map(|(id, name, tags)| Sticker {
						sticker: model::Sticker {
							id: Id(id),
							name: name.into(),
							description: "Original synthetic sticker artwork".into(),
							tags: tags.into(),
							format_type: 1,
							guild_id: Some(guild),
							pack_id: None,
							available: true,
						},
						uploader: Some(owner.clone()),
					})
					.collect(),
					limit: Some(5),
				});
			match action {
				Action::CreateSticker {
					name,
					description,
					tags,
					..
				} => {
					let id = Id(page
						.items
						.iter()
						.map(|row| row.sticker.id.0)
						.max()
						.unwrap_or(9100)
						+ 1);
					page.items.push(Sticker {
						sticker: model::Sticker {
							id,
							name,
							description,
							tags,
							format_type: 1,
							guild_id: Some(guild),
							pack_id: None,
							available: true,
						},
						uploader: Some(owner.clone()),
					});
				}
				Action::EditSticker {
					id,
					name,
					description,
					tags,
				} => {
					if let Some(row) = page.items.iter_mut().find(|row| row.sticker.id == id) {
						row.sticker.name = name;
						row.sticker.description = description;
						row.sticker.tags = tags;
					}
				}
				Action::DeleteSticker { id } => page.items.retain(|row| row.sticker.id != id),
				_ => {}
			}
			Outcome::Stickers(page)
		}
		Action::LoadMembers(query) => Outcome::Members(members(state, guild, &query)),
		Action::SetRole { user, .. }
		| Action::SetNickname { user, .. }
		| Action::Timeout { user, .. } => {
			// Context menus act on live member rows without the settings member page.
			let mut member = state
				.server_admin
				.members
				.as_ref()
				.and_then(|page| page.items.iter().find(|row| row.user.id == user))
				.cloned()
				.or_else(|| {
					state
						.members
						.as_ref()?
						.slots
						.iter()
						.flatten()
						.find_map(|slot| match slot {
							model::MemberSlot::Person(row) if row.user.id == user => Some(Member {
								user: row.user.clone(),
								nick: row.nick.clone(),
								roles: row.roles.clone(),
								joined_at: None,
								join_source: None,
								invite_code: None,
								flags: None,
								unusual_dm_until: None,
								timeout_until: None,
							}),
							_ => None,
						})
				})
				.expect("fixture target member");
			match action {
				Action::SetRole { role, assigned, .. } => {
					member.roles.retain(|id| *id != role);
					if assigned {
						member.roles.push(role);
					}
				}
				Action::SetNickname { nick, .. } => {
					member.nick = (!nick.is_empty()).then_some(nick)
				}
				Action::Timeout { seconds, .. } => {
					member.timeout_until =
						seconds.map(|seconds| 1_789_200_000_000 + i128::from(seconds) * 1000)
				}
				_ => {}
			}
			Outcome::Member(member)
		}
		Action::Voice { user, .. } => Outcome::VoiceUpdated(user),
		Action::Kick { user } | Action::Ban { user, .. } => Outcome::Kicked(user),
		Action::BanMany { users, .. } => Outcome::Banned { users, failed: 0 },
		Action::Prune { execute, .. } => Outcome::Pruned(Some(if execute { 0 } else { 12 })),
		Action::ShowMembers { enabled } => Outcome::ChannelList(enabled),
	};
	assert!(
		result.valid(),
		"synthetic administration response must stay bounded"
	);
	Event::ServerAdmin(client_core::server_admin::Event {
		guild,
		request,
		result: Ok(result),
	})
}

/// 214 synthetic members, searched, filtered, sorted and cut into chunks like Discord does.
fn members(
	state: &State,
	guild: Id,
	query: &model::server_admin::Query,
) -> model::server_admin::Members {
	use model::server_admin::{Cursor, Member, Members, PAGE_SIZE, Role, Signal};
	const NAMES: [&str; 12] = [
		"Avery", "Mika", "Rowan", "Sam", "Taylor", "Morgan", "Alex", "Jamie", "Noor", "Kai",
		"Robin", "Ezra",
	];
	const WORDS: [&str; 9] = [
		"", "moss", "pixel", "tide", "ember", "quartz", "drift", "lumen", "fern",
	];
	const DAY: i128 = 86_400_000;
	let owner = state.user.clone().expect("fixture user");
	// Whole hours, so the same members come back for every page.
	let now = i128::from(time::OffsetDateTime::now_utc().unix_timestamp() / 3600) * 3_600_000;
	let created = |id: Id| i128::from(id.0 >> 22) + 1_420_070_400_000;
	let roles: Vec<_> = role_catalog(state, guild)
		.items
		.iter()
		.map(|role| Role {
			role: role.permission_role(),
			managed: role.managed,
		})
		.collect();
	let cached = state.server_admin.members.as_ref();
	let mut items: Vec<_> = (0..214usize)
		.map(|index| {
			let (first, word) = (NAMES[index % 12], WORDS[index / 12 % 9]);
			let joined = now - (index * index) as i128 * DAY / 40 - 1_860_000 * (index as i128 + 1);
			let age = ((index * 137) % 2900 + 3) as i128 * DAY;
			let mut user = owner.clone();
			user.id = Id((((joined - age - 1_420_070_400_000) as u64) << 22) | index as u64);
			user.name = [first, word].join(" ").trim().to_owned();
			user.username = Some(format!("{}{word}{index}", first.to_lowercase()).into());
			user.avatar = None;
			user.primary_guild = (index % 7 == 1).then(|| {
				Box::new(model::ClanTag {
					guild,
					tag: "MOSS".into(),
					badge: None,
				})
			});
			let held = match index {
				3 => vec![9500, 9502, 9503, 9504],
				_ if index % 5 == 0 => vec![9502, 9503],
				_ if index % 5 == 4 => Vec::new(),
				_ => vec![9502 + (index % 3) as u64],
			};
			let row = Member {
				user,
				nick: (index % 11 == 2).then(|| format!("{first} (she/they)")),
				roles: held.into_iter().map(Id).collect(),
				joined_at: Some(joined),
				join_source: Some([5, 5, 6, 3, 5, 1][index % 6]),
				invite_code: (index % 6 < 2 || index % 6 == 4)
					.then(|| ["fern", "Xk29bQzp", "launch-week"][index % 3].into()),
				flags: Some(if index % 23 == 9 { 1 << 7 } else { 0 }),
				unusual_dm_until: (index % 17 == 6).then_some(now + DAY),
				timeout_until: (index % 29 == 4).then_some(now + DAY),
			};
			cached
				.and_then(|page| page.items.iter().find(|old| old.user.id == row.user.id))
				.cloned()
				.unwrap_or(row)
		})
		.collect();
	let search = query.search.to_lowercase();
	let within = |seconds: Option<u32>, at: i128| {
		seconds.is_none_or(|seconds| now - at < i128::from(seconds) * 1000)
	};
	items.retain(|row| {
		let named = |name: &str| name.to_lowercase().contains(&search);
		(named(&row.user.name)
			|| row.user.username.as_deref().is_some_and(named)
			|| row.nick.as_deref().is_some_and(named)
			|| row.user.id.to_string() == search)
			&& within(query.joined_within, row.joined_at.unwrap_or(0))
			&& within(query.created_within, created(row.user.id))
			&& query
				.source
				.is_none_or(|source| row.join_source == Some(source))
			&& query.roles.iter().all(|role| row.roles.contains(role))
			&& query.signal.is_none_or(|signal| match signal {
				Signal::Timeout => row.timeout_until.is_some(),
				Signal::UnusualDms => row.unusual_dm_until.is_some(),
				Signal::QuarantinedName => row.flags != Some(0),
				Signal::UnusualAccount => false,
			})
	});
	match query.sort {
		2 => items.sort_by_key(|row| row.joined_at),
		3 => items.sort_by_key(|row| std::cmp::Reverse(row.user.id)),
		4 => items.sort_by_key(|row| row.user.id),
		_ => items.sort_by_key(|row| std::cmp::Reverse(row.joined_at)),
	}
	let total = items.len() as u64;
	if let Some(after) = query.after {
		let start = items.iter().position(|row| row.user.id == after.user);
		items.drain(..start.map_or(0, |at| at + 1));
	}
	let more = items.len() > PAGE_SIZE;
	items.truncate(PAGE_SIZE);
	Members {
		total,
		next: items.last().filter(|_| more).map(|row| Cursor {
			user: row.user.id,
			joined_at: row.joined_at.unwrap_or(0) as i64,
		}),
		items,
		roles,
		features: Vec::new(),
		show_in_channel_list: Some(true),
	}
}

fn role_catalog(state: &State, guild: Id) -> model::server_roles::Catalog {
	use model::server_roles::{Catalog, Colors, Role};
	state.server_admin.roles.clone().unwrap_or_else(|| {
		let mut items = vec![Role {
			id: guild,
			name: "@everyone".into(),
			permissions: model::permissions::VIEW_CHANNEL,
			member_count: Some(8),
			..Default::default()
		}];
		for (index, (name, color, count, managed)) in [
			("Founder", 0xa93226, 2, false),
			("Game For Dev Shooting Blaster 2D", 0x34495e, 0, false),
			("Members", 0x1abc9c, 4, false),
			("Marketing", 0xf1c40f, 1, false),
			("Support", 0x99aab5, 0, false),
			("Bots", 0x99aab5, 2, true),
			("Tickety", 0x99aab5, 1, true),
			("carl-bot", 0x99aab5, 1, true),
		]
		.into_iter()
		.enumerate()
		{
			items.push(Role {
				id: Id(9500 + index as u64),
				name: name.into(),
				colors: Colors {
					primary: color,
					..Default::default()
				},
				permissions: model::permissions::VIEW_CHANNEL,
				position: 8 - index as i32,
				member_count: Some(count),
				managed,
				..Default::default()
			});
		}
		items.sort_by(|a, b| b.position.cmp(&a.position).then_with(|| a.id.cmp(&b.id)));
		Catalog {
			guild,
			items,
			features: vec!["ROLE_ICONS".into(), "ENHANCED_ROLE_COLORS".into()],
		}
	})
}

fn execute_roles(
	state: &State,
	guild: Id,
	action: model::server_roles::Action,
) -> model::server_admin::Result {
	use model::server_roles::{Action, Result as Outcome, Role};
	let mut catalog = role_catalog(state, guild);
	let mut selected = None;
	match action {
		Action::Load => {}
		Action::Create(edit) => {
			let id = Id(catalog
				.items
				.iter()
				.map(|role| role.id.0)
				.max()
				.unwrap_or(9500)
				+ 1);
			let mut role = Role {
				id,
				position: 1,
				member_count: Some(0),
				..Default::default()
			};
			edit.apply(&mut role);
			for existing in &mut catalog.items {
				if existing.position >= 1 {
					existing.position += 1;
				}
			}
			catalog.items.push(role);
			selected = Some(id);
		}
		Action::Edit { id, edit } => {
			if let Some(role) = catalog.items.iter_mut().find(|role| role.id == id) {
				edit.apply(role);
				if matches!(edit.icon, model::Patch::Value(_)) {
					role.icon = Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into());
				}
			}
			selected = Some(id);
		}
		Action::Delete(id) => catalog.items.retain(|role| role.id != id),
		Action::Move { id, position } => {
			for (id, position) in catalog.moved(id, position).unwrap_or_default() {
				if let Some(role) = catalog.items.iter_mut().find(|role| role.id == id) {
					role.position = position;
				}
			}
		}
		Action::Members { role, mut query } => {
			query.roles.extend(role);
			let event = execute_admin(
				state,
				guild,
				0,
				model::server_admin::Action::LoadMembers(query),
			);
			let Event::ServerAdmin(client_core::server_admin::Event {
				result: Ok(model::server_admin::Result::Members(mut page)),
				..
			}) = event
			else {
				unreachable!()
			};
			page.roles = catalog
				.items
				.iter()
				.map(|role| model::server_admin::Role {
					role: role.permission_role(),
					managed: role.managed,
				})
				.collect();
			return model::server_admin::Result::Roles(Outcome::Members { role, page });
		}
	}
	catalog
		.items
		.sort_by(|a, b| b.position.cmp(&a.position).then_with(|| a.id.cmp(&b.id)));
	model::server_admin::Result::Roles(Outcome::Catalog { catalog, selected })
}

/// Synthetic bans, AutoMod rules, sounds, template, widget, access and invite link.
fn execute_tools(
	state: &State,
	guild: Id,
	action: model::server_tools::Action,
) -> model::server_tools::Result {
	use model::server_tools::{
		Access, Action, Ban, Bans, Result as Outcome, Rule, Sound, Template, Vanity, Widget,
		trigger,
	};
	let loaded = &state.server_admin.tools;
	let owner = state.user.clone().expect("fixture user");
	let person = |id: u64, name: &str| {
		let mut user = owner.clone();
		user.id = Id(id);
		user.name = name.into();
		user.avatar = None;
		user
	};
	let channel = text_channel(state, guild);
	let rules = || {
		loaded.rules.clone().unwrap_or_else(|| {
			let mut words = Rule::new(trigger::KEYWORD, "Giveaway scams".into());
			words.id = Some(Id(9701));
			words.keywords = vec!["free nitro*".into(), "steam gift".into()];
			words.alert = channel;
			words.timeout = Some(3600);
			let mut spam = Rule::new(trigger::SPAM, "Block suspected spam".into());
			spam.id = Some(Id(9702));
			vec![words, spam]
		})
	};
	let sounds = || {
		loaded.sounds.clone().unwrap_or_else(|| {
			[
				("airhorn", "📣", 1.0),
				("rimshot", "🥁", 0.8),
				("quack", "🦆", 0.5),
			]
			.into_iter()
			.zip(9801..)
			.map(|((name, emoji, volume), id)| Sound {
				id: Id(id),
				name: name.into(),
				volume,
				emoji: Some(emoji.into()),
				emoji_id: None,
				available: true,
				uploader: Some(owner.clone()),
			})
			.collect()
		})
	};
	match action {
		Action::LoadBans { query, after } => {
			let items = [
				(9601, "crypto_deals_daily", Some("Spam in every channel")),
				(9602, "old_troll", None),
				(9603, "raid.leader", Some("Organized a raid")),
			]
			.into_iter()
			.filter(|(id, name, _)| name.contains(&query) || id.to_string() == query)
			.map(|(id, name, reason)| Ban {
				user: person(id, name),
				reason: reason.map(str::to_owned),
			})
			.collect();
			Outcome::Bans {
				page: Bans {
					items,
					query,
					more: false,
				},
				append: after.is_some(),
			}
		}
		Action::Unban(user) => Outcome::Unbanned(user),
		Action::LoadRules => Outcome::Rules(rules()),
		Action::SaveRule(rule) => {
			let mut rules = rules();
			let mut rule = *rule;
			let next = rules.iter().filter_map(|rule| rule.id).max();
			let id = *rule.id.get_or_insert(Id(next.map_or(9700, |id| id.0) + 1));
			rules.retain(|known| known.id != Some(id));
			rules.push(rule);
			Outcome::Rules(rules)
		}
		Action::EnableRule { id, enabled } => {
			let mut rules = rules();
			for rule in rules.iter_mut().filter(|rule| rule.id == Some(id)) {
				rule.enabled = enabled;
			}
			Outcome::Rules(rules)
		}
		Action::DeleteRule(id) => {
			let mut rules = rules();
			rules.retain(|rule| rule.id != Some(id));
			Outcome::Rules(rules)
		}
		Action::LoadSounds => Outcome::Sounds(sounds()),
		Action::CreateSound {
			name,
			volume,
			emoji,
			..
		} => {
			let mut sounds = sounds();
			let id = sounds.iter().map(|sound| sound.id.0).max().unwrap_or(9800) + 1;
			sounds.push(Sound {
				id: Id(id),
				name,
				volume,
				emoji,
				emoji_id: None,
				available: true,
				uploader: Some(owner.clone()),
			});
			Outcome::Sounds(sounds)
		}
		Action::EditSound {
			id,
			name,
			volume,
			emoji,
			emoji_id,
		} => {
			let mut sounds = sounds();
			if let Some(sound) = sounds.iter_mut().find(|sound| sound.id == id) {
				sound.name = name;
				sound.volume = volume;
				sound.emoji = emoji;
				sound.emoji_id = emoji_id;
			}
			Outcome::Sounds(sounds)
		}
		Action::DeleteSound(id) => {
			let mut sounds = sounds();
			sounds.retain(|sound| sound.id != id);
			Outcome::Sounds(sounds)
		}
		Action::LoadTemplate => Outcome::Template(loaded.template.clone().unwrap_or_else(|| {
			(!plain()).then(|| Template {
				code: "demoTemplate42".into(),
				name: "Friends and games".into(),
				description: "Voice rooms, a help desk and a place for screenshots.".into(),
				uses: 3,
				dirty: true,
			})
		})),
		Action::CreateTemplate { name, description } => Outcome::Template(Some(Template {
			code: "demoTemplate42".into(),
			name,
			description,
			uses: 0,
			dirty: false,
		})),
		Action::EditTemplate {
			code,
			name,
			description,
		} => Outcome::Template(Some(Template {
			code,
			name,
			description,
			uses: 3,
			dirty: false,
		})),
		Action::SyncTemplate(_) => {
			let mut template = loaded.template.clone().flatten();
			if let Some(template) = &mut template {
				template.dirty = false;
			}
			Outcome::Template(template)
		}
		Action::DeleteTemplate(_) => Outcome::Template(None),
		Action::LoadWidget => Outcome::Widget(loaded.widget.unwrap_or_default()),
		Action::SetWidget(widget) => Outcome::Widget(Widget { ..widget }),
		Action::LoadAccess => Outcome::Access(loaded.access.clone().unwrap_or_else(|| Access {
			rules_required: true,
			rules: vec!["Be kind to each other.".into()],
			..Access::default()
		})),
		Action::SetAccess(access) => Outcome::Access(access),
		Action::LoadVanity => Outcome::Vanity(Some(Vanity::default())),
		Action::SetVanity(code) => Outcome::Vanity(Some(Vanity {
			code: Some(code),
			uses: 0,
		})),
		Action::SetModeratorMfa(required) => Outcome::ModeratorMfa(required),
	}
}

fn invite_snapshot(state: &State, guild: Id) -> model::server_invites::Snapshot {
	use model::server_invites::{Invite, Snapshot};
	if let Some(snapshot) = &state.server_admin.invites {
		return snapshot.clone();
	}
	let now = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.unwrap_or_default()
		.as_nanos() as i128;
	let channel = state.invite_channel(guild);
	Snapshot {
		guild,
		features: vec!["COMMUNITY".into()],
		items: [
			"Avery", "Mika", "Rowan", "Sam", "Taylor", "Morgan", "Alex", "Jamie",
		]
		.into_iter()
		.enumerate()
		.map(|(index, name)| {
			let mut user = state.user.clone().expect("fixture owner");
			user.id = Id(9800 + index as u64);
			user.name = name.into();
			user.avatar = None;
			Invite {
				code: format!("demo-link-{}", index + 1),
				inviter: Some(user),
				channel,
				channel_name: Some(
					[
						"general",
						"game-night",
						"announcements",
						"a-long-channel-name-for-the-community",
					][index % 4]
						.into(),
				),
				uses: Some(if index == 2 { 6 } else { 0 }),
				max_uses: Some(0),
				max_age: Some(if index == 5 { 0 } else { 30 * 86400 }),
				created_at: Some(now - 3600 * 1_000_000_000),
				expires_at: (index != 5).then_some(
					now + (if index == 6 {
						435
					} else {
						2_505_600 - index as i128 * 85123
					}) * 1_000_000_000,
				),
				temporary: Some(false),
				roles: None,
			}
		})
		.collect(),
	}
}

fn execute_invites(
	state: &State,
	guild: Id,
	action: model::server_invites::Action,
) -> model::server_admin::Result {
	use model::server_invites::Action;
	let mut snapshot = invite_snapshot(state, guild);
	match action {
		Action::Load => {}
		Action::Revoke { code } => snapshot.items.retain(|invite| invite.code != code),
		Action::SetPaused { paused } => {
			snapshot
				.features
				.retain(|feature| feature != "INVITES_DISABLED");
			if paused {
				snapshot.features.push("INVITES_DISABLED".into());
			}
		}
	}
	model::server_admin::Result::Invites(snapshot)
}

/// Same offline invite creation for the desktop demo and framebuffer harness.
pub fn execute_action(
	state: &mut State,
	action: client_core::server_actions::Action,
	request: u64,
) -> Event {
	use client_core::server_actions::Action;
	let result = match action {
		Action::CreateInvite {
			guild,
			channel,
			options,
		} => {
			let code = format!("synthetic-{request}");
			if state.server_admin.guild == Some(guild) {
				let mut snapshot = invite_snapshot(state, guild);
				let now = std::time::SystemTime::now()
					.duration_since(std::time::UNIX_EPOCH)
					.unwrap_or_default()
					.as_nanos() as i128;
				snapshot.items.push(model::server_invites::Invite {
					code: code.clone(),
					inviter: state.user.clone(),
					channel: Some(channel),
					channel_name: state.channel(channel).map(|channel| channel.name.clone()),
					uses: Some(0),
					max_uses: Some(u64::from(options.max_uses)),
					max_age: Some(u64::from(options.max_age)),
					created_at: Some(now),
					expires_at: (options.max_age != 0)
						.then_some(now + i128::from(options.max_age) * 1_000_000_000),
					temporary: Some(options.temporary),
					roles: None,
				});
				if !snapshot.valid() {
					return Event::ServerAction(client_core::server_actions::Event::Written {
						action,
						request,
						result: Err(client_core::auth::Failure::Protocol),
					});
				}
				state.server_admin.invites = Some(snapshot);
			}
			Some(code)
		}
		Action::Leave(_) | Action::Delete(_) | Action::Notifications { .. } => None,
	};
	Event::ServerAction(client_core::server_actions::Event::Written {
		action,
		request,
		result: Ok(result),
	})
}

pub fn open(state: &mut State, messaging: &mut ui::MessagingUi) {
	let guild = state.guilds[0].id;
	let user = state.user.as_ref().expect("fixture user").id;
	let mut permissions = test_support::permission_snapshot(state);
	let permission = permissions
		.guilds
		.iter_mut()
		.find(|permission| permission.id == guild)
		.unwrap();
	permission.owner = Some(user);
	// The members and roles pages share these roles, so assigning them works offline too.
	if let Some(roles) = &mut permission.roles {
		roles.extend(
			role_catalog(state, guild)
				.items
				.iter()
				.filter(|role| role.id != guild)
				.map(model::server_roles::Role::permission_role),
		);
	}
	let scenario = std::env::args().find_map(|arg| {
		arg.strip_prefix("--demo-server-permission=")
			.map(str::to_owned)
	});
	if let Some(scenario) = scenario.as_deref() {
		permission.owner = Some(Id(u64::MAX));
		if let Some(roles) = &mut permission.roles {
			roles[0].bits |= match scenario {
				"admin" => model::permissions::ADMINISTRATOR,
				"manager" => model::permissions::MANAGE_GUILD,
				"webhooks" => model::permissions::MANAGE_WEBHOOKS,
				"audit" => model::permissions::VIEW_AUDIT_LOG,
				_ => 0,
			};
		}
		if scenario == "unknown" {
			permission.roles = None;
		}
	}
	state.apply(Envelope {
		generation: state.generation,
		event: Event::Permissions(client_core::permissions::Event::Snapshot(permissions)),
	});
	// `--demo-loading` sends the same loads and leaves them unanswered.
	let loading = crate::demo_loading();
	// The pages of the settings draft need it beside their own data.
	if !loading
		&& let Some(Command::ServerSettings {
			guild,
			request,
			edit,
		}) = state.load_server_settings(guild)
	{
		let event = execute(state, guild, request, edit);
		state.apply(Envelope {
			generation: state.generation,
			event,
		});
	}
	if let Some(page) =
		std::env::args().find_map(|arg| arg.strip_prefix("--demo-server-page=").map(str::to_owned))
	{
		if page == "members" {
			let load = model::server_admin::Action::LoadMembers(Default::default());
			if !loading
				&& let Some(Command::ServerAdmin {
					request, action, ..
				}) = state.request_server_admin(guild, load)
			{
				let event = execute_admin(state, guild, request, *action);
				state.apply(Envelope {
					generation: state.generation,
					event,
				});
			}
			let members = members(state, guild, &Default::default()).items;
			let picked = if std::env::args().any(|arg| arg == "--demo-members-selected") {
				3
			} else {
				0
			};
			messaging.preview_member_selection(
				state,
				guild,
				members.iter().skip(1).take(picked).map(|row| row.user.id),
			);
			return;
		}
		if let Some(Command::ServerAdmin {
			guild,
			request,
			action,
		}) = messaging.preview_server_admin(state, guild, &page)
			&& !loading
		{
			let event = execute_admin(state, guild, request, *action);
			state.apply(Envelope {
				generation: state.generation,
				event,
			});
		}
		return;
	}
	if let Some(Command::ServerSettings {
		guild,
		request,
		edit,
	}) = messaging.preview_server_settings(state, guild)
		&& !loading
	{
		let event = execute(state, guild, request, edit);
		state.apply(Envelope {
			generation: state.generation,
			event,
		});
	}
}

fn execute_integrations(
	state: &State,
	guild: Id,
	action: model::server_integrations::Action,
) -> model::server_admin::Result {
	use model::server_integrations::{Action, Application, Integration, Snapshot, Source, Webhook};
	let channel = state
		.channels
		.iter()
		.find(|channel| channel.guild == Some(guild) && channel.kind == 0)
		.unwrap()
		.id;
	let mut page = state.server_admin.integrations.clone().unwrap_or(Snapshot {
		guild,
		channel: None,
		integrations: None,
		webhooks: None,
	});
	if page.integrations.is_none() {
		page.integrations = Some(
			[
				("Orbit", "Moderation and community tools."),
				("Tickets", "A helping hand for your support team."),
			]
			.into_iter()
			.enumerate()
			.map(|(index, (name, description))| {
				let id = Id(9800 + index as u64);
				let mut bot = state.user.as_ref().unwrap().clone();
				bot.id = id;
				bot.name = name.into();
				bot.avatar = None;
				bot.kind = model::AccountKind::Bot;
				Integration {
					id,
					name: name.into(),
					kind: "discord".into(),
					enabled: true,
					user: state.user.clone(),
					synced_at: None,
					role_id: None,
					application: Some(Application {
						id,
						name: name.into(),
						icon: None,
						description: description.into(),
						bot: Some(bot),
					}),
				}
			})
			.collect(),
		);
	}
	if page.webhooks.is_none() {
		page.webhooks = Some(
			(0..3)
				.map(|index| Webhook {
					id: Id(9900 + index),
					guild,
					channel: Some(channel),
					kind: if index == 2 { 2 } else { 1 },
					name: Some(
						["Build updates", "Support updates", "Community news"][index as usize]
							.into(),
					),
					avatar: None,
					application_id: (index == 1).then_some(Id(9801)),
					user: state.user.clone(),
					source_guild: (index == 2).then(|| Source {
						id: Id(9990),
						name: Some("Serein Community".into()),
					}),
					source_channel: (index == 2).then(|| Source {
						id: Id(9991),
						name: Some("announcements".into()),
					}),
				})
				.collect(),
		);
	}
	match action {
		Action::CopyWebhookUrl {
			webhook, channel, ..
		} => {
			return model::server_admin::Result::WebhookUrl(
				model::server_integrations::WebhookUrl::new(
					guild,
					webhook,
					channel,
					"SYNTHETIC_DEMO_WEBHOOK_TOKEN",
				)
				.expect("valid synthetic URL"),
			);
		}
		Action::Load {
			channel,
			integrations,
			webhooks,
		} => {
			page.channel = channel;
			if !integrations {
				page.integrations = None;
			}
			if !webhooks {
				page.webhooks = None;
			}
		}
		Action::CreateWebhook {
			channel,
			name,
			scope,
		} => {
			page.channel = scope;
			let items = page.webhooks.as_mut().unwrap();
			let id = Id(items.iter().map(|item| item.id.0).max().unwrap_or(9900) + 1);
			items.push(Webhook {
				id,
				guild,
				channel: Some(channel),
				kind: 1,
				name: Some(name),
				avatar: None,
				application_id: None,
				user: state.user.clone(),
				source_guild: None,
				source_channel: None,
			});
			page.integrations = None;
		}
		Action::EditWebhook {
			scope,
			webhook,
			channel,
			name,
		} => {
			page.channel = scope;
			let hook = page
				.webhooks
				.as_mut()
				.unwrap()
				.iter_mut()
				.find(|hook| hook.id == webhook)
				.unwrap();
			hook.channel = Some(channel);
			hook.name = Some(name);
			page.integrations = None;
		}
		Action::DeleteWebhook { webhook, scope } => {
			page.channel = scope;
			page.webhooks
				.as_mut()
				.unwrap()
				.retain(|hook| hook.id != webhook);
			page.integrations = None;
		}
		Action::DeleteIntegration { integration } => {
			page.integrations
				.as_mut()
				.unwrap()
				.retain(|item| item.id != integration);
			page.webhooks = None;
		}
	}
	if let Some(channel) = page.channel
		&& let Some(hooks) = &mut page.webhooks
	{
		hooks.retain(|hook| hook.channel == Some(channel));
	}
	model::server_admin::Result::Integrations(page)
}

fn execute_audit_log(
	state: &State,
	guild: Id,
	query: model::server_audit_log::Query,
) -> model::server_admin::Result {
	use model::{
		Patch,
		server_audit_log::{Change, Entry, PAGE_SIZE, Page},
	};
	let mut moderator = state.user.as_ref().unwrap().clone();
	moderator.id = Id(9801);
	moderator.name = "Morgan".into();
	moderator.avatar = None;
	let mut owner = state.user.as_ref().unwrap().clone();
	owner.name = "Avery".into();
	let users = vec![owner, moderator];
	let channel = state
		.channels
		.iter()
		.find(|channel| channel.guild == Some(guild) && channel.kind == 0)
		.unwrap()
		.id;
	let entries: Vec<_> = (0..75)
		.map(|index| {
			let action_type = [30, 61, 60, 1, 40, 40, 50, 31, 72][index % 9];
			let (key, name) = match action_type {
				30 | 31 => ("name", "Community".to_owned()),
				60 | 61 => ("name", "serein".to_owned()),
				1 => ("name", "Synthetic Workspace".to_owned()),
				40 => ("code", format!("demoInvite{index}")),
				50 => ("name", "Build updates".to_owned()),
				_ => ("count", "1".to_owned()),
			};
			let mut changes = vec![Change {
				key: key.into(),
				old: if matches!(action_type, 1 | 31 | 61) {
					Patch::Value("Previous name".into())
				} else {
					Patch::Absent
				},
				new: Patch::Value(name.clone()),
			}];
			if action_type == 40 {
				changes.extend(
					[
						("channel_id", channel.to_string()),
						("max_uses", "0".into()),
						("max_age", "2592000".into()),
						("temporary", "false".into()),
					]
					.into_iter()
					.map(|(key, value)| Change {
						key: key.into(),
						old: Patch::Absent,
						new: Patch::Value(value),
					}),
				);
			}
			Entry {
				// Fixed synthetic September 12, 2026 timestamps; never real account history.
				id: Id(
					((1_789_243_200_000u64 - index as u64 * 900_000 - 1_420_070_400_000) << 22)
						+ index as u64,
				),
				user_id: Some(users[index % 2].id),
				target_id: Some(if action_type == 40 {
					name
				} else {
					(9700 + index).to_string()
				}),
				action_type,
				reason: (index == 0).then(|| "Organize community permissions (synthetic).".into()),
				changes,
				options: vec![],
			}
		})
		.filter(|entry| {
			query.user.is_none_or(|user| entry.user_id == Some(user))
				&& query
					.action
					.is_none_or(|action| entry.action_type == action)
				&& query.before.is_none_or(|before| entry.id < before)
		})
		.take(PAGE_SIZE)
		.collect();
	let page = Page {
		guild,
		has_more: entries.len() == PAGE_SIZE,
		entries,
		users,
	};
	assert!(page.valid_response());
	model::server_admin::Result::AuditLog(page)
}
