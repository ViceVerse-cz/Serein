//! Runs the HTTPS requests of `network` plugins off the UI thread.
//!
//! Requests run as tasks on the app's runtime, reach only the plugin's declared hosts at public
//! addresses, carry no cookies or Discord credentials and are bounded in time and bytes.
//! Finished results wait until the bridge can run the plugin again. At most [`MAX_HELD`]
//! requests, and [`extensions::MAX_FETCHES`] of one plugin, are running or waiting at once; a
//! request past that gets an immediate `cancelled` result unless [`MAX_ANSWERED`] such answers
//! are already waiting, when it gets none. In the offline demo every request is answered
//! `unavailable` without touching the network, and so is every request while Settings > Network
//! uses anything but a direct connection.
use std::{
	collections::{BTreeMap, VecDeque},
	future::Future,
	pin::Pin,
	sync::mpsc,
	time::Duration,
};

use extensions::{FetchError, FetchMethod, FetchRequest, FetchResult, MAX_FETCH_RESPONSE_BYTES};
use tokio::sync::watch;

/// Requests running or waiting for delivery across all plugins.
const MAX_HELD: usize = 8;
/// Immediate answers (`cancelled`, or `unavailable` offline) waiting for delivery beside the
/// `MAX_HELD` slots; past this, further requests get no answer.
const MAX_ANSWERED: usize = MAX_HELD * 2;
const TIMEOUT: Duration = Duration::from_secs(20);
/// Most DNS addresses a host may answer with; each one must be public.
const MAX_ADDRESSES: usize = 16;
const MAX_REDIRECTS: usize = 4;

/// What waits for a request: the asking run, so an earlier settings page load's request never
/// keeps a newer load waiting.
pub type Group = ui::RunKey;

/// A finished request for the plugin `id`, carrying what the caller stored with it.
pub struct Finished<C> {
	pub id: String,
	pub group: Group,
	pub context: C,
	pub result: FetchResult,
	access_bound: bool,
}

/// The run asking for requests.
pub struct Asker<'a> {
	pub id: &'a str,
	pub group: &'a Group,
	/// Whether the run's input holds data copied under the user's current access.
	pub access_bound: bool,
}

struct Sent<C> {
	finished: Finished<C>,
	generation: u64,
}

/// One group's requests that have not reported back.
struct Running {
	generation: u64,
	/// Requests still holding a slot, cancelled ones included.
	running: usize,
	/// Requests whose results will be delivered.
	owed: usize,
	/// Whether an owed request's input holds data copied under the user's current access.
	access_bound: bool,
	cancel: watch::Sender<bool>,
}

impl Running {
	/// Stops the group's requests; the new `generation` discards what they still send.
	fn cancel(&mut self, generation: u64) {
		self.cancel.send_replace(true);
		self.cancel = watch::channel(false).0;
		self.generation = generation;
		self.owed = 0;
		self.access_bound = false;
	}
}

pub struct Fetcher<C> {
	send: mpsc::Sender<Sent<C>>,
	receive: mpsc::Receiver<Sent<C>>,
	runtime: Option<tokio::runtime::Handle>,
	/// Admitted requests that [`Fetcher::launch`] has not let onto the network yet.
	queued: Vec<Pin<Box<dyn Future<Output = ()> + Send>>>,
	/// Results ready for delivery, each marked when it holds one of the `held` slots, which
	/// also count running requests.
	ready: VecDeque<(Finished<C>, bool)>,
	held: usize,
	/// Requests still running, by plugin and the group waiting for them.
	plugins: BTreeMap<String, BTreeMap<Group, Running>>,
	/// Set in the offline demo: nothing reaches the network.
	pub offline: bool,
	/// Source of generations; a result whose generation is no longer its group's is discarded.
	generations: u64,
}

impl<C> Default for Fetcher<C> {
	fn default() -> Self {
		let (send, receive) = mpsc::channel();
		Self {
			send,
			receive,
			runtime: None,
			queued: Vec::new(),
			ready: VecDeque::new(),
			held: 0,
			plugins: BTreeMap::new(),
			offline: false,
			generations: 0,
		}
	}
}

impl<C: Send + 'static> Fetcher<C> {
	/// Collects finished requests and frees the slots of discarded ones. Call every frame;
	/// requests can start only after the first call supplies the runtime.
	pub fn poll(&mut self, runtime: &tokio::runtime::Handle) {
		self.runtime.get_or_insert_with(|| runtime.clone());
		while let Ok(sent) = self.receive.try_recv() {
			let Sent {
				finished,
				generation,
			} = sent;
			let mut current = false;
			if let Some(groups) = self.plugins.get_mut(&finished.id) {
				if let Some(group) = groups.get_mut(&finished.group) {
					group.running -= 1;
					current = group.generation == generation;
					if current {
						group.owed -= 1;
					}
					if group.running == 0 {
						groups.remove(&finished.group);
					}
				}
				if groups.is_empty() {
					self.plugins.remove(&finished.id);
				}
			}
			if current {
				self.ready.push_back((finished, true));
			} else {
				self.held -= 1;
			}
		}
	}

	/// Admits `requests` for `asker`, to be sent by [`Fetcher::launch`]; each yields exactly one
	/// result from [`Fetcher::next`] unless its plugin or group is cancelled first. `context` is
	/// built once per request. Returns how many requests will get a result; the rest were
	/// dropped because too many answers wait.
	pub fn start(
		&mut self,
		asker: Asker,
		hosts: &[String],
		requests: Vec<FetchRequest>,
		mut context: impl FnMut() -> C,
		wake: impl Fn() + Clone + Send + 'static,
	) -> usize {
		let Asker {
			id,
			group,
			access_bound,
		} = asker;
		let mut admitted = 0;
		for request in requests {
			// One slow plugin cannot take every slot. Cancelled requests that have not stopped yet
			// only count toward `held`, so a replaced run does not refuse the one replacing it.
			let mine = self
				.plugins
				.get(id)
				.map_or(0, |groups| groups.values().map(|group| group.owed).sum())
				+ self
					.ready
					.iter()
					.filter(|(finished, counted)| *counted && finished.id == id)
					.count();
			let free = self.runtime.is_some()
				&& !self.offline
				&& self.held < MAX_HELD
				&& mine < extensions::MAX_FETCHES;
			if !free {
				// Answered at once and not held, so a burst cannot grow memory without bound.
				let answered = self.ready.iter().filter(|(_, counted)| !counted).count();
				if answered < MAX_ANSWERED {
					let error = if self.offline {
						FetchError::Unavailable
					} else {
						FetchError::Cancelled
					};
					let finished = Finished {
						id: id.to_owned(),
						group: group.clone(),
						context: context(),
						result: failure(&request.request_id, error),
						access_bound,
					};
					self.ready.push_back((finished, false));
					admitted += 1;
					wake();
				}
				continue;
			}
			let finished = Finished {
				id: id.to_owned(),
				group: group.clone(),
				context: context(),
				result: failure(&request.request_id, FetchError::Cancelled),
				access_bound,
			};
			self.held += 1;
			let generations = &mut self.generations;
			let running = self
				.plugins
				.entry(id.to_owned())
				.or_default()
				.entry(group.clone())
				.or_insert_with(|| {
					*generations += 1;
					Running {
						generation: *generations,
						running: 0,
						owed: 0,
						access_bound: false,
						cancel: watch::channel(false).0,
					}
				});
			running.running += 1;
			running.owed += 1;
			running.access_bound |= access_bound;
			let mut cancelled = running.cancel.subscribe();
			let generation = running.generation;
			let send = self.send.clone();
			let hosts = hosts.to_vec();
			let wake = wake.clone();
			self.queued.push(Box::pin(async move {
				// Sends a result even if the request panics, so its slot is always returned.
				let mut sent = Some(Sent {
					finished: Finished {
						result: failure(&request.request_id, FetchError::Unavailable),
						..finished
					},
					generation,
				});
				let deliver = Deliver {
					sent: &mut sent,
					send,
					wake,
				};
				let result = tokio::select! {
					biased;
					_ = cancelled.wait_for(|cancelled| *cancelled) => {
						failure(&request.request_id, FetchError::Cancelled)
					}
					outcome = tokio::time::timeout(TIMEOUT, exchange(&request, &hosts)) => {
						match outcome.unwrap_or(Err(FetchError::TimedOut)) {
							Ok((status, content_type, body)) => FetchResult {
								request_id: request.request_id.clone(),
								status: Some(status),
								content_type,
								body,
								error: None,
							},
							Err(error) => failure(&request.request_id, error),
						}
					}
				};
				if let Some(sent) = deliver.sent.as_mut() {
					sent.finished.result = result;
				}
				drop(deliver);
			}));
			admitted += 1;
		}
		admitted
	}

	/// Sends the requests admitted since the last call. Call it once the frame's clicks are
	/// handled: a request cancelled by then ends without connecting.
	pub fn launch(&mut self) {
		if let Some(runtime) = &self.runtime {
			for request in self.queued.drain(..) {
				runtime.spawn(request);
			}
		}
	}

	/// Stops plugin `id`'s requests and discards results it has not received yet.
	pub fn cancel(&mut self, id: &str) {
		self.cancel_where(|plugin, _| plugin == id);
	}

	/// Stops the requests of every plugin and group `stop` selects and discards their results.
	pub fn cancel_where(&mut self, stop: impl Fn(&str, &Group) -> bool) {
		self.stop(|id, group, _| stop(id, group));
	}

	/// Stops every plugin's requests, as when the account changes.
	pub fn cancel_all(&mut self) {
		self.stop(|_, _, _| true);
	}

	/// Stops the runs whose input holds data copied under access that changed, and returns the
	/// plugins and groups that were still owed a result.
	pub fn cancel_access_bound(&mut self) -> Vec<(String, Group)> {
		let running = self.plugins.iter().flat_map(|(id, groups)| {
			groups
				.iter()
				.filter(|(_, running)| running.owed > 0 && running.access_bound)
				.map(move |(group, _)| (id.clone(), group.clone()))
		});
		let ready = self
			.ready
			.iter()
			.filter(|(finished, _)| finished.access_bound)
			.map(|(finished, _)| (finished.id.clone(), finished.group.clone()));
		let owed: std::collections::BTreeSet<_> = running.chain(ready).collect();
		self.stop(|_, _, access_bound| access_bound);
		owed.into_iter().collect()
	}

	/// Stops what `stop` selects by plugin, group and whether it is access bound.
	fn stop(&mut self, stop: impl Fn(&str, &Group, bool) -> bool) {
		for (id, groups) in &mut self.plugins {
			for (group, running) in groups {
				if running.owed > 0 && stop(id, group, running.access_bound) {
					self.generations += 1;
					running.cancel(self.generations);
				}
			}
		}
		let held = &mut self.held;
		self.ready.retain(|(finished, counted)| {
			let keep = !stop(&finished.id, &finished.group, finished.access_bound);
			if !keep && *counted {
				*held -= 1;
			}
			keep
		});
	}

	/// Whether no request is running and no result waits for delivery.
	pub fn is_idle(&self) -> bool {
		self.held == 0 && self.ready.is_empty()
	}

	/// Whether plugin `id`'s `group` still has a request running or a result waiting.
	pub fn owes(&self, id: &str, group: &Group) -> bool {
		self.plugins
			.get(id)
			.and_then(|groups| groups.get(group))
			.is_some_and(|running| running.owed > 0)
			|| self
				.ready
				.iter()
				.any(|(finished, _)| finished.id == id && finished.group == *group)
	}

	/// The next finished result still owed to its plugin, if any. Call only when the result
	/// can be delivered; undelivered results keep their slot.
	pub fn next(&mut self) -> Option<Finished<C>> {
		let (finished, counted) = self.ready.pop_front()?;
		if counted {
			self.held -= 1;
		}
		Some(finished)
	}
}

/// Sends its result when dropped, including while a panicking request unwinds.
struct Deliver<'a, C, W: Fn()> {
	sent: &'a mut Option<Sent<C>>,
	send: mpsc::Sender<Sent<C>>,
	wake: W,
}

impl<C, W: Fn()> Drop for Deliver<'_, C, W> {
	fn drop(&mut self) {
		if let Some(sent) = self.sent.take() {
			let _ = self.send.send(sent);
			(self.wake)();
		}
	}
}

fn failure(request_id: &str, error: FetchError) -> FetchResult {
	FetchResult {
		request_id: request_id.to_owned(),
		status: None,
		content_type: None,
		body: String::new(),
		error: Some(error),
	}
}

/// What the next hop of a redirect sends, or `None` when the redirect must not be followed.
#[derive(Debug, PartialEq, Eq)]
struct Hop {
	method: FetchMethod,
	keep_body: bool,
}

/// Follows only real redirects. A body never crosses to another host, since it may carry the
/// plugin's secrets or the user's text.
fn redirect(status: u16, method: FetchMethod, cross_host: bool) -> Option<Hop> {
	match status {
		301 | 302 if method == FetchMethod::Post => Some(Hop {
			method: FetchMethod::Get,
			keep_body: false,
		}),
		303 => Some(Hop {
			method: FetchMethod::Get,
			keep_body: false,
		}),
		301 | 302 => Some(Hop {
			method,
			keep_body: false,
		}),
		307 | 308 if method == FetchMethod::Post && cross_host => None,
		307 | 308 => Some(Hop {
			method,
			keep_body: true,
		}),
		_ => None,
	}
}

/// The plugin's own headers, such as an API key, for one hop: none once any hop has left the
/// host it named, and no body type once a redirect turned the request into a bodyless one.
fn hop_headers(
	request: &FetchRequest,
	same_host: bool,
	has_body: bool,
) -> impl Iterator<Item = (&String, &String)> {
	request.headers.iter().filter(move |(name, _)| {
		same_host
			&& (has_body || request.body.is_none() || !name.eq_ignore_ascii_case("content-type"))
	})
}

/// Lookups still running, including ones whose request already timed out or was cancelled:
/// a system lookup cannot be stopped, so its permit is held until it returns.
static LOOKUPS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(MAX_HELD);

/// Resolves `host`, returning at most one address past [`MAX_ADDRESSES`].
async fn lookup(host: String) -> Result<Vec<std::net::SocketAddr>, FetchError> {
	let permit = LOOKUPS
		.acquire()
		.await
		.map_err(|_| FetchError::Unavailable)?;
	tokio::task::spawn_blocking(move || {
		let _permit = permit;
		std::net::ToSocketAddrs::to_socket_addrs(&(host.as_str(), 443))
			.map(|addresses| addresses.take(MAX_ADDRESSES + 1).collect())
	})
	.await
	.ok()
	.and_then(Result::ok)
	.ok_or(FetchError::Unavailable)
}

/// The pinned address check needs a direct connection, and a chosen proxy or bypass must not be
/// skipped silently, so any other route makes no request.
fn require_direct_route() -> Result<(), FetchError> {
	use client_core::network_bypass::{Route, current};
	if current().route == Route::Direct {
		Ok(())
	} else {
		Err(FetchError::Unavailable)
	}
}

async fn exchange(
	request: &FetchRequest,
	hosts: &[String],
) -> Result<(u16, Option<String>, String), FetchError> {
	let mut url = url::Url::parse(&request.url).map_err(|_| FetchError::Blocked)?;
	let mut method = request.method;
	let mut body = request.body.clone();
	let origin = extensions::https_host(&request.url);
	// Once a redirect leaves the named host, the plugin's headers never come back.
	let mut same_host = true;
	for _ in 0..=MAX_REDIRECTS {
		let host = extensions::https_host(url.as_str())
			.filter(|host| hosts.contains(host))
			.ok_or(FetchError::Blocked)?;
		require_direct_route()?;
		same_host &= origin.as_deref() == Some(host.as_str());
		let addresses = lookup(host.clone()).await?;
		// A longer answer is refused whole: every address must pass the check below.
		if addresses.is_empty()
			|| addresses.len() > MAX_ADDRESSES
			|| addresses
				.iter()
				.any(|address| !crate::extensions::public_ip(address.ip()))
		{
			return Err(FetchError::Blocked);
		}
		// Pin the checked addresses; each redirect is checked and resolved again.
		let client = wreq::Client::builder()
			.no_proxy()
			.no_gzip()
			.no_deflate()
			.no_brotli()
			.no_zstd()
			.https_only(true)
			.redirect(wreq::redirect::Policy::none())
			.resolve_to_addrs(host.clone(), addresses.iter().copied())
			.build()
			.map_err(|_| FetchError::Unavailable)?;
		let verb = match method {
			FetchMethod::Get => wreq::Method::GET,
			FetchMethod::Post => wreq::Method::POST,
		};
		let mut builder = client
			.request(verb, url.as_str())
			.header(wreq::header::ACCEPT_ENCODING, "identity");
		for (name, value) in hop_headers(request, same_host, body.is_some()) {
			builder = builder.header(name.as_str(), value.as_str());
		}
		if let Some(body) = &body {
			builder = builder.body(body.clone());
		}
		// The route may have changed during the lookup.
		require_direct_route()?;
		let response = builder.send().await.map_err(|_| FetchError::Unavailable)?;
		let status = response.status().as_u16();
		// The wire allows any three digits; plugins get only the standard range.
		if !(100..=599).contains(&status) {
			return Err(FetchError::Unavailable);
		}
		if matches!(status, 301 | 302 | 303 | 307 | 308) {
			let location = response
				.headers()
				.get(wreq::header::LOCATION)
				.and_then(|location| location.to_str().ok())
				.ok_or(FetchError::Blocked)?;
			let mut next = url.join(location).map_err(|_| FetchError::Blocked)?;
			next.set_fragment(None);
			let cross_host = extensions::https_host(next.as_str()) != Some(host);
			let hop = redirect(status, method, cross_host).ok_or(FetchError::Blocked)?;
			method = hop.method;
			if !hop.keep_body {
				body = None;
			}
			url = next;
			continue;
		}
		if response
			.headers()
			.get_all(wreq::header::CONTENT_ENCODING)
			.iter()
			.any(|encoding| {
				let encoding = encoding.as_bytes().trim_ascii();
				!encoding.is_empty() && !encoding.eq_ignore_ascii_case(b"identity")
			}) {
			return Err(FetchError::NotText);
		}
		if response
			.content_length()
			.is_some_and(|size| size > MAX_FETCH_RESPONSE_BYTES as u64)
		{
			return Err(FetchError::TooLarge);
		}
		let content_type = response
			.headers()
			.get(wreq::header::CONTENT_TYPE)
			.and_then(|value| value.to_str().ok())
			.filter(|value| value.len() <= 256 && !value.chars().any(char::is_control))
			.map(str::to_owned);
		let mut bytes = Vec::new();
		let mut stream = std::pin::pin!(response.bytes_stream());
		while let Some(chunk) = futures_util::StreamExt::next(&mut stream)
			.await
			.transpose()
			.map_err(|_| FetchError::Unavailable)?
		{
			if bytes.len().saturating_add(chunk.len()) > MAX_FETCH_RESPONSE_BYTES {
				return Err(FetchError::TooLarge);
			}
			bytes.extend_from_slice(&chunk);
		}
		let text = String::from_utf8(bytes).map_err(|_| FetchError::NotText)?;
		return Ok((status, content_type, text));
	}
	Err(FetchError::Blocked)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn request(url: &str) -> FetchRequest {
		FetchRequest {
			request_id: "r".into(),
			method: FetchMethod::Get,
			url: url.into(),
			headers: BTreeMap::new(),
			body: None,
		}
	}

	fn run() -> Group {
		Group {
			action: "run".into(),
			..Default::default()
		}
	}

	fn asker<'a>(id: &'a str, group: &'a Group) -> Asker<'a> {
		Asker {
			id,
			group,
			access_bound: true,
		}
	}

	/// Delivers results as their requests wake the caller, until none is outstanding.
	fn drain(
		fetcher: &mut Fetcher<()>,
		runtime: &tokio::runtime::Runtime,
		woken: &mpsc::Receiver<()>,
	) -> Vec<Finished<()>> {
		let mut delivered = Vec::new();
		fetcher.launch();
		loop {
			fetcher.poll(runtime.handle());
			while let Some(done) = fetcher.next() {
				delivered.push(done);
			}
			if fetcher.held == 0 && fetcher.plugins.is_empty() {
				return delivered;
			}
			woken.recv().unwrap();
		}
	}

	/// Nothing connects to a host the manifest did not declare or to a non-HTTPS URL.
	#[test]
	fn undeclared_hosts_are_blocked_before_connecting() {
		let runtime = tokio::runtime::Runtime::new().unwrap();
		let hosts = vec!["api.example.com".to_owned()];
		for url in ["https://other.example.com/", "http://api.example.com/"] {
			let blocked = runtime.block_on(exchange(&request(url), &hosts));
			assert_eq!(blocked, Err(FetchError::Blocked), "{url}");
		}
	}

	/// Redirects never carry a body to another host and only real redirect codes are followed.
	#[test]
	fn redirects_keep_bodies_on_their_host() {
		use FetchMethod::{Get, Post};
		let hop = |method, keep_body| Some(Hop { method, keep_body });
		assert_eq!(redirect(307, Post, false), hop(Post, true));
		assert_eq!(redirect(308, Post, true), None);
		assert_eq!(redirect(302, Post, true), hop(Get, false));
		assert_eq!(redirect(303, Get, false), hop(Get, false));
		assert_eq!(redirect(308, Get, true), hop(Get, true));
		// Headers: an API key goes only to the named host, and a body type only with a body.
		let request = |method, body: Option<&str>, headers: &[(&str, &str)]| FetchRequest {
			request_id: "r".into(),
			method,
			url: "https://api.example.com/".into(),
			headers: headers
				.iter()
				.map(|(name, value)| ((*name).into(), (*value).into()))
				.collect(),
			body: body.map(Into::into),
		};
		let post = request(
			Post,
			Some("{}"),
			&[
				("Authorization", "Bearer key"),
				("Content-Type", "application/json"),
			],
		);
		let names = |request: &FetchRequest, same_host, has_body| -> Vec<String> {
			hop_headers(request, same_host, has_body)
				.map(|(name, _)| name.clone())
				.collect()
		};
		assert_eq!(names(&post, true, true), ["Authorization", "Content-Type"]);
		assert_eq!(names(&post, true, false), ["Authorization"]);
		assert!(names(&post, false, true).is_empty());
		// A bodyless request keeps a content type the plugin chose itself.
		let get = request(Get, None, &[("Content-Type", "text/plain")]);
		assert_eq!(names(&get, true, false), ["Content-Type"]);
	}

	/// A plugin holds at most its share of the slots and requests past the limits get an
	/// immediate `cancelled` result; leaving the account discards every pending result, and
	/// every slot comes back afterwards.
	#[test]
	fn cancelled_and_overflowing_requests_return_their_slots() {
		let runtime = tokio::runtime::Runtime::new().unwrap();
		let (wake, woken) = mpsc::channel();
		let wake = move || {
			let _ = wake.send(());
		};
		let mut fetcher = Fetcher::<()>::default();
		fetcher.poll(runtime.handle());
		let urls = |count| {
			(0..count)
				.map(|_| request("http://api.example.com/"))
				.collect()
		};
		fetcher.start(
			asker("busy", &run()),
			&[],
			urls(extensions::MAX_FETCHES + 1),
			|| (),
			wake.clone(),
		);
		assert_eq!(fetcher.held, extensions::MAX_FETCHES);
		fetcher.start(
			asker("other", &run()),
			&[],
			urls(MAX_HELD),
			|| (),
			wake.clone(),
		);
		assert_eq!(fetcher.held, MAX_HELD);
		let answered: Vec<_> = fetcher
			.ready
			.iter()
			.map(|(done, _)| done.id.as_str())
			.collect();
		assert_eq!(answered, ["busy", "other", "other", "other", "other"]);
		// Past the answer limit, requests are dropped and the caller learns it.
		let room = MAX_ANSWERED - answered.len();
		let admitted = fetcher.start(
			asker("other", &run()),
			&[],
			urls(room + 1),
			|| (),
			wake.clone(),
		);
		assert_eq!(admitted, room);
		assert_eq!(
			fetcher.start(asker("other", &run()), &[], urls(1), || (), wake.clone()),
			0
		);
		// A waiting window counts only its own group's requests.
		assert!(fetcher.owes("busy", &run()));
		assert!(!fetcher.owes("busy", &Group::default()));
		assert_eq!(
			fetcher.cancel_access_bound(),
			[("busy".into(), run()), ("other".into(), run())]
		);
		// Nothing is owed any more, even before the cancelled requests return their slots.
		assert!(fetcher.cancel_access_bound().is_empty());
		assert!(drain(&mut fetcher, &runtime, &woken).is_empty());
		fetcher.start(asker("other", &run()), &[], urls(1), || (), wake.clone());
		let delivered = drain(&mut fetcher, &runtime, &woken);
		assert_eq!(delivered.len(), 1);
		assert_eq!(delivered[0].result.error, Some(FetchError::Blocked));
		assert_eq!(fetcher.held, 0);
		assert!(fetcher.plugins.is_empty());
		// A cancelled run leaves the plugin's whole share to the run replacing it at once.
		fetcher.start(
			asker("other", &run()),
			&[],
			urls(extensions::MAX_FETCHES),
			|| (),
			wake.clone(),
		);
		// Cancelled before it was let out, so a replaced run's request never connects.
		assert_eq!(fetcher.queued.len(), extensions::MAX_FETCHES);
		fetcher.cancel("other");
		fetcher.start(
			asker("other", &run()),
			&[],
			urls(extensions::MAX_FETCHES),
			|| (),
			wake.clone(),
		);
		assert!(fetcher.ready.is_empty());
		let delivered = drain(&mut fetcher, &runtime, &woken);
		assert_eq!(delivered.len(), extensions::MAX_FETCHES);
		// Cancelling one settings page load leaves the same action's newer load alone.
		let page = |load| Group {
			action: "page".into(),
			load: Some(load),
			..Default::default()
		};
		fetcher.start(asker("other", &page(1)), &[], urls(1), || (), wake.clone());
		fetcher.start(asker("other", &page(2)), &[], urls(1), || (), wake.clone());
		fetcher.cancel_where(|_, group| group.load == Some(1));
		assert!(!fetcher.owes("other", &page(1)));
		let delivered = drain(&mut fetcher, &runtime, &woken);
		assert_eq!(delivered.len(), 1);
		assert_eq!(delivered[0].group, page(2));
		assert_eq!(fetcher.held, 0);
		// The offline demo answers without starting anything.
		fetcher.offline = true;
		fetcher.start(asker("other", &run()), &[], urls(1), || (), wake);
		assert!(fetcher.plugins.is_empty());
		let offline = fetcher.next().unwrap();
		assert_eq!(offline.result.error, Some(FetchError::Unavailable));
	}
}
