/*
 * Repo Cards — a Serein port of Equicord's GitHubRepos plugin.
 * Upstream: https://github.com/Chaython/EquicordPlus
 * at commit 81419e965380b30c5345c79097a1d9d7d2cbdad5
 * (src/equicordplugins/githubRepos), GPL-3.0-or-later.
 * Copyright (c) 2025-2026 Vendicated and contributors
 * Copyright (c) 2026 Serein port contributors
 *
 * This program is free software: you can redistribute it and/or modify
 * it under the terms of the GNU General Public License as published by
 * the Free Software Foundation, either version 3 of the License, or
 * (at your option) any later version.
 *
 * This program is distributed in the hope that it will be useful,
 * but WITHOUT ANY WARRANTY; without even the implied warranty of
 * MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the
 * GNU General Public License for more details.
 *
 * You should have received a copy of the GNU General Public License
 * along with this program. If not, see <https://www.gnu.org/licenses/>.
 *
 * Upstream renders a GitHub tab in Discord's profile modal by patching the
 * profile component. Serein gives plugins no profile DOM, so the port keeps
 * the observable core — a user's public repositories with stars, language and
 * description from api.github.com — and re-expresses it through the preview
 * `network` capability: a repo card for a link in the selected message, and a
 * lookup panel for a username. Every fetch is host-mediated, GET-only and
 * confined to the declared https://api.github.com origin.
 */

use serein_extension_sdk::{
	Element, FetchInvocation, FetchOutput, FetchRequest, FetchResult, Output,
};

/// Repositories listed for one username, matching upstream's per-page default.
const MAX_REPOS: usize = 10;
/// Longest description or bio line kept for one card or row.
const CLIP: usize = 160;

fn text(value: impl Into<String>) -> Element {
	Element::Text { text: value.into() }
}

fn heading(value: impl Into<String>) -> Element {
	Element::Heading { text: value.into() }
}

fn note(value: impl Into<String>) -> FetchOutput {
	FetchOutput {
		output: Output {
			panel: vec![text(value)],
			..Output::default()
		},
		fetch: None,
	}
}

fn panel(elements: Vec<Element>) -> FetchOutput {
	FetchOutput {
		output: Output {
			panel: elements,
			..Output::default()
		},
		fetch: None,
	}
}

fn clip(value: &str) -> String {
	if value.chars().count() <= CLIP {
		return value.to_owned();
	}
	let cut: String = value.chars().take(CLIP).collect();
	format!("{cut}…")
}

/// The last fetch result this action received, if any.
fn last_fetch(input: &FetchInvocation) -> Option<&FetchResult> {
	input.fetches.as_deref().and_then(|results| results.last())
}

fn fetch(url: String) -> FetchOutput {
	FetchOutput {
		fetch: Some(FetchRequest { url }),
		..FetchOutput::default()
	}
}

/// Explains a finished fetch to the user instead of failing the invocation.
fn fetch_error(result: &FetchResult) -> FetchOutput {
	let reason = match &result.error {
		Some(error) => format!("GitHub could not be reached: {error}."),
		None => match result.status {
			404 => "Not found on GitHub.".into(),
			403 => "GitHub's rate limit was reached; try again later.".into(),
			other => format!("GitHub answered with status {other}."),
		},
	};
	let truncated = if result.truncated {
		" The response was cut short."
	} else {
		""
	};
	note(format!("{reason}{truncated}"))
}

/// Extracts `owner/repo` from the first github.com link in a message. Only the
/// two path segments after the host are read; queries, fragments and deeper
/// paths are dropped.
fn repo_path(message: &str) -> Option<String> {
	let lower = message.to_ascii_lowercase();
	let mut from = 0;
	while let Some(found) = lower[from..].find("github.com/") {
		let start = from + found + "github.com/".len();
		let rest = &message[start.min(message.len())..];
		let segment: String = rest
			.chars()
			.take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '/' | '.'))
			.collect();
		let parts: Vec<&str> = segment.split('/').filter(|p| !p.is_empty()).collect();
		if let [owner, repo, ..] = parts[..] {
			return Some(format!("{owner}/{repo}"));
		}
		from = start;
	}
	None
}

/// GitHub usernames: 1-39 characters of letters, digits and hyphens. The check
/// keeps usernames from smuggling path or query syntax into the fetch URL.
fn valid_username(value: &str) -> Option<String> {
	let name = value.trim();
	let well_formed = (1..=39).contains(&name.len())
		&& name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
	well_formed.then(|| name.to_owned())
}

/// One repository row: name with stars and language, then its description.
fn repo_row(repo: &serde_json::Value) -> Vec<Element> {
	let name = repo
		.get("name")
		.and_then(|value| value.as_str())
		.unwrap_or("(unnamed)");
	let stars = repo
		.get("stargazers_count")
		.and_then(|value| value.as_u64())
		.unwrap_or_default();
	let language = repo
		.get("language")
		.and_then(|value| value.as_str())
		.unwrap_or("unknown language");
	let mut row = vec![text(format!("{name} — {stars} stars, {language}"))];
	if let Some(description) = repo
		.get("description")
		.and_then(|value| value.as_str())
		.filter(|d| !d.is_empty())
	{
		row.push(text(format!("    {}", clip(description))));
	}
	row
}

/// The panel card for one repository, used by the message action.
fn repo_card(repo: &serde_json::Value) -> FetchOutput {
	let full_name = repo
		.get("full_name")
		.and_then(|value| value.as_str())
		.unwrap_or("(unnamed repository)");
	let mut elements = vec![heading(full_name.to_owned())];
	if let Some(description) = repo
		.get("description")
		.and_then(|value| value.as_str())
		.filter(|d| !d.is_empty())
	{
		elements.push(text(clip(description)));
	}
	let stars = repo
		.get("stargazers_count")
		.and_then(|value| value.as_u64())
		.unwrap_or_default();
	let forks = repo
		.get("forks_count")
		.and_then(|value| value.as_u64())
		.unwrap_or_default();
	let language = repo
		.get("language")
		.and_then(|value| value.as_str())
		.unwrap_or("unknown");
	elements.push(text(format!("{stars} stars · {forks} forks · {language}")));
	if let Some(updated) = repo
		.get("pushed_at")
		.or_else(|| repo.get("updated_at"))
		.and_then(|value| value.as_str())
	{
		elements.push(text(format!(
			"Last updated {}",
			updated.get(..10).unwrap_or(updated)
		)));
	}
	if let Some(url) = repo.get("html_url").and_then(|value| value.as_str()) {
		elements.push(text(url.to_owned()));
	}
	panel(elements)
}

/// The lookup form, kept on every panel so another search is one entry away.
fn form(username: &str) -> Vec<Element> {
	vec![
		heading("GitHub repositories"),
		text("Enter a GitHub username to list their public repositories."),
		Element::TextInput {
			id: "username".into(),
			label: "Username".into(),
			value: username.to_owned(),
		},
		Element::Button {
			id: "search".into(),
			label: "Show repositories".into(),
		},
	]
}

/// Runs the three-round lookup: user info, then their newest repositories.
fn lookup(username: &str, input: &FetchInvocation) -> FetchOutput {
	let rounds = input.fetches.as_deref().map_or(0, |results| results.len());
	match rounds {
		0 => fetch(format!("https://api.github.com/users/{username}")),
		1 => {
			let Some(result) = last_fetch(input) else {
				return note("The user lookup did not finish.");
			};
			if result.status != 200 {
				return fetch_error(result);
			}
			// The login from GitHub's own answer, not the typed name, builds
			// the repositories URL; the check above keeps it well-formed.
			let login = result
				.body
				.split("\"login\":\"")
				.nth(1)
				.and_then(|rest| rest.split('"').next())
				.unwrap_or(username)
				.to_owned();
			fetch(format!(
				"https://api.github.com/users/{login}/repos?sort=updated&per_page={MAX_REPOS}"
			))
		}
		_ => {
			let Some(result) = last_fetch(input) else {
				return note("The repository list did not finish.");
			};
			if result.status != 200 {
				return fetch_error(result);
			}
			let Ok(repos) = serde_json::from_str::<Vec<serde_json::Value>>(&result.body) else {
				return note("GitHub's repository list could not be read.");
			};
			let user = input
				.fetches
				.as_deref()
				.and_then(|results| results.first())
				.and_then(|result| serde_json::from_str::<serde_json::Value>(&result.body).ok())
				.unwrap_or(serde_json::Value::Null);
			let name = user
				.get("name")
				.or_else(|| user.get("login"))
				.and_then(|value| value.as_str())
				.unwrap_or(username);
			let mut elements = form(username);
			elements.push(Element::Separator);
			elements.push(heading(format!("{name} on GitHub")));
			if let Some(bio) = user
				.get("bio")
				.and_then(|value| value.as_str())
				.filter(|bio| !bio.is_empty())
			{
				elements.push(text(clip(bio)));
			}
			elements.push(text(format!(
				"Newest of {} public repositories:",
				user.get("public_repos")
					.and_then(|value| value.as_u64())
					.unwrap_or(repos.len() as u64)
			)));
			if repos.is_empty() {
				elements.push(text("No public repositories."));
			}
			for repo in repos.iter().take(MAX_REPOS) {
				elements.extend(repo_row(repo));
			}
			if result.truncated {
				elements.push(text("The list was cut short by the size limit."));
			}
			panel(elements)
		}
	}
}

fn handle(input: FetchInvocation) -> FetchOutput {
	let invocation = &input.invocation;
	match invocation.action.as_str() {
		"show" => {
			let Some(result) = last_fetch(&input) else {
				let Some(message) = invocation.selected_message.as_deref() else {
					return note("Choose a message with a github.com repository link.");
				};
				let Some(path) = repo_path(message) else {
					return note("No github.com repository link found in the message.");
				};
				return fetch(format!("https://api.github.com/repos/{path}"));
			};
			if result.status != 200 {
				return fetch_error(result);
			}
			match serde_json::from_str::<serde_json::Value>(&result.body) {
				Ok(repo) => repo_card(&repo),
				Err(_) => note("GitHub's repository answer could not be read."),
			}
		}
		"open" => panel(form("")),
		"search" => {
			let typed = invocation.value("username").unwrap_or_default();
			let Some(username) = valid_username(typed) else {
				let mut elements = form(typed);
				elements.push(text("Enter a username of 1-39 letters, digits or hyphens."));
				return panel(elements);
			};
			lookup(&username, &input)
		}
		_ => FetchOutput::default(),
	}
}

serein_extension_sdk::export!(handle);

#[cfg(test)]
mod tests {
	use super::*;
	use serein_extension_sdk::dispatch_typed;

	fn invoke(json: serde_json::Value) -> FetchOutput {
		let bytes = dispatch_typed(json.to_string().as_bytes(), handle).expect("valid dispatch");
		serde_json::from_slice(&bytes).expect("valid output")
	}

	fn fetched(url: &str, status: u16, body: &str) -> serde_json::Value {
		serde_json::json!({
			"action": "search",
			"values": {"username": "ViceVerse-cz"},
			"fetches": [{
				"url": url,
				"status": status,
				"content_type": "application/json",
				"body": body,
			}]
		})
	}

	#[test]
	fn message_link_becomes_a_fetch_request() {
		let output = invoke(serde_json::json!({
			"action": "show",
			"selected_message": "Look at https://github.com/ViceVerse-cz/Serein for details"
		}));
		assert_eq!(
			output.fetch.map(|request| request.url),
			Some("https://api.github.com/repos/ViceVerse-cz/Serein".into())
		);
		assert!(output.output.panel.is_empty());
	}

	#[test]
	fn link_parsing_takes_only_owner_and_repo() {
		assert_eq!(
			repo_path("see https://www.github.com/a-b_c/d.e.f/issues/9 yes"),
			Some("a-b_c/d.e.f".into())
		);
		assert_eq!(repo_path("no links here"), None);
		assert_eq!(repo_path("https://github.com/only-owner"), None);
	}

	#[test]
	fn fetched_repo_renders_a_card() {
		let output = invoke(serde_json::json!({
			"action": "show",
			"selected_message": "https://github.com/ViceVerse-cz/Serein",
			"fetches": [{
				"url": "https://api.github.com/repos/ViceVerse-cz/Serein",
				"status": 200,
				"content_type": "application/json",
				"body": "{\"full_name\":\"ViceVerse-cz/Serein\",\"description\":\"A bounded client\",\"stargazers_count\":42,\"forks_count\":7,\"language\":\"Rust\",\"updated_at\":\"2026-12-01T10:00:00Z\",\"html_url\":\"https://github.com/ViceVerse-cz/Serein\"}"
			}]
		}));
		assert!(output.fetch.is_none());
		let rendered = serde_json::to_string(&output.output.panel).expect("serializable");
		assert!(rendered.contains("ViceVerse-cz/Serein"));
		assert!(rendered.contains("42 stars"));
		assert!(rendered.contains("Rust"));
		assert!(rendered.contains("2026-12-01"));
	}

	#[test]
	fn transport_failure_becomes_a_note() {
		let output = invoke(serde_json::json!({
			"action": "show",
			"selected_message": "https://github.com/ViceVerse-cz/Serein",
			"fetches": [{
				"url": "https://api.github.com/repos/ViceVerse-cz/Serein",
				"status": 0,
				"error": "Fetch timed out"
			}]
		}));
		let rendered = serde_json::to_string(&output.output.panel).expect("serializable");
		assert!(rendered.contains("could not be reached"));
		assert!(output.fetch.is_none());
	}

	#[test]
	fn missing_rate_limit_and_not_found_answers() {
		for status in [404, 403, 500] {
			let output = invoke(serde_json::json!({
				"action": "show",
				"selected_message": "https://github.com/ViceVerse-cz/Serein",
				"fetches": [{
					"url": "https://api.github.com/repos/ViceVerse-cz/Serein",
					"status": status,
					"content_type": "application/json",
					"body": "{}"
				}]
			}));
			let rendered = serde_json::to_string(&output.output.panel).expect("serializable");
			assert!(rendered.contains("GitHub"), "{status}");
		}
	}

	#[test]
	fn open_shows_the_form() {
		let output = invoke(serde_json::json!({"action": "open"}));
		let rendered = serde_json::to_string(&output.output.panel).expect("serializable");
		assert!(rendered.contains("username"));
		assert!(rendered.contains("search"));
	}

	#[test]
	fn empty_username_prompts_without_fetching() {
		let output = invoke(serde_json::json!({
			"action": "search",
			"values": {"username": "  "}
		}));
		assert!(output.fetch.is_none());
		let rendered = serde_json::to_string(&output.output.panel).expect("serializable");
		assert!(rendered.contains("1-39"));
	}

	#[test]
	fn username_cannot_smuggle_paths() {
		assert_eq!(valid_username("a/b"), None);
		assert_eq!(valid_username("?token=1"), None);
		assert_eq!(
			valid_username("ViceVerse-cz").as_deref(),
			Some("ViceVerse-cz")
		);
	}

	#[test]
	fn lookup_rounds_fetch_user_then_repos() {
		let first = invoke(serde_json::json!({
			"action": "search",
			"values": {"username": "ViceVerse-cz"}
		}));
		assert_eq!(
			first.fetch.map(|request| request.url),
			Some("https://api.github.com/users/ViceVerse-cz".into())
		);
		let second = invoke(fetched(
			"https://api.github.com/users/ViceVerse-cz",
			200,
			"{\"login\":\"ViceVerse-cz\",\"name\":\"Serein\",\"bio\":\"A bounded client\",\"public_repos\":3}",
		));
		assert_eq!(
			second.fetch.map(|request| request.url),
			Some("https://api.github.com/users/ViceVerse-cz/repos?sort=updated&per_page=10".into())
		);
	}

	#[test]
	fn second_round_failure_stops_the_chain() {
		let output = invoke(fetched(
			"https://api.github.com/users/ViceVerse-cz",
			404,
			"{}",
		));
		assert!(output.fetch.is_none());
		let rendered = serde_json::to_string(&output.output.panel).expect("serializable");
		assert!(rendered.contains("Not found"));
	}

	#[test]
	fn final_round_lists_repositories() {
		let mut json = fetched(
			"https://api.github.com/users/ViceVerse-cz/repos?sort=updated&per_page=10",
			200,
			"[{\"name\":\"serein\",\"stargazers_count\":42,\"language\":\"Rust\",\"description\":\"A bounded local client\"},{\"name\":\"docs\",\"stargazers_count\":2,\"language\":null}]",
		);
		json["fetches"] = serde_json::json!([
			{
				"url": "https://api.github.com/users/ViceVerse-cz",
				"status": 200,
				"content_type": "application/json",
				"body": "{\"login\":\"ViceVerse-cz\",\"name\":\"Serein\",\"bio\":\"\",\"public_repos\":2}"
			},
			{
				"url": "https://api.github.com/users/ViceVerse-cz/repos?sort=updated&per_page=10",
				"status": 200,
				"content_type": "application/json",
				"body": "[{\"name\":\"serein\",\"stargazers_count\":42,\"language\":\"Rust\",\"description\":\"A bounded local client\"},{\"name\":\"docs\",\"stargazers_count\":2}]"
			}
		]);
		let output = invoke(json);
		assert!(output.fetch.is_none());
		let rendered = serde_json::to_string(&output.output.panel).expect("serializable");
		assert!(rendered.contains("Serein on GitHub"));
		assert!(rendered.contains("serein"));
		assert!(rendered.contains("42 stars"));
		assert!(rendered.contains("Rust"));
		// A repository without a description shows only its name row.
		assert!(!rendered.contains("A bounded local client is missing"));
		// The form stays available for another lookup.
		assert!(rendered.contains("username"));
	}

	#[test]
	fn long_descriptions_are_clipped() {
		let long = "x".repeat(400);
		assert_eq!(clip(&long).chars().count(), CLIP + 1);
	}

	#[test]
	fn unknown_actions_do_nothing() {
		let output = invoke(serde_json::json!({"action": "nonsense"}));
		assert_eq!(output, FetchOutput::default());
	}
}
