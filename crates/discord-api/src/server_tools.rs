use crate::{DiscordApi, Failure};
use discord_protocol::server_tools::{self as wire, MAX_WIRE};
use model::{
	Id,
	server_tools::{Access, Action, BANS_PAGE, Result as Outcome, Template},
};
use serde_json::{Value, json};
use wreq::Method;

const SMALL: usize = 256 * 1024;

impl DiscordApi {
	pub(super) async fn server_tool_action(
		&self,
		guild: Id,
		action: &Action,
	) -> Result<Outcome, Failure> {
		if guild.0 == 0 || !action.valid() {
			return Err(Failure::Protocol);
		}
		let root = format!("/guilds/{guild}");
		match action {
			Action::LoadBans { query, after } => {
				let path = if query.is_empty() {
					let after = after.map_or_else(String::new, |id| format!("&after={id}"));
					format!("{root}/bans?limit={BANS_PAGE}{after}")
				} else if query.len() >= 17 && query.bytes().all(|byte| byte.is_ascii_digit()) {
					format!("{root}/bans/search?limit=10&user_ids={query}")
				} else {
					format!("{root}/bans/search?limit=10&query={}", encoded(query))
				};
				let bytes = self.read(&path, MAX_WIRE).await?;
				Ok(Outcome::Bans {
					page: wire::bans(&bytes, query).map_err(|_| Failure::Protocol)?,
					append: after.is_some(),
				})
			}
			Action::Unban(user) => {
				self.write(Method::DELETE, &format!("{root}/bans/{user}"), None)
					.await?;
				Ok(Outcome::Unbanned(*user))
			}
			Action::LoadRules => self.automod(guild).await,
			Action::SaveRule(rule) => {
				let body = Some(wire::rule_body(rule));
				let path = format!("{root}/auto-moderation/rules");
				match rule.id {
					Some(id) => {
						self.write(Method::PATCH, &format!("{path}/{id}"), body)
							.await?
					}
					None => self.write(Method::POST, &path, body).await?,
				};
				self.automod(guild).await.map_err(unconfirmed)
			}
			Action::EnableRule { id, enabled } => {
				self.write(
					Method::PATCH,
					&format!("{root}/auto-moderation/rules/{id}"),
					Some(json!({"enabled":enabled})),
				)
				.await?;
				self.automod(guild).await.map_err(unconfirmed)
			}
			Action::DeleteRule(id) => {
				self.write(
					Method::DELETE,
					&format!("{root}/auto-moderation/rules/{id}"),
					None,
				)
				.await?;
				self.automod(guild).await.map_err(unconfirmed)
			}
			Action::LoadSounds => self.sounds(guild).await,
			Action::CreateSound {
				name,
				sound,
				volume,
				emoji,
			} => {
				self.write(
					Method::POST,
					&format!("{root}/soundboard-sounds"),
					Some(json!({
						"name":name,"sound":sound,"volume":volume,
						"emoji_id":null,"emoji_name":emoji,
					})),
				)
				.await?;
				self.sounds(guild).await.map_err(unconfirmed)
			}
			Action::EditSound {
				id,
				name,
				volume,
				emoji,
				emoji_id,
			} => {
				self.write(
					Method::PATCH,
					&format!("{root}/soundboard-sounds/{id}"),
					Some(json!({
						"name":name,"volume":volume,
						"emoji_id":emoji_id,
						"emoji_name":if emoji_id.is_some() { None } else { emoji.as_ref() },
					})),
				)
				.await?;
				self.sounds(guild).await.map_err(unconfirmed)
			}
			Action::DeleteSound(id) => {
				self.write(
					Method::DELETE,
					&format!("{root}/soundboard-sounds/{id}"),
					None,
				)
				.await?;
				self.sounds(guild).await.map_err(unconfirmed)
			}
			Action::LoadTemplate => self.template(guild).await.map(Outcome::Template),
			Action::CreateTemplate { name, description } => {
				self.write(
					Method::POST,
					&format!("{root}/templates"),
					Some(json!({"name":name,"description":description})),
				)
				.await?;
				self.saved_template(guild, true).await
			}
			Action::EditTemplate {
				code,
				name,
				description,
			} => {
				self.write(
					Method::PATCH,
					&format!("{root}/templates/{code}"),
					Some(json!({"name":name,"description":description})),
				)
				.await?;
				self.saved_template(guild, true).await
			}
			Action::SyncTemplate(code) => {
				self.write(Method::PUT, &format!("{root}/templates/{code}"), None)
					.await?;
				self.saved_template(guild, true).await
			}
			Action::DeleteTemplate(code) => {
				self.write(Method::DELETE, &format!("{root}/templates/{code}"), None)
					.await?;
				self.saved_template(guild, false).await
			}
			Action::LoadWidget => {
				let bytes = self.read(&format!("{root}/widget"), SMALL).await?;
				wire::widget(&bytes)
					.map(Outcome::Widget)
					.map_err(|_| Failure::Protocol)
			}
			Action::SetWidget(widget) => {
				let bytes = self
					.write(
						Method::PATCH,
						&format!("{root}/widget"),
						Some(json!({"enabled":widget.enabled,"channel_id":widget.channel})),
					)
					.await?;
				let saved = wire::widget(&bytes).map_err(|_| Failure::Ambiguous)?;
				if saved != *widget {
					return Err(Failure::Ambiguous);
				}
				Ok(Outcome::Widget(saved))
			}
			Action::LoadAccess => self.access(guild).await.map(|(access, _, _)| access),
			Action::SetAccess(access) => self.save_access(guild, access).await,
			Action::LoadVanity => match self.read(&format!("{root}/vanity-url"), SMALL).await {
				Ok(bytes) => wire::vanity(&bytes)
					.map(|vanity| Outcome::Vanity(Some(vanity)))
					.map_err(|_| Failure::Protocol),
				// The service refuses the route until the server unlocks the perk.
				Err(Failure::Forbidden) => Ok(Outcome::Vanity(None)),
				Err(failure) => Err(failure),
			},
			Action::SetVanity(code) => {
				let bytes = self
					.write(
						Method::PATCH,
						&format!("{root}/vanity-url"),
						Some(json!({"code":code})),
					)
					.await?;
				let saved = wire::vanity(&bytes).map_err(|_| Failure::Ambiguous)?;
				if saved.code.as_ref() != Some(code) {
					return Err(Failure::Ambiguous);
				}
				Ok(Outcome::Vanity(Some(saved)))
			}
			Action::SetModeratorMfa(required) => {
				let bytes = self
					.write(
						Method::POST,
						&format!("{root}/mfa"),
						Some(json!({"level":u8::from(*required)})),
					)
					.await?;
				let saved: Value =
					serde_json::from_slice(&bytes).map_err(|_| Failure::Ambiguous)?;
				if saved["level"].as_u64() != Some(u64::from(*required)) {
					return Err(Failure::Ambiguous);
				}
				Ok(Outcome::ModeratorMfa(*required))
			}
		}
	}

	async fn read(&self, path: &str, max: usize) -> Result<Vec<u8>, Failure> {
		self.request_limited(Method::GET, path, None, max).await
	}
	/// One write. An oversized answer means it may have applied, so it is never a plain failure.
	async fn write(
		&self,
		method: Method,
		path: &str,
		body: Option<Value>,
	) -> Result<Vec<u8>, Failure> {
		self.request_limited(method, path, body, SMALL)
			.await
			.map_err(|failure| {
				if failure == Failure::Capacity {
					Failure::Ambiguous
				} else {
					failure
				}
			})
	}
	async fn automod(&self, guild: Id) -> Result<Outcome, Failure> {
		let bytes = self
			.read(&format!("/guilds/{guild}/auto-moderation/rules"), MAX_WIRE)
			.await?;
		wire::rules(&bytes, guild)
			.map(Outcome::Rules)
			.map_err(|_| Failure::ProtocolAt("AutoMod rules response was unsupported"))
	}
	async fn sounds(&self, guild: Id) -> Result<Outcome, Failure> {
		let bytes = self
			.read(&format!("/guilds/{guild}/soundboard-sounds"), SMALL)
			.await?;
		wire::sounds(&bytes)
			.map(Outcome::Sounds)
			.map_err(|_| Failure::ProtocolAt("Soundboard response was unsupported"))
	}
	async fn template(&self, guild: Id) -> Result<Option<Template>, Failure> {
		// Each row repeats the whole serialized server.
		let bytes = self
			.read(&format!("/guilds/{guild}/templates"), MAX_WIRE)
			.await?;
		wire::template(&bytes, guild).map_err(|_| Failure::Protocol)
	}
	async fn saved_template(&self, guild: Id, exists: bool) -> Result<Outcome, Failure> {
		let template = self.template(guild).await.map_err(unconfirmed)?;
		if template.is_some() != exists {
			return Err(Failure::Ambiguous);
		}
		Ok(Outcome::Template(template))
	}
	/// Current access settings with the features and form fields they were read from.
	async fn access(&self, guild: Id) -> Result<(Outcome, Vec<String>, Vec<Value>), Failure> {
		let (_, features) = self
			.admin_metadata(guild)
			.await?
			.checked_roles()
			.map_err(|_| Failure::Protocol)?;
		let fields = match self
			.read(
				&format!("/guilds/{guild}/member-verification?with_guild=false"),
				SMALL,
			)
			.await
		{
			Ok(bytes) => wire::form_fields(&bytes)
				.map_err(|_| Failure::ProtocolAt("Server rules response was unsupported"))?,
			// A server that never set up rules has no form.
			Err(Failure::Protocol) => Vec::new(),
			Err(failure) => return Err(failure),
		};
		let access = wire::access(&features, &fields).map_err(|_| Failure::Protocol)?;
		Ok((Outcome::Access(access), features, fields))
	}
	async fn save_access(&self, guild: Id, access: &Access) -> Result<Outcome, Failure> {
		use model::server_tools::MANUAL_APPROVAL;
		let (_, mut features, fields) = self.access(guild).await?;
		let mut written = false;
		if features.iter().any(|feature| feature == MANUAL_APPROVAL) != access.apply {
			features.retain(|feature| feature != MANUAL_APPROVAL);
			if access.apply {
				features.push(MANUAL_APPROVAL.into());
			}
			// A server object is larger than the other write answers.
			self.request_limited(
				Method::PATCH,
				&format!("/guilds/{guild}"),
				Some(json!({"features":features})),
				MAX_WIRE,
			)
			.await?;
			written = true;
		}
		self.write(
			Method::PATCH,
			&format!("/guilds/{guild}/member-verification"),
			Some(wire::form_body(access, fields)),
		)
		.await
		// The two routes are not transactional: a late failure leaves the first one applied.
		.map_err(|failure| {
			if written {
				unconfirmed(failure)
			} else {
				failure
			}
		})?;
		let (saved, _, _) = self.access(guild).await.map_err(unconfirmed)?;
		if !matches!(&saved, Outcome::Access(saved)
			if saved.apply == access.apply && saved.rules_required == access.rules_required)
		{
			return Err(Failure::Ambiguous);
		}
		Ok(saved)
	}
}
fn unconfirmed(failure: Failure) -> Failure {
	if failure.ends_session() {
		failure
	} else {
		Failure::Ambiguous
	}
}
fn encoded(value: &str) -> String {
	let mut out = String::with_capacity(value.len());
	for byte in value.bytes() {
		if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
			out.push(byte as char);
		} else {
			out.push_str(&format!("%{byte:02X}"));
		}
	}
	out
}
