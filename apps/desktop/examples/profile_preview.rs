//! Offline native framebuffer capture; no account, filesystem cache, or network adapters.
use eframe::egui;
#[path = "../src/server_settings_demo.rs"]
mod server_settings_demo;
#[allow(dead_code)] // The shared fixture's CLI check is called by the desktop binary.
#[path = "../src/slash_demo.rs"]
mod slash_demo;
use std::{
	path::PathBuf,
	sync::{
		Arc,
		atomic::{AtomicBool, Ordering},
	},
	thread::JoinHandle,
	time::{Duration, Instant},
};

struct Preview {
	interactive: bool,
	smoke: bool,
	messaging: ui::MessagingUi,
	state: client_core::State,
	server_profiles: std::collections::BTreeMap<model::Id, model::UserProfile>,
	output: PathBuf,
	thumbnail: bool,
	proxy_artwork: bool,
	frames: u8,
	/// Wheel distance and pointer position injected over the first frames, for pages below the fold.
	scroll: Option<(f32, egui::Pos2)>,
	/// Demo-only message hover position and whether Shift is held.
	toolbar_hover: Option<(egui::Pos2, bool)>,
	/// Demo-only primary click injected after the first frames, to open a popup.
	click: Option<egui::Pos2>,
	/// Input frames seen, counted in every mode so `--interactive` still gets the click.
	inputs: u8,
	/// Close settings on the first frame before presenting the conversation.
	close_settings: bool,
	requested: bool,
	screenshot: Option<std::sync::mpsc::Receiver<Arc<egui::ColorImage>>>,
	writer: Option<JoinHandle<Result<(), String>>>,
	saved: Arc<AtomicBool>,
	started: Instant,
}

impl eframe::App for Preview {
	fn persist_egui_memory(&self) -> bool {
		false
	}

	fn raw_input_hook(&mut self, _: &egui::Context, raw_input: &mut egui::RawInput) {
		if self.close_settings && self.inputs == 0 {
			// The Chat settings page shares its route name with the timeline's semantic page.
			// Close it first so this fixture reaches the conversation.
			raw_input.events.push(egui::Event::Key {
				key: egui::Key::Escape,
				physical_key: None,
				pressed: true,
				repeat: false,
				modifiers: egui::Modifiers::NONE,
			});
		}
		if let Some((at, shift)) = self.toolbar_hover {
			raw_input.events.push(egui::Event::PointerMoved(at));
			raw_input
				.events
				.push(egui::Event::ModifiersChanged(if shift {
					egui::Modifiers::SHIFT
				} else {
					egui::Modifiers::NONE
				}));
		}
		if let Some(at) = self.click.filter(|_| (4..=5).contains(&self.inputs)) {
			raw_input.events.push(egui::Event::PointerMoved(at));
			raw_input.events.push(egui::Event::PointerButton {
				pos: at,
				button: egui::PointerButton::Primary,
				pressed: self.inputs == 4,
				modifiers: egui::Modifiers::NONE,
			});
		}
		if let Some((distance, at)) = self.scroll.filter(|_| (1..=3).contains(&self.frames)) {
			raw_input.events.push(egui::Event::PointerMoved(at));
			raw_input.events.push(egui::Event::MouseWheel {
				unit: egui::MouseWheelUnit::Point,
				phase: egui::TouchPhase::Move,
				source: egui::MouseWheelSource::Unknown,
				delta: egui::vec2(0.0, -distance / 3.0),
				modifiers: egui::Modifiers::NONE,
			});
		}
		self.inputs = self.inputs.saturating_add(1);
	}

	fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
		let ctx = ui.ctx().clone();
		ui::design::paint_backdrop(&ctx);
		// Only synthetic fixtures execute these commands; no service adapters exist here.
		for command in self.messaging.show(ui, &mut self.state) {
			let event = match command {
				client_core::Command::ApplicationCommands {
					channel,
					guild,
					request,
				} => client_core::Event::ApplicationCommands {
					channel,
					request,
					result: Ok(slash_demo::catalog(guild)),
				},
				client_core::Command::Interaction(request) => {
					slash_demo::respond(&mut self.state, request);
					continue;
				}
				client_core::Command::BadgeSettings { request, settings } => {
					client_core::Event::BadgeSettings {
						request,
						result: Ok(settings),
					}
				}
				client_core::Command::GuildTagProfile { guild, request } => {
					client_core::Event::GuildTagProfile {
						guild,
						request,
						result: Ok(Box::new(test_support::guild_tag_profile(
							guild,
							self.state.guild(guild),
						))),
					}
				}
				client_core::Command::ServerAdmin {
					guild,
					request,
					action,
				} => server_settings_demo::execute_admin(&self.state, guild, request, *action),
				client_core::Command::ServerSettings {
					guild,
					request,
					edit,
				} => server_settings_demo::execute(&self.state, guild, request, edit),
				client_core::Command::ServerAction { action, request } => {
					server_settings_demo::execute_action(&mut self.state, action, request)
				}
				client_core::Command::EditServerProfile {
					user,
					guild,
					request,
					changes,
				} => client_core::Event::ServerProfileEdited {
					user,
					guild,
					request,
					result: self
						.state
						.user
						.as_ref()
						.filter(|own| own.id == user && self.state.guild(guild).is_some())
						.map(|own| {
							ui::edit_synthetic_server_profile(
								&mut self.server_profiles,
								own,
								guild,
								changes,
							)
						})
						.unwrap_or(Err(client_core::auth::Failure::Protocol)),
				},
				client_core::Command::ChannelAction {
					guild,
					channel,
					request,
					action: client_core::channel_actions::Action::Load,
				} => client_core::Event::ChannelAction(
					client_core::channel_actions::Event::Finished {
						guild,
						channel,
						request,
						result: Ok(client_core::channel_actions::Outcome::Details(
							channel_settings(&self.state, channel),
						)),
					},
				),
				client_core::Command::Stage(stage_cmd) => {
					use client_core::voice::{Event as VoiceEvent, StageCommand};
					let request = stage_cmd.request();
					match stage_cmd {
						StageCommand::SelfVoiceState {
							guild,
							channel,
							suppress,
							request_to_speak,
							..
						} => {
							if let Some(user) = self.state.user.as_ref().map(|u| u.id) {
								let call = self
									.state
									.voice
									.active
									.as_ref()
									.filter(|c| c.channel == channel);
								let existing = self
									.state
									.voice
									.roster
									.iter()
									.find(|e| {
										e.guild == guild
											&& e.channel == channel
											&& e.participant.user == user
									})
									.map(|e| e.participant);
								let cur_suppressed = suppress.unwrap_or_else(|| {
									call.map_or(existing.is_none_or(|p| p.suppressed), |c| {
										c.suppressed
									})
								});
								let cur_rts = request_to_speak.unwrap_or_else(|| {
									call.map_or(existing.is_some_and(|p| p.request_to_speak), |c| {
										c.request_to_speak
									})
								});
								let rts = if suppress.is_some() { false } else { cur_rts };
								let p = existing.unwrap_or(client_core::voice::Participant {
									user,
									muted: false,
									deafened: false,
									server_muted: false,
									server_deafened: false,
									video: false,
									streaming: false,
									suppressed: cur_suppressed,
									request_to_speak: rts,
								});
								self.state.apply_voice(VoiceEvent::State {
									guild: Some(guild),
									member: None,
									server_muted: p.server_muted,
									server_deafened: p.server_deafened,
									request: call.map(|c| c.request),
									channel: Some(channel),
									user,
									session: None,
									negotiation_revision: None,
									muted: p.muted,
									deafened: p.deafened,
									video: p.video && !cur_suppressed && !rts,
									streaming: p.streaming && !cur_suppressed && !rts,
									suppressed: cur_suppressed,
									request_to_speak: rts,
								});
							}
							client_core::Event::Voice(VoiceEvent::StageActionResult {
								request,
								result: Ok(None),
							})
						}
						StageCommand::ModerateSpeaker {
							guild,
							channel,
							user,
							suppress,
							..
						} => {
							if let Some(entry) = self
								.state
								.voice
								.roster
								.iter()
								.find(|e| {
									e.guild == guild
										&& e.channel == channel
										&& e.participant.user == user
								})
								.cloned()
							{
								let p = entry.participant;
								let is_human = entry
									.member
									.as_ref()
									.map(|member| member.user.kind)
									.or_else(|| {
										self.state
											.members
											.as_ref()
											.filter(|list| list.guild == Some(guild))
											.and_then(|list| {
												list.slots
													.iter()
													.flatten()
													.filter_map(|slot| match slot {
														model::MemberSlot::Person(member) => {
															Some(member)
														}
														_ => None,
													})
													.find(|member| member.user.id == user)
													.map(|member| member.user.kind)
											})
									})
									.is_none_or(|kind| kind == model::AccountKind::Human);
								let request_to_speak = !suppress && is_human;
								self.state.apply_voice(VoiceEvent::State {
									guild: Some(guild),
									member: entry.member.map(Box::new),
									server_muted: p.server_muted,
									server_deafened: p.server_deafened,
									request: None,
									channel: Some(channel),
									user,
									session: None,
									negotiation_revision: None,
									muted: p.muted,
									deafened: p.deafened,
									video: p.video && !suppress && !request_to_speak,
									streaming: p.streaming && !suppress && !request_to_speak,
									suppressed: suppress,
									request_to_speak,
								});
							}
							client_core::Event::Voice(VoiceEvent::StageActionResult {
								request,
								result: Ok(None),
							})
						}
						StageCommand::Start {
							guild,
							channel,
							topic,
							..
						}
						| StageCommand::UpdateTopic {
							guild,
							channel,
							topic,
							..
						} => {
							let id = self
								.state
								.voice
								.stage_instance(channel)
								.map_or(model::Id(channel.0.saturating_add(10_000)), |inst| {
									inst.id
								});
							client_core::Event::Voice(VoiceEvent::StageActionResult {
								request,
								result: Ok(Some(model::StageInstance {
									id,
									guild_id: guild,
									channel_id: channel,
									topic,
									privacy_level: model::STAGE_PRIVACY_GUILD_ONLY,
								})),
							})
						}
						StageCommand::End { .. } => {
							client_core::Event::Voice(VoiceEvent::StageActionResult {
								request,
								result: Ok(None),
							})
						}
					}
				}
				_ => continue,
			};
			self.state.apply(client_core::Envelope {
				generation: self.state.generation,
				event,
			});
		}
		if self.proxy_artwork {
			// Only generated artwork is served. There is no network/image-worker adapter in
			// this executable, so a gateway reference rejected by the model stays blank.
			for key in self.messaging.take_avatar_requests() {
				let image = if key == model::ActivityImage::Proxy(PROXY_ART.into()).key() {
					let mut image =
						egui::ColorImage::filled([64, 64], egui::Color32::from_rgb(41, 63, 105));
					for y in 0..64 {
						for x in 0..64 {
							if (x / 8 + y / 8) % 2 == 0 {
								image.pixels_mut()[y * 64 + x] =
									egui::Color32::from_rgb(100, 205, 175);
							}
						}
					}
					Some(image)
				} else if key == "activity-10-20" {
					Some(egui::ColorImage::filled(
						[32, 32],
						egui::Color32::from_rgb(225, 95, 100),
					))
				} else {
					None
				};
				if image.is_some() {
					self.messaging.accept_avatar(&ctx, key, image);
				}
			}
		}
		for request in std::mem::take(&mut self.messaging.extensions.requests) {
			if let ui::ExtensionRequest::PreviewTheme { theme, image } = request {
				ui::design::set_extension_theme(theme.as_deref());
				ui::design::set_background_image(&ctx, image);
				ui::design::apply(&ctx);
			}
		}
		if self.interactive {
			return;
		}
		if self.smoke {
			self.frames += 1;
			if self.frames >= 5 {
				self.saved.store(true, Ordering::Release);
				println!("Offline UI smoke run completed; no screenshot captured.");
				ctx.send_viewport_cmd(egui::ViewportCommand::Close);
			}
			ctx.request_repaint();
			return;
		}
		if self.requested && self.writer.is_none() {
			let screenshot = self
				.screenshot
				.as_ref()
				.and_then(|receiver| receiver.try_recv().ok());
			if let Some(image) = screenshot {
				let output = self.output.clone();
				let thumbnail = self.thumbnail;
				self.writer = Some(std::thread::spawn(move || {
					if image.resolution()[0] > 4096 || image.resolution()[1] > 4096 {
						return Err("Screenshot exceeds the 4096-pixel dimension limit".into());
					}
					let pixels: Vec<u8> = image
						.pixels()
						.iter()
						.flat_map(|pixel| pixel.to_srgba_unmultiplied())
						.collect();
					let image = image::RgbaImage::from_raw(
						image.resolution()[0] as u32,
						image.resolution()[1] as u32,
						pixels,
					)
					.ok_or("Invalid screenshot pixel count")?;
					let image = image::DynamicImage::ImageRgba8(image);
					let image = if thumbnail {
						image.thumbnail(640, 360)
					} else {
						image
					};
					image
						.save_with_format(&output, image::ImageFormat::Png)
						.map_err(|error| error.to_string())
				}));
			}
		}
		if self.writer.as_ref().is_some_and(JoinHandle::is_finished) {
			match self.writer.take().unwrap().join() {
				Ok(Ok(())) => {
					self.saved.store(true, Ordering::Release);
					println!(
						"Saved offline native framebuffer: {}",
						self.output.display()
					);
				}
				Ok(Err(error)) => eprintln!("Screenshot save failed: {error}"),
				Err(_) => eprintln!("Screenshot worker failed"),
			}
			ctx.send_viewport_cmd(egui::ViewportCommand::Close);
			return;
		}
		if self.started.elapsed() > Duration::from_secs(20) {
			eprintln!("Native screenshot callback did not complete within 20 seconds");
			ctx.send_viewport_cmd(egui::ViewportCommand::Close);
			return;
		}
		self.frames = self.frames.saturating_add(1);
		if self.frames >= 5 && self.started.elapsed() >= Duration::from_secs(1) && !self.requested {
			self.requested = true;
			let (send, receive) = std::sync::mpsc::sync_channel(1);
			self.screenshot = Some(receive);
			let wake = ctx.clone();
			ctx.request_screenshot(move |image| {
				let _ = send.try_send(image);
				wake.request_repaint();
			});
		}
		ctx.request_repaint_after(Duration::from_millis(100));
	}
}

/// The desktop binary owns `--demo-loading`. This example includes the same
/// server-settings fixture, which asks the crate root whether loads stay pending.
fn demo_loading() -> bool {
	std::env::args().any(|arg| arg == "--demo-loading" || arg == "--demo-loading=partial")
}

/// Two synthetic roles on the demo conversation. Author 1 has both, so the higher
/// dark red role colors that name. Author 2 has only the pink role.
fn prime_name_colors(state: &mut client_core::State) {
	let guild = model::Id(10);
	let red = model::Id(201);
	let pink = model::Id(202);
	for (id, name, color, position) in [
		(red, "Synthetic operative", 0xBD_202A_u32, 8_i32),
		(pink, "Synthetic personnel", 0xFF_7C7C_u32, 2),
	] {
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::Permissions(client_core::permissions::Event::Role {
				guild,
				role: model::permissions::Role {
					id,
					name: name.into(),
					bits: 0,
					color,
					secondary_color: None,
					tertiary_color: None,
					position,
					hoist: false,
					managed: false,
				},
			}),
		});
	}
	state
		.timeline
		.apply_author_membership(model::Id(1), &[red, pink], None);
	state
		.timeline
		.apply_author_membership(model::Id(2), &[pink], None);
}

/// Gives the voice fixture's participants the synthetic name-color roles; Fern keeps none.
fn prime_voice_roles(state: &mut client_core::State) {
	prime_name_colors(state);
	for (index, roles) in [
		(0, vec![model::Id(201)]),
		(1, vec![model::Id(202)]),
		(3, vec![model::Id(201), model::Id(202)]),
	] {
		if let Some(member) = state.voice.roster[index].member.as_mut() {
			member.roles = roles;
		}
	}
}

fn prime_profile(state: &mut client_core::State) {
	if let Some(client_core::Command::EditProfile { user, request, .. }) = state.load_own_profile()
	{
		let mut profile = ui::synthetic_own_profile(state.user.as_ref().unwrap());
		profile.bio = "✦ quiet corners ✦\nSynthetic preview with a four-pointed star.".into();
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::ProfileEdited {
				user,
				request,
				result: Ok(Box::new(profile)),
			},
		});
	}
}

fn prime_server_profile(state: &mut client_core::State, guild: model::Id) {
	state
		.permissions
		.replace(test_support::permission_snapshot(state))
		.expect("valid synthetic server profile permissions");
	if let Some(client_core::Command::EditServerProfile {
		user,
		guild,
		request,
		..
	}) = state.load_own_server_profile(guild)
	{
		let mut profile = ui::synthetic_own_server_profile(state.user.as_ref().unwrap(), guild);
		if let Some(server) = profile.guild.as_mut() {
			server.nick = Some("Server Alias".into());
			server.pronouns = "they / them".into();
			server.bio = "Customizing how I appear in this server.".into();
		}
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::ServerProfileEdited {
				user,
				guild,
				request,
				result: Ok(Box::new(profile)),
			},
		});
	}
}

/// Role ids for the profile-card fixture, in snowflake order rather than hierarchy.
fn profile_card_role_ids() -> Vec<model::Id> {
	vec![
		model::Id(101),
		model::Id(102),
		model::Id(103),
		model::Id(104),
	]
}

/// Puts four roles in the catalog in an order that is not top-of-hierarchy first.
/// Reversing the stored list yields Member, Moderator, Guest, Owner.
/// `owner` makes you the server owner, so you may assign the member's roles.
fn install_profile_roles(state: &mut client_core::State, owner: bool) {
	let mut permissions = test_support::permission_snapshot(state);
	if let Some(guild) = permissions
		.guilds
		.iter_mut()
		.find(|guild| guild.id == model::Id(10))
	{
		let mut roles = guild.roles.clone().unwrap_or_default();
		roles.truncate(1);
		let role = |id, position, name: &str, color| model::permissions::Role {
			id: model::Id(id),
			name: name.into(),
			bits: 0,
			color,
			secondary_color: None,
			tertiary_color: None,
			position,
			hoist: false,
			managed: false,
		};
		roles.extend([
			role(104, 9, "Owner", 0xE74C3C),
			role(101, 1, "Guest", 0x95A5A6),
			role(103, 6, "Moderator", 0x3498DB),
			role(102, 2, "Member", 0x2ECC71),
		]);
		guild.roles = Some(roles);
		if owner {
			guild.owner = state.user.as_ref().map(|own| own.id);
		}
	}
	state
		.permissions
		.replace(permissions)
		.expect("synthetic profile roles");
}

/// Opaque external artwork reference; only generated pixels are served in this example.
const PROXY_ART: &str = "external/abcdefghijklmnopqrstuvwxyzABCDEFG/%3Falbum%3Dart%2Fcover/https/example.invalid/cover%2Epng";

/// Several synthetic Rich Presence entries for the first friend and the message author.
fn prime_activities(state: &mut client_core::State, proxy_artwork: bool) {
	let activity =
		|kind, name: &str, details: Option<&str>, state: Option<&str>| model::RichActivity {
			kind,
			name: name.into(),
			details: details.map(Into::into),
			state: state.map(Into::into),
			large_text: None,
			image: None,
			small_image: None,
			ends_at: None,
			started_at: Some(1_700_000_000_000),
		};
	let mut activities = vec![
		activity(
			0,
			"Synthetic Quest",
			Some("Exploring the hollow"),
			Some("Chapter 3"),
		),
		activity(2, "Spotify", Some("Quiet Harbor"), Some("The Offline Band")),
		activity(3, "Harbor Stories", None, None),
	];
	if proxy_artwork {
		let wire = serde_json::json!({"user_id":"2","status":"online","activities":[{
			"type":2,"name":"Synthetic music","details":"An encoded album cover",
			"state":"The Offline Band","application_id":"10",
			"assets":{"large_image":format!("mp:{PROXY_ART}"),"small_image":"20"}
		}]});
		let presence =
			discord_protocol::presence::decode(&serde_json::to_vec(&wire).unwrap()).unwrap();
		let model::Patch::Value(projected) = presence.activities else {
			unreachable!()
		};
		activities = projected;
	}
	let author = test_support::message(1, model::Id(20)).author.id;
	state.apply(client_core::Envelope {
		generation: state.generation,
		event: client_core::Event::DirectPresence(
			[model::Id(1001), author]
				.into_iter()
				.map(|user| client_core::presence::Update {
					user,
					avatar: model::Patch::Absent,
					status: model::Patch::Value("online".into()),
					custom_status: model::Patch::Absent,
					activities: model::Patch::Value(activities.clone()),
					clients: model::Patch::Absent,
				})
				.collect(),
		),
	});
}

/// Synthetic saved-media picker for the `--page=media-picker` screenshot. CDN URLs are
/// illustrative; in demo mode the media path paints synthetic artwork for them.
fn media_picker_fixture() -> extensions::MediaPicker {
	let image = |id: &str, file: &str| extensions::MediaPickerItem {
		id: id.into(),
		value: format!("https://cdn.discordapp.com/attachments/10/20/{file}?ex=1"),
		label: file.into(),
		subtitle: "image/png · message 20".into(),
		kind: extensions::MediaPickerKind::Image,
		preview: Some(format!(
			"https://cdn.discordapp.com/attachments/10/20/{file}?ex=1"
		)),
	};
	let plain = |id: &str, file: &str, kind: extensions::MediaPickerKind, subtitle: &str| {
		extensions::MediaPickerItem {
			id: id.into(),
			value: format!("https://cdn.discordapp.com/attachments/10/20/{file}?ex=1"),
			label: file.into(),
			subtitle: subtitle.into(),
			kind,
			preview: None,
		}
	};
	extensions::MediaPicker {
		items: vec![
			image("picker:a:0:0", "shot.png"),
			image("picker:a:0:1", "cat.png"),
			plain(
				"picker:a:0:2",
				"clip.mp4",
				extensions::MediaPickerKind::Video,
				"video/mp4 · message 20",
			),
			image("picker:e:1:0", "embed.png"),
			plain(
				"picker:a:1:1",
				"song.mp3",
				extensions::MediaPickerKind::Audio,
				"audio/mpeg · message 21",
			),
			plain(
				"picker:a:1:2",
				"notes.txt",
				extensions::MediaPickerKind::File,
				"text/plain · message 21",
			),
		],
		send_action: "send-selected".into(),
		copy_action: "copy-selected".into(),
		open_action: Some("open-selected".into()),
		remove_action: Some("remove-selected".into()),
		load_more_action: None,
		next_cursor: None,
		truncated: false,
	}
}

fn prime_extension_chat(state: &mut client_core::State) {
	let channel = state.selected.expect("selected fixture channel");
	let messages = [
		"Welcome to our little corner of the internet.",
		"A place for good conversations and late-night ideas.",
		"**Game night** starts at 8. Everyone is welcome!",
		"I'll bring the playlist. Any requests?",
		"Something with a little more synth, please.",
		"Hey everyone, ready for game night?",
	]
	.into_iter()
	.enumerate()
	.map(|(index, content)| {
		let mut message = test_support::message(600 + index as u64, channel);
		message.content = content.into();
		message.attachments.clear();
		message.embeds.clear();
		message.reactions = Some(vec![]);
		message
	})
	.collect();
	state.timeline.clear();
	state
		.timeline
		.seed_cache(messages)
		.expect("valid synthetic conversation");
}

/// Shared before/after fixture; all channel metadata and server artwork are synthetic.
fn prime_channel_links(state: &mut client_core::State) {
	let channel = state.selected.expect("synthetic channel-link conversation");
	let mut guild = state.guilds[0].clone();
	guild.id = model::Id(11);
	guild.name = "Synthetic elsewhere".into();
	guild.icon = Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into());
	state.guilds.push(guild);
	let mut foreign = state.channel(channel).unwrap().clone();
	foreign.id = model::Id(30);
	foreign.guild = Some(model::Id(11));
	foreign.parent_id = None;
	foreign.name = "other-server-chat".into();
	state.channels.push(foreign);
	let mut long = state.channel(model::Id(27)).unwrap().clone();
	long.id = model::Id(31);
	long.name = "Příliš žluťoučký kůň · 日本語の長い投稿名 · A deliberately long forum post title for narrow windows".into();
	state.channels.push(long);
	let base = state.channel(model::Id(20)).unwrap().clone();
	for (id, kind, name) in [(32, 5, "announcements"), (33, 0, "staff-only")] {
		let mut extra = base.clone();
		extra.id = model::Id(id);
		extra.kind = kind;
		extra.name = name.into();
		state.channels.push(extra);
	}
	state.invalidate_navigation();
	let mut permissions = test_support::permission_snapshot(state);
	// The cached name of a channel the session cannot view must not be displayed.
	if let Some(hidden) = permissions
		.channels
		.iter_mut()
		.find(|channel| channel.id == model::Id(33))
	{
		hidden.overwrites = Some(vec![model::permissions::Overwrite {
			id: model::Id(10),
			kind: 0,
			allow: 0,
			deny: model::permissions::VIEW_CHANNEL,
		}]);
	}
	state
		.permissions
		.replace(permissions)
		.expect("valid synthetic channel-link permissions");
	state.apply(client_core::Envelope {
		generation: state.generation,
		event: client_core::Event::Permissions(client_core::permissions::Event::Role {
			guild: model::Id(10),
			role: model::permissions::Role {
				id: model::Id(101),
				name: "Synthetic colored role".into(),
				bits: 0,
				color: 0x68ada4,
				secondary_color: None,
				tertiary_color: None,
				position: 1,
				hoist: false,
				// An ordinary role the fixture can hand out; only integrations are managed.
				managed: false,
			},
		}),
	});
	let mut message = test_support::message(600, channel);
	message.content = "**Channel and thread references**\n\
Regular channel: <#20>\n\
Regular thread: <#28>\n\
Forum channel: <#26>\n\
Forum post: <#27>\n\n\
**Message links**\n\
Regular channel: https://discord.com/channels/10/20/501\n\
Regular thread: https://discord.com/channels/10/28/501\n\
Forum post: https://discord.com/channels/10/27/501\n\
Another server: https://discord.com/channels/11/30/501\n\n\
**Conversations and channel kinds**\n\
Announcement: https://discord.com/channels/10/32/501\n\
Voice chat: https://discord.com/channels/10/25/501\n\
Direct message: https://discord.com/channels/@me/22/501\n\
Group: https://discord.com/channels/@me/29/501\n\
Hidden channel: https://discord.com/channels/10/33/501\n\
Repeated: https://discord.com/channels/10/20/501 https://discord.com/channels/10/20/501\n\
Channel link: https://discord.com/channels/10/32\n\n\
**Mentions and spoilers**\n\
Mentions: <@8001> <@&101> @everyone\n\
Spoilers: ||a hidden synthetic secret|| and ||x||\n\n\
**Fallbacks and long names**\n\
Unavailable: <#999> https://discord.com/channels/10/998/501\n\
Long post: <#31> https://discord.com/channels/10/31/501\n\
Named link: [Open the original message](https://discord.com/channels/10/20/501)\n\
Literal: `<#28>` · Concealed: ||<#27> https://discord.com/channels/11/30/501||"
		.into();
	// Discord's ping-hiding trick: many empty spoilers, then adjacent mentions.
	message.content.push_str(
		"\n\n**How to Join:**\n1. Make your profile themed\n\
2. Take a screenshot, and post it in https://discord.com/channels/10/20\n\n\
**Please read the full rules & information in https://discord.com/channels/10/21**\n",
	);
	message.content.push_str(
		"\n🚀 **How to claim it**\n1. Download it and create an account\n\
3. Copy your **reward code**\n\
4. Redeem it at **[example.com/account/redeem](https://example.com/account/redeem)**\n\n\
The badge unlocks instantly once redeemed.\n",
	);
	message.content.push_str(
		"\n# 🐰 🥚Easter💎Deals🌞Sale\nDon’t 🐣 miss it, it ends soon 🌞.\n\
- **10% off** all gifts\n- **15% off** all products\n",
	);
	message.content.push_str("\nHidden ping: ");
	message.content.push_str(&"||\u{200b}||".repeat(60));
	message.content.push_str(" @everyone<@&101>");
	message.attachments.clear();
	message.embeds.clear();
	message.reactions = Some(vec![]);
	state.timeline.clear();
	state.older_exhausted = true;
	state
		.timeline
		.seed_cache(vec![message])
		.expect("valid synthetic channel-link message");
}

fn prime_channel_link_replies(state: &mut client_core::State) {
	prime_channel_links(state);
	let channel = state.selected.unwrap();
	let mut messages = Vec::new();
	for (index, target) in ["10/20", "10/27", "11/30", "10/31"].iter().enumerate() {
		let mut original = test_support::message(700 + index as u64 * 2, channel);
		original.content = format!("https://discord.com/channels/{target}/501");
		original.attachments.clear();
		original.embeds.clear();
		original.reactions = Some(vec![]);
		let mut reply = original.clone();
		reply.id = model::Id(original.id.0 + 1);
		reply.reply_to = Some(original.id);
		reply.content = "Synthetic reply to the message link above.".into();
		messages.extend([original, reply]);
	}
	state.timeline.clear();
	state.timeline.seed_cache(messages).unwrap();
}

// Fixture packages are checked-in inputs; execution never calls desktop adapters.
fn extension_fixture(
	id: &str,
) -> Result<
	(
		extensions::Package,
		extensions::Invocation,
		Option<extensions::Output>,
	),
	Box<dyn std::error::Error>,
> {
	let external = std::env::var_os("SEREIN_PREVIEW_PACKAGE")
		.map(std::fs::read)
		.transpose()?;
	let bytes: &[u8] = match id {
		"custom-rpc" => external
			.as_deref()
			.ok_or("Set SEREIN_PREVIEW_PACKAGE to the external plugin package")?,
		"serein-ocean" => {
			include_bytes!("../../../extensions/themes/ocean.serein-extension")
		}
		"message-delete-protector" => include_bytes!(
			"../../../extensions/plugins/packages/message-delete-protector.serein-extension"
		),
		"serein-midnight" => {
			include_bytes!("../../../extensions/themes/midnight.serein-extension")
		}
		"serein-rose" => {
			include_bytes!("../../../extensions/themes/rose.serein-extension")
		}
		"serein-forest" => {
			include_bytes!("../../../extensions/themes/forest.serein-extension")
		}
		"serein-latte" => {
			include_bytes!("../../../extensions/themes/latte.serein-extension")
		}
		"golden-theme" => {
			include_bytes!("../../../extensions/themes/golden.serein-extension")
		}
		"black-theme" => {
			include_bytes!("../../../extensions/themes/katana.serein-extension")
		}
		"obsidian-theme" => {
			include_bytes!("../../../extensions/themes/obsidian.serein-extension")
		}
		"teal-theme" => {
			include_bytes!("../../../extensions/themes/teal.serein-extension")
		}
		_ => return Err("Unknown fixture extension".into()),
	};
	let package = extensions::parse_package(bytes)?;
	let invocation = extensions::Invocation {
		action: if id == "custom-rpc" {
			"preview"
		} else {
			"activate"
		}
		.into(),
		values: if id == "custom-rpc" {
			[
				("application-id", "123456789"),
				("name", "Stargazing"),
				("details", "Exploring the night sky"),
				("state", "In the observatory"),
				("button1-label", "Visit the observatory"),
				("button1-url", "https://example.com/observatory"),
				("party-current", "2"),
				("party-max", "4"),
			]
			.into_iter()
			.map(|(k, v)| (k.into(), v.into()))
			.collect()
		} else {
			Default::default()
		},
		..Default::default()
	};
	let output = if package.theme.is_none() {
		Some(extensions::invoke(&package, &invocation)?)
	} else {
		None
	};
	Ok((package, invocation, output))
}

fn seed_catalog(extensions: &mut ui::ExtensionUi, themes: bool) {
	if themes {
		let packages: [(&[u8], &str); 6] = [
			(
				include_bytes!("../../../extensions/themes/ocean.serein-extension"),
				"",
			),
			(
				include_bytes!("../../../extensions/themes/obsidian.serein-extension"),
				"Obsidian violet surfaces and lavender accents.",
			),
			(
				include_bytes!("../../../extensions/themes/forest.serein-extension"),
				"Calm forest greens and fresh leafy accents.",
			),
			(
				include_bytes!("../../../extensions/themes/latte.serein-extension"),
				"Warm coffee tones and a creamy caramel accent.",
			),
			(
				include_bytes!("../../../extensions/themes/rose.serein-extension"),
				"Soft rose accents.",
			),
			(
				include_bytes!("../../../extensions/themes/midnight.serein-extension"),
				"Deep, quiet surfaces.",
			),
		];
		let mut entries: Vec<_> = packages
			.into_iter()
			.enumerate()
			.map(|(index, (bytes, description))| {
				let package = extensions::parse_package(bytes).expect("valid synthetic theme");
				ui::ExtensionEntry {
					cover_image: None,
					local_theme: index == 0,
					manifest: package.manifest,
					theme_preview: package.theme,
					description: description.into(),
					preview: None,
					reviewed: true,
					sha256: "a".repeat(64),
					download_bytes: bytes.len() as u64,
					enabled: index < 2,
					cleanup_pending: false,
					update_available: false,
					update_manifest: None,
					attachment_marks: Default::default(),
					embed_marks: Default::default(),
				}
			})
			.collect();
		entries[0].manifest.name = "My ocean".into();
		entries[0].manifest.author = "You".into();
		let image =
			image::load_from_memory(include_bytes!("../../../extensions/previews/ocean.png"))
				.expect("valid synthetic cover")
				.to_rgba8();
		entries[0].cover_image = Some(Arc::new(egui::ColorImage::from_rgba_unmultiplied(
			[image.width() as usize, image.height() as usize],
			image.as_raw(),
		)));
		extensions.active_theme = Some(entries[0].manifest.id.clone());
		extensions.set_entries(entries);
		return;
	}
	let catalog = extensions::parse_catalog(include_bytes!("../../../extensions/catalog.json"))
		.expect("valid fixture catalog");
	extensions.set_entries(
		catalog
			.entries
			.into_iter()
			.map(|entry| ui::ExtensionEntry {
				cover_image: None,
				local_theme: false,
				manifest: entry.manifest,
				description: entry.description,
				preview: entry.preview,
				theme_preview: None,
				reviewed: true,
				sha256: entry.sha256,
				download_bytes: entry.download_bytes,
				enabled: false,
				cleanup_pending: false,
				update_available: false,
				update_manifest: None,
				attachment_marks: Default::default(),
				embed_marks: Default::default(),
			})
			.collect(),
	);
	let previews = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../extensions/previews");
	{
		let (id, filename) = ("serein-ocean", "ocean.png");
		let image = image::open(previews.join(filename))
			.expect("valid fixture preview")
			.to_rgba8();
		let size = [image.width() as usize, image.height() as usize];
		extensions.preview_fixture_image(
			id.into(),
			egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw()),
		);
	}
}

/// Synthetic settings for a fixture channel, including a forum's tags and post defaults.
fn channel_settings(
	state: &client_core::State,
	channel: model::Id,
) -> client_core::channel_actions::Edit {
	let source = state.channel(channel).expect("fixture channel");
	let tags = source.tags.as_deref().cloned().unwrap_or_default();
	client_core::channel_actions::Edit {
		name: source.name.clone(),
		topic: "Share one idea per post. Search first, and tag what the idea is about.".into(),
		forum: matches!(source.kind, 15 | 16).then(|| {
			Box::new(client_core::channel_actions::ForumEdit {
				tags: tags.available,
				require_tag: tags.required,
				reaction: tags.reaction,
				layout: tags.layout,
				sort: tags.sort,
				match_all: tags.match_all,
				hide_after: 4320,
				..Default::default()
			})
		}),
		..Default::default()
	}
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
	let args: Vec<_> = std::env::args().skip(1).collect();
	let value = |prefix: &str| args.iter().find_map(|arg| arg.strip_prefix(prefix));
	if !args.iter().any(|arg| arg == "--demo") {
		return Err("Usage: profile_preview --demo [--output=PATH.png | --smoke | --interactive] [--page=stickers|slash-commands|slash-command-search|slash-command-options|stage-channel|profile|markdown|embeds|media-picker|channel-links|channel-link-replies|profile-card|collectibles|member-tags|dm-tags|account|appearance|storage|updates|general|chat|language|notifications|keybinds|extensions|server|server-engagement|server-safety|server-emoji|server-stickers|server-members|server-roles|server-invites|server-integrations|server-audit-log] [--command=help|weather] [--themes] [--extension=ID] [--thumbnail] [--proxy-artwork] [--width=1120] [--height=760] [--scroll=PIXELS] [--toolbar-hover=normal|shift] [--close-settings] [--name-colors] [--voice-roles] [--keybinds-custom] [--keybinds-side] [--light] [--toasts] [--compact] [--transparency=0..100]".into());
	}
	let smoke = args.iter().any(|arg| arg == "--smoke");
	let interactive = args.iter().any(|arg| arg == "--interactive");
	let output = PathBuf::from(
		value("--output=")
			.or((smoke || interactive).then_some(""))
			.ok_or("Missing --output=PATH.png")?,
	);
	let mut page = value("--page=").unwrap_or("profile").to_owned();
	if !matches!(
		page.as_str(),
		"profile"
			| "server-profile"
			| "stickers"
			| "slash-commands"
			| "slash-command-search"
			| "slash-command-options"
			| "profile-card"
			| "guild-tag"
			| "stage-channel"
			| "collectibles"
			| "member-tags"
			| "markdown"
			| "embeds"
			| "media-picker"
			| "channel-links"
			| "channel-link-replies"
			| "dm-tags"
			| "dm-intro"
			| "channel-intro"
			| "post-intro"
			| "account"
			| "appearance"
			| "storage"
			| "updates"
			| "general"
			| "chat"
			| "language"
			| "notifications"
			| "keybinds"
			| "extensions"
			| "server"
			| "server-engagement"
			| "server-stickers"
			| "server-safety"
			| "server-emoji"
			| "server-members"
			| "server-roles"
			| "server-invites"
			| "server-integrations"
			| "server-audit-log"
			| "forum"
			| "forum-post"
			| "forum-gallery"
			| "forum-settings"
			| "friends"
	) {
		return Err("Page must be profile, markdown, embeds, channel-links, channel-link-replies, profile-card, collectibles, member-tags, dm-tags, account, appearance, storage, general, chat, language, notifications, keybinds, extensions, slash-commands, slash-command-search, slash-command-options, stage-channel, server, server-engagement, server-safety, server-emoji, server-stickers, server-members, server-roles, server-invites, server-integrations or server-audit-log".into());
	}
	let slash_command = value("--command=").unwrap_or("help").to_owned();
	if !matches!(slash_command.as_str(), "help" | "weather") {
		return Err("Command fixture must be help or weather".into());
	}
	let width: f32 = value("--width=").unwrap_or("1120").parse()?;
	let height: f32 = value("--height=").unwrap_or("760").parse()?;
	let scroll = value("--scroll=")
		.map(str::parse::<f32>)
		.transpose()?
		.map(|distance| (distance, egui::pos2(width * 0.6, height * 0.5)));
	if !(500.0..=1920.0).contains(&width) || !(520.0..=1200.0).contains(&height) {
		return Err("Viewport must be 500-1920 by 520-1200".into());
	}
	let toolbar_hover = value("--toolbar-hover=")
		.map(|mode| {
			let shift = match mode {
				"normal" => false,
				"shift" => true,
				_ => return Err("Hover mode must be normal or shift"),
			};
			Ok((egui::pos2(width * 0.625, height * 0.525), shift))
		})
		.transpose()?;
	if toolbar_hover.is_some() {
		page = "chat".into();
	}
	let name_colors = args.iter().any(|arg| arg == "--name-colors");
	// --voice-roles shows the offline voice fixture with colored roles on its participants.
	let voice_roles = args.iter().any(|arg| arg == "--voice-roles");
	// --voice-ptt shows the same fixture holding push-to-talk, so the local speaking ring
	// the desktop poll derives renders offline. Synthetic state; no transport or device.
	let voice_ptt = args.iter().any(|arg| arg == "--voice-ptt");
	// `--click=X,Y` presses the primary button there; `--manage-roles` makes you the owner.
	let click = value("--click=")
		.map(|at| {
			let (x, y) = at.split_once(',').ok_or("Click must be X,Y")?;
			Ok::<_, Box<dyn std::error::Error>>(egui::pos2(x.parse()?, y.parse()?))
		})
		.transpose()?;
	let manage_roles = args.iter().any(|arg| arg == "--manage-roles");
	let close_settings = toolbar_hover.is_some()
		|| name_colors
		|| voice_roles
		|| voice_ptt
		|| args.iter().any(|arg| arg == "--close-settings");
	let forum_tags: Vec<_> = value("--tags=")
		.map(|list| {
			list.split(',')
				.filter_map(|id| id.parse().ok())
				.map(model::Id)
				.collect()
		})
		.unwrap_or_default();
	let light = args.iter().any(|arg| arg == "--light");
	let toasts = args.iter().any(|arg| arg == "--toasts");
	let transparency = value("--transparency=").map(str::parse::<u8>).transpose()?;
	if transparency.is_some_and(|amount| amount > 100) {
		return Err("Transparency must be in 0..=100".into());
	}
	let proxy_artwork = args.iter().any(|arg| arg == "--proxy-artwork");
	let activities = proxy_artwork || args.iter().any(|arg| arg == "--activities");
	let friends_tab = value("--tab=").unwrap_or("online").to_owned();
	let theme_editor = value("--theme-editor=").map(str::to_owned);
	let theme_preview = args.iter().any(|arg| arg == "--theme-preview");
	let thumbnail = args.iter().any(|arg| arg == "--thumbnail");
	let extension = value("--extension=").map(str::to_owned);
	let name_style = value("--name-style=").and_then(|id| id.parse::<u32>().ok());
	let name_font = value("--name-font=").and_then(|id| id.parse::<u32>().ok());
	// `--name-style=` and `--name-font=` give the previewed user a synthetic Nitro name style;
	// a font alone uses the solid effect.
	let styled = name_style.is_some() || name_font.is_some();
	let style_name = |user: &mut model::User| {
		if styled {
			user.cosmetics.get_or_insert_default().name_style = Some(model::NameStyle {
				font: name_font.unwrap_or(0),
				effect: model::NameEffect::from_id(name_style.unwrap_or(1)),
				colors: vec![0xff7ab8, 0x7a5cff, 0x34d6ff, 0xffd166],
			});
		}
	};
	let member_presence = value("--presence=").unwrap_or("online").to_owned();
	let card_status = value("--status=").map(str::to_owned);
	let private_profile = args.iter().any(|arg| arg == "--private");
	let fixture = extension.as_deref().map(extension_fixture).transpose()?;
	let saved = Arc::new(AtomicBool::new(false));
	let completed = saved.clone();
	eframe::run_native(
		"Serein · offline profile preview",
		eframe::NativeOptions {
			viewport: egui::ViewportBuilder::default()
				.with_inner_size([width, height])
				.with_decorations(false),
			renderer: eframe::Renderer::Wgpu,
			persist_window: false,
			..Default::default()
		},
		Box::new(move |cc| {
			ui::fonts::install(&cc.egui_ctx);
			let _ = ui::emoji::install(&cc.egui_ctx);
			ui::design::set_window_effects(transparency.is_some(), transparency.unwrap_or(0), 0);
			ui::design::apply(&cc.egui_ctx);
			cc.egui_ctx.set_theme(if light {
				egui::ThemePreference::Light
			} else {
				egui::ThemePreference::Dark
			});
			let mut state = if matches!(
				page.as_str(),
				"slash-commands" | "slash-command-search" | "slash-command-options"
			) {
				slash_demo::preview()
			} else if page == "friends" {
				test_support::friends_demo_state()
			} else {
				test_support::demo_state()
			};
			if toolbar_hover.is_some() || close_settings {
				state = test_support::chat_demo_state();
			}
			if voice_roles || voice_ptt {
				state = test_support::voice_demo_state();
				prime_voice_roles(&mut state);
			}
			if name_colors {
				prime_name_colors(&mut state);
			}
			if activities {
				prime_activities(&mut state, proxy_artwork);
			}
			if page == "embeds" {
				let channel = state.selected.expect("synthetic embed conversation");
				let messages: Vec<model::Message> = (0..3)
					.rev()
					.map(|variant| {
						let mut message = test_support::message(600 + variant, channel);
						let url = format!("https://example.org/synthetic/post/{variant}");
						message.content = if variant == 0 {
							url.clone()
						} else {
							"Synthetic post without its source URL in the message".into()
						};
						message.attachments.clear();
						message.reactions = Some(vec![]);
						message.embeds = vec![model::Embed {
							kind: "rich".into(),
							url: Some(url),
							description: Some(
								match variant {
									0 => {
										"The message already links the source. No extra source action is needed."
									}
									1 => {
										"An untitled card with a footer and a separate author link."
									}
									_ => "An untitled card with no footer or timestamp.",
								}
								.into(),
							),
							author: Some(model::EmbedAuthor {
								name: "Synthetic (@synthetic)".into(),
								url: Some("https://example.org/synthetic/author".into()),
								..Default::default()
							}),
							footer: (variant != 2).then(|| model::EmbedFooter {
								text: "X".into(),
								..Default::default()
							}),
							timestamp: (variant != 2).then(|| "2026-10-12T17:37:03Z".into()),
							..Default::default()
						}];
						message
					})
					.collect();
				// A link that resolves to a hosted clip carries the clip and no poster.
				let mut clip = test_support::message(604, channel);
				clip.content = "https://example.org/synthetic/reel/".into();
				clip.attachments.clear();
				clip.reactions = Some(vec![]);
				clip.embeds = vec![model::Embed {
					kind: "video".into(),
					url: Some(clip.content.clone()),
					video: Some(model::EmbedMedia {
						url: Some("https://example.org/synthetic/reel/clip.mp4".into()),
						width: 640,
						height: 1136,
						..Default::default()
					}),
					..Default::default()
				}];
				state.timeline.clear();
				state
					.timeline
					.seed_cache(messages.into_iter().chain(std::iter::once(clip)).collect())
					.expect("valid synthetic embeds");
			}
			if page == "markdown" {
				let channel = state.selected.expect("synthetic markdown conversation");
				let mut message = test_support::message(600, channel);
				message.content =
					include_str!("../../../crates/ui/tests/fixtures/prune-announcement.txt").into();
				message.attachments.clear();
				message.embeds.clear();
				message.reactions = Some(vec![]);
				state.timeline.clear();
				state
					.timeline
					.seed_cache(vec![message])
					.expect("valid synthetic markdown");
			}
			if page == "channel-links" {
				prime_channel_links(&mut state);
			}
			if page == "channel-link-replies" {
				prime_channel_link_replies(&mut state);
			}
			if page == "profile" {
				if let Some(own) = state.user.as_mut() {
					style_name(own);
				}
				prime_profile(&mut state);
			}
			if page == "server-profile" {
				if let Some(own) = state.user.as_mut() {
					style_name(own);
				}
				prime_profile(&mut state);
				prime_server_profile(&mut state, model::Id(10));
			}
			if page == "member-tags" {
				let mut user = test_support::message(1, model::Id(20)).author;
				style_name(&mut user);
				state.members = Some(model::MemberList {
					channel: model::Id(20),
					guild: Some(model::Id(10)),
					request: 0,
					total: 1,
					lazy: false,
					groups: vec![],
					ranges: vec![],
					freshness: model::Freshness::Fresh,
					start: 0,
					slots: vec![Some(model::MemberSlot::Person(model::Member {
						user,
						nick: None,
						roles: vec![],
						// `--presence=` shows another status glyph (idle, dnd, offline).
						status: Some(member_presence.clone()),
						custom_status: Some("Building a quieter place".into()),
						activities: vec![],
						clients: model::ClientPlatforms {
							mobile: true,
							..Default::default()
						},
					}))],
				});
			} else if page == "dm-tags" {
				let _ = state.select(model::Id(22));
			} else if let Some(channel) = match page.as_str() {
				"dm-intro" => Some(model::Id(22)),
				"channel-intro" => Some(model::Id(21)),
				"post-intro" => Some(model::Id(27)),
				_ => None,
			} {
				// A short synthetic conversation whose whole history fits one page.
				state.gateway_connected = true;
				state.auth = client_core::auth::AuthState::Authenticated;
				if let Some(client_core::Command::History { request, .. }) = state.select(channel) {
					let messages = (0..4u64)
						.rev()
						.map(|n| {
							let mut message =
								test_support::message(1_000_000 + n * 9_000_000_000_000, channel);
							message.content = [
								"Hey!",
								"Synthetic hello",
								"How was the trip?",
								"Great, thanks",
							][n as usize]
								.into();
							message.attachments.clear();
							message.embeds.clear();
							message.reactions = Some(vec![]);
							message
						})
						.collect();
					state.apply(client_core::Envelope {
						generation: state.generation,
						event: client_core::Event::History {
							channel,
							request,
							older: false,
							messages,
						},
					});
				}
			} else if page.starts_with("forum") {
				state.gateway_connected = true;
				state.auth = client_core::auth::AuthState::Authenticated;
				let _ = state.select(model::Id(26));
			} else if page == "stage-channel" {
				use client_core::voice::{Call, Participant, Phase, RosterEntry};
				use model::permissions as p;
				use std::time::{Duration, Instant};

				state.channels.push(model::Channel {
					user_limit: None,
					bitrate: None,
					slowmode: 0,
					id: model::Id(38),
					guild: Some(model::Id(10)),
					parent_id: Some(model::Id(24)),
					position: 3,
					name: "town-hall".into(),
					kind: 13,
					recipients: vec![],
					icon: None,
					member_list_id: None,
					tags: None,
					message_count: None,
					last_message: None,
				});
				state.invalidate_navigation();
				let mut snapshot = test_support::permission_snapshot(&state);
				for guild in &mut snapshot.guilds {
					if let Some(roles) = &mut guild.roles {
						for role in roles {
							role.bits |= p::MUTE_MEMBERS | p::MOVE_MEMBERS | p::STREAM;
						}
					}
				}
				state
					.permissions
					.replace(snapshot)
					.expect("valid synthetic stage permissions");
				state.voice.stage_instances.push(model::StageInstance {
					id: model::Id(500),
					guild_id: model::Id(10),
					channel_id: model::Id(38),
					topic: "Release 0.9 Q&A & Roadmap".into(),
					privacy_level: model::STAGE_PRIVACY_GUILD_ONLY,
				});
				let entry = |id, name: &str, muted, suppressed, request_to_speak| RosterEntry {
					guild: model::Id(10),
					channel: model::Id(38),
					participant: Participant {
						user: model::Id(id),
						muted,
						deafened: false,
						server_muted: false,
						server_deafened: false,
						video: false,
						streaming: false,
						suppressed,
						request_to_speak,
					},
					member: Some(model::Member {
						roles: vec![],
						user: model::User {
							id: model::Id(id),
							name: name.into(),
							avatar: None,
							webhook: false,
							kind: Default::default(),
							discriminator: 0,
							username: None,
							primary_guild: None,
							cosmetics: None,
						},
						nick: None,
						status: None,
						custom_status: None,
						activities: vec![],
						clients: model::ClientPlatforms::default(),
					}),
				};
				state.voice.roster = vec![
					entry(2, "Robin", false, false, false),
					entry(3, "Fern", false, false, false),
					entry(4, "Ash", true, false, false),
					entry(5, "Wren", true, true, true),
					entry(6, "Moss", true, true, true),
					entry(1, "You (synthetic)", true, true, false),
					entry(7, "Lark", true, true, false),
					entry(8, "Cedar", true, true, false),
					entry(9, "Rowan", true, true, false),
					entry(11, "Kestrel", true, true, false),
					entry(12, "Briar", true, true, false),
				];
				state.voice.active = Some(Call {
					channel: model::Id(38),
					guild: Some(model::Id(10)),
					connected_at: Some(Instant::now() - Duration::from_secs(742)),
					channel_started_at: Some(Instant::now() - Duration::from_secs(742)),
					server_muted: false,
					server_deafened: false,
					request: 0,
					phase: Phase::Connected,
					muted: true,
					deafened: false,
					camera: false,
					watching: [None; client_core::voice::MAX_WATCHED_STREAMS],
					participants: state.voice.roster.iter().map(|r| r.participant).collect(),
					error: None,
					reconnecting: None,
					suppressed: true,
					request_to_speak: false,
				});
				let _ = state.select(model::Id(38));
			}
			let mut messaging = ui::MessagingUi::default();
			if styled {
				messaging.cosmetics.name_styles = true;
			}
			if args.iter().any(|arg| arg == "--compact") {
				messaging.apply_reading_preferences(
					&cc.egui_ctx,
					model::ReadingPreferences {
						compact_messages: true,
						..messaging.reading_preferences
					},
				);
			}
			messaging.transparency_blur = transparency.is_some();
			messaging.transparency = transparency.unwrap_or(0);
			messaging.tray_available = platform::tray::supported();
			messaging.startup_available = platform::startup::available();
			messaging.startup_enabled = args.iter().any(|arg| arg == "--startup-enabled");
			messaging.startup_minimized = args.iter().any(|arg| arg == "--startup-minimized");
			if voice_ptt {
				messaging.voice_push_to_talk = true;
				messaging.voice_ptt_active = true;
				// Mirror the desktop poll's push-to-talk presentation so the fixture lights
				// the local ring only while an eligible transmission is open. The derivation
				// itself is verified offline by the desktop voice poll test.
				if let Some(call) = &state.voice.active
					&& matches!(
						call.phase,
						client_core::voice::Phase::Connected | client_core::voice::Phase::Waiting
					)
					&& !call.muted
					&& !call.deafened
					&& !call.server_muted
					&& !call.server_deafened
					&& state.can_speak(call.channel)
					&& let Some(own) = state.user.as_ref()
				{
					messaging.voice_speaking.push(own.id);
				}
			}
			if page == "friends" {
				messaging.preview_friends_tab(&friends_tab);
			} else if page == "forum" {
				messaging.preview_forum(model::Id(26), &forum_tags, None);
			} else if page == "forum-gallery" {
				messaging.preview_forum(model::Id(26), &[], None);
				messaging.preview_forum_layout(model::forum::Layout::Gallery);
			} else if page == "forum-settings" {
				messaging.preview_channel_settings(model::Id(26), state.generation);
			} else if page == "forum-post" {
				messaging.preview_forum(
					model::Id(26),
					&[model::Id(2603)],
					Some("Faster startup on older phones"),
				);
			} else if page == "stage-channel" {
				messaging.voice_speaking.push(model::Id(2));
			} else if matches!(
				page.as_str(),
				"member-tags"
					| "dm-tags"
					| "dm-intro"
					| "channel-intro"
					| "post-intro"
					| "markdown"
					| "channel-links"
					| "channel-link-replies"
					| "embeds"
					| "stage-channel"
			) {
				// State is primed above; the normal offline messaging surface renders the list.
			} else if page == "slash-commands" {
				messaging.preview_slash_commands();
			} else if page == "slash-command-search" {
				// A partial name: the flat "commands matching" list with per-row icons.
				let channel = state.selected.expect("synthetic command conversation");
				state
					.drafts
					.insert(channel, format!("/{}", &slash_command[..2]));
				messaging.preview_slash_commands();
			} else if page == "slash-command-options" {
				let channel = state.selected.expect("synthetic command conversation");
				state.drafts.insert(channel, format!("/{slash_command}"));
				messaging.preview_slash_command_options(&mut state);
			} else if page == "stickers" {
				test_support::seed_stickers(&mut state);
				messaging.preview_sticker_picker();
			} else if page == "collectibles" {
				// Synthetic cosmetics: the UI draws their artwork locally, offline. They are
				// opt-in, so this page turns all four on.
				messaging.cosmetics = model::CosmeticPreferences::SHOWN;
				let mut user = test_support::message(1, model::Id(20)).author;
				style_name(&mut user);
				if let Some(own) = state.user.as_mut() {
					style_name(own);
				}
				let mut offline = test_support::message(2, model::Id(20)).author;
				offline.id = model::Id(3);
				offline.name = "Sky (synthetic)".into();
				offline.cosmetics = user.cosmetics.clone();
				let member = |user: model::User, status: &str| {
					Some(model::MemberSlot::Person(model::Member {
						user,
						nick: None,
						roles: vec![],
						status: Some(status.into()),
						custom_status: None,
						activities: vec![],
						clients: model::ClientPlatforms::default(),
					}))
				};
				state.members = Some(model::MemberList {
					channel: model::Id(20),
					guild: Some(model::Id(10)),
					request: 0,
					total: 3,
					start: 0,
					lazy: false,
					groups: vec![],
					ranges: vec![],
					freshness: model::Freshness::Fresh,
					slots: vec![
						member(user.clone(), "online"),
						member(test_support::message(2, model::Id(20)).author, "online"),
						member(offline, "offline"),
					],
				});
				let own = state.user.clone().expect("synthetic account");
				if args.iter().any(|arg| arg == "--full") {
					messaging.preview_full_profile(user);
				} else if args.iter().any(|arg| arg == "--badge-directory") {
					messaging.preview_badges(
						own,
						Some(model::badges::id::ACCOUNT_AGE),
						egui::Pos2::ZERO,
					);
				} else if args.iter().any(|arg| arg == "--badge-customize") {
					messaging.preview_badges(own, None, egui::pos2(1010.0, 330.0));
				} else if args.iter().any(|arg| arg == "--own") {
					messaging.preview_profile_popout(own);
				} else {
					messaging.preview_profile_popout(user);
				}
			} else if page == "profile-card" || page == "guild-tag" {
				state.demo = false;
				state.gateway_connected = true;
				state.selected = Some(model::Id(20));
				install_profile_roles(&mut state, manage_roles);
				if manage_roles {
					state.auth = client_core::auth::AuthState::Authenticated;
				}
				let mut user = test_support::message(1, model::Id(20)).author;
				style_name(&mut user);
				state.members = Some(model::MemberList {
					channel: model::Id(20),
					guild: Some(model::Id(10)),
					request: 0,
					total: 1,
					start: 0,
					lazy: false,
					groups: vec![],
					ranges: vec![],
					freshness: model::Freshness::Fresh,
					slots: vec![Some(model::MemberSlot::Person(model::Member {
						user: user.clone(),
						nick: None,
						roles: profile_card_role_ids(),
						status: Some("online".into()),
						// `--status=` gives the synthetic member a custom status.
						custom_status: card_status.clone(),
						activities: state
							.presence_for(user.id)
							.filter(|_| proxy_artwork)
							.map_or_else(Vec::new, |presence| presence.activities.clone()),
						clients: model::ClientPlatforms {
							mobile: true,
							..Default::default()
						},
					}))],
				});
				let mut profile = ui::synthetic_own_profile(&user);
				profile.bio = "Synthetic member used to check role order.".into();
				profile.board = None;
				profile.badges.clear();
				profile.connections.clear();
				profile.guild = Some(model::GuildProfile {
					guild: model::Id(10),
					roles: profile_card_role_ids(),
					nick: None,
					avatar: None,
					banner: None,
					bio: String::new(),
					pronouns: String::new(),
					joined_at: Some("2026-01-01T00:00:00Z".into()),
				});
				state.profile = Some(client_core::profile::ProfileView {
					user: user.id,
					guild: Some(model::Id(10)),
					request: 0,
					loading: false,
					error: None,
					data: Some(profile),
				});
				// `--private` serves the card a private profile, as Discord sends a non-friend.
				let guild = Some(model::Id(10));
				if private_profile
					&& let Some(client_core::Command::Profile { request, .. }) =
						state.request_profile(user.id, guild)
				{
					let mut profile = ui::synthetic_own_profile(&user);
					profile.private = true;
					profile.bio.clear();
					profile.badges.clear();
					profile.connections.clear();
					state.apply(client_core::Envelope {
						generation: state.generation,
						event: client_core::Event::Profile {
							user: user.id,
							guild,
							request,
							result: Ok(Box::new(profile)),
						},
					});
					state.clear_profile();
				}
				if page == "guild-tag" {
					let tag = model::ClanTag {
						guild: model::Id(10),
						tag: "SRN".into(),
						badge: Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into()),
					};
					state.auth = client_core::auth::AuthState::Authenticated;
					messaging.preview_guild_tag(
						user,
						tag,
						egui::Rect::from_min_size(egui::pos2(770.0, 315.0), egui::vec2(52.0, 22.0)),
					);
				} else {
					messaging.preview_profile(user);
				}
			} else if let Some((package, invocation, result)) = fixture {
				prime_extension_chat(&mut state);
				if let Some(theme) = package.theme.as_ref() {
					ui::design::set_extension_theme(Some(theme));
					ui::design::apply(&cc.egui_ctx);
				}
				if let Some(output) = result {
					if package.manifest.id == "custom-rpc" {
						messaging.extensions.set_entries(vec![ui::ExtensionEntry {
							description: package.manifest.name.clone(),
							preview: None,
							theme_preview: None,
							cover_image: None,
							local_theme: false,
							manifest: package.manifest.clone(),
							reviewed: true,
							sha256: String::new(),
							download_bytes: 0,
							enabled: true,
							cleanup_pending: false,
							update_available: false,
							update_manifest: None,
							attachment_marks: Default::default(),
							embed_marks: Default::default(),
						}]);
						messaging.extensions.present_output(
							package.manifest.id.clone(),
							invocation,
							ui::ExtensionContext::panel(&state),
							output.clone(),
							&state,
						);
					}
					if output.preserve_deleted_messages {
						let channel = state.selected.unwrap();
						state.apply(client_core::Envelope {
							generation: state.generation,
							event: client_core::Event::Delete {
								channel,
								id: model::Id(601),
							},
						});
					}
				}
			} else if page == "media-picker" {
				let context = ui::ExtensionContext::capture(&state, false);
				messaging.extensions.preview_media_picker(
					media_picker_fixture(),
					&context,
					egui::Rect::from_min_size(
						egui::pos2(width - 320.0, height - 64.0),
						egui::vec2(32.0, 32.0),
					),
				);
			} else if page.starts_with("server") && page != "server-profile" {
				server_settings_demo::open(&mut state, &mut messaging);
				if page == "server-engagement" {
					messaging.preview_server_engagement();
				} else if page == "server-safety" {
					messaging.preview_server_safety();
				} else if page != "server"
					&& let Some(client_core::Command::ServerAdmin {
						guild,
						request,
						action,
					}) = messaging.preview_server_admin(
						&mut state,
						model::Id(10),
						page.trim_start_matches("server-"),
					) {
					let event =
						server_settings_demo::execute_admin(&state, guild, request, *action);
					state.apply(client_core::Envelope {
						generation: state.generation,
						event,
					});
				}
			} else {
				messaging.preview_settings(
					if page == "extensions" && args.iter().any(|arg| arg == "--themes") {
						"themes"
					} else {
						&page
					},
				);
				if page == "keybinds" && args.iter().any(|arg| arg == "--keybinds-custom") {
					// Synthetic rows for the extra-binding card; no saved preference is read.
					messaging.keybinds.custom = vec![
						model::CustomBinding {
							action: model::KeybindAction::PushToTalk,
							chord: model::KeyChord::new("Y", 0),
						},
						model::CustomBinding {
							action: model::KeybindAction::ToggleMute,
							chord: model::KeyChord::new("F8", 0),
						},
					];
				}
				if page == "keybinds" && args.iter().any(|arg| arg == "--keybinds-side") {
					// Synthetic binding; no saved preference is read.
					messaging.keybinds.push_to_talk = model::KeyChord::new("ControlRight", 0);
				}
				if page == "storage" {
					// Synthetic measurements; the demo image worker keeps no disk cache.
					messaging.image_cache_usage = Some([
						model::CacheUsage {
							bytes: 318 * 1024 * 1024,
							files: 1_204,
						},
						model::CacheUsage {
							bytes: 9 * 1024 * 1024 + 300 * 1024,
							files: 642,
						},
					]);
				}
				if page == "chat" {
					// The app applies saved preferences at startup; this fixture skips them.
					messaging.preload_on_hover =
						local_store::AppPreferences::default().preload_on_hover;
				}
				if page == "extensions" {
					seed_catalog(
						&mut messaging.extensions,
						args.iter().any(|arg| arg == "--themes"),
					);
					messaging
						.extensions
						.preview_themes(args.iter().any(|arg| arg == "--themes"));
					if theme_preview {
						prime_extension_chat(&mut state);
						let package = extensions::parse_package(include_bytes!(
							"../../../extensions/themes/katana.serein-extension"
						))?;
						messaging.extensions.receive_theme_edit(
							Box::new(package),
							None,
							None,
							false,
							true,
						);
					}
					if let Some(tab) = &theme_editor {
						let mut package = extensions::parse_package(include_bytes!(
							"../../../extensions/themes/ocean.serein-extension"
						))
						.expect("valid theme fixture");
						package.manifest.name = "My ocean".into();
						package.manifest.author = "You".into();
						messaging.extensions.receive_theme_edit(
							Box::new(package),
							None,
							None,
							true,
							false,
						);
						let bytes = include_bytes!("../../../extensions/previews/ocean.png");
						let pixels = image::load_from_memory(bytes)
							.expect("valid fixture image")
							.to_rgba8();
						messaging.extensions.receive_theme_image(
							bytes.to_vec(),
							Arc::new(egui::ColorImage::from_rgba_unmultiplied(
								[pixels.width() as usize, pixels.height() as usize],
								pixels.as_raw(),
							)),
						);
						messaging.extensions.preview_theme_editor_tab(tab);
					}
				}
			}
			// `--toasts`: a full stack of notices, short to wrapping, over the shown page.
			if toasts {
				for (level, text) in [
					(ui::design::Level::Success, "Note saved"),
					(
						ui::design::Level::Warning,
						"Attachments must total at most 1 GB; account limits may be lower",
					),
					(
						ui::design::Level::Error,
						"Attach up to 10 files per message",
					),
				] {
					messaging.toasts.push(level, text);
				}
			}
			let mut server_profiles = std::collections::BTreeMap::new();
			if let Some(profile) = state.own_server_profile.data.as_ref()
				&& let Some(guild) = profile.guild.as_ref().map(|g| g.guild)
			{
				server_profiles.insert(guild, profile.clone());
			}
			Ok(Box::new(Preview {
				interactive,
				smoke,
				messaging,
				state,
				server_profiles,
				output,
				thumbnail,
				proxy_artwork,
				frames: 0,
				scroll,
				toolbar_hover,
				click,
				inputs: 0,
				close_settings,
				requested: false,
				screenshot: None,
				writer: None,
				saved: completed,
				started: Instant::now(),
			}))
		}),
	)?;
	if !interactive && !saved.load(Ordering::Acquire) {
		return Err("No screenshot saved".into());
	}
	Ok(())
}
