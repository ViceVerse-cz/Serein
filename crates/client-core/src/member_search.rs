//! Bounded, session-only composer, visible-author and channel editor member lookups.
use crate::{Command, State, auth::Failure};
use model::{Id, Member};

use std::sync::{
	Arc, Weak,
	atomic::{AtomicBool, Ordering},
};

// Only the active editor owns the permit. Gateway queues and watch snapshots
// must neither extend its lifetime nor send it twice across reconnects.
#[derive(Clone, Debug)]
pub struct Dispatch(Weak<AtomicBool>);
impl PartialEq for Dispatch {
	fn eq(&self, other: &Self) -> bool {
		self.0.ptr_eq(&other.0)
	}
}
impl Eq for Dispatch {}

const CHANNEL_EDITOR: usize = 2;
pub const SLOTS: usize = 3;
pub type Queries = [Option<Request>; SLOTS];

pub const LIMIT: usize = 100;
pub const MAX_BYTES: usize = 128 * 1024;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
	pub guild: Id,
	pub channel: Id,
	pub query: String,
	pub users: Vec<Id>,
	pub nonce: u64,
	pub slot: usize,
	pub dispatch: Option<Dispatch>,
}
impl Request {
	pub fn pending_dispatch(&self) -> bool {
		self.valid()
			&& (self.slot != CHANNEL_EDITOR
				|| self
					.dispatch
					.as_ref()
					.and_then(|d| d.0.upgrade())
					.is_some_and(|permit| permit.load(Ordering::Acquire)))
	}
	pub fn claim_dispatch(&self) -> bool {
		self.valid()
			&& (self.slot != CHANNEL_EDITOR
				|| self
					.dispatch
					.as_ref()
					.and_then(|d| d.0.upgrade())
					.is_some_and(|permit| permit.swap(false, Ordering::AcqRel)))
	}

	pub fn valid(&self) -> bool {
		self.guild.0 != 0
			&& self.channel.0 != 0
			&& match self.slot {
				0 | CHANNEL_EDITOR if self.users.is_empty() => {
					!self.query.is_empty()
						&& self.query.len() <= 256
						&& self.query.chars().count() <= 64
						&& !self.query.chars().any(char::is_control)
				}
				1 | CHANNEL_EDITOR => {
					self.query.is_empty()
						&& !self.users.is_empty()
						&& self.users.len() <= LIMIT
						&& self.users.iter().all(|id| id.0 != 0)
						&& self.users.windows(2).all(|ids| ids[0] < ids[1])
				}
				_ => false,
			}
	}
}
#[derive(Default)]
pub struct View {
	permit: Option<Arc<AtomicBool>>,
	pub request: Option<Request>,
	pub rows: Vec<Member>,
	pub finished: bool,
	pub error: Option<&'static str>,
}
impl View {
	/// Rows answering the current request; `rows` can still hold the previous answer until then.
	pub fn answer(&self) -> &[Member] {
		if self.finished && self.error.is_none() {
			&self.rows
		} else {
			&[]
		}
	}
}
impl State {
	/// Include retained pages from the current subscription when the pane has scrolled.
	pub fn loaded_guild_members(&self, guild: Id) -> impl Iterator<Item = &Member> {
		let list = self.members.as_ref().filter(|l| l.guild == Some(guild));
		let pages = list.filter(|l| l.lazy && l.request == self.member_chunks.request);
		pages
			.into_iter()
			.flat_map(|_| self.member_chunks.chunks.values().flatten())
			.chain(list.into_iter().flat_map(|l| &l.slots))
			.flatten()
			.filter_map(|slot| match slot {
				model::MemberSlot::Person(m) => Some(m),
				_ => None,
			})
	}

	pub fn search_members(&mut self, channel: Id, query: &str, slot: usize) -> Option<Command> {
		let guild = self.channel(channel)?.guild?;
		if slot != 0
			|| !self.gateway_connected
			|| !self.can_view(channel)
			|| self.selected != Some(channel)
		{
			return None;
		}
		self.member_search_nonce = self.member_search_nonce.wrapping_add(1);
		let request = Request {
			guild,
			channel,
			query: query.to_owned(),
			users: vec![],
			nonce: self.member_search_nonce,
			slot,
			dispatch: None,
		};
		if !request.valid() {
			return None;
		}
		// People already found stay known until the new answer replaces them.
		let view = &mut self.member_search[slot];
		let rows = if view
			.request
			.as_ref()
			.is_some_and(|old| old.channel == channel && old.guild == guild)
		{
			std::mem::take(&mut view.rows)
		} else {
			vec![]
		};
		*view = View {
			rows,
			request: Some(request.clone()),
			..Default::default()
		};
		Some(Command::MemberSearch(request))
	}
	pub fn request_author_members(&mut self, users: &[Id]) -> Option<Command> {
		let channel = self.selected?;
		let guild = self.channel(channel)?.guild?;
		if self.demo || !self.gateway_connected || !self.can_view(channel) {
			return None;
		}
		let mut users: Vec<_> = users
			.iter()
			.copied()
			.filter(|id| id.0 != 0)
			.take(LIMIT)
			.collect();
		users.sort_unstable();
		users.dedup();
		let view = &self.member_search[1];
		if users.is_empty()
			|| view.request.as_ref().is_some_and(|request| {
				request.channel == channel
					&& request.guild == guild
					&& (!view.finished || users.iter().all(|user| request.users.contains(user)))
			}) {
			return None;
		}
		self.member_search_nonce = self.member_search_nonce.wrapping_add(1);
		let request = Request {
			guild,
			channel,
			query: String::new(),
			users,
			nonce: self.member_search_nonce,
			slot: 1,
			dispatch: None,
		};
		let rows = if view
			.request
			.as_ref()
			.is_some_and(|old| old.channel == channel && old.guild == guild)
		{
			std::mem::take(&mut self.member_search[1].rows)
		} else {
			vec![]
		};
		self.member_search[1] = View {
			rows,
			request: Some(request.clone()),
			..Default::default()
		};
		Some(Command::MemberSearch(request))
	}
	pub fn can_lookup_channel_members(&self, channel: Id) -> bool {
		self.gateway_connected
			&& self.auth == crate::auth::AuthState::Authenticated
			&& !self.demo
			&& self.channel_details(channel).is_some()
			&& self.can_manage_channel(channel)
			&& self.permission(channel, model::permissions::MANAGE_ROLES) == Some(true)
	}
	/// Use the existing throttled guild lookup without replacing composer or author results.
	pub fn lookup_channel_members(
		&mut self,
		channel: Id,
		query: &str,
		mut users: Vec<Id>,
	) -> Option<Command> {
		let guild = self.channel(channel)?.guild?;
		if !self.can_lookup_channel_members(channel) || query.len() > 256 || users.len() > LIMIT {
			return None;
		}
		users.sort_unstable();
		users.dedup();
		self.member_search_nonce = self.member_search_nonce.wrapping_add(1);
		let permit = Arc::new(AtomicBool::new(true));
		let request = Request {
			guild,
			channel,
			query: query.to_owned(),
			users,
			nonce: self.member_search_nonce,
			slot: CHANNEL_EDITOR,
			dispatch: Some(Dispatch(Arc::downgrade(&permit))),
		};
		if !request.valid() {
			return None;
		}
		self.channel_actions.member_lookup = View {
			permit: Some(permit),
			request: Some(request.clone()),
			..Default::default()
		};
		Some(Command::MemberSearch(request))
	}

	pub(crate) fn searched_members(
		&mut self,
		request: Request,
		result: Result<Vec<Member>, Failure>,
	) {
		if !request.valid()
			|| (request.slot != CHANNEL_EDITOR && self.selected != Some(request.channel))
			|| !self.gateway_connected
			|| !self.can_view(request.channel)
			|| self.channel(request.channel).and_then(|c| c.guild) != Some(request.guild)
		{
			return;
		}
		let view = if request.slot == CHANNEL_EDITOR {
			if !self.can_lookup_channel_members(request.channel) {
				return;
			}
			&mut self.channel_actions.member_lookup
		} else {
			&mut self.member_search[request.slot]
		};
		if view.request.as_ref() != Some(&request) || view.finished {
			return;
		}
		view.permit = None;
		view.finished = true;
		match result {
			Ok(rows)
				if rows.len() <= LIMIT
					&& rows.iter().all(|m| {
						m.valid() && m.roles.len() <= model::permissions::MAX_MEMBER_ROLES
					})
					&& (request.users.is_empty()
						|| rows
							.iter()
							.all(|member| request.users.contains(&member.user.id)))
					&& rows.iter().map(Member::bytes).sum::<usize>() <= MAX_BYTES =>
			{
				if request.slot == 1 {
					// Only a lookup issued after the unconfirmed write may reconcile it;
					// an older in-flight result can predate the save.
					let fresh = request.nonce > self.nickname_reconcile_after;
					for member in &rows {
						if fresh {
							// A fresh author lookup reconciles an unconfirmed write for that member,
							// so nickname-only moderators (who cannot load the settings page) can
							// edit again after checking the current nickname.
							self.server_admin
								.reconcile_nickname(request.guild, member.user.id);
						}
						self.timeline.apply_author_membership(
							member.user.id,
							&member.roles,
							member.nick.as_deref(),
						);
					}
				}
				view.rows = rows;
			}
			Ok(_) => {
				view.error = Some("Member search exceeded its safety limit");
			}
			Err(error) => view.error = Some(error.label()),
		}
	}
}
