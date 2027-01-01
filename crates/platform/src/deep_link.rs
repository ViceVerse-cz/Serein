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
	!url.is_empty() && url.len() <= 2048 && !url.bytes().any(|byte| byte == b'\n' || byte == b'\r')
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
pub fn command_line_url() -> Option<String> {
	std::env::args_os()
		.skip(1)
		.filter_map(|argument| argument.into_string().ok())
		.find(|argument| is_deep_link(argument))
}

fn is_deep_link(url: &str) -> bool {
	if !forwardable(url) {
		return false;
	}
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
