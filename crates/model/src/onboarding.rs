//! Server rules screening (member verification) and onboarding questions for the current user.
use crate::{Id, ReactionEmoji, server_guide::Look};

/// Guild member flag set once the member finished onboarding.
pub const COMPLETED_ONBOARDING: u64 = 1 << 1;
/// Guild member flag a moderator sets to exempt the member from the server's verification level.
pub const BYPASSES_VERIFICATION: u64 = 1 << 2;
pub const MAX_FIELDS: usize = 5;
pub const MAX_RULES: usize = 16;
pub const MAX_CHOICES: usize = 8;
pub const MAX_DEFAULT_CHANNELS: usize = 500;
pub const MAX_RESPONSES: usize = 750;
pub const MAX_PROMPTS: usize = 50;
pub const MAX_OPTIONS: usize = 50;
/// Roles or channels one answer may grant.
pub const MAX_GRANTS: usize = 100;
pub const MAX_TEXT: usize = 1000;
pub const MAX_SHORT_TEXT: usize = 150;

/// Server features that can hold a fresh member back from talking.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Features {
	pub verification: bool,
	pub onboarding: bool,
	/// Community servers have the Channels & Roles and Server Guide pages.
	pub community: bool,
	pub guide: bool,
	/// The server has questions members can answer again later.
	pub prompts: bool,
	pub verified: bool,
	pub partnered: bool,
	/// Lists the Members page above the channels of a server that is not a community.
	pub members: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MemberGate {
	pub pending: bool,
	pub flags: u64,
	/// UTC Unix seconds; None when this observation did not carry it.
	pub joined_at: Option<i64>,
}
/// The signed-in account's checks behind server verification levels; None is unknown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AccountGate {
	pub email_verified: Option<bool>,
	pub phone: Option<bool>,
}
/// One gateway observation; `None` parts are unknown in this event and keep their old value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GuildGate {
	pub guild: Id,
	pub features: Option<Features>,
	/// Discord's `verification_level`: 0 none … 4 verified phone.
	pub level: Option<u8>,
	pub member: Option<MemberGate>,
	pub look: Option<Look>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FieldKind {
	Terms,
	TextInput,
	Paragraph,
	MultipleChoice,
	Unknown,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
	pub kind: FieldKind,
	/// The wire `field_type`, echoed back unchanged in the join request.
	pub wire_kind: String,
	pub label: String,
	pub description: Option<String>,
	pub placeholder: Option<String>,
	pub rules: Vec<String>,
	pub choices: Vec<String>,
	pub required: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verification {
	pub version: Option<String>,
	pub description: Option<String>,
	pub fields: Vec<Field>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromptOption {
	pub id: Id,
	pub title: String,
	pub description: Option<String>,
	pub emoji: Option<ReactionEmoji>,
	/// Roles and channels this answer grants.
	pub roles: Vec<Id>,
	pub channels: Vec<Id>,
	/// Members who already hold this answer's role; unknown when Discord sent no counts.
	pub members: Option<u64>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prompt {
	pub id: Id,
	pub title: String,
	pub single_select: bool,
	pub required: bool,
	/// Asked while joining; other questions wait in Channels & Roles.
	pub joining: bool,
	/// This account has not seen the question yet.
	pub fresh: bool,
	pub options: Vec<PromptOption>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Onboarding {
	pub prompts: Vec<Prompt>,
	/// Option IDs the member already chose.
	pub responses: Vec<Id>,
	/// True only when the wire response explicitly included an answer list.
	pub responses_known: bool,
	pub default_channels: Vec<Id>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Form {
	pub verification: Option<Verification>,
	pub onboarding: Option<Onboarding>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
	Terms(bool),
	Text(String),
	Choice(Option<usize>),
}
/// Everything the member chose; answers are index-aligned with the verification fields.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Submission {
	pub onboarding: Option<Vec<Id>>,
	pub verification: Option<Vec<Answer>>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
	/// The member can now talk.
	Approved,
	/// A moderator must review the application first.
	Submitted,
	Rejected,
}

fn text_bytes(text: &str) -> usize {
	text.len()
}
fn opt_bytes(text: &Option<String>) -> usize {
	text.as_ref().map_or(0, |t| text_bytes(t))
}
impl Field {
	pub fn answered(&self, answer: &Answer) -> bool {
		match (&self.kind, answer) {
			(FieldKind::Terms, Answer::Terms(agreed)) => *agreed,
			(FieldKind::TextInput | FieldKind::Paragraph, Answer::Text(text)) => {
				!text.trim().is_empty()
			}
			(FieldKind::MultipleChoice, Answer::Choice(choice)) => {
				choice.is_some_and(|c| c < self.choices.len())
			}
			_ => false,
		}
	}
	pub fn max_chars(&self) -> usize {
		if self.kind == FieldKind::Paragraph {
			MAX_TEXT
		} else {
			MAX_SHORT_TEXT
		}
	}
}
impl Verification {
	/// A form Serein cannot answer completely (an unknown required question).
	pub fn supported(&self) -> bool {
		self.fields
			.iter()
			.all(|f| !f.required || f.kind != FieldKind::Unknown)
	}
	/// Non-rules questions need a moderator to approve the application.
	pub fn needs_review(&self) -> bool {
		self.fields.iter().any(|f| f.kind != FieldKind::Terms)
	}
	pub fn complete(&self, answers: &[Answer]) -> bool {
		answers.len() == self.fields.len()
			&& self.supported()
			&& self.fields.iter().zip(answers).all(|(field, answer)| {
				(!field.required || field.answered(answer))
					&& match answer {
						Answer::Text(text) => text.chars().count() <= field.max_chars(),
						_ => true,
					}
			})
	}
}
impl Onboarding {
	/// Only the questions asked while joining, with the answers that belong to them.
	pub fn joining(mut self) -> Option<Self> {
		self.prompts.retain(|p| p.joining);
		self.keep_known_responses();
		(!self.prompts.is_empty()).then_some(self)
	}
	/// Drops answers whose option no longer exists; Discord keeps reporting them.
	pub fn keep_known_responses(&mut self) {
		let prompts = &self.prompts;
		let mut seen = std::collections::BTreeSet::new();
		self.responses.retain(|id| {
			seen.insert(*id)
				&& prompts
					.iter()
					.any(|p| p.options.iter().any(|o| o.id == *id))
		});
	}
	pub fn valid(&self) -> bool {
		self.responses.len() <= MAX_RESPONSES
			&& self.default_channels.len() <= MAX_DEFAULT_CHANNELS
			&& self.prompts.len() <= MAX_PROMPTS
			&& self.prompts.iter().all(|p| {
				p.options.len() <= MAX_OPTIONS
					&& p.options
						.iter()
						.all(|o| o.roles.len() <= MAX_GRANTS && o.channels.len() <= MAX_GRANTS)
			})
	}
	pub fn bytes(&self) -> usize {
		size_of::<Self>()
			+ (self.responses.capacity() + self.default_channels.capacity()) * size_of::<Id>()
			+ self
				.prompts
				.iter()
				.map(|p| {
					size_of::<Prompt>()
						+ p.title.len()
						+ p.options
							.iter()
							.map(|option| {
								size_of::<PromptOption>()
									+ option.title.len()
									+ opt_bytes(&option.description)
									+ option.emoji.as_ref().map_or(0, |e| opt_bytes(&e.name))
									+ (option.roles.capacity() + option.channels.capacity())
										* size_of::<Id>()
							})
							.sum::<usize>()
				})
				.sum::<usize>()
	}
	/// Picks or clears an answer. A question keeps its required last answer, and a
	/// single-choice question replaces the old one. Returns whether `chosen` changed.
	pub fn toggle(&self, prompt: Id, option: Id, chosen: &mut Vec<Id>) -> bool {
		let Some(prompt) = self
			.prompts
			.iter()
			.find(|p| p.id == prompt && p.options.iter().any(|o| o.id == option))
		else {
			return false;
		};
		let ours = |id: &Id| prompt.options.iter().any(|o| o.id == *id);
		if let Some(at) = chosen.iter().position(|id| *id == option) {
			if prompt.required && chosen.iter().filter(|id| ours(id)).count() == 1 {
				return false;
			}
			chosen.remove(at);
		} else {
			let replaced = if prompt.single_select {
				chosen.iter().filter(|id| ours(id)).count()
			} else {
				0
			};
			if chosen.len().saturating_sub(replaced) >= MAX_RESPONSES {
				return false;
			}
			if prompt.single_select {
				chosen.retain(|id| !ours(id));
			}
			chosen.push(option);
		}
		true
	}
	/// Valid intermediate answer selection: every ID belongs to a current option,
	/// and single-select prompts have at most one choice. Required questions may
	/// remain unanswered while the user is editing their draft.
	pub fn valid_draft(&self, chosen: &[Id]) -> bool {
		chosen.len() <= MAX_RESPONSES
			&& self.prompts.iter().all(|prompt| {
				!prompt.single_select
					|| prompt
						.options
						.iter()
						.filter(|option| chosen.contains(&option.id))
						.count()
						<= 1
			})
			&& chosen.iter().all(|id| {
				self.prompts
					.iter()
					.any(|prompt| prompt.options.iter().any(|option| option.id == *id))
			})
	}
	pub fn complete(&self, chosen: &[Id]) -> bool {
		self.valid_draft(chosen)
			&& self.prompts.iter().all(|prompt| {
				!prompt.required
					|| prompt
						.options
						.iter()
						.any(|option| chosen.contains(&option.id))
			})
	}
}
impl Form {
	pub fn is_empty(&self) -> bool {
		self.verification.is_none() && self.onboarding.is_none()
	}
	pub fn valid(&self) -> bool {
		self.verification.as_ref().is_none_or(|v| {
			v.fields.len() <= MAX_FIELDS
				&& v.fields
					.iter()
					.all(|f| f.rules.len() <= MAX_RULES && f.choices.len() <= MAX_CHOICES)
		}) && self.onboarding.as_ref().is_none_or(Onboarding::valid)
	}
	pub fn bytes(&self) -> usize {
		size_of::<Self>()
			+ self.verification.as_ref().map_or(0, |v| {
				size_of::<Verification>()
					+ opt_bytes(&v.version)
					+ opt_bytes(&v.description)
					+ v.fields
						.iter()
						.map(|f| {
							size_of::<Field>()
								+ f.wire_kind.len()
								+ f.label.len()
								+ opt_bytes(&f.description)
								+ opt_bytes(&f.placeholder)
								+ f.rules
									.iter()
									.chain(&f.choices)
									.map(|t| size_of::<String>() + t.len())
									.sum::<usize>()
						})
						.sum::<usize>()
			})
			+ self.onboarding.as_ref().map_or(0, Onboarding::bytes)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn field(kind: FieldKind, required: bool) -> Field {
		Field {
			kind,
			wire_kind: String::new(),
			label: "Rules".into(),
			description: None,
			placeholder: None,
			rules: vec!["Be kind".into()],
			choices: vec!["A".into(), "B".into()],
			required,
		}
	}

	#[test]
	fn verification_requires_every_required_answer_and_known_kinds() {
		let form = Verification {
			version: None,
			description: None,
			fields: vec![
				field(FieldKind::Terms, true),
				field(FieldKind::MultipleChoice, true),
				field(FieldKind::TextInput, false),
			],
		};
		let mut answers = vec![
			Answer::Terms(true),
			Answer::Choice(Some(1)),
			Answer::Text(String::new()),
		];
		assert!(form.complete(&answers));
		answers[1] = Answer::Choice(Some(2));
		assert!(!form.complete(&answers));
		answers[1] = Answer::Choice(Some(0));
		answers[2] = Answer::Text("x".repeat(MAX_SHORT_TEXT + 1));
		assert!(!form.complete(&answers));
		let unknown = Verification {
			fields: vec![field(FieldKind::Unknown, true)],
			..form
		};
		assert!(!unknown.supported());
	}

	#[test]
	fn onboarding_respects_required_and_single_select_prompts() {
		let option = |id| PromptOption {
			id: Id(id),
			title: "Option".into(),
			description: None,
			emoji: None,
			roles: Vec::new(),
			channels: Vec::new(),
			members: None,
		};
		let onboarding = Onboarding {
			prompts: vec![Prompt {
				id: Id(1),
				title: "Pick".into(),
				single_select: true,
				required: true,
				joining: true,
				fresh: false,
				options: vec![option(10), option(11)],
			}],
			responses: Vec::new(),
			responses_known: true,
			default_channels: vec![],
		};
		assert!(!onboarding.complete(&[]));
		assert!(onboarding.complete(&[Id(10)]));
		assert!(!onboarding.complete(&[Id(10), Id(11)]));
		assert!(!onboarding.complete(&[Id(99)]));
		let mut chosen = vec![Id(10)];
		assert!(!onboarding.toggle(Id(1), Id(10), &mut chosen));
		assert!(onboarding.toggle(Id(1), Id(11), &mut chosen));
		assert_eq!(chosen, [Id(11)]);
	}
}
