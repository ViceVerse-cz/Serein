use std::{
	fmt,
	sync::{Arc, OnceLock},
};
use zeroize::Zeroizing;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthState {
	Unauthenticated,
	Authenticating,
	Challenged,
	Authenticated,
	Expired,
	Failed,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Failure {
	#[error("Session expired; authenticated traffic stopped")]
	Expired,
	#[error("Verification challenge unsupported; complete it in an official flow")]
	Challenged,
	#[error(
		"Discord restricted this account; authenticated traffic stopped; check the official client"
	)]
	AccountRestricted,
	#[error("Discord blocked this client request; connection stopped; check the official client")]
	ServiceBlocked,
	#[error("Permission denied")]
	Forbidden,
	#[error("Rate limited; wait for the service cooldown before retrying")]
	RateLimited,
	#[error("Connection failed; no automatic write retry")]
	Network,
	#[error("Outcome unknown; inspect the conversation before a deliberate retry")]
	Ambiguous,
	#[error("Service response rejected or incompatible")]
	Protocol,
	// Only compile-time labels are allowed here, never remote text, IDs or decode errors.
	#[error("{0}")]
	ProtocolAt(&'static str),
	#[error("Safe session capacity exceeded; connection stopped")]
	Capacity,
	// Fixed local labels only; never include remote payloads or account identifiers.
	#[error("{0}")]
	CapacityAt(&'static str),
	#[error("Only an owner-supplied normal-user session is supported")]
	InvalidCredential,
}
/// Shown when Linux has no usable WebKitGTK for a login or verification window; the interface
/// translates it.
pub const WEBKIT_MISSING: &str =
	"WebKitGTK 6.0 is needed to open this window. Install it and try again.";
impl Failure {
	pub fn protocol_at(self, stage: &'static str) -> Self {
		if self == Self::Protocol {
			Self::ProtocolAt(stage)
		} else {
			self
		}
	}
	pub fn label(self) -> &'static str {
		match self {
			Self::Expired => "Your session expired. Sign in again.",
			Self::Challenged => {
				"Discord asked for a security check Serein cannot complete. Finish it in the official client."
			}
			Self::Forbidden => "Permission denied",
			Self::AccountRestricted => {
				"Discord needs attention on your account. Check the official client."
			}
			Self::ServiceBlocked => "Discord blocked this request. Check the official client.",
			Self::RateLimited => "Rate limited. Wait a moment and try again.",
			Self::Network => "Connection failed",
			Self::Ambiguous => {
				"Could not confirm that it went through. Check the official client before retrying."
			}
			Self::Protocol => "Discord sent a response Serein cannot read.",
			Self::ProtocolAt(stage) | Self::CapacityAt(stage) => stage,
			Self::Capacity => "Too much data to handle safely. Connection stopped.",
			Self::InvalidCredential => "That is not a valid user session.",
		}
	}
	pub fn ends_session(self) -> bool {
		matches!(
			self,
			Self::Expired
				| Self::AccountRestricted
				| Self::ServiceBlocked
				| Self::Challenged
				| Self::Capacity
				| Self::CapacityAt(_)
				| Self::InvalidCredential
		)
	}
}
/// Which response ended a session as expired, for the copyable failure report. `source` is a
/// fixed label; `route` keeps only static path words, never IDs, invite codes, queries or
/// remote text. `code` is the response's numeric JSON error code, which tells one 401 from another.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Expiry {
	pub source: &'static str,
	pub code: Option<u32>,
	pub route: Option<Box<str>>,
}
impl fmt::Display for Expiry {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(self.source)?;
		if let Some(code) = self.code {
			write!(f, " code {code}")?;
		}
		match &self.route {
			Some(route) => write!(f, " on {route}"),
			None => Ok(()),
		}
	}
}
/// Shared between the transports and the app; the first recorded cause wins.
pub type ExpirySlot = Arc<OnceLock<Expiry>>;
/// Intentionally neither Clone nor Serialize. Exposure is limited to transport adapters.
pub struct SessionSecret(Zeroizing<String>);
impl SessionSecret {
	pub fn from_owner_input(value: String) -> Result<Self, Failure> {
		let input = Zeroizing::new(value);
		// Browser storage shows the token JSON-quoted; pasting it verbatim would be rejected as expired.
		let trimmed = input.trim();
		let value = trimmed
			.strip_prefix('"')
			.and_then(|inner| inner.strip_suffix('"'))
			.unwrap_or(trimmed);
		if value.len() < 16
			|| value.len() > 2048
			|| value.starts_with("Bot ")
			|| value.starts_with("Bearer ")
			|| !value.bytes().all(|b| b.is_ascii_graphic())
		{
			return Err(Failure::InvalidCredential);
		}
		Ok(Self(Zeroizing::new(value.to_owned())))
	}
	pub fn expose(&self) -> &str {
		&self.0
	}
	/// The account a user token names in its first segment, base64 of the decimal user ID
	/// (unofficial layout). Only picks local data to show early; READY decides the account.
	pub fn account_hint(&self) -> Option<model::Id> {
		let encoded = self.0.split('.').next()?.trim_end_matches('=');
		// A user ID has at most 20 digits, so 28 base64 characters.
		if encoded.is_empty() || encoded.len() > 28 {
			return None;
		}
		let mut digits = Vec::with_capacity(21);
		let (mut bits, mut width) = (0u32, 0u32);
		for byte in encoded.bytes() {
			let value = match byte {
				b'A'..=b'Z' => byte - b'A',
				b'a'..=b'z' => byte - b'a' + 26,
				b'0'..=b'9' => byte - b'0' + 52,
				b'+' | b'-' => 62,
				b'/' | b'_' => 63,
				_ => return None,
			};
			bits = (bits << 6) | u32::from(value);
			width += 6;
			if width >= 8 {
				width -= 8;
				digits.push((bits >> width) as u8);
				bits &= (1 << width) - 1;
			}
		}
		let text = std::str::from_utf8(&digits).ok()?;
		if text.is_empty() || text.len() > 20 || !text.bytes().all(|b| b.is_ascii_digit()) {
			return None;
		}
		text.parse().ok().filter(|id| *id != 0).map(model::Id)
	}
}
impl fmt::Debug for SessionSecret {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str("SessionSecret([REDACTED])")
	}
}
#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn secret_is_redacted_and_header_injection_rejected() {
		let contextual = Failure::Protocol.protocol_at("Synthetic stage");
		assert_eq!(contextual.label(), "Synthetic stage");
		let capacity = Failure::CapacityAt("Synthetic capacity limit");
		assert_eq!(capacity.label(), "Synthetic capacity limit");
		assert!(capacity.ends_session());
		for failure in [
			Failure::Expired,
			Failure::Challenged,
			Failure::Forbidden,
			Failure::RateLimited,
			Failure::Network,
			Failure::Capacity,
			capacity,
			contextual,
		] {
			assert_eq!(failure.protocol_at("Other stage"), failure);
		}
		let secret = SessionSecret::from_owner_input("SYNTHETIC_SECRET_MARKER".into()).unwrap();
		assert!(!format!("{secret:?}").contains("SYNTHETIC"));
		for pasted in ["\"SYNTHETIC_SECRET_MARKER\"", " SYNTHETIC_SECRET_MARKER\n"] {
			let secret = SessionSecret::from_owner_input(pasted.into()).unwrap();
			assert_eq!(secret.expose(), "SYNTHETIC_SECRET_MARKER");
		}
		// Synthetic token: base64("123456789012345678") then two filler segments.
		let token = SessionSecret::from_owner_input(
			"MTIzNDU2Nzg5MDEyMzQ1Njc4.SYNTH.SYNTHETIC_FILLER".into(),
		)
		.unwrap();
		assert_eq!(
			token.account_hint(),
			Some(model::Id(123_456_789_012_345_678))
		);
		for value in [
			"SYNTHETIC_SECRET_MARKER",
			"bm90LWRpZ2l0cw.SYNTH.SYNTHETIC_FILLER",
			"MA.SYNTH.SYNTHETIC_FILLER_MARKER",
			"OTk5OTk5OTk5OTk5OTk5OTk5OTk5.SYNTH.SYNTHETIC",
		] {
			let secret = SessionSecret::from_owner_input(value.into()).unwrap();
			assert_eq!(secret.account_hint(), None, "{value}");
		}
		for value in [
			"Bot SYNTHETIC_SECRET",
			"Bearer SYNTHETIC_SECRET",
			"SYNTHETIC\r\nAuthorization: injected",
		] {
			assert!(SessionSecret::from_owner_input(value.into()).is_err());
		}
	}
}
