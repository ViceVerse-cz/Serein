//! Private-channel access is a projection of the unsaved overwrites. Never write
//! owner, administrator or role-derived membership back as individual grants.
use super::{PermissionsUi, set_permission};
use crate::{avatars::Avatars, design, dialog, i18n::translate, icons};
use client_core::{Command, State, member_search};
use model::{Channel, Id, Member, User, permissions as p};
use std::collections::{BTreeMap, BTreeSet};

type Target = (u8, Id);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Access {
	Direct,
	Owner,
	Admin,
	ServerRole,
	Via(Id),
}

#[derive(Clone, Copy)]
struct Person<'a> {
	user: &'a User,
	nick: Option<&'a str>,
	roles: &'a [Id],
}

impl Person<'_> {
	fn name(&self) -> &str {
		self.nick
			.filter(|n| !n.is_empty())
			.unwrap_or(&self.user.name)
	}
}

#[derive(Default)]
pub(super) struct Lookup {
	// Only the owner and member overwrites survive changing the search text.
	known: BTreeMap<Id, Member>,
	attempted: BTreeSet<Id>,
	last_nonce: Option<u64>,
	changed: f64,
	open: bool,
	retry: bool,
}

fn lookup_ids(rows: &[p::Overwrite], original: &[p::Overwrite]) -> BTreeSet<Id> {
	let mut needed: BTreeSet<_> = rows.iter().filter(|o| o.kind == 1).map(|o| o.id).collect();
	// Include removed grants for a role refresh. Only unique IDs consume space.
	for o in original {
		if needed.len() >= p::MAX_OVERWRITES {
			break;
		}
		if o.kind == 1 && o.allow & p::VIEW_CHANNEL != 0 {
			needed.insert(o.id);
		}
	}
	needed
}

impl Lookup {
	fn people<'a>(&'a self, state: &'a State, guild: Id) -> BTreeMap<Id, Person<'a>> {
		let mut people = BTreeMap::new();
		for m in self.known.values().chain(state.loaded_guild_members(guild)) {
			people.insert(
				m.user.id,
				Person {
					user: &m.user,
					nick: m.nick.as_deref(),
					roles: &m.roles,
				},
			);
		}
		if let Some(user) = &state.user {
			let roles = state
				.permissions
				.guilds
				.get(&guild)
				.and_then(|g| g.member.as_ref())
				.map(|m| m.roles.as_slice());
			let me = people.entry(user.id).or_insert(Person {
				user,
				nick: None,
				roles: &[],
			});
			if let Some(roles) = roles {
				me.roles = roles;
			}
		}
		people
	}

	fn sync(
		&mut self,
		ctx: &egui::Context,
		state: &mut State,
		channel: &Channel,
		rows: &[p::Overwrite],
		query: &str,
		commands: &mut Vec<Command>,
	) {
		let guild = channel.guild.unwrap();
		let view = &state.channel_actions.member_lookup;
		let request = view
			.request
			.as_ref()
			.filter(|r| r.guild == guild && r.channel == channel.id);
		let original = state
			.channel_details(channel.id)
			.map_or(&[][..], |detail| detail.overwrites.as_slice());
		let mut needed = lookup_ids(rows, original);
		needed.extend(state.permissions.guilds.get(&guild).and_then(|g| g.owner));
		self.known.retain(|id, _| needed.contains(id));
		self.attempted.retain(|id| needed.contains(id));
		if let Some(request) = request.filter(|r| view.finished && self.last_nonce != Some(r.nonce))
		{
			self.last_nonce = Some(request.nonce);
			ctx.request_repaint();
			self.attempted.extend(
				request
					.users
					.iter()
					.copied()
					.filter(|id| needed.contains(id)),
			);
			let mut bytes: usize = self.known.values().map(Member::bytes).sum();
			for m in &view.rows {
				if needed.contains(&m.user.id) && bytes + m.bytes() <= 2 * member_search::MAX_BYTES
				{
					bytes += m.bytes();
					self.known.insert(m.user.id, m.clone());
				}
			}
		}
		if !query.is_empty() {
			if !std::mem::take(&mut self.retry) && request.is_some_and(|r| r.query == query) {
				return;
			}
			let delay = self.changed + 0.35 - ctx.input(|input| input.time);
			if delay > 0.0 {
				ctx.request_repaint_after(std::time::Duration::from_secs_f64(delay));
				return;
			}
			commands.extend(state.lookup_channel_members(channel.id, query, vec![]));
		} else if request.is_none() || view.finished {
			for id in self.people(state, guild).keys() {
				needed.remove(id);
			}
			let ids: Vec<_> = needed
				.difference(&self.attempted)
				.copied()
				.take(member_search::LIMIT)
				.collect();
			if !ids.is_empty() {
				commands.extend(state.lookup_channel_members(channel.id, "", ids));
			}
		}
	}
}

fn access_list(
	state: &State,
	guild: Id,
	rows: &[p::Overwrite],
	people: &BTreeMap<Id, Person<'_>>,
) -> BTreeMap<Target, Access> {
	let mut access = BTreeMap::new();
	let mut denied = BTreeSet::new();
	let mut role_denies = BTreeSet::new();
	for row in rows {
		if row.id != guild && row.allow & p::VIEW_CHANNEL != 0 {
			access.insert((row.kind, row.id), Access::Direct);
		} else if row.deny & p::VIEW_CHANNEL != 0 {
			if row.kind == 1 {
				denied.insert(row.id);
			} else {
				role_denies.insert(row.id);
			}
		}
	}
	for role in state.guild_roles(guild).unwrap_or_default() {
		if role.id == guild {
			continue;
		}
		if role.bits & p::ADMINISTRATOR != 0 {
			access.insert((0, role.id), Access::Admin);
		} else if role.bits & p::VIEW_CHANNEL != 0
			&& !role_denies.contains(&guild)
			&& !role_denies.contains(&role.id)
		{
			// @everyone may lack View Channels at server level without a channel deny.
			access.entry((0, role.id)).or_insert(Access::ServerRole);
		}
	}
	for (&id, person) in people {
		let mut inherited = None;
		let mut denied_by_role = false;
		for &role in person.roles {
			denied_by_role |= role_denies.contains(&role);
			match access.get(&(0, role)) {
				Some(Access::Admin) => {
					access.insert((1, id), Access::Admin);
					break;
				}
				Some(Access::Direct) if !denied.contains(&id) => {
					access.entry((1, id)).or_insert(Access::Via(role));
				}
				Some(Access::ServerRole) => inherited = Some(role),
				_ => {}
			}
		}
		if let Some(role) = inherited
			&& !denied_by_role
			&& !denied.contains(&id)
		{
			access.entry((1, id)).or_insert(Access::Via(role));
		}
	}
	if let Some(owner) = state.permissions.guilds.get(&guild).and_then(|g| g.owner) {
		access.insert((1, owner), Access::Owner);
	}
	access
}

fn direct_grant(rows: &[p::Overwrite], key: Target) -> Option<usize> {
	rows.iter()
		.position(|o| (o.kind, o.id) == key && o.allow & p::VIEW_CHANNEL != 0)
}

fn remove_grant(rows: &mut Vec<p::Overwrite>, key: Target) {
	if let Some(i) = direct_grant(rows, key) {
		rows[i].allow &= !p::VIEW_CHANNEL;
		if rows[i].allow | rows[i].deny == 0 {
			rows.remove(i);
		}
	}
}

impl PermissionsUi {
	pub(super) fn sync_lookup(
		&mut self,
		ui: &egui::Ui,
		state: &mut State,
		channel: &Channel,
		rows: &[p::Overwrite],
		commands: &mut Vec<Command>,
	) {
		if !std::mem::take(&mut self.lookup.open) {
			self.search.clear();
			self.member_id.clear();
		}
		if !state.can_lookup_channel_members(channel.id) {
			self.lookup = Lookup::default();
		} else if ui.is_enabled() {
			self.lookup
				.sync(ui.ctx(), state, channel, rows, self.search.trim(), commands);
		}
	}

	pub(super) fn target_name(&self, state: &State, guild: Id, key: Target) -> String {
		if key == (0, guild) {
			return "@everyone".into();
		}
		let kind = if key.0 == 0 {
			if let Some(role) = state
				.guild_roles(guild)
				.unwrap_or_default()
				.iter()
				.find(|r| r.id == key.1)
			{
				return role.name.clone();
			}
			"channel-permissions-role-fallback"
		} else {
			if let Some(m) = state
				.loaded_guild_members(guild)
				.find(|m| m.user.id == key.1)
				.or_else(|| self.lookup.known.get(&key.1))
			{
				return m.nick.as_ref().unwrap_or(&m.user.name).clone();
			}
			if let Some(user) = state.user.as_ref().filter(|u| u.id == key.1) {
				return user.name.clone();
			}
			"channel-permissions-member-fallback"
		};
		crate::i18n::translate_args(kind, &[("id", &key.1.to_string())])
	}

	pub(super) fn access(
		&mut self,
		ui: &mut egui::Ui,
		state: &State,
		channel: &Channel,
		rows: &mut Vec<p::Overwrite>,
		avatars: &mut Avatars,
		editable: bool,
	) {
		let guild = channel.guild.unwrap();
		let colors = design::palette(ui);
		design::card_divider(ui);
		let heading = if channel.kind == 4 {
			"channel-access-category"
		} else {
			"channel-access-title"
		};
		let button = |ui: &mut egui::Ui| {
			ui.add_enabled_ui(editable, |ui| {
				dialog::action(ui, "channel-access-add", dialog::Action::Primary)
			})
			.inner
		};
		let add = if ui.available_width() >= 500.0 {
			ui.horizontal(|ui| {
				ui.label(design::semibold(ui, translate(heading), 15.0).color(colors.text_strong));
				ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), button)
					.inner
			})
			.inner
		} else {
			ui.label(design::semibold(ui, translate(heading), 15.0).color(colors.text_strong));
			button(ui)
		};
		let access = access_list(state, guild, rows, &self.lookup.people(state, guild));
		if editable {
			self.picker(&add, state, channel, rows, Some(&access));
		}
		let people = self.lookup.people(state, guild);
		let mut remove = None;
		for (kind, heading) in [(0, "server-settings-page-roles"), (1, "members")] {
			let mut entries: Vec<_> = access.iter().filter(|(k, _)| k.0 == kind).collect();
			if entries.is_empty() {
				continue;
			}
			entries.sort_by_key(|(_, reason)| match reason {
				Access::Owner => 0,
				Access::Admin | Access::ServerRole => 1,
				Access::Direct => 2,
				Access::Via(_) => 3,
			});
			design::card_divider(ui);
			ui.label(design::semibold(ui, translate(heading), 14.0).color(colors.text_strong));
			ui.scope(|ui| {
				ui.spacing_mut().item_spacing.y = 2.0;
				egui::ScrollArea::vertical()
					.id_salt(("access", channel.id, kind))
					.min_scrolled_height(248.0)
					.max_height(248.0)
					.show_rows(ui, 34.0, entries.len(), |ui, range| {
						for &(&key, &reason) in &entries[range] {
							let badge = match reason {
								Access::Owner => Some(translate("owner-badge-server")),
								Access::ServerRole => Some(translate("switcher-kind-server")),
								Access::Admin => {
									Some(translate("server-roles-permissions-administrator"))
								}
								Access::Via(role) => {
									Some(self.target_name(state, guild, (0, role)))
								}
								Access::Direct => None,
							};
							let row = AccessRow {
								key,
								name: self.target_name(state, guild, key),
								user: people.get(&key.1).filter(|_| kind == 1).map(|m| m.user),
								badge,
							};
							if ui
								.push_id(key, |ui| {
									row.show(
										ui,
										avatars,
										state.demo,
										editable && direct_grant(rows, key).is_some(),
									)
								})
								.inner
							{
								remove = Some(key);
							}
						}
					});
			});
		}
		if let Some(key) = remove {
			remove_grant(rows, key);
			if key.0 == 1 {
				// A previous search is not a current role snapshot.
				self.lookup.last_nonce = state
					.channel_actions
					.member_lookup
					.request
					.as_ref()
					.map(|r| r.nonce);
				self.lookup.known.remove(&key.1);
				self.lookup.attempted.remove(&key.1);
			}
		}
		dialog::hint(ui, "channel-access-inherited");
		let lookup = &state.channel_actions.member_lookup;
		if lookup
			.request
			.as_ref()
			.is_some_and(|r| r.channel == channel.id && r.query.is_empty())
		{
			if !lookup.finished {
				dialog::hint(ui, "loading-people");
			} else if lookup.error.is_some() {
				dialog::hint(ui, "channel-access-unavailable");
				if ui.button(translate("channel-menu-show-retry")).clicked() {
					self.lookup.attempted.clear();
				}
			}
		}
	}

	pub(super) fn advanced_picker(
		&mut self,
		button: &egui::Response,
		state: &State,
		channel: &Channel,
		rows: &mut Vec<p::Overwrite>,
	) {
		self.picker(button, state, channel, rows, None);
	}

	fn picker(
		&mut self,
		button: &egui::Response,
		state: &State,
		channel: &Channel,
		rows: &mut Vec<p::Overwrite>,
		access: Option<&BTreeMap<Target, Access>>,
	) {
		let guild = channel.guild.unwrap();
		let mut chosen = None;
		egui::Popup::menu(button)
			.close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
			.show(|ui| {
				self.lookup.open = true;
				ui.set_width(280.0);
				let search = ui.add(
					egui::TextEdit::singleline(&mut self.search)
						.hint_text(translate("channel-access-search"))
						.char_limit(64)
						.desired_width(f32::INFINITY),
				);
				if search.changed() {
					self.lookup.changed = ui.input(|i| i.time);
					ui.ctx().request_repaint();
				}
				let query = self.search.trim();
				let lower = query.to_lowercase();
				let roles = state.guild_roles(guild).unwrap_or_default();
				let lookup = &state.channel_actions.member_lookup;
				let current = lookup.request.as_ref().is_some_and(|r| {
					r.channel == channel.id
						&& r.guild == guild
						&& r.query == query
						&& !query.is_empty()
				});
				let allowed = |key: Target| {
					!access.is_some_and(|a| a.contains_key(&key) || key == (0, guild))
						&& (rows.len() < p::MAX_OVERWRITES
							|| rows.iter().any(|o| (o.kind, o.id) == key))
				};
				let mut people = self.lookup.people(state, guild);
				if current {
					for m in &lookup.rows {
						people.insert(
							m.user.id,
							Person {
								user: &m.user,
								nick: m.nick.as_deref(),
								roles: &m.roles,
							},
						);
					}
				}
				let mut count = 0;
				let mut retry = false;
				egui::ScrollArea::vertical()
					.id_salt("access-picker")
					.max_height(210.0)
					.show(ui, |ui| {
						for role in roles.iter().filter(|r| {
							allowed((0, r.id)) && r.name.to_lowercase().contains(&lower)
						}) {
							let label = format!(
								"{} · {}",
								translate("channel-permissions-targets-role"),
								if role.id == guild {
									"@everyone"
								} else {
									&role.name
								}
							);
							let text = crate::role_names::galley(
								ui,
								&label,
								egui::FontId::proportional(14.0),
								Some(role.colors()),
								ui.visuals().extreme_bg_color,
								design::palette(ui).text,
								ui.available_width() - 12.0,
							);
							if ui.selectable_label(false, text).clicked() {
								chosen = Some((0, role.id));
							}
							count += 1;
						}
						for (&id, person) in &people {
							if !allowed((1, id)) {
								continue;
							}
							let name = person.name();
							let user = person.user;
							let handle = user.username.as_deref().unwrap_or(&user.name);
							if !(name.to_lowercase().contains(&lower)
								|| handle.to_lowercase().contains(&lower)
								|| user.name.to_lowercase().contains(&lower)
								|| id.to_string() == query)
							{
								continue;
							}
							let label = if name == handle {
								format!("{name} · {id}")
							} else {
								format!("{name}  @{handle}")
							};
							if ui
								.add(egui::Button::selectable(false, label).truncate())
								.on_hover_text(id.to_string())
								.clicked()
							{
								chosen = Some((1, id));
							}
							count += 1;
						}
						if current && lookup.error.is_some() {
							dialog::hint(ui, "channel-access-unavailable");
							retry = ui.button(translate("channel-menu-show-retry")).clicked();
						} else if state.can_lookup_channel_members(channel.id)
							&& !query.is_empty()
							&& (!current || !lookup.finished)
						{
							dialog::hint(ui, "loading-people");
						} else if count == 0 {
							dialog::hint(ui, "search-pane-no-results");
						}
					});
				self.lookup.retry = retry;
				ui.separator();
				let label = dialog::label(ui, "channel-permissions-targets-member-id");
				ui.add(
					egui::TextEdit::singleline(&mut self.member_id)
						.char_limit(20)
						.desired_width(f32::INFINITY),
				)
				.labelled_by(label.id);
				let id = self
					.member_id
					.trim()
					.parse::<u64>()
					.ok()
					.map(Id)
					.filter(|&id| {
						id.0 != 0
							&& id != guild
							&& allowed((1, id))
							&& !roles.iter().any(|r| r.id == id)
							&& !rows.iter().any(|o| o.id == id && o.kind != 1)
					});
				if ui
					.add_enabled(
						id.is_some(),
						egui::Button::new(translate("channel-permissions-targets-add-member")),
					)
					.clicked()
				{
					chosen = id.map(|id| (1, id));
				}
				if chosen.is_some() {
					ui.close();
				}
			});
		if let Some(key) = chosen {
			if access.is_some() {
				set_permission(rows, key, p::VIEW_CHANNEL, 1);
			} else {
				self.add(rows, key);
			}
			self.search.clear();
			self.member_id.clear();
		}
	}
}

struct AccessRow<'a> {
	key: Target,
	name: String,
	user: Option<&'a User>,
	badge: Option<String>,
}

impl AccessRow<'_> {
	fn show(&self, ui: &mut egui::Ui, avatars: &mut Avatars, demo: bool, removable: bool) -> bool {
		let colors = design::palette(ui);
		ui.horizontal(|ui| {
			ui.set_height(34.0);
			if let Some(user) = self.user {
				avatars.show_plain(ui, user, 24.0, demo);
			} else if self.key.0 == 0 {
				let (rect, _) =
					ui.allocate_exact_size(egui::Vec2::splat(24.0), egui::Sense::hover());
				icons::paint(
					ui.painter(),
					icons::Icon::People,
					rect.shrink(2.0),
					colors.muted,
				);
			} else {
				design::avatar(ui, &self.name, 24.0);
			}
			ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
				let remove = removable
					&& icons::button(
						ui,
						icons::Icon::Close,
						26.0,
						&format!("{} · {}", translate("channel-access-remove"), self.name),
					)
					.clicked();
				if let Some(badge) = &self.badge {
					let w = (ui.available_width() * 0.45).min(200.0);
					ui.add_sized(
						[w, 24.0],
						egui::Label::new(egui::RichText::new(badge).size(12.0).color(colors.muted))
							.truncate(),
					)
					.on_hover_text(badge);
				}
				ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
					self.label(ui)
				});
				remove
			})
			.inner
		})
		.inner
	}

	fn label(&self, ui: &mut egui::Ui) {
		let colors = design::palette(ui);
		let font = egui::FontId::new(14.0, design::medium_family(ui.ctx()));
		let mut job = egui::text::LayoutJob::default();
		job.append(
			&self.name,
			0.0,
			egui::TextFormat::simple(font, colors.text_strong),
		);
		if let Some(handle) = self
			.user
			.and_then(|u| u.username.as_deref())
			.filter(|&s| s != self.name)
		{
			job.append(
				&format!("  @{handle}"),
				0.0,
				egui::TextFormat::simple(egui::FontId::proportional(12.0), colors.muted),
			);
		}
		ui.add(egui::Label::new(job).truncate())
			.on_hover_text(format!("{} · {}", self.name, self.key.1));
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn removed_grant_is_refreshed_even_at_the_overwrite_limit() {
		let original: Vec<_> = (1..=p::MAX_OVERWRITES)
			.map(|n| p::Overwrite {
				id: Id(n as u64),
				kind: 1,
				allow: p::VIEW_CHANNEL,
				deny: 0,
			})
			.collect();
		let (removed, draft) = original.split_last().unwrap();
		assert!(lookup_ids(draft, &original).contains(&removed.id));
	}
	#[test]
	fn private_access_distinguishes_grants_from_inherited_and_unrelated_overwrites() {
		let mut state = test_support::demo_state();
		test_support::seed_access_marks(&mut state);
		let guild = Id(10);
		let staff = Id(11);
		let meta = state.permissions.guilds.get_mut(&guild).unwrap();
		meta.owner = Some(Id(2));
		let roles = meta.roles.as_mut().unwrap();
		roles.push(p::Role {
			id: Id(12),
			bits: p::ADMINISTRATOR,
			..roles[0].clone()
		});
		let mut rows = state.permissions.channels[&Id(61)]
			.overwrites
			.clone()
			.unwrap();
		let user = state.user.as_ref().unwrap();
		let people = Lookup::default();
		let mut known = people.people(&state, guild);
		known.insert(
			Id(3),
			Person {
				user,
				nick: None,
				roles: &[Id(12)],
			},
		);
		let unrelated = p::Overwrite {
			id: Id(4),
			kind: 1,
			allow: 1 << 90,
			deny: p::SEND_MESSAGES,
		};
		rows.push(unrelated);
		set_permission(&mut rows, (1, Id(3)), p::VIEW_CHANNEL, -1);
		let access = access_list(&state, guild, &rows, &known);
		assert_eq!(access.get(&(1, user.id)), Some(&Access::Via(staff)));
		assert_eq!(access.get(&(1, Id(2))), Some(&Access::Owner));
		assert_eq!(access.get(&(0, Id(12))), Some(&Access::Admin));
		assert_eq!(access.get(&(1, Id(3))), Some(&Access::Admin));
		assert!(!access.contains_key(&(1, Id(4))));
		assert!(!access.contains_key(&(0, guild)));
		for (key, reason) in [
			((1, Id(2)), Access::Owner),
			((0, Id(12)), Access::Admin),
			((1, Id(3)), Access::Admin),
		] {
			set_permission(&mut rows, key, p::VIEW_CHANNEL, 1);
			assert!(direct_grant(&rows, key).is_some());
			assert_eq!(access_list(&state, guild, &rows, &known)[&key], reason);
			remove_grant(&mut rows, key);
			assert!(direct_grant(&rows, key).is_none());
			assert_eq!(access_list(&state, guild, &rows, &known)[&key], reason);
		}
		set_permission(&mut rows, (1, user.id), p::VIEW_CHANNEL, -1);
		set_permission(&mut rows, (1, Id(4)), p::VIEW_CHANNEL, 1);
		let access = access_list(&state, guild, &rows, &known);
		assert!(!access.contains_key(&(1, user.id)));
		assert_eq!(access.get(&(1, Id(4))), Some(&Access::Direct));
		remove_grant(&mut rows, (1, Id(4)));
		remove_grant(&mut rows, (0, staff));
		assert!(rows.contains(&unrelated));
		assert!(!rows.iter().any(|o| o.id == staff));

		// Server-level view permission survives unless an assigned role explicitly denies it.
		let roles = state
			.permissions
			.guilds
			.get_mut(&guild)
			.unwrap()
			.roles
			.as_mut()
			.unwrap();
		roles[0].bits &= !p::VIEW_CHANNEL;
		roles.iter_mut().find(|r| r.id == staff).unwrap().bits |= p::VIEW_CHANNEL;
		let mut known = people.people(&state, guild);
		known.get_mut(&user.id).unwrap().roles = &[Id(11), Id(13)];
		assert_eq!(
			access_list(&state, guild, &[], &known).get(&(1, user.id)),
			Some(&Access::Via(staff))
		);
		let deny = p::Overwrite {
			kind: 0,
			id: Id(13),
			allow: 0,
			deny: p::VIEW_CHANNEL,
		};
		assert!(!access_list(&state, guild, &[deny], &known).contains_key(&(1, user.id)));
	}
}
