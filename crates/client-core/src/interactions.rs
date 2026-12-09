//! One explicit interaction in flight. Modal drafts and private replies are session-only.
use crate::{
	Command, State,
	auth::{AuthState, Failure},
};
use model::{Component, Freshness, Id, Message};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub struct Request {
	pub request: u64,
	pub nonce: String,
	pub application_id: Id,
	pub channel_id: Id,
	pub guild_id: Option<Id>,
	pub message_id: Option<Id>,
	pub message_flags: u64,
	pub data: Data,
}
fn focused_string(options: &[model::application_commands::Argument]) -> bool {
	options.iter().any(|option| {
		(option.focused
			&& matches!(
				option.value,
				Some(model::application_commands::Value::String(_))
			))
			|| focused_string(&option.options)
	})
}

impl Request {
	pub fn valid(&self) -> bool {
		if let Data::Autocomplete { command, options } = &self.data {
			return self.application_id.0 != 0
				&& self.channel_id.0 != 0
				&& self.guild_id.is_none_or(|id| id.0 != 0)
				&& self.nonce.len() <= 32
				&& !self.nonce.is_empty()
				&& self.nonce.bytes().all(|b| b.is_ascii_digit())
				&& self.message_id.is_none()
				&& self.message_flags == 0
				&& self.application_id == command.application_id
				&& command
					.guild_id
					.is_none_or(|guild| Some(guild) == self.guild_id)
				&& command.valid()
				&& !options.is_empty()
				&& options.len() <= 25
				&& focused_string(&options);
		}
		self.application_id.0 != 0
			&& self.channel_id.0 != 0
			&& self.guild_id.is_none_or(|id| id.0 != 0)
			&& self.nonce.len() <= 32
			&& !self.nonce.is_empty()
			&& self.nonce.bytes().all(|b| b.is_ascii_digit())
			&& match &self.data {
				Data::ApplicationCommand { invocation } => {
					self.message_id.is_none()
						&& self.message_flags == 0
						&& self.application_id == invocation.command.application_id
						&& invocation
							.command
							.guild_id
							.is_none_or(|guild| Some(guild) == self.guild_id)
						&& invocation.valid()
				}
				Data::Component {
					custom_id,
					component_type,
					values,
				} => {
					self.message_id.is_some_and(|id| id.0 != 0)
						&& !custom_id.is_empty()
						&& custom_id.chars().count() <= 100
						&& matches!(component_type, 2 | 3 | 5..=8)
						&& values.len() <= 25
						&& values.iter().all(|v| v.len() <= 400)
						&& (*component_type != 2 || values.is_empty())
				}
				Data::Modal {
					id,
					custom_id,
					components,
				} => {
					id.0 != 0
						&& !custom_id.is_empty()
						&& custom_id.chars().count() <= 100
						&& components.len() <= 5
						&& model::valid_components(components)
				}
				// Autocomplete is handled by the early return above.
				Data::Autocomplete { .. } => false,
			}
	}
}
pub enum Data {
	ApplicationCommand {
		invocation: Box<model::application_commands::Invocation>,
	},
	Component {
		custom_id: String,
		component_type: u8,
		values: Vec<String>,
	},
	Modal {
		id: Id,
		custom_id: String,
		components: Vec<Component>,
	},
	Autocomplete {
		command: Box<model::application_commands::Command>,
		options: Vec<model::application_commands::Argument>,
	},
}
#[derive(Clone)]
pub struct Modal {
	pub id: Id,
	pub application_id: Id,
	pub custom_id: String,
	pub title: String,
	pub components: Vec<Component>,
}
pub enum Event {
	Session(zeroize::Zeroizing<String>),
	Submitted {
		nonce: String,
		result: Result<(), Failure>,
	},
	Success {
		nonce: String,
	},
	Failed {
		nonce: String,
	},
	Modal {
		nonce: String,
		modal: Box<Modal>,
	},
	Autocomplete {
		nonce: String,
		result: Result<Vec<model::application_commands::Choice>, Failure>,
	},
	Ephemeral(Box<Message>),
}
impl Event {
	pub fn bytes(&self) -> usize {
		match self {
			Self::Session(s) => s.capacity(),
			Self::Submitted { nonce, .. } | Self::Success { nonce } | Self::Failed { nonce } => {
				nonce.capacity()
			}
			Self::Modal { nonce, modal } => {
				nonce.capacity()
					+ modal.title.capacity()
					+ modal.custom_id.capacity()
					+ model::component_bytes(&modal.components)
			}
			Self::Autocomplete { nonce, result } => {
				nonce.capacity()
					+ result.as_ref().map_or(0, |choices| {
						choices
							.iter()
							.map(|choice| {
								choice.name.capacity()
									+ match &choice.value {
										model::application_commands::Value::String(value) => {
											value.capacity()
										}
										_ => 32,
									}
							})
							.sum()
					})
			}
			Self::Ephemeral(m) => m.bytes(),
		}
	}
}
pub struct Pending {
	pub nonce: String,
	pub channel: Id,
	pub application: Id,
	pub message: Option<Id>,
	pub deadline: Instant,
	modal: bool,
}
/// The latest autocomplete exchange. It is separate from the one-in-flight submit state so
/// typing never blocks or cancels a command submission.
#[derive(Default)]
pub struct Autocomplete {
	pub nonce: String,
	pub option: String,
	pub value: String,
	pub choices: Vec<model::application_commands::Choice>,
	pub error: Option<&'static str>,
	pending: bool,
	deadline: Option<Instant>,
}
impl Autocomplete {
	pub fn begin(&mut self, nonce: String, option: String, value: String) {
		self.nonce = nonce;
		self.option = option;
		self.value = value;
		self.choices.clear();
		self.error = None;
		self.pending = true;
		self.deadline = Some(Instant::now() + Duration::from_secs(5));
	}
	pub fn finish(
		&mut self,
		nonce: &str,
		result: Result<Vec<model::application_commands::Choice>, Failure>,
	) {
		if !self.pending || self.nonce != nonce {
			return;
		}
		self.pending = false;
		self.deadline = None;
		match result {
			Ok(choices) => self.choices = choices,
			Err(failure) => {
				self.choices.clear();
				self.error = Some(failure.label());
			}
		}
	}
	pub fn expire(&mut self, now: Instant) {
		if self.pending && self.deadline.is_some_and(|deadline| now >= deadline) {
			self.pending = false;
			self.deadline = None;
			self.error = Some("Autocomplete took too long");
		}
	}
	/// Choices for the exact option and typed value that produced them.
	pub fn choices(&self, option: &str, value: &str) -> &[model::application_commands::Choice] {
		if !self.pending && self.option == option && self.value == value {
			&self.choices
		} else {
			&[]
		}
	}
}

#[derive(Default)]
pub struct Interactions {
	pub pending: Option<Pending>,
	pub modal: Option<Modal>,
	pub autocomplete: Autocomplete,
	pub error: Option<&'static str>,
	pub ephemeral: Vec<Message>,
	sequence: u64,
	modal_channel: Option<Id>,
	// A success acknowledgement can precede the modal dispatch.
	completed: Option<Pending>,
}
impl Interactions {
	pub fn busy(&self) -> bool {
		self.pending.is_some()
	}
	pub fn reset(&mut self) {
		self.pending = None;
		self.completed = None;
		self.modal = None;
		self.modal_channel = None;
		self.autocomplete = Autocomplete::default();
		self.ephemeral.clear();
		self.error = None;
	}

	/// Retains both service replies and local previews within the shared private-row budget.
	fn push_ephemeral(&mut self, message: Message) {
		self.ephemeral.retain(|m| m.id != message.id);
		let bytes = message.bytes();
		while self.ephemeral.len() >= 16
			|| self.ephemeral.iter().map(Message::bytes).sum::<usize>() + bytes > 512 * 1024
		{
			self.ephemeral.remove(0);
		}
		self.ephemeral.push(message);
	}
}
fn valid_values(c: &Component, values: &[String], required: bool) -> bool {
	let min = c.min_values.unwrap_or(if required { 1 } else { 0 }) as usize;
	let max = c.max_values.unwrap_or(if c.kind == 22 {
		c.options.len() as u16
	} else {
		1
	}) as usize;
	(!required || !values.is_empty())
		&& (values.is_empty() && !required || values.len() >= min)
		&& values.len() <= max.min(25)
		&& values.iter().enumerate().all(|(i, v)| {
			!v.is_empty()
				&& v.len() <= 400
				&& !values[..i].contains(v)
				&& match c.kind {
					3 | 21 | 22 => c.options.iter().any(|o| o.value == *v),
					5..=8 => v.parse::<Id>().is_ok(),
					19 => v.parse::<usize>().is_ok_and(|n| n < 10),
					_ => false,
				}
		})
}
/// Validate edited inputs against the exact received form; never accept replacement schema.
pub fn valid_modal_values(source: &[Component], values: &[Component]) -> bool {
	source.len() == values.len()
		&& source.iter().zip(values).all(|(a, b)| {
			let mut schema = b.clone();
			schema.value = a.value.clone();
			schema.values = a.values.clone();
			schema.checked = a.checked;
			if matches!(a.kind, 1 | 18) {
				schema.components = a.components.clone();
				schema.component = a.component.clone();
			}
			if schema != *a {
				return false;
			}
			match a.kind {
				1 | 18 => {
					valid_modal_values(&a.components, &b.components)
						&& match (&a.component, &b.component) {
							(None, None) => true,
							(Some(a), Some(b)) => {
								valid_modal_values(std::slice::from_ref(a), std::slice::from_ref(b))
							}
							_ => false,
						}
				}
				10 => a == b,
				4 => {
					let text = b.value.as_deref().unwrap_or("");
					let len = text.chars().count();
					(!a.required || !text.is_empty())
						&& text.len() <= 16000
						&& len <= a.max_length.unwrap_or(4000).min(4000) as usize
						&& (len == 0 && !a.required
							|| len >= a.min_length.unwrap_or(u16::from(a.required)) as usize)
						&& b.values.is_empty()
						&& b.checked.is_none()
				}
				3 | 5..=8 | 19 | 22 => valid_values(a, &b.values, a.required),
				21 => b.value.as_ref().map_or(!a.required, |v| {
					valid_values(a, std::slice::from_ref(v), a.required)
				}),
				23 => b.checked.is_some(),
				_ => false,
			}
		})
}
/// Marks a [`State::push_local_message`] message, which only this device shows.
pub const LOCAL_MESSAGE_NONCE: &str = "serein-local";

/// Whether `message` is a local message, which no service reply replaces.
pub fn is_local_message(message: &Message) -> bool {
	message.ephemeral && message.nonce.as_deref() == Some(LOCAL_MESSAGE_NONCE)
}

impl State {
	pub(crate) fn interactions_allowed(&self) -> bool {
		self.auth == AuthState::Authenticated
			&& self.gateway_connected
			&& self.freshness == Freshness::Fresh
			&& self.selected.is_some_and(|id| self.can_view(id))
	}
	pub fn prepare_component(
		&mut self,
		message: Id,
		custom_id: &str,
		values: Vec<String>,
	) -> Option<Command> {
		if !self.interactions_allowed()
			|| self.interactions.busy()
			|| self.interactions.modal.is_some()
		{
			return None;
		}
		let source = self
			.timeline
			.get(message)
			.or_else(|| self.interactions.ephemeral.iter().find(|m| m.id == message))?;
		if source.forwarded || Some(source.channel) != self.selected {
			return None;
		}
		let c = source.components.iter().find_map(|c| c.find(custom_id))?;
		if c.disabled || custom_id.is_empty() || custom_id.chars().count() > 100 {
			return None;
		}
		if !match c.kind {
			2 => matches!(c.style, Some(1..=4)) && values.is_empty(),
			3 | 5..=8 => valid_values(c, &values, c.min_values.unwrap_or(1) > 0),
			_ => false,
		} {
			return None;
		}
		let application = source.application_id.or_else(|| {
			(!source.author.webhook
				&& matches!(
					source.author.kind,
					model::AccountKind::Bot
						| model::AccountKind::App
						| model::AccountKind::VerifiedBot
				))
			.then_some(source.author.id)
		})?;
		let flags = source.flags;
		let data = Data::Component {
			custom_id: custom_id.to_owned(),
			component_type: c.kind,
			values,
		};
		self.begin_interaction(application, Some(message), flags, data)
	}
	/// Ask the application for choices for one option being typed. No submit slot is taken.
	pub fn prepare_autocomplete(
		&mut self,
		command_id: Id,
		path: &[String],
		option: &str,
		value: &str,
	) -> Option<Command> {
		if !self.interactions_allowed()
			|| option.is_empty()
			|| value.is_empty()
			|| value.len() > 6000
		{
			return None;
		}
		let command = self
			.application_commands
			.commands
			.iter()
			.find(|command| command.id == command_id)?
			.clone();
		let options = command.autocomplete_arguments(path, option, value).ok()?;
		let channel_id = self.selected?;
		let guild_id = self.channel(channel_id)?.guild;
		let application_id = command.application_id;
		self.interactions.sequence = self.interactions.sequence.wrapping_add(1);
		let request = self.interactions.sequence;
		let nonce = crate::fingerprint::nonce(
			SystemTime::now()
				.duration_since(UNIX_EPOCH)
				.unwrap_or_default()
				.as_millis(),
			request,
		);
		self.interactions
			.autocomplete
			.begin(nonce.clone(), option.to_owned(), value.to_owned());
		Some(Command::Interaction(Request {
			request,
			nonce,
			application_id,
			channel_id,
			guild_id,
			message_id: None,
			message_flags: 0,
			data: Data::Autocomplete {
				command: Box::new(command),
				options,
			},
		}))
	}
	pub(crate) fn begin_interaction(
		&mut self,
		application_id: Id,
		message_id: Option<Id>,
		message_flags: u64,
		data: Data,
	) -> Option<Command> {
		let channel_id = self.selected?;
		let guild_id = self.channel(channel_id)?.guild;
		self.interactions.sequence = self.interactions.sequence.wrapping_add(1);
		let request = self.interactions.sequence;
		let nonce = crate::fingerprint::nonce(
			SystemTime::now()
				.duration_since(UNIX_EPOCH)
				.unwrap_or_default()
				.as_millis(),
			request,
		);
		self.interactions.pending = Some(Pending {
			nonce: nonce.clone(),
			channel: channel_id,
			application: application_id,
			message: message_id,
			deadline: Instant::now() + Duration::from_secs(30),
			modal: matches!(data, Data::Modal { .. }),
		});
		self.interactions.completed = None;
		self.interactions.error = None;
		Some(Command::Interaction(Request {
			request,
			nonce,
			application_id,
			channel_id,
			guild_id,
			message_id,
			message_flags,
			data,
		}))
	}
	pub fn submit_interaction_modal(&mut self, components: Vec<Component>) -> Option<Command> {
		if !self.interactions_allowed()
			|| self.interactions.busy()
			|| self.selected != self.interactions.modal_channel
		{
			return None;
		}
		let modal = self.interactions.modal.as_ref()?;
		if !model::valid_components(&components)
			|| !valid_modal_values(&modal.components, &components)
		{
			self.interactions.error = Some("Complete the required fields within their limits");
			return None;
		}
		let data = Data::Modal {
			id: modal.id,
			custom_id: modal.custom_id.clone(),
			components,
		};
		self.begin_interaction(modal.application_id, None, 0, data)
	}
	pub fn dismiss_interaction_modal(&mut self) {
		if !self.interactions.busy() {
			self.interactions.modal = None;
			self.interactions.modal_channel = None;
			self.interactions.error = None;
		}
	}
	pub fn dismiss_ephemeral(&mut self, id: Id) {
		self.interactions.ephemeral.retain(|m| m.id != id);
	}
	/// Adds a message only this device shows to the selected conversation, authored by the
	/// signed-in user and dismissible like a private command reply (a plugin's message
	/// preview). Nothing is sent. Returns whether it was added.
	pub fn push_local_message(&mut self, channel: Id, content: String) -> bool {
		let Some(author) = self.user.as_ref() else {
			return false;
		};
		if Some(channel) != self.selected
			|| !self.can_view(channel)
			|| content.trim().is_empty()
			|| content.len() > 8 * 1024
		{
			return false;
		}
		const DISCORD_EPOCH_MS: u64 = 1_420_070_400_000;
		let now = SystemTime::now()
			.duration_since(UNIX_EPOCH)
			.map_or(0, |elapsed| elapsed.as_millis() as u64)
			.saturating_sub(DISCORD_EPOCH_MS);
		// Probe the reserved range rather than reusing the vector length after a dismissal.
		let base = (now << 22) | (0x3ff << 12);
		let Some(id) = (0..4096).map(|offset| Id(base | offset)).find(|id| {
			!self.interactions.ephemeral.iter().any(|m| m.id == *id)
				&& self.timeline.get(*id).is_none()
		}) else {
			return false;
		};
		let message = Message {
			poll: None,
			sticker_items: vec![],
			flags: 64,
			ephemeral: true,
			components: vec![],
			application_id: None,
			reactions: Some(vec![]),
			id,
			channel,
			author: author.clone(),
			author_roles: vec![],
			author_nick: None,
			content,
			mentions: vec![],
			mention_roles: vec![],
			mention_everyone: false,
			suppress_notifications: false,
			edited: false,
			edited_at: None,
			revision: 0,
			nonce: Some(LOCAL_MESSAGE_NONCE.into()),
			reply_to: None,
			kind: 0,
			reply_deleted: false,
			forwarded: false,
			forward_origin: None,
			interaction: None,
			unsupported: false,
			extra_content: Default::default(),
			embeds: vec![],
			embeds_suppressed: false,
			attachments: vec![],
		};
		self.interactions.push_ephemeral(message);
		self.revision = self.revision.wrapping_add(1);
		true
	}
	/// Clears interaction state once interactions are disallowed, keeping only local ephemeral previews,
	/// and drops pending or completed interactions past their deadline, reporting a timeout error.
	pub fn expire_interaction(&mut self, now: Instant) {
		self.interactions.autocomplete.expire(now);
		if !self.interactions_allowed()
			&& (self.interactions.busy()
				|| self.interactions.modal.is_some()
				|| self
					.interactions
					.ephemeral
					.iter()
					.any(|message| !is_local_message(message)))
		{
			// Local previews are this device's own; they stay until dismissed.
			let local: Vec<_> = self
				.interactions
				.ephemeral
				.drain(..)
				.filter(is_local_message)
				.collect();
			self.interactions.reset();
			self.interactions.ephemeral = local;
		}
		if self
			.interactions
			.pending
			.as_ref()
			.is_some_and(|p| now >= p.deadline)
		{
			self.interactions.pending = None;
			self.interactions.error =
				Some("No response received; check the conversation before trying again");
		}
		if self
			.interactions
			.completed
			.as_ref()
			.is_some_and(|p| now >= p.deadline)
		{
			self.interactions.completed = None;
		}
	}
	pub fn apply_interaction(&mut self, event: Event) -> Result<(), &'static str> {
		if !self.interactions_allowed() {
			return Ok(());
		}
		match event {
			Event::Session(_) => {}
			Event::Autocomplete { nonce, result } => {
				self.interactions.autocomplete.finish(&nonce, result);
				return Ok(());
			}
			Event::Ephemeral(message) => {
				if !message.ephemeral
					|| Some(message.channel) != self.selected
					|| !session_cache::Timeline::valid_message(&message)
					|| message.bytes() > 256 * 1024
				{
					return Ok(());
				}
				self.interactions.push_ephemeral(*message);
			}
			Event::Modal { nonce, modal } => {
				let pending = self
					.interactions
					.pending
					.as_ref()
					.or(self.interactions.completed.as_ref());
				if !pending.is_some_and(|p| {
					p.nonce == nonce
						&& p.application == modal.application_id
						&& Some(p.channel) == self.selected
						&& Instant::now() < p.deadline
				}) || modal.id.0 == 0
					|| modal.title.chars().count() > 45
					|| modal.custom_id.is_empty()
					|| modal.custom_id.chars().count() > 100
					|| !model::valid_components(&modal.components)
				{
					return Ok(());
				}
				self.interactions.pending = None;
				self.interactions.completed = None;
				self.interactions.modal_channel = self.selected;
				self.interactions.modal = Some(*modal);
				self.interactions.error = None;
			}
			Event::Success { nonce } => {
				if self
					.interactions
					.pending
					.as_ref()
					.is_some_and(|p| p.nonce == nonce)
				{
					let p = self.interactions.pending.take().unwrap();
					if p.modal {
						self.interactions.modal = None;
						self.interactions.modal_channel = None;
					}
					self.interactions.completed = Some(p);
					self.interactions.error = None;
				}
			}
			Event::Failed { nonce } => self.interaction_failed(
				&nonce,
				"The application could not complete this interaction",
			),
			Event::Submitted {
				nonce,
				result: Err(failure),
			} => {
				self.interaction_failed(&nonce, failure.label());
				if failure.ends_session() {
					self.fail(failure);
				}
			}
			Event::Submitted {
				nonce,
				result: Ok(()),
			} => {
				if let Some(pending) = &mut self.interactions.pending
					&& pending.nonce == nonce
				{
					pending.deadline = Instant::now() + Duration::from_secs(30);
				}
			}
		}
		self.revision = self.revision.wrapping_add(1);
		Ok(())
	}
	fn interaction_failed(&mut self, nonce: &str, error: &'static str) {
		if self
			.interactions
			.pending
			.as_ref()
			.is_some_and(|p| p.nonce == nonce)
		{
			self.interactions.pending = None;
			self.interactions.error = Some(error);
		}
	}
}

impl State {
	pub(crate) fn handle_private_message_event(&mut self, event: &crate::Event) -> bool {
		match event {
			crate::Event::Message(message) if message.ephemeral => {
				let _ = self.apply_interaction(Event::Ephemeral(Box::new(message.clone())));
				true
			}
			crate::Event::Patch(patch) => {
				let Some(index) = self
					.interactions
					.ephemeral
					.iter()
					.position(|m| m.id == patch.id && m.channel == patch.channel)
				else {
					return matches!(patch.flags, model::Patch::Value(flags) if flags & 64 != 0);
				};
				let mut updated = self.interactions.ephemeral[index].clone();
				session_cache::apply_patch(&mut updated, patch);
				updated.ephemeral = true;
				updated.flags |= 64;
				let bytes = self
					.interactions
					.ephemeral
					.iter()
					.map(Message::bytes)
					.sum::<usize>()
					- self.interactions.ephemeral[index].bytes()
					+ updated.bytes();
				if updated.bytes() <= 256 * 1024
					&& bytes <= 512 * 1024
					&& session_cache::Timeline::valid_message(&updated)
				{
					self.interactions.ephemeral[index] = updated;
					self.revision = self.revision.wrapping_add(1);
				}
				true
			}
			crate::Event::Delete { channel, id } => {
				let before = self.interactions.ephemeral.len();
				self.interactions
					.ephemeral
					.retain(|m| m.channel != *channel || m.id != *id);
				before != self.interactions.ephemeral.len()
			}
			crate::Event::DeleteBulk { channel, ids } => {
				self.interactions
					.ephemeral
					.retain(|m| m.channel != *channel || !ids.contains(&m.id));
				false
			}
			_ => false,
		}
	}
}
