//! Unofficial session-scoped interaction responses. Uncorrelatable events are ignored.
use client_core::{Event, auth::Failure, interactions};
use model::{Id, application_commands as schema};
use serde::Deserialize;

#[derive(Deserialize)]
struct Outcome {
	#[serde(default)]
	id: Option<Id>,
	#[serde(default)]
	nonce: Option<Nonce>,
	#[serde(default)]
	reason_code: Option<u8>,
}
#[derive(Deserialize)]
#[serde(untagged)]
enum Nonce {
	Text(String),
	Number(u64),
}
impl Nonce {
	fn into_string(self) -> String {
		match self {
			Self::Text(s) => s,
			Self::Number(n) => n.to_string(),
		}
	}
}
fn nonce(value: Option<Nonce>) -> Option<String> {
	value
		.map(Nonce::into_string)
		.filter(|n| !n.is_empty() && n.len() <= 64 && !n.chars().any(char::is_control))
}
fn id(value: Option<Id>) -> Option<Id> {
	value.filter(|id| id.0 != 0)
}
#[derive(Deserialize)]
struct Application {
	id: model::Id,
}
#[derive(Deserialize)]
struct Modal {
	id: model::Id,
	application: Application,
	custom_id: String,
	title: String,
	components: Vec<model::Component>,
	#[serde(default)]
	nonce: Option<Nonce>,
}
#[derive(Deserialize)]
struct Autocomplete {
	#[serde(default)]
	nonce: Option<Nonce>,
	choices: Vec<schema::Choice>,
}
fn choices(value: Autocomplete) -> Option<Vec<schema::Choice>> {
	if value.choices.len() > 25
		|| value.choices.iter().any(|choice| {
			choice.name.is_empty()
				|| choice.name.chars().count() > 100
				|| choice.name.chars().any(char::is_control)
				|| matches!(
					&choice.value,
					schema::Value::String(text)
						if text.chars().count() > 100 || text.chars().any(char::is_control)
				)
				|| matches!(&choice.value, schema::Value::Number(number) if !number.is_finite())
		}) {
		return None;
	}
	Some(value.choices)
}
pub(super) fn event(name: &str, bytes: &[u8]) -> Result<Option<Event>, Failure> {
	if bytes.len() > 256 * 1024 {
		return Ok(None);
	}
	let event = match name {
		"APPLICATION_COMMAND_AUTOCOMPLETE_RESPONSE" => {
			let Ok(Autocomplete {
				nonce: raw_nonce,
				choices: raw_choices,
			}) = serde_json::from_slice::<Autocomplete>(bytes)
			else {
				return Ok(None);
			};
			let Some(nonce) = nonce(raw_nonce) else {
				return Ok(None);
			};
			let Some(choices) = choices(Autocomplete {
				nonce: None,
				choices: raw_choices,
			}) else {
				return Ok(None);
			};
			interactions::Event::Autocomplete {
				nonce: Some(nonce),
				id: None,
				choices,
			}
		}
		"INTERACTION_MODAL_CREATE" => {
			let Ok(modal) = serde_json::from_slice::<Modal>(bytes) else {
				return Ok(None);
			};
			let nonce = nonce(modal.nonce);
			let interaction = id(Some(modal.id));
			if interaction.is_none() && nonce.is_none() {
				return Ok(None);
			}
			if modal.id.0 == 0
				|| modal.application.id.0 == 0
				|| modal.title.is_empty()
				|| modal.title.chars().count() > 45
				|| modal.custom_id.is_empty()
				|| modal.custom_id.chars().count() > 100
				|| modal.components.len() > 5
				|| !model::valid_components(&modal.components)
			{
				return Ok(None);
			}
			interactions::Event::Modal {
				nonce,
				id: interaction,
				modal: Box::new(interactions::Modal {
					id: modal.id,
					application_id: modal.application.id,
					custom_id: modal.custom_id,
					title: modal.title,
					components: modal.components,
				}),
			}
		}
		"INTERACTION_SUCCESS" | "INTERACTION_FAILURE" | "INTERACTION_CREATE" => {
			let Ok(outcome) = serde_json::from_slice::<Outcome>(bytes) else {
				return Ok(None);
			};
			let nonce = nonce(outcome.nonce);
			let interaction = id(outcome.id);
			if nonce.is_none() && interaction.is_none() {
				return Ok(None);
			}
			match name {
				"INTERACTION_CREATE" => {
					let Some(interaction) = interaction else {
						return Ok(None);
					};
					interactions::Event::Created {
						nonce,
						id: interaction,
					}
				}
				"INTERACTION_SUCCESS" => interactions::Event::Success {
					nonce,
					id: interaction,
				},
				_ => interactions::Event::Failed {
					nonce,
					id: interaction,
					reason: outcome.reason_code,
				},
			}
		}
		_ => return Ok(None),
	};
	Ok(Some(Event::Interaction(event)))
}

#[cfg(test)]
mod tests {
	use super::*;
	use serde_json::json;

	fn parse(name: &str, value: serde_json::Value) -> Option<interactions::Event> {
		match event(name, &serde_json::to_vec(&value).unwrap()).unwrap() {
			Some(Event::Interaction(event)) => Some(event),
			_ => None,
		}
	}

	#[test]
	fn correlates_outcomes_and_bounds_autocomplete_choices() {
		let created = parse("INTERACTION_CREATE", json!({"id":"40","nonce":"17"}));
		assert!(matches!(
			created,
			Some(interactions::Event::Created { ref nonce, id: Id(40) })
				if nonce.as_deref() == Some("17")
		));
		assert!(matches!(
			parse("INTERACTION_SUCCESS", json!({"id":"40"})),
			Some(interactions::Event::Success {
				nonce: None,
				id: Some(Id(40))
			})
		));
		assert!(matches!(
			parse(
				"INTERACTION_FAILURE",
				json!({"nonce":"17","reason_code":13})
			),
			Some(interactions::Event::Failed {
				nonce: Some(_),
				id: None,
				reason: Some(13)
			})
		));
		assert!(parse("INTERACTION_SUCCESS", json!({})).is_none());
		assert!(parse("INTERACTION_CREATE", json!({"nonce":"17"})).is_none());
		let choices: Vec<_> = (0..25)
			.map(|i| json!({"name": format!("choice {i}"), "value": format!("value {i}")}))
			.collect();
		assert!(matches!(
			parse(
				"APPLICATION_COMMAND_AUTOCOMPLETE_RESPONSE",
				json!({"nonce":"17","choices":choices}),
			),
			Some(interactions::Event::Autocomplete { choices, .. }) if choices.len() == 25
		));
		let mut too_many = choices.clone();
		too_many.push(json!({"name":"extra","value":"extra"}));
		assert!(
			parse(
				"APPLICATION_COMMAND_AUTOCOMPLETE_RESPONSE",
				json!({"nonce":"17","choices":too_many}),
			)
			.is_none()
		);
		assert!(
			parse(
				"APPLICATION_COMMAND_AUTOCOMPLETE_RESPONSE",
				json!({"nonce":"17","choices":[{"name":"","value":"x"}]}),
			)
			.is_none()
		);
		assert!(
			parse(
				"APPLICATION_COMMAND_AUTOCOMPLETE_RESPONSE",
				json!({"choices":[{"name":"a","value":"a"}]}),
			)
			.is_none(),
			"a response without a nonce cannot be correlated"
		);
	}
}
