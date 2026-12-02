use crate::{
	Command, State,
	auth::{AuthState, Failure},
};
use model::{Freshness, Id, SearchPage};

/// Off-channel changes kept while a search response is in flight.
const MAX_SEARCH_CHANGES: usize = 256;

pub struct SearchView {
	pub pins: bool,
	/// Conversation the search was started from; results route back to it.
	pub channel: Id,
	/// Server-wide text searches keep their results while the selection stays in this server.
	pub guild: Option<Id>,
	pub query: String,
	pub before: Option<Id>,
	/// Discord sorts the whole result set oldest first; later pages keep this order.
	pub oldest: bool,
	pub offset: u32,
	/// Retained during navigation and failures without retaining previous result pages.
	pub total: Option<u64>,
	pub pin_before: Option<i128>,
	pub request: u64,
	pub loading: bool,
	pub error: Option<&'static str>,
	pub page: Option<SearchPage>,
}
impl SearchView {
	pub fn page_count(&self) -> u32 {
		self.total
			.unwrap_or(0)
			.div_ceil(model::SEARCH_PAGE_SIZE as u64)
			.clamp(
				1,
				u64::from(model::MAX_SEARCH_OFFSET) / model::SEARCH_PAGE_SIZE as u64 + 1,
			) as u32
	}
}
pub enum Outcome {
	Page(SearchPage),
	Pins(SearchPage),
	Indexing,
}
impl State {
	pub fn can_search(&self) -> bool {
		self.auth == AuthState::Authenticated
			&& self.gateway_connected
			&& self.freshness != Freshness::Unavailable
			&& self.channels.iter().any(|c| {
				Some(c.id) == self.selected && c.supports_text() && self.can_read_history(c.id)
			})
	}
	pub fn request_search(&mut self, query: String, before: Option<Id>) -> Option<Command> {
		if !self.can_search() || !model::valid_search_query(&query) {
			return None;
		}
		let channel = self.channel(self.selected?)?;
		let (channel, guild) = (channel.id, channel.guild);
		if before.is_some()
			&& !self.search.as_ref().is_some_and(|s| {
				!s.pins
					&& s.channel == channel
					&& s.query == query
					&& !s.loading
					&& s.page.as_ref().and_then(|p| p.hits.last()).map(|h| h.id) == before
			}) {
			return None;
		}
		self.search_request = self.search_request.wrapping_add(1);
		self.archives = None;
		// Markers count from the request: the response may predate any later change.
		self.search_stale.clear();
		self.search = Some(SearchView {
			pins: false,
			channel,
			guild,
			query: query.clone(),
			before,
			oldest: self.search_oldest,
			offset: 0,
			total: None,
			pin_before: None,
			request: self.search_request,
			loading: true,
			error: None,
			page: None,
		});
		Some(Command::Search {
			channel,
			guild,
			query,
			before,
			offset: 0,
			oldest: self.search_oldest,
			request: self.search_request,
		})
	}
	/// Select a zero-based page within the original query and cursor scope.
	pub fn request_search_page(&mut self, page: u32) -> Option<Command> {
		if !self.can_search() {
			return None;
		}
		let view = self.search.as_ref()?;
		if view.pins || view.loading || !self.search_in_scope(view) || page >= view.page_count() {
			return None;
		}
		let offset = page.checked_mul(model::SEARCH_PAGE_SIZE as u32)?;
		if offset > model::MAX_SEARCH_OFFSET {
			return None;
		}
		let guild = view.guild;
		self.search_request = self.search_request.wrapping_add(1);
		self.archives = None;
		self.search_stale.clear();
		let view = self.search.as_mut()?;
		view.offset = offset;
		view.request = self.search_request;
		view.loading = true;
		view.error = None;
		view.page = None;
		Some(Command::Search {
			channel: view.channel,
			guild,
			query: view.query.clone(),
			before: view.before,
			offset,
			oldest: view.oldest,
			request: view.request,
		})
	}
	pub fn request_pins(&mut self) -> Option<Command> {
		self.request_pins_page(None)
	}
	pub fn request_older_pins(&mut self) -> Option<Command> {
		let view = self.search.as_ref()?;
		if !view.pins || view.loading || Some(view.channel) != self.selected {
			return None;
		}
		let before = if view.error.is_some() {
			view.pin_before?
		} else {
			view.page.as_ref()?.pin_cursor?
		};
		self.request_pins_page(Some(before))
	}
	fn request_pins_page(&mut self, before: Option<i128>) -> Option<Command> {
		if !self.can_search() {
			return None;
		}
		let channel = self.selected?;
		self.search_request = self.search_request.wrapping_add(1);
		self.archives = None;
		self.search_stale.clear();
		self.search = Some(SearchView {
			pins: true,
			channel,
			guild: None,
			query: String::new(),
			before: None,
			oldest: false,
			offset: 0,
			total: None,
			pin_before: before,
			request: self.search_request,
			loading: true,
			error: None,
			page: None,
		});
		Some(Command::Pins {
			channel,
			before,
			request: self.search_request,
		})
	}
	pub fn clear_search(&mut self) -> Command {
		self.search_request = self.search_request.wrapping_add(1);
		self.search = None;
		self.archives = None;
		self.search_stale.clear();
		Command::CancelSearch
	}
	pub fn apply_search(&mut self, channel: Id, request: u64, result: Result<Outcome, Failure>) {
		if let Err(f) = &result
			&& f.ends_session()
			&& *f != Failure::Capacity
		{
			self.fail(*f);
			return;
		}
		if !self.can_search()
			|| !self
				.search
				.as_ref()
				.is_some_and(|view| self.search_in_scope(view))
		{
			return;
		}
		let Some(view) = self
			.search
			.as_mut()
			.filter(|s| s.channel == channel && s.request == request && s.loading)
		else {
			return;
		};
		view.loading = false;
		let scope = view.guild.is_none().then_some(channel);
		let accepted = match result {
			Ok(Outcome::Page(page))
				if !view.pins && page.valid(scope, view.before, view.oldest) =>
			{
				view.total = Some(page.total);
				view.page = Some(page);
				view.error = None;
				true
			}
			Ok(Outcome::Pins(page))
				if view.pins
					&& page.valid_pins(channel)
					&& page.partial == page.pin_cursor.is_some()
					&& page.pin_cursor.is_none_or(|cursor| {
						!page.hits.is_empty() && view.pin_before.is_none_or(|b| cursor < b)
					}) =>
			{
				self.message_actions
					.reconcile_pins(channel, &page, view.pin_before.is_none());
				view.page = Some(page);
				view.error = None;
				true
			}
			Ok(Outcome::Indexing) if !view.pins => {
				view.error = Some("Discord is indexing this conversation. Try Search again later.");
				false
			}
			Ok(_) => {
				view.error = Some("Message results were invalid or too large");
				false
			}
			Err(f) => {
				view.error = Some(f.label());
				false
			}
		};
		// The response may predate changes recorded while it was in flight: its hits among
		// them stay stale, and markers for messages it does not hold are dropped.
		if accepted && let Some(page) = self.search.as_ref().and_then(|view| view.page.as_ref()) {
			self.search_stale
				.retain(|id| page.hits.iter().any(|hit| hit.id == *id));
		}
	}
	/// Records messages changed outside the open channel. No loaded timeline holds them, so
	/// nothing refreshes a search hit's page shell: the page keeps its text and drops its media.
	/// While a response is in flight, which messages it holds is unknown, so every change is
	/// kept until it arrives; past [`MAX_SEARCH_CHANGES`] the response is refused instead.
	pub(crate) fn mark_search_changed(&mut self, ids: &[Id]) {
		let Some(view) = self.search.as_mut() else {
			return;
		};
		for id in ids {
			if self.search_stale.contains(id) {
				continue;
			}
			if view.loading {
				if self.search_stale.len() >= MAX_SEARCH_CHANGES {
					view.loading = false;
					view.error = Some("Messages changed during this search. Try Search again.");
					return;
				}
			} else if !view
				.page
				.as_ref()
				.is_some_and(|page| page.hits.iter().any(|hit| hit.id == *id))
			{
				continue;
			}
			self.search_stale.push(*id);
		}
	}
	/// Server-wide results stay valid while the selection remains in the searched server.
	fn search_in_scope(&self, view: &SearchView) -> bool {
		Some(view.channel) == self.selected
			|| view.guild.is_some_and(|guild| {
				!view.pins
					&& self
						.selected
						.and_then(|id| self.channel(id))
						.is_some_and(|channel| channel.guild == Some(guild))
			})
	}
	pub fn open_search_hit(&mut self, message: Id) -> Option<Command> {
		if !self.can_search() {
			return None;
		}
		let view = self.search.as_ref()?;
		if !self.search_in_scope(view) {
			return None;
		}
		let channel = view
			.page
			.as_ref()?
			.hits
			.iter()
			.find(|h| h.id == message)?
			.channel;
		if Some(channel) == self.selected {
			return self.open_target_window(message);
		}
		let guild = view.guild?;
		// Opening another channel clears search; keep the results beside it like Discord does,
		// stale markers included, so the page keeps refusing the media of changed hits.
		let view = self.search.take();
		let stale = std::mem::take(&mut self.search_stale);
		let result = self.open_chat_link(Some(guild), channel, Some(message));
		self.search = view;
		self.search_stale = stale;
		result.unwrap_or_else(|status| {
			self.status = status;
			None
		})
	}
}
