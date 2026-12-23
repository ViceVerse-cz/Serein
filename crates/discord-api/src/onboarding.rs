use crate::{DiscordApi, Failure};
use client_core::{
	onboarding::{Action, Event},
	server_guide,
};
use discord_protocol::{
	onboarding::{self as wire, MAX_FORM_WIRE},
	profile, server_guide as guide_wire,
};
use model::{
	Id,
	onboarding::{Form, Onboarding, Outcome, Submission},
	server_guide::Guide,
};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use wreq::Method;

/// Extras (author, server card, "people in common") never hold a page longer than this.
const EXTRAS: Duration = Duration::from_secs(4);

fn now_ms() -> u64 {
	SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map_or(0, |d| d.as_millis() as u64)
}

impl DiscordApi {
	/// A missing or inaccessible form (404/403) means that step does not apply.
	async fn optional_form(&self, path: &str) -> Result<Option<Vec<u8>>, Failure> {
		match self
			.request_limited(Method::GET, path, None, MAX_FORM_WIRE)
			.await
		{
			Ok(bytes) => Ok(Some(bytes)),
			Err(Failure::Forbidden | Failure::Protocol) => Ok(None),
			Err(failure) => Err(failure),
		}
	}
	async fn load_onboarding(
		&self,
		guild: Id,
		verification: bool,
		onboarding: bool,
	) -> Result<Box<Form>, Failure> {
		let mut form = Form::default();
		// Unofficial user endpoints; documented by discord-userdoccers (resources/guild, 2026-09-30).
		if verification
			&& let Some(bytes) = self
				.optional_form(&format!(
					"/guilds/{guild}/member-verification?with_guild=false"
				))
				.await?
		{
			form.verification = wire::verification(&bytes)
				.map_err(|_| Failure::ProtocolAt("Server rules response was unsupported"))?;
		}
		if onboarding
			&& let Some(prompts) = self.load_prompts(guild).await?
			&& let Some(mut prompts) = prompts.joining()
		{
			// Optional counts; a lost session is the only failure that matters here.
			match tokio::time::timeout(EXTRAS, self.load_people_in_common(guild, &mut prompts))
				.await
			{
				Ok(Err(failure)) if failure.ends_session() => return Err(failure),
				_ => {}
			}
			form.onboarding = Some(prompts);
		}
		Ok(Box::new(form))
	}
	async fn load_prompts(&self, guild: Id) -> Result<Option<Onboarding>, Failure> {
		let Some(bytes) = self
			.optional_form(&format!("/guilds/{guild}/onboarding"))
			.await?
		else {
			return Ok(None);
		};
		wire::onboarding(&bytes)
			.map_err(|_| Failure::ProtocolAt("Server onboarding response was unsupported"))
	}
	async fn load_people_in_common(
		&self,
		guild: Id,
		prompts: &mut Onboarding,
	) -> Result<(), Failure> {
		let path = format!("/guilds/{guild}/roles/member-counts");
		let bytes = self
			.request_limited(Method::GET, &path, None, MAX_FORM_WIRE)
			.await?;
		wire::people_in_common(&bytes, prompts).map_err(|_| Failure::Protocol)
	}
	async fn load_guide(
		&self,
		guild: Id,
		started: bool,
		full: bool,
	) -> Result<Box<Guide>, Failure> {
		let path = format!("/guilds/{guild}/new-member-welcome");
		let progress_path = format!("/guilds/{guild}/new-member-actions");
		let (welcome, progress) = tokio::join!(self.optional_form(&path), async {
			if !started {
				return Ok(Vec::new());
			}
			self.request_limited(Method::GET, &progress_path, None, guide_wire::MAX_WIRE)
				.await
		});
		// A refused or missing guide is a server without one.
		let unsupported = |_| Failure::ProtocolAt("Server guide response was unsupported");
		let mut guide = guide_wire::welcome(&welcome?.unwrap_or_default()).map_err(unsupported)?;
		guide.completed = guide_wire::completed(&progress?).map_err(unsupported)?;
		if full {
			let (author, profile) = tokio::join!(
				tokio::time::timeout(EXTRAS, async {
					let Some(author) = guide.author_id else {
						return Ok(None);
					};
					let path = format!(
						"/users/{author}/profile?with_mutual_guilds=false&with_mutual_friends=false&with_mutual_friends_count=false&guild_id={guild}"
					);
					let bytes = self
						.request_limited(Method::GET, &path, None, profile::MAX_PROFILE_WIRE)
						.await?;
					profile::decode_profile(&bytes, Some(guild), false)
						.map(|profile| Some(profile.user).filter(|user| user.id == author))
						.map_err(|_| Failure::Protocol)
				}),
				tokio::time::timeout(EXTRAS, async {
					let path = format!("/guilds/{guild}/profile");
					let bytes = self
						.request_limited(Method::GET, &path, None, profile::MAX_PROFILE_WIRE)
						.await?;
					profile::decode_guild_tag_profile(guild, &bytes).map_err(|_| Failure::Protocol)
				}),
			);
			// Both only decorate the page; a lost session still ends it.
			match author {
				Ok(Err(failure)) if failure.ends_session() => return Err(failure),
				Ok(Ok(author)) => guide.author = author,
				_ => {}
			}
			match profile {
				Ok(Err(failure)) if failure.ends_session() => return Err(failure),
				Ok(Ok(profile)) => guide.profile = Some(profile),
				_ => {}
			}
		}
		Ok(Box::new(guide))
	}
	/// Unofficial user endpoints, observed in Discord's client on 2026-12-22.
	async fn guide(
		&self,
		guild: Id,
		action: server_guide::Action,
	) -> Result<server_guide::Outcome, Failure> {
		use server_guide::{Action, Outcome};
		Ok(match action {
			Action::Load { started, full } => {
				Outcome::Guide(self.load_guide(guild, started, full).await?)
			}
			Action::Prompts => Outcome::Prompts(self.load_prompts(guild).await?.map(Box::new)),
			Action::Answer { prompts, chosen } => {
				self.request_limited(
					Method::PUT,
					&format!("/guilds/{guild}/onboarding-responses"),
					Some(wire::onboarding_body(&prompts, &chosen, now_ms())),
					MAX_FORM_WIRE,
				)
				.await
				.map_err(|f| f.protocol_at("Discord rejected the answers"))?;
				Outcome::Written
			}
			Action::Complete(channel) => {
				self.request_limited(
					Method::POST,
					&format!("/guilds/{guild}/new-member-action/{channel}"),
					None,
					guide_wire::MAX_WIRE,
				)
				.await?;
				Outcome::Written
			}
		})
	}
	async fn submit_onboarding(
		&self,
		guild: Id,
		form: &Form,
		submission: &Submission,
	) -> Result<Outcome, Failure> {
		if let (Some(onboarding), Some(chosen)) = (&form.onboarding, &submission.onboarding) {
			self.request_limited(
				Method::POST,
				&format!("/guilds/{guild}/onboarding-responses"),
				Some(wire::onboarding_body(onboarding, chosen, now_ms())),
				MAX_FORM_WIRE,
			)
			.await
			.map_err(|f| f.protocol_at("Discord rejected the onboarding answers"))?;
		}
		let (Some(verification), Some(answers)) = (&form.verification, &submission.verification)
		else {
			return Ok(Outcome::Approved);
		};
		let bytes = self
			.request_limited(
				Method::PUT,
				&format!("/guilds/{guild}/requests/@me"),
				Some(wire::join_request_body(verification, answers)),
				MAX_FORM_WIRE,
			)
			.await
			.map_err(|f| f.protocol_at("Discord rejected the rules answers"))?;
		wire::join_request(&bytes).map_err(|_| Failure::Ambiguous)
	}
	pub(super) async fn onboarding(&self, guild: Id, request: u64, action: Action) -> Event {
		if let Action::Guide(action) = action {
			let result = if guild.0 == 0 {
				Err(Failure::Protocol)
			} else {
				self.guide(guild, action).await
			};
			return Event::Guide {
				guild,
				request,
				result,
			};
		}
		if guild.0 == 0 {
			return Event::Loaded {
				guild,
				request,
				result: Err(Failure::Protocol),
			};
		}
		match action {
			Action::Load {
				verification,
				onboarding,
			} => Event::Loaded {
				guild,
				request,
				result: self.load_onboarding(guild, verification, onboarding).await,
			},
			Action::Submit { form, submission } => Event::Submitted {
				guild,
				request,
				result: self.submit_onboarding(guild, &form, &submission).await,
			},
			Action::Guide(_) => unreachable!("answered above"),
		}
	}
}
