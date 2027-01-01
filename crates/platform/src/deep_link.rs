//! Deep links handed to the running instance by the OS or a forwarded launch.
//!
//! macOS delivers `discord://` URLs as Apple Events; Windows and Linux forward a URL from a
//! second process over their single-instance channel. All of them land in one bounded queue so
//! the UI can open them once it is signed in and connected, and so a burst of links cannot
//! grow memory without limit.

use std::collections::VecDeque;
use std::sync::Mutex;

const MAX_LINKS: usize = 16;
/// Deep links are short route strings; this also bounds a malformed caller.
const MAX_BYTES: usize = 16 * 1024;

static QUEUE: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

fn lock() -> std::sync::MutexGuard<'static, VecDeque<String>> {
	QUEUE
		.lock()
		.unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Whether a candidate can ever be queued or forwarded: non-empty, within the byte bound
/// every transport enforces, and free of CR/LF (the IPC framing terminator — one inside
/// means the payload was truncated or coalesced). Fresh launches, both single-instance
/// forwarders, and the queue all share this one rule so an oversized or malformed link is
/// rejected — and, on the fresh-launch path, reported — at the door instead of after the
/// primary has been told the launch was forwarded.
pub fn forwardable(url: &str) -> bool {
	if url == REJECTED {
		return true;
	}
	!url.is_empty() && url.len() <= 2048 && !url.bytes().any(|byte| byte == b'\n' || byte == b'\r')
}

/// A stand-in queued in place of a candidate no transport can carry, so the UI still
/// reports it through the usual not-a-chat toast instead of the link vanishing with no
/// feedback. It is deliberately not a chat route (the UI validator rejects it), carries
/// no user data, and is the only oversized-shaped string `forwardable` accepts.
pub const REJECTED: &str = "discord://rejected";

/// The value to queue or forward for a candidate: itself when [`forwardable`], otherwise
/// [`REJECTED`] — a bounded rejection signal in place of dropping the link silently.
pub fn queued_form(url: &str) -> String {
	if forwardable(url) {
		url.to_owned()
	} else {
		REJECTED.to_owned()
	}
}

/// Queue a URL for the UI. Duplicates of the pending link and an over-full queue drop the
/// oldest entry; the caller still gets its show-window request.
pub fn offer(url: String) {
	if !forwardable(&url) {
		return;
	}
	let mut queue = lock();
	if queue.back().is_some_and(|last| last == &url) {
		return;
	}
	// Evict oldest entries until the new link fits both limits; removing one entry can still
	// leave a queue of many full-sized links over the byte budget.
	loop {
		let bytes: usize = queue.iter().map(String::len).sum();
		if queue.len() < MAX_LINKS && bytes + url.len() <= MAX_BYTES {
			break;
		}
		if queue.pop_front().is_none() {
			break;
		}
	}
	queue.push_back(url);
}

/// Take the next queued URL, if any.
pub fn take() -> Option<String> {
	lock().pop_front()
}

/// The first command-line argument that looks like a Discord chat link, for `open -a Serein
/// <url>` and protocol handlers that launch a fresh process with the URL as an argument.
/// A candidate that fails [`forwardable`] is returned as [`queued_form`] (i.e. the
/// [`REJECTED`] stand-in) rather than filtered out, so it still reaches the UI's
/// invalid-link report instead of vanishing.
pub fn command_line_url() -> Option<String> {
	std::env::args_os()
		.skip(1)
		.filter_map(|argument| argument.into_string().ok())
		.find_map(|argument| {
			if is_deep_link(&argument) {
				Some(argument)
			} else if looks_like_deep_link(&argument) {
				Some(crate::deep_link::queued_form(&argument))
			} else {
				None
			}
		})
}

/// Scheme/host shape of a Discord chat link, ignoring size and CR/LF, so an oversized or
/// framing-tainted candidate is still recognized as a link the user asked to open.
fn looks_like_deep_link(url: &str) -> bool {
	if let Some((scheme, rest)) = url.split_once("://")
		&& (scheme.eq_ignore_ascii_case("discord") || scheme.eq_ignore_ascii_case("discordapp"))
		&& !rest.is_empty()
	{
		return true;
	}
	let Ok(parsed) = url::Url::parse(url) else {
		return false;
	};
	if parsed.scheme() != "https" {
		return false;
	}
	const HOSTS: &[&str] = &[
		"discord.com",
		"www.discord.com",
		"ptb.discord.com",
		"canary.discord.com",
		"discordapp.com",
		"www.discordapp.com",
		"ptb.discordapp.com",
		"canary.discordapp.com",
	];
	parsed.host_str().is_some_and(|host| {
		HOSTS
			.iter()
			.any(|allowed| host.eq_ignore_ascii_case(allowed))
	}) && parsed.path().starts_with("/channels/")
}

fn is_deep_link(url: &str) -> bool {
	forwardable(url) && looks_like_deep_link(url)
}
