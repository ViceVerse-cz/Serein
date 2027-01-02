//! Local Rich Presence: Discord-compatible IPC and WebSocket transports plus opt-in
//! detection of running games. Everything here is off until activity sharing is enabled.
use discord_api::{
	detectable::{Game, Index},
	external_assets::external_image_url,
	rpc::Metadata,
};
use discord_protocol::rpc::{self, Activity, Request};
use eframe::egui;
use futures_util::{SinkExt, StreamExt};
use model::{
	Id, User,
	registered_games::{RegisteredGame, RunningGame},
};
use std::{future::Future, io, net::Ipv4Addr, path::PathBuf, sync::Arc, time::Duration};
use tokio::{
	io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
	net::{TcpListener, TcpStream},
	sync::{mpsc, watch},
	task::JoinSet,
	time::{Instant, timeout},
};
use tokio_tungstenite::{
	WebSocketStream,
	tungstenite::{
		Message,
		handshake::server::{ErrorResponse, Request as Handshake, Response},
		protocol::WebSocketConfig,
	},
};

mod custom;

pub type Detection = Result<Vec<model::RichActivity>, &'static str>;
const MAX_CLIENTS: usize = 8;
/// Two images per activity, and a client normally repeats the same pair.
const MAX_EXTERNAL_CACHE: usize = 8;
/// Artwork uploaded while a game runs is picked up, without polling Discord per update.
const ASSET_REFRESH: Duration = Duration::from_secs(60);
const SCAN_INTERVAL: Duration = Duration::from_secs(10);
/// Minimum wait before a connection retries an application lookup that failed.
const LOOKUP_RETRY: Duration = Duration::from_secs(5);
/// Origins Discord's own RPC WebSocket accepts. A native client sends no origin at all.
const WEB_ORIGINS: [&str; 6] = [
	"https://discord.com",
	"https://ptb.discord.com",
	"https://canary.discord.com",
	"https://discordapp.com",
	"https://ptb.discordapp.com",
	"https://canary.discordapp.com",
];
const INVALID: &str = "A game sent activity that could not be read.";

type Update = (usize, Option<Activity>);

/// The credential-free and account lookups a session may perform, so tests never reach Discord.
trait Applications: Clone + Send + Sync + 'static {
	fn metadata(&self, id: Id) -> impl Future<Output = Result<Metadata, &'static str>> + Send;
	/// Registered artwork only; used again when a key was uploaded after the game connected.
	fn assets(
		&self,
		id: Id,
	) -> impl Future<Output = Result<Vec<discord_api::rpc::Asset>, &'static str>> + Send;
	/// Ask Discord to proxy caller-supplied image URLs. Serein never fetches them itself.
	fn external(
		&self,
		id: Id,
		urls: &[String],
	) -> impl Future<Output = Result<Vec<String>, &'static str>> + Send;
	fn detectable(&self) -> impl Future<Output = Result<Vec<Game>, &'static str>> + Send;
}

/// One routed REST adapter and one shared rate-limit cooldown for a sharing session.
#[derive(Clone)]
struct Service {
	cooldown: Arc<tokio::sync::Mutex<Instant>>,
	api: Arc<discord_api::DiscordApi>,
}
impl Applications for Service {
	async fn metadata(&self, id: Id) -> Result<Metadata, &'static str> {
		let client = self
			.api
			.rest_client()
			.await
			.map_err(|_| "Game application lookup is unavailable.")?;
		discord_api::rpc::metadata(&client, &mut *self.cooldown.lock().await, id).await
	}
	async fn assets(&self, id: Id) -> Result<Vec<discord_api::rpc::Asset>, &'static str> {
		let client = self
			.api
			.rest_client()
			.await
			.map_err(|_| "Game artwork lookup is unavailable.")?;
		discord_api::rpc::assets(&client, &mut *self.cooldown.lock().await, id).await
	}
	async fn external(&self, id: Id, urls: &[String]) -> Result<Vec<String>, &'static str> {
		self.api
			.external_assets(id, urls)
			.await
			.map_err(|_| "Discord could not prepare the game's artwork.")
	}
	async fn detectable(&self) -> Result<Vec<Game>, &'static str> {
		let client = self
			.api
			.rest_client()
			.await
			.map_err(|_| "Game detection is unavailable.")?;
		let bytes =
			discord_api::detectable::download_list(&client, &mut *self.cooldown.lock().await)
				.await?;
		// Several megabytes of JSON must never be parsed on a runtime worker.
		tokio::task::spawn_blocking(move || discord_api::detectable::decode(&bytes))
			.await
			.map_err(|_| "The detectable game list is unavailable.")?
	}
}

/// The user's registered games in, and the scanned "Current Game" out.
pub struct Registered {
	pub games: watch::Receiver<Vec<RegisteredGame>>,
	pub current: watch::Sender<Option<RunningGame>>,
}

/// Sharing owns the listeners and all clients. Dropping it cancels every pending operation.
pub async fn run(
	sharing: (
		watch::Receiver<bool>,
		watch::Receiver<Option<extensions::CustomRichPresence>>,
		Registered,
	),
	activity: watch::Sender<Vec<Activity>>,
	report: watch::Sender<Detection>,
	invites: watch::Sender<Option<(u64, String)>>,
	ctx: egui::Context,
	user: User,
	api: Arc<discord_api::DiscordApi>,
) {
	let (enabled, custom_requests, registered) = sharing;
	let registered = &registered;
	run_enabled(enabled, &activity, &report, &ctx, || async {
		let _clear = ClearCurrent(&registered.current);
		let service = Service {
			cooldown: Arc::new(tokio::sync::Mutex::new(Instant::now())),
			api: api.clone(),
		};
		let (detected_send, mut detected) = watch::channel(Vec::new());
		let (detected_report_send, mut detected_report) = watch::channel(Ok(Vec::new()));
		let (custom_send, mut custom_report) = watch::channel(Ok(None));
		let _custom = Abort(tokio::spawn(custom::run(
			custom_requests.clone(),
			custom_send,
			service.clone(),
		)));
		let listener = listen(
			&detected_send,
			&detected_report_send,
			&invites,
			&ctx,
			&user,
			&service,
			registered,
		);
		tokio::pin!(listener);
		let mut listening = true;
		loop {
			tokio::select! {
				result = &mut listener, if listening => {
					listening = false;
					detected_send.send_replace(Vec::new());
					let _ = detected_report_send.send_replace(result.map(|()| Vec::new()));
				}
				result = detected.changed() => { if result.is_err() { return Ok(()); } }
				result = detected_report.changed() => { if result.is_err() { return Ok(()); } }
				result = custom_report.changed() => { if result.is_err() { return Ok(()); } }
			}
			let custom = custom_report.borrow_and_update().clone();
			let (latest, display) = match custom {
				Ok(Some(value)) => {
					let display = display_activity(&value);
					(vec![value], Ok(vec![display]))
				}
				Ok(None) => (
					detected.borrow_and_update().clone(),
					detected_report.borrow_and_update().clone(),
				),
				Err(error) => (Vec::new(), Err(error)),
			};
			activity.send_if_modified(|current| {
				if *current == latest {
					false
				} else {
					*current = latest;
					true
				}
			});
			let _ = report.send_replace(display);
			ctx.request_repaint();
		}
	})
	.await;
}
async fn run_enabled<F, Fut>(
	mut enabled: watch::Receiver<bool>,
	activity: &watch::Sender<Vec<Activity>>,
	report: &watch::Sender<Detection>,
	ctx: &egui::Context,
	start: F,
) where
	F: Fn() -> Fut,
	Fut: std::future::Future<Output = Result<(), &'static str>>,
{
	loop {
		activity.send_replace(Vec::new());
		let _ = report.send_replace(Ok(Vec::new()));
		ctx.request_repaint();
		while !*enabled.borrow_and_update() {
			if enabled.changed().await.is_err() {
				return;
			}
		}
		tokio::select! {
			biased;
			_ = enabled.changed() => {},
			result = start() => {
				if let Err(error) = result {
					activity.send_replace(Vec::new());
					let _ = report.send_replace(Err(error));
					ctx.request_repaint();
				}
				// Do not repeatedly bind or retry failed metadata/service operations.
				if enabled.changed().await.is_err() { return; }
			}
		}
		if enabled.has_changed().is_err() {
			activity.send_replace(Vec::new());
			let _ = report.send_replace(Ok(Vec::new()));
			return;
		}
	}
}

/// A stopped scanner no longer knows what runs, so the settings page must not claim it.
struct ClearCurrent<'a>(&'a watch::Sender<Option<RunningGame>>);
impl Drop for ClearCurrent<'_> {
	fn drop(&mut self) {
		self.0.send_replace(None);
	}
}

/// Aborts the scanner when the sharing session ends or the toggle is turned off.
struct Abort(tokio::task::JoinHandle<()>);
impl Drop for Abort {
	fn drop(&mut self) {
		self.0.abort();
	}
}

async fn listen<A: Applications>(
	activity: &watch::Sender<Vec<Activity>>,
	report: &watch::Sender<Detection>,
	invites: &watch::Sender<Option<(u64, String)>>,
	ctx: &egui::Context,
	user: &User,
	service: &A,
	registered: &Registered,
) -> Result<(), &'static str> {
	let mut listener = platform::game_activity::Listener::bind().map_err(
		|_| "Game activity is unavailable. Close other Discord clients, then turn sharing off and on.",
	)?;
	// Browser and Electron clients speak the same RPC over localhost. Its absence is not fatal.
	let web = bind_web().await;
	let (send, mut receive) = mpsc::channel::<Update>(16);
	let (invite_send, mut invite_receive) = mpsc::channel::<String>(4);
	let (scan_send, mut scan_receive) = mpsc::channel::<Option<Activity>>(4);
	let mut workers = JoinSet::new();
	let mut slots = [false; MAX_CLIENTS];
	let mut values: [Option<(Instant, Activity)>; MAX_CLIENTS] = std::array::from_fn(|_| None);
	let mut scanned = None;
	let mut next_accept_ipc = Instant::now();
	let mut next_accept_web = Instant::now();
	let mut invite_count = 0;
	let _scanner = Abort(tokio::spawn(scan(
		service.clone(),
		scan_send,
		registered.games.clone(),
		registered.current.clone(),
		ctx.clone(),
	)));
	loop {
		tokio::select! {
			// An admission interval also bounds credential-free metadata requests (two per client).
			accepted = async {
				tokio::time::sleep_until(next_accept_ipc).await;
				listener.accept().await
			}, if workers.len() < MAX_CLIENTS => {
				let stream = accepted.map_err(|_| "Game activity stopped. Turn sharing off and on to retry.")?;
				next_accept_ipc = Instant::now() + Duration::from_secs(5);
				let slot = claim(&mut slots);
				let (send, user, service, invites) = (send.clone(), user.clone(), service.clone(), invite_send.clone());
				workers.spawn(async move {
					(slot, serve_ipc(stream, &user, send, slot, invites, &service).await)
				});
			},
			accepted = async {
				match &web {
					Some(listener) => {
						tokio::time::sleep_until(next_accept_web).await;
						listener.accept().await.map(Some)
					}
					// Never resolves: an unavailable WebSocket port must not spin this loop.
					None => std::future::pending().await,
				}
			}, if workers.len() < MAX_CLIENTS => {
				next_accept_web = Instant::now() + Duration::from_secs(5);
				let Ok(Some((stream, peer))) = accepted else { continue };
				if !peer.ip().is_loopback() { continue; }
				let slot = claim(&mut slots);
				let (send, user, service, invites) = (send.clone(), user.clone(), service.clone(), invite_send.clone());
				workers.spawn(async move {
					(slot, serve_web(stream, &user, send, slot, invites, &service).await)
				});
			},
			Some((slot, value)) = receive.recv() => {
				values[slot] = value.map(|value| (Instant::now(), value));
				publish(&values, &scanned, activity, report, ctx);
			},
			Some(value) = scan_receive.recv() => {
				scanned = value;
				publish(&values, &scanned, activity, report, ctx);
			},
			Some(code) = invite_receive.recv() => {
				invite_count += 1;
				let _ = invites.send_replace(Some((invite_count, code)));
				ctx.request_repaint();
			},
			Some(result) = workers.join_next(), if !workers.is_empty() => {
				let (slot, result) = result.map_err(|_| "Game activity stopped. Turn sharing off and on to retry.")?;
				// Drain accepted updates before retiring the slot so an old update cannot revive it.
				while let Ok((index, value)) = receive.try_recv() {
					values[index] = value.map(|value| (Instant::now(), value));
				}
				slots[slot] = false;
				values[slot] = None;
				publish(&values, &scanned, activity, report, ctx);
				if let Err(error) = result && activity.borrow().is_empty() {
					let _ = report.send_replace(Err(error)); ctx.request_repaint();
				}
			}
		}
	}
}

fn claim(slots: &mut [bool; MAX_CLIENTS]) -> usize {
	let slot = slots
		.iter()
		.position(|used| !used)
		.expect("bounded client slots");
	slots[slot] = true;
	slot
}

/// Discord's RPC WebSocket range. Every slot being taken only disables this transport.
async fn bind_web() -> Option<TcpListener> {
	for port in 6463..=6472 {
		if let Ok(listener) = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await {
			return Some(listener);
		}
	}
	None
}

/// Every connected game or app, newest first, then the scanned game and the newest listening
/// client. RPC has richer information than process detection, so it leads and replaces a
/// scanned duplicate. Two windows of one app are one row.
fn selected_activities(
	values: &[Option<(Instant, Activity)>; MAX_CLIENTS],
	scanned: Option<&Activity>,
) -> Vec<Activity> {
	let mut clients: Vec<_> = values.iter().flatten().collect();
	clients.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
	let (listening, apps): (Vec<_>, Vec<_>) = clients
		.into_iter()
		.map(|(_, activity)| activity)
		.partition(|activity| activity.kind == 2);
	let mut rows: Vec<Activity> = Vec::new();
	for activity in apps.into_iter().chain(scanned) {
		if rows.len() < client_core::presence::MAX_LOCAL_APPS
			&& !rows.iter().any(|row| same_app(row, activity))
		{
			rows.push(activity.clone());
		}
	}
	rows.extend(listening.first().copied().cloned());
	rows
}

/// A game may connect under another application than the one Discord's list detects it by.
fn same_app(a: &Activity, b: &Activity) -> bool {
	(a.application_id.0 != 0 && a.application_id == b.application_id)
		|| a.name.trim().to_lowercase() == b.name.trim().to_lowercase()
}

fn publish(
	values: &[Option<(Instant, Activity)>; MAX_CLIENTS],
	scanned: &Option<Activity>,
	activity: &watch::Sender<Vec<Activity>>,
	report: &watch::Sender<Detection>,
	ctx: &egui::Context,
) {
	let latest = selected_activities(values, scanned.as_ref());
	let display = latest.iter().map(display_activity).collect::<Vec<_>>();
	activity.send_if_modified(|current| {
		if *current == latest {
			return false;
		}
		*current = latest;
		true
	});
	if report.send_if_modified(|current| {
		if *current == Ok(display.clone()) {
			return false;
		}
		*current = Ok(display);
		true
	}) {
		ctx.request_repaint();
	}
}

fn display_activity(activity: &Activity) -> model::RichActivity {
	let text = |value: &Option<String>| {
		value
			.as_deref()
			.map(str::trim)
			.filter(|text| !text.is_empty())
			.map(str::to_owned)
	};
	let image = |key: &String| match key.strip_prefix("mp:") {
		Some(path) => Some(model::ActivityImage::Proxy(path.to_owned())),
		None => key.parse().ok().map(|asset| model::ActivityImage::Asset {
			application: activity.application_id,
			asset,
		}),
	};
	let assets = activity.assets.as_ref();
	let large = assets
		.and_then(|assets| assets.large_image.as_ref())
		.and_then(image);
	let small = assets
		.and_then(|assets| assets.small_image.as_ref())
		.and_then(image);
	// Discord shows the application icon in the large slot when no large image resolves;
	// the small image stays the corner badge and never becomes the artwork.
	// A user-added game has no application, so nothing to show beyond its name.
	let application = (activity.application_id.0 != 0)
		.then_some(model::ActivityImage::Application(activity.application_id));
	let primary = large.clone().or_else(|| application.clone());
	let small_image = small
		.or_else(|| {
			application
				.clone()
				.filter(|_| large.is_some() && assets.is_some_and(|a| a.small_image.is_none()))
		})
		.filter(|small| Some(small) != primary.as_ref());
	model::RichActivity {
		kind: activity.kind,
		name: activity.name.trim().to_owned(),
		details: text(&activity.details),
		state: text(&activity.state),
		large_text: assets.and_then(|assets| text(&assets.large_text)),
		image: primary,
		small_image,
		ends_at: activity.timestamps.as_ref().and_then(|timestamps| {
			timestamps.end.filter(|end| {
				*end <= model::MAX_ACTIVITY_TIMESTAMP
					&& timestamps.start.is_none_or(|start| *end > start)
			})
		}),
		started_at: activity
			.timestamps
			.as_ref()
			.and_then(|timestamps| timestamps.start),
	}
}

#[cfg(feature = "demo")]
pub fn demo_activity() -> model::RichActivity {
	model::RichActivity {
		kind: 0,
		name: "osu!".into(),
		details: Some("Playing a synthetic beatmap".into()),
		state: Some("Solo".into()),
		large_text: None,
		image: None,
		small_image: None,
		ends_at: None,
		started_at: None,
	}
}

/// One connected client: its application, the metadata it needs and the artwork it reused.
struct Session<'a, A> {
	application: Id,
	service: &'a A,
	metadata: Option<Metadata>,
	/// When a failed application lookup may be tried again. Updates that arrive sooner are
	/// refused without another request, so a connection that is kept cannot hammer the endpoint.
	retry_lookup_at: Option<Instant>,
	refreshed: Option<Instant>,
	external: Vec<(String, String)>,
}
impl<'a, A: Applications> Session<'a, A> {
	fn new(application: Id, service: &'a A) -> Self {
		Self {
			application,
			service,
			metadata: None,
			retry_lookup_at: None,
			refreshed: None,
			external: Vec::new(),
		}
	}
	async fn activity(&mut self, fields: rpc::ActivityFields) -> Result<Activity, &'static str> {
		if self.metadata.is_none() {
			if self.retry_lookup_at.is_some_and(|at| Instant::now() < at) {
				return Err(INVALID);
			}
			match self.service.metadata(self.application).await {
				Ok(metadata) => self.metadata = Some(metadata),
				Err(error) => {
					self.retry_lookup_at = Some(Instant::now() + LOOKUP_RETRY);
					return Err(error);
				}
			}
		}
		let name = self
			.metadata
			.as_ref()
			.expect("resolved metadata")
			.name
			.clone();
		let mut value = fields
			.into_activity(self.application, name)
			.map_err(|_| INVALID)?;
		if let Some(assets) = value.assets.take() {
			value.assets = Some(self.resolve(assets).await);
		}
		value.validate().map_err(|_| INVALID)?;
		Ok(value)
	}
	/// Registered keys, already-proxied `mp:` keys and caller-supplied URLs all end up as
	/// something Discord will render, or as nothing at all. A URL is never forwarded raw.
	async fn resolve(&mut self, mut assets: rpc::Assets) -> rpc::Assets {
		let mut pending: Vec<String> = [&assets.large_image, &assets.small_image]
			.into_iter()
			.flatten()
			.filter(|value| external_image_url(value).is_some() && self.remembered(value).is_none())
			.cloned()
			.collect();
		pending.dedup();
		if !pending.is_empty()
			&& let Ok(paths) = self.service.external(self.application, &pending).await
		{
			for (url, path) in pending.into_iter().zip(paths) {
				if self.external.len() >= MAX_EXTERNAL_CACHE {
					self.external.remove(0);
				}
				self.external.push((url, path));
			}
		}
		for image in [&mut assets.large_image, &mut assets.small_image] {
			*image = match image.take() {
				Some(key) => self.key(&key).await,
				None => None,
			};
		}
		if assets.large_image.is_none() {
			assets.large_text = None;
			assets.large_url = None;
		}
		if assets.small_image.is_none() {
			assets.small_text = None;
			assets.small_url = None;
		}
		assets
	}
	fn remembered(&self, url: &str) -> Option<String> {
		self.external
			.iter()
			.find(|(key, _)| key == url)
			.map(|(_, path)| path.clone())
	}
	async fn key(&mut self, value: &str) -> Option<String> {
		if let Some(path) = value.strip_prefix("mp:") {
			return model::ActivityImage::Proxy(path.to_owned())
				.valid()
				.then(|| value.to_owned());
		}
		if external_image_url(value).is_some() {
			return self.remembered(value);
		}
		if let Some(id) = self.metadata.as_ref().and_then(|data| data.asset(value)) {
			return Some(id);
		}
		// A launcher may upload artwork seconds after it connects; refetch, but not per update.
		if self
			.refreshed
			.is_none_or(|at| at.elapsed() >= ASSET_REFRESH)
		{
			self.refreshed = Some(Instant::now());
			if let Ok(assets) = self.service.assets(self.application).await
				&& let Some(metadata) = self.metadata.as_mut()
			{
				metadata.assets = assets;
			}
		}
		self.metadata.as_ref().and_then(|data| data.asset(value))
	}
}

/// A framed local transport reduced to what a session needs.
enum Incoming {
	Command(Vec<u8>),
	Close,
}
trait Channel {
	fn receive(&mut self) -> impl Future<Output = io::Result<Incoming>> + Send;
	fn reply(&mut self, bytes: &[u8]) -> impl Future<Output = io::Result<()>> + Send;
}

struct Ipc<S>(S);
impl<S: AsyncRead + AsyncWrite + Unpin + Send> Channel for Ipc<S> {
	async fn receive(&mut self) -> io::Result<Incoming> {
		loop {
			let (opcode, bytes) = read_frame(&mut self.0).await?;
			match opcode {
				1 => return Ok(Incoming::Command(bytes)),
				2 => return Ok(Incoming::Close),
				3 => write_frame(&mut self.0, 4, &bytes).await?,
				4 => {}
				_ => return Err(io::Error::from(io::ErrorKind::InvalidData)),
			}
		}
	}
	async fn reply(&mut self, bytes: &[u8]) -> io::Result<()> {
		write_frame(&mut self.0, 1, bytes).await
	}
}

struct Web(WebSocketStream<TcpStream>);
impl Channel for Web {
	async fn receive(&mut self) -> io::Result<Incoming> {
		loop {
			let Some(message) = self.0.next().await else {
				return Ok(Incoming::Close);
			};
			// Ping/Pong are answered by the protocol layer; only payloads reach a session.
			match message.map_err(io::Error::other)? {
				Message::Text(text) => return Ok(Incoming::Command(text.as_bytes().to_vec())),
				Message::Binary(bytes) => return Ok(Incoming::Command(bytes.to_vec())),
				Message::Close(_) => return Ok(Incoming::Close),
				_ => {}
			}
		}
	}
	async fn reply(&mut self, bytes: &[u8]) -> io::Result<()> {
		let text = String::from_utf8(bytes.to_vec()).map_err(io::Error::other)?;
		self.0
			.send(Message::Text(text.into()))
			.await
			.map_err(io::Error::other)
	}
}

async fn serve_ipc<S, A>(
	mut stream: S,
	user: &User,
	send: mpsc::Sender<Update>,
	slot: usize,
	invites: mpsc::Sender<String>,
	service: &A,
) -> Result<(), &'static str>
where
	S: AsyncRead + AsyncWrite + Unpin + Send,
	A: Applications,
{
	let (opcode, bytes) = timeout(Duration::from_secs(10), read_frame(&mut stream))
		.await
		.map_err(|_| INVALID)?
		.map_err(|_| INVALID)?;
	if opcode != 0 {
		return Err(INVALID);
	}
	let application = rpc::decode_handshake(&bytes).map_err(|_| INVALID)?;
	let mut channel = Ipc(stream);
	channel
		.reply(&rpc::ready(user.id, &user.name))
		.await
		.map_err(|_| INVALID)?;
	serve(channel, application, send, slot, invites, service).await
}

/// Browser clients hand the application id to the upgrade request instead of a handshake frame.
// tungstenite fixes the rejection type of an upgrade callback; it cannot be boxed.
#[allow(clippy::result_large_err)]
async fn serve_web<A: Applications>(
	stream: TcpStream,
	user: &User,
	send: mpsc::Sender<Update>,
	slot: usize,
	invites: mpsc::Sender<String>,
	service: &A,
) -> Result<(), &'static str> {
	let accepted = Arc::new(std::sync::Mutex::new(None));
	let captured = accepted.clone();
	let config = WebSocketConfig::default()
		.max_message_size(Some(rpc::MAX_FRAME_BYTES))
		.max_frame_size(Some(rpc::MAX_FRAME_BYTES));
	// Browsers, extensions and port scanners all reach these ports. A refused upgrade is
	// ordinary traffic, not a game failing, so it never becomes a reported error.
	let Ok(Ok(socket)) = timeout(
		Duration::from_secs(10),
		tokio_tungstenite::accept_hdr_async_with_config(
			stream,
			move |request: &Handshake, response: Response| match upgrade_application(request) {
				Some(id) => {
					if let Ok(mut slot) = captured.lock() {
						*slot = Some(id);
					}
					Ok(response)
				}
				None => Err(ErrorResponse::new(None)),
			},
			Some(config),
		),
	)
	.await
	else {
		return Ok(());
	};
	let Some(application) = accepted.lock().ok().and_then(|id| *id) else {
		return Ok(());
	};
	let mut channel = Web(socket);
	channel
		.reply(&rpc::ready(user.id, &user.name))
		.await
		.map_err(|_| INVALID)?;
	serve(channel, application, send, slot, invites, service).await
}

/// Only Discord's own web origins, or a native client that sends no origin, may connect.
fn upgrade_application(request: &Handshake) -> Option<Id> {
	let origin = request.headers().get("origin");
	if let Some(origin) = origin {
		let origin = origin.to_str().ok()?;
		WEB_ORIGINS.contains(&origin).then_some(())?;
	}
	let query = request.uri().query()?;
	let mut version = None;
	let mut client = None;
	for pair in query.split('&').take(16) {
		match pair.split_once('=') {
			Some(("v", value)) => version = Some(value),
			Some(("client_id", value)) => client = Some(value),
			_ => {}
		}
	}
	(version == Some("1")).then_some(())?;
	client?.parse().ok()
}

async fn serve<C: Channel, A: Applications>(
	mut channel: C,
	application: Id,
	send: mpsc::Sender<Update>,
	slot: usize,
	invites: mpsc::Sender<String>,
	service: &A,
) -> Result<(), &'static str> {
	let mut session = Session::new(application, service);
	loop {
		let bytes = match channel.receive().await {
			Ok(Incoming::Command(bytes)) => bytes,
			Ok(Incoming::Close) => return Ok(()),
			Err(error)
				if matches!(
					error.kind(),
					io::ErrorKind::UnexpectedEof
						| io::ErrorKind::BrokenPipe
						| io::ErrorKind::ConnectionReset
				) =>
			{
				return Ok(());
			}
			Err(_) => return Err(INVALID),
		};
		match rpc::decode_request(&bytes) {
			Ok(Request::SetActivity(command)) => {
				let ack = rpc::acknowledge(&command);
				let nonce = command.nonce;
				let value = match command.activity {
					Some(fields) => match session.activity(fields).await {
						Ok(value) => Some(value),
						// An update that cannot be used (too large once its artwork is resolved, or an
						// application lookup that failed) is answered with an error, as Discord's own
						// client does. The connection and the card it already published stay, so the
						// next song is still shown.
						Err(_) => {
							channel
								.reply(&rpc::error(Some(&nonce)))
								.await
								.map_err(|_| INVALID)?;
							tokio::time::sleep(Duration::from_millis(100)).await;
							continue;
						}
					},
					None => None,
				};
				// A client that disconnected during a lookup must not publish stale activity.
				channel.reply(&ack).await.map_err(|_| INVALID)?;
				send.send((slot, value)).await.map_err(|_| INVALID)?;
			}
			Ok(Request::Invite { nonce, code }) => {
				// Handing an invite to the client only opens a dialog; joining stays confirmed.
				let _ = invites.try_send(code.clone());
				channel
					.reply(&rpc::invite_acknowledge(&nonce, &code))
					.await
					.map_err(|_| INVALID)?;
			}
			Err(_) => channel
				.reply(&rpc::error_for_payload(&bytes))
				.await
				.map_err(|_| INVALID)?,
		}
		// Backpressure on chatty local senders; no polling when clients are idle.
		tokio::time::sleep(Duration::from_millis(100)).await;
	}
}

/// Detection for games that never speak RPC. Publishes only the public application identity.
async fn scan<A: Applications>(
	service: A,
	send: mpsc::Sender<Option<Activity>>,
	mut registered: watch::Receiver<Vec<RegisteredGame>>,
	report: watch::Sender<Option<RunningGame>>,
	ctx: egui::Context,
) {
	// A failed list download still leaves the user's own games detectable.
	let games = Index::new(&detectable(&service).await.unwrap_or_default());
	let mut current: Option<(RunningGame, u64)> = None;
	loop {
		let paths = tokio::task::spawn_blocking(platform::processes::running).await;
		let found = paths.ok().and_then(Result::ok).and_then(|paths| {
			choose(
				&games,
				&registered.borrow_and_update(),
				&paths,
				current.as_ref().map(|(game, _)| game.executable.as_str()),
			)
		});
		let started = match (found.as_ref(), current.as_ref()) {
			(Some(game), Some((previous, at))) if game.executable == previous.executable => *at,
			(Some(_), _) => std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.unwrap_or_default()
				.as_millis()
				.min(u64::MAX as u128) as u64,
			(None, _) => 0,
		};
		let next = found.map(|game| (game, started));
		if next != current {
			current = next;
			let value = current.as_ref().and_then(|(game, started)| {
				rpc::ActivityFields {
					timestamps: Some(rpc::Timestamps {
						start: Some(*started),
						end: None,
					}),
					..Default::default()
				}
				.into_activity(game.application.unwrap_or(Id(0)), game.name.clone())
				.ok()
			});
			report.send_replace(current.as_ref().map(|(game, _)| game.clone()));
			ctx.request_repaint();
			if send.send(value).await.is_err() {
				return;
			}
		}
		// An edit on the Registered Games page applies now rather than on the next tick.
		tokio::select! {
			_ = tokio::time::sleep(SCAN_INTERVAL) => {}
			changed = registered.changed() => if changed.is_err() { return },
		}
	}
}

/// Registered games outrank Discord's list, removed ones are never reported, and keeping the
/// running match stable avoids flapping between two matching processes.
fn choose(
	games: &Index,
	registered: &[RegisteredGame],
	paths: &[String],
	previous: Option<&str>,
) -> Option<RunningGame> {
	let mut first = None;
	for path in paths {
		let Some(executable) = discord_api::detectable::normalize(path) else {
			continue;
		};
		let own = registered
			.iter()
			.find(|game| game.executable == executable)
			// Records from before Windows scans reported paths hold a bare image name. They
			// rank below an exact record, so a game added again by path is not overridden by
			// its older row. A detection among them stands only while Discord's list still
			// agrees, so an old `gh.exe` match does not keep reporting a game.
			.or_else(|| {
				registered.iter().find(|game| {
					!game.executable.contains('/')
						&& executable.rsplit('/').next() == Some(game.executable.as_str())
						&& game
							.application
							.is_none_or(|id| games.find(path).is_some_and(|(found, _)| found == id))
				})
			});
		let found = match own {
			Some(game) if game.hidden => continue,
			// Recorded detections are registered too; only a changed name counts as renamed.
			Some(game) => RunningGame {
				renamed: game.application.is_none()
					|| games.find(path).is_none_or(|(_, name)| name != game.name),
				// The record's own spelling, so a bare-name record is updated, not duplicated.
				executable: game.executable.clone(),
				name: game.name.clone(),
				// A manually added game borrows Discord's application when the process or its
				// exact title names one, so both clients show the game's artwork.
				application: game.application.or_else(|| {
					games
						.find(path)
						.map(|(id, _)| id)
						.or_else(|| games.find_title(&game.name))
				}),
			},
			None => {
				let Some((id, name)) = games.find(path) else {
					continue;
				};
				let named = registered.iter().find(|game| game.application == Some(id));
				if named.is_some_and(|game| game.hidden) {
					continue;
				}
				RunningGame {
					executable,
					name: named.map_or(name, |game| game.name.clone()),
					application: Some(id),
					renamed: named.is_some(),
				}
			}
		};
		if Some(found.executable.as_str()) == previous {
			return Some(found);
		}
		first.get_or_insert(found);
	}
	first
}

/// The published list changes slowly and is large, so a refresh is a daily cost at most.
const LIST_TTL: Duration = Duration::from_secs(24 * 60 * 60);
const MAX_CACHED_LIST: u64 = 8 * 1024 * 1024;

fn list_path() -> Option<PathBuf> {
	local_store::data_dir()
		.ok()
		.map(|root| root.join(LIST_FILE))
}

/// Renamed when the cached shape gains entries an older list lacks, so it refreshes at once.
const LIST_FILE: &str = "detectable-games.json";
const LEGACY_LIST_FILE: &str = "detectable.json";

async fn detectable<A: Applications>(service: &A) -> Option<Vec<Game>> {
	if let Some(games) = tokio::task::spawn_blocking(|| read_list(list_path()?))
		.await
		.ok()
		.flatten()
	{
		return Some(games);
	}
	let games = service.detectable().await.ok()?;
	let stored = games.clone();
	let _ = tokio::task::spawn_blocking(move || write_list(list_path(), &stored)).await;
	Some(games)
}

fn read_list(path: PathBuf) -> Option<Vec<Game>> {
	let metadata = std::fs::metadata(&path).ok()?;
	(metadata.len() <= MAX_CACHED_LIST).then_some(())?;
	(metadata.modified().ok()?.elapsed().ok()? < LIST_TTL).then_some(())?;
	discord_api::detectable::decode_cached(&std::fs::read(&path).ok()?).ok()
}

fn write_list(path: Option<PathBuf>, games: &[Game]) -> Option<()> {
	let path = path?;
	std::fs::create_dir_all(path.parent()?).ok()?;
	let bytes = serde_json::to_vec(games).ok()?;
	(bytes.len() as u64 <= MAX_CACHED_LIST).then_some(())?;
	std::fs::write(&path, bytes).ok()?;
	let _ = std::fs::remove_file(path.with_file_name(LEGACY_LIST_FILE));
	Some(())
}

async fn read_frame(stream: &mut (impl AsyncRead + Unpin)) -> io::Result<(u32, Vec<u8>)> {
	let mut header = [0; 8];
	// Idle clients may publish only once. Once a frame begins it must finish promptly.
	stream.read_exact(&mut header[..1]).await?;
	timeout(Duration::from_secs(5), async {
		stream.read_exact(&mut header[1..]).await?;
		let opcode = u32::from_le_bytes(header[..4].try_into().expect("opcode"));
		let size = u32::from_le_bytes(header[4..].try_into().expect("size")) as usize;
		if size > rpc::MAX_FRAME_BYTES {
			return Err(io::Error::new(
				io::ErrorKind::InvalidData,
				"IPC frame limit",
			));
		}
		let mut bytes = vec![0; size];
		stream.read_exact(&mut bytes).await?;
		Ok((opcode, bytes))
	})
	.await
	.map_err(|_| io::Error::from(io::ErrorKind::TimedOut))?
}
async fn write_frame(
	stream: &mut (impl AsyncWrite + Unpin),
	opcode: u32,
	bytes: &[u8],
) -> io::Result<()> {
	if bytes.len() > rpc::MAX_FRAME_BYTES {
		return Err(io::Error::from(io::ErrorKind::InvalidData));
	}
	// Some game SDKs parse each pipe read as a complete frame; a separate
	// opcode/header write makes them reject READY and disconnect immediately.
	let mut frame = Vec::with_capacity(8 + bytes.len());
	frame.extend_from_slice(&opcode.to_le_bytes());
	frame.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
	frame.extend_from_slice(bytes);
	timeout(Duration::from_secs(5), async {
		stream.write_all(&frame).await?;
		stream.flush().await
	})
	.await
	.map_err(|_| io::Error::from(io::ErrorKind::TimedOut))?
}

#[cfg(test)]
mod tests {
	use super::*;
	use discord_api::rpc::Asset;
	use std::sync::{
		Mutex,
		atomic::{AtomicUsize, Ordering},
	};
	use tokio::sync::Notify;

	fn user() -> User {
		User {
			username: None,
			primary_guild: None,
			cosmetics: None,
			id: model::Id(1),
			name: "Synthetic user".into(),
			avatar: None,
			webhook: false,
			kind: Default::default(),
			discriminator: 0,
		}
	}

	/// Offline stand-in for Discord's public application lookups and proxy endpoint.
	#[derive(Clone)]
	struct Offline {
		assets: Arc<Mutex<Vec<Asset>>>,
		proxied: Arc<Mutex<Vec<(String, String)>>>,
		asset_calls: Arc<AtomicUsize>,
		proxy_calls: Arc<AtomicUsize>,
		started: Arc<Notify>,
		release: Option<Arc<Notify>>,
		games: Arc<Vec<Game>>,
		metadata_calls: Arc<AtomicUsize>,
		lookup_fails: bool,
	}
	impl Default for Offline {
		fn default() -> Self {
			Self {
				assets: Arc::new(Mutex::new(vec![Asset {
					id: model::Id(9),
					name: "map".into(),
				}])),
				proxied: Arc::new(Mutex::new(Vec::new())),
				asset_calls: Arc::new(AtomicUsize::new(0)),
				proxy_calls: Arc::new(AtomicUsize::new(0)),
				started: Arc::new(Notify::new()),
				release: None,
				games: Arc::new(Vec::new()),
				metadata_calls: Arc::new(AtomicUsize::new(0)),
				lookup_fails: false,
			}
		}
	}
	impl Applications for Offline {
		async fn metadata(&self, _: Id) -> Result<Metadata, &'static str> {
			self.metadata_calls.fetch_add(1, Ordering::SeqCst);
			if self.lookup_fails {
				return Err(INVALID);
			}
			self.started.notify_one();
			if let Some(release) = &self.release {
				release.notified().await;
			}
			Ok(Metadata {
				name: "A game outside the old list".into(),
				assets: self.assets.lock().unwrap().clone(),
			})
		}
		async fn assets(&self, _: Id) -> Result<Vec<Asset>, &'static str> {
			self.asset_calls.fetch_add(1, Ordering::SeqCst);
			Ok(self.assets.lock().unwrap().clone())
		}
		async fn external(&self, _: Id, urls: &[String]) -> Result<Vec<String>, &'static str> {
			self.proxy_calls.fetch_add(1, Ordering::SeqCst);
			let proxied = self.proxied.lock().unwrap();
			urls.iter()
				.map(|url| {
					proxied
						.iter()
						.find(|(key, _)| key == url)
						.map(|(_, path)| path.clone())
						.ok_or("no artwork")
				})
				.collect()
		}
		async fn detectable(&self) -> Result<Vec<Game>, &'static str> {
			Ok(self.games.as_ref().clone())
		}
	}

	async fn handshake(game: &mut tokio::io::DuplexStream) {
		write_frame(game, 0, br#"{"v":1,"client_id":"7"}"#)
			.await
			.unwrap();
		let ready = read_frame(game).await.unwrap();
		assert_eq!(ready.0, 1);
		assert!(String::from_utf8(ready.1).unwrap().contains("READY"));
	}

	#[tokio::test]
	async fn ipc_handshake_rich_update_clear_ping_and_disconnect() {
		let (mut game, server) = tokio::io::duplex(32 * 1024);
		let (send, mut receive) = mpsc::channel(16);
		let (invites, _held) = mpsc::channel(4);
		let service = Offline::default();
		let worker =
			tokio::spawn(
				async move { serve_ipc(server, &user(), send, 0, invites, &service).await },
			);
		handshake(&mut game).await;
		write_frame(
			&mut game,
			1,
			br#"{"cmd":"SUBSCRIBE","evt":"ACTIVITY_JOIN","nonce":"subscription"}"#,
		)
		.await
		.unwrap();
		let error = read_frame(&mut game).await.unwrap();
		assert!(String::from_utf8(error.1).unwrap().contains("subscription"));
		write_frame(&mut game, 3, b"ping").await.unwrap();
		assert_eq!(read_frame(&mut game).await.unwrap(), (4, b"ping".to_vec()));
		write_frame(&mut game, 1, br#"{"cmd":"SET_ACTIVITY","nonce":"one","args":{"pid":123,"activity":{"details":"Level 4","state":"In match","timestamps":{"start":1700000000},"assets":{"large_image":"map","small_image":"https://localhost/private"},"secrets":{"join":"synthetic-not-forwarded"}}}}"#).await.unwrap();
		let ack = read_frame(&mut game).await.unwrap();
		assert!(String::from_utf8(ack.1).unwrap().contains("one"));
		let (_, value) = receive.recv().await.unwrap();
		let value = value.unwrap();
		assert_eq!(value.application_id, model::Id(7));
		assert_eq!(value.name, "A game outside the old list");
		assert_eq!(value.details.as_deref(), Some("Level 4"));
		assert_eq!(value.state.as_deref(), Some("In match"));
		assert_eq!(value.timestamps.unwrap().start, Some(1700000000000));
		let assets = value.assets.unwrap();
		assert_eq!(assets.large_image.as_deref(), Some("9"));
		assert!(assets.small_image.is_none());
		for clear in [
			br#"{"cmd":"SET_ACTIVITY","nonce":"clear","args":{"pid":123,"activity":null}}"#
				.as_slice(),
			br#"{"cmd":"SET_ACTIVITY","nonce":"legacy-clear","args":{"pid":123}}"#,
		] {
			write_frame(&mut game, 1, clear).await.unwrap();
			read_frame(&mut game).await.unwrap();
			assert_eq!(receive.recv().await.unwrap(), (0, None));
		}
		drop(game);
		timeout(Duration::from_secs(2), worker)
			.await
			.unwrap()
			.unwrap()
			.unwrap();
	}

	#[tokio::test]
	async fn an_unusable_update_is_answered_with_an_error_and_the_connection_survives() {
		let (mut game, server) = tokio::io::duplex(64 * 1024);
		let (send, mut receive) = mpsc::channel(16);
		let (invites, _held) = mpsc::channel(4);
		let service = Offline::default();
		let worker =
			tokio::spawn(
				async move { serve_ipc(server, &user(), send, 0, invites, &service).await },
			);
		handshake(&mut game).await;
		write_frame(&mut game, 1, br#"{"cmd":"SET_ACTIVITY","nonce":"first","args":{"pid":123,"activity":{"details":"First song"}}}"#)
			.await
			.unwrap();
		read_frame(&mut game).await.unwrap();
		let (_, shown) = receive.recv().await.unwrap();
		assert_eq!(shown.unwrap().details.as_deref(), Some("First song"));
		// Well formed, but two 1500-character links push the activity past its size bound.
		let link = format!("https://example.com/{}", "a".repeat(1500));
		let oversized = serde_json::json!({"cmd":"SET_ACTIVITY","nonce":"too-big","args":{"pid":123,
			"activity":{"details":"Song","assets":{"large_image":"map","large_url":link,"small_url":link}}}});
		write_frame(&mut game, 1, oversized.to_string().as_bytes())
			.await
			.unwrap();
		let reply = String::from_utf8(read_frame(&mut game).await.unwrap().1).unwrap();
		assert!(
			reply.contains("ERROR") && reply.contains("too-big"),
			"{reply}"
		);
		// The card already on show is kept: the refusal publishes neither a clear nor a replacement.
		assert!(receive.try_recv().is_err());
		// The next song on the same connection still reaches the card.
		write_frame(&mut game, 1, br#"{"cmd":"SET_ACTIVITY","nonce":"next","args":{"pid":123,"activity":{"details":"Next song"}}}"#)
			.await
			.unwrap();
		let ack = String::from_utf8(read_frame(&mut game).await.unwrap().1).unwrap();
		assert!(ack.contains("next") && !ack.contains("ERROR"), "{ack}");
		let (_, value) = receive.recv().await.unwrap();
		assert_eq!(value.unwrap().details.as_deref(), Some("Next song"));
		drop(game);
		timeout(Duration::from_secs(2), worker)
			.await
			.unwrap()
			.unwrap()
			.unwrap();
	}

	#[tokio::test(start_paused = true)]
	async fn a_failed_application_lookup_is_not_repeated_by_every_update() {
		let (mut game, server) = tokio::io::duplex(64 * 1024);
		let (send, _receive) = mpsc::channel(16);
		let (invites, _held) = mpsc::channel(4);
		let service = Offline {
			lookup_fails: true,
			..Offline::default()
		};
		let calls = service.metadata_calls.clone();
		let worker =
			tokio::spawn(
				async move { serve_ipc(server, &user(), send, 0, invites, &service).await },
			);
		handshake(&mut game).await;
		let update = br#"{"cmd":"SET_ACTIVITY","nonce":"song","args":{"pid":123,"activity":{"details":"Song"}}}"#;
		for _ in 0..3 {
			write_frame(&mut game, 1, update).await.unwrap();
			let reply = String::from_utf8(read_frame(&mut game).await.unwrap().1).unwrap();
			assert!(reply.contains("ERROR"), "{reply}");
		}
		assert_eq!(calls.load(Ordering::SeqCst), 1);
		tokio::time::advance(LOOKUP_RETRY).await;
		write_frame(&mut game, 1, update).await.unwrap();
		read_frame(&mut game).await.unwrap();
		assert_eq!(calls.load(Ordering::SeqCst), 2);
		drop(game);
		timeout(Duration::from_secs(2), worker)
			.await
			.unwrap()
			.unwrap()
			.unwrap();
	}

	#[tokio::test]
	async fn artwork_urls_are_proxied_once_and_late_uploads_still_resolve() {
		let service = Offline::default();
		service.assets.lock().unwrap().clear();
		service.proxied.lock().unwrap().push((
			"https://example.com/cover.png".into(),
			"mp:external/synthetic-hash-01/https/example.com/cover.png".into(),
		));
		let mut session = Session::new(model::Id(7), &service);
		let sent = rpc::Assets {
			large_image: Some("https://example.com/cover.png".into()),
			large_text: Some("Cover".into()),
			small_image: Some("map".into()),
			small_text: Some("Rank".into()),
			..Default::default()
		};
		let activity = session
			.activity(rpc::ActivityFields {
				assets: Some(sent.clone()),
				..Default::default()
			})
			.await
			.unwrap();
		let assets = activity.assets.unwrap();
		// The URL became a media-proxy key; the not-yet-uploaded registered key dropped out.
		assert_eq!(
			assets.large_image.as_deref(),
			Some("mp:external/synthetic-hash-01/https/example.com/cover.png")
		);
		assert_eq!(assets.large_text.as_deref(), Some("Cover"));
		assert!(assets.small_image.is_none() && assets.small_text.is_none());
		assert_eq!(service.proxy_calls.load(Ordering::SeqCst), 1);
		assert_eq!(service.asset_calls.load(Ordering::SeqCst), 1);
		// Repeating the same activity reuses both lookups instead of asking Discord again.
		session
			.activity(rpc::ActivityFields {
				assets: Some(sent.clone()),
				..Default::default()
			})
			.await
			.unwrap();
		assert_eq!(service.proxy_calls.load(Ordering::SeqCst), 1);
		assert_eq!(service.asset_calls.load(Ordering::SeqCst), 1);
		// Artwork uploaded after the game connected is picked up on the next refresh.
		service.assets.lock().unwrap().push(Asset {
			id: model::Id(9),
			name: "map".into(),
		});
		session.refreshed = None;
		let assets = session
			.activity(rpc::ActivityFields {
				assets: Some(sent),
				..Default::default()
			})
			.await
			.unwrap()
			.assets
			.unwrap();
		assert_eq!(assets.small_image.as_deref(), Some("9"));
		assert_eq!(
			assets.large_image.as_deref(),
			Some("mp:external/synthetic-hash-01/https/example.com/cover.png")
		);
		assert_eq!(service.proxy_calls.load(Ordering::SeqCst), 1);
		assert_eq!(service.asset_calls.load(Ordering::SeqCst), 2);
		// An already-proxied key passes through; traversal and unknown URLs never do.
		for (key, expected) in [
			(
				"mp:external/hash-02/https/example.com/a.png",
				Some("mp:external/hash-02/https/example.com/a.png"),
			),
			("mp:external/../secret", None),
			("https://example.com/unknown.png", None),
			("http://example.com/insecure.png", None),
		] {
			let assets = session
				.activity(rpc::ActivityFields {
					assets: Some(rpc::Assets {
						large_image: Some(key.into()),
						..Default::default()
					}),
					..Default::default()
				})
				.await
				.unwrap()
				.assets
				.unwrap();
			assert_eq!(assets.large_image.as_deref(), expected, "for {key}");
		}
	}

	#[tokio::test]
	async fn websocket_requires_a_discord_origin_and_publishes_activity() {
		let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
		let port = listener.local_addr().unwrap().port();
		let (send, mut receive) = mpsc::channel(16);
		let (invites, mut asked) = mpsc::channel(4);
		let service = Offline::default();
		let server = tokio::spawn(async move {
			let mut results = Vec::new();
			for slot in 0..3 {
				let (stream, _) = listener.accept().await.unwrap();
				results.push(
					serve_web(
						stream,
						&user(),
						send.clone(),
						slot,
						invites.clone(),
						&service,
					)
					.await,
				);
			}
			results
		});
		let connect = |origin: Option<&'static str>, query: &str| {
			let url = format!("ws://127.0.0.1:{port}/{query}");
			async move {
				let mut request =
					tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(
						url.as_str(),
					)
					.unwrap();
				if let Some(origin) = origin {
					request
						.headers_mut()
						.insert("origin", origin.parse().unwrap());
				}
				tokio_tungstenite::connect_async(request).await
			}
		};
		assert!(
			connect(Some("https://evil.example"), "?v=1&client_id=7")
				.await
				.is_err()
		);
		assert!(connect(None, "?v=2&client_id=7").await.is_err());
		let (mut socket, _) = connect(Some("https://discord.com"), "?v=1&client_id=7")
			.await
			.unwrap();
		let ready = socket.next().await.unwrap().unwrap();
		assert!(ready.to_text().unwrap().contains("READY"));
		socket.send(Message::Text(r#"{"cmd":"SET_ACTIVITY","nonce":"one","args":{"pid":123,"activity":{"details":"From a browser"}}}"#.into())).await.unwrap();
		let ack = socket.next().await.unwrap().unwrap();
		assert!(ack.to_text().unwrap().contains("one"));
		let value = receive.recv().await.unwrap().1.unwrap();
		assert_eq!(value.application_id, model::Id(7));
		assert_eq!(value.details.as_deref(), Some("From a browser"));
		socket
			.send(Message::Text(
				r#"{"cmd":"INVITE_BROWSER","nonce":"two","args":{"code":"hTKzmak"}}"#.into(),
			))
			.await
			.unwrap();
		let ack = socket.next().await.unwrap().unwrap();
		assert!(ack.to_text().unwrap().contains("hTKzmak"));
		assert_eq!(asked.recv().await.unwrap(), "hTKzmak");
		socket.close(None).await.unwrap();
		let results = timeout(Duration::from_secs(5), server)
			.await
			.unwrap()
			.unwrap();
		// A refused upgrade is silence, not a reported game failure.
		assert!(results.iter().all(Result::is_ok));
	}

	#[tokio::test]
	async fn disconnect_during_metadata_lookup_never_queues_activity() {
		let (mut game, server) = tokio::io::duplex(4096);
		let (send, mut receive) = mpsc::channel(16);
		let (invites, _held) = mpsc::channel(4);
		let release = Arc::new(Notify::new());
		let service = Offline {
			release: Some(release.clone()),
			..Offline::default()
		};
		let started = service.started.clone();
		let worker =
			tokio::spawn(
				async move { serve_ipc(server, &user(), send, 0, invites, &service).await },
			);
		write_frame(&mut game, 0, br#"{"v":1,"client_id":"7"}"#)
			.await
			.unwrap();
		read_frame(&mut game).await.unwrap();
		write_frame(
			&mut game,
			1,
			br#"{"cmd":"SET_ACTIVITY","nonce":"one","args":{"pid":123,"activity":{}}}"#,
		)
		.await
		.unwrap();
		started.notified().await;
		drop(game);
		release.notify_one();
		assert!(worker.await.unwrap().is_err());
		assert!(receive.recv().await.is_none());
	}

	#[tokio::test]
	#[cfg(windows)]
	async fn replies_reach_pending_game_reads_as_complete_frames() {
		use tokio::net::windows::named_pipe::{ClientOptions, ServerOptions};
		let name = format!(
			r"\\.\pipe\serein-test-reply-{}-{}",
			std::process::id(),
			getrandom::u64().unwrap()
		);
		let mut server = ServerOptions::new()
			.first_pipe_instance(true)
			.create(&name)
			.unwrap();
		let mut game = ClientOptions::new().open(&name).unwrap();
		server.connect().await.unwrap();
		let reply = rpc::ready(user().id, &user().name);
		let mut buffer = vec![0; rpc::MAX_FRAME_BYTES + 8];
		let read = game.read(&mut buffer);
		tokio::pin!(read);
		// osu!'s SDK parses each completed pipe read as a whole frame. Start its
		// read first so a separately written header cannot hide in buffered data.
		tokio::select! {
			biased;
			result = &mut read => panic!("unexpected read before reply: {result:?}"),
			_ = tokio::task::yield_now() => {}
		}
		write_frame(&mut server, 1, &reply).await.unwrap();
		let length = timeout(Duration::from_secs(2), read)
			.await
			.unwrap()
			.unwrap();
		assert_eq!(length, reply.len() + 8);
		assert_eq!(&buffer[..4], &1u32.to_le_bytes());
		assert_eq!(&buffer[4..8], &(reply.len() as u32).to_le_bytes());
		assert_eq!(&buffer[8..length], reply);
	}

	#[tokio::test]
	async fn frames_bound_before_allocation_and_handle_partial_reads() {
		let (mut client, mut server) = tokio::io::duplex(64);
		client.write_all(&1u32.to_le_bytes()).await.unwrap();
		client
			.write_all(&(rpc::MAX_FRAME_BYTES as u32 + 1).to_le_bytes())
			.await
			.unwrap();
		assert_eq!(
			read_frame(&mut server).await.unwrap_err().kind(),
			io::ErrorKind::InvalidData
		);
		let worker = tokio::spawn(async move {
			for byte in [1, 0, 0, 0, 2, 0, 0, 0, b'{', b'}'] {
				client.write_all(&[byte]).await.unwrap();
				tokio::task::yield_now().await;
			}
		});
		assert_eq!(read_frame(&mut server).await.unwrap(), (1, b"{}".to_vec()));
		worker.await.unwrap();
	}

	#[test]
	fn detection_fills_in_for_games_that_never_connect() {
		let games = Index::new(
			&discord_api::detectable::decode(
				br#"[{"id":"7","name":"Scanned game","executables":[{"name":"scanned"}]},
				     {"id":"8","name":"Other game","executables":[{"name":"other"}]}]"#,
			)
			.unwrap(),
		);
		let paths = ["/usr/bin/other".to_owned(), "/opt/scanned".to_owned()];
		let id = |found: Option<RunningGame>| found.unwrap().application;
		// Without a previous match the first running process wins.
		assert_eq!(id(choose(&games, &[], &paths, None)), Some(model::Id(8)));
		// With one, the running match is kept so the presence does not flap.
		assert_eq!(
			id(choose(&games, &[], &paths, Some("opt/scanned"))),
			Some(model::Id(7))
		);
		assert!(choose(&games, &[], &["/usr/bin/none".to_owned()], None).is_none());
		// Removing a detected game hides it; a renamed one keeps its application.
		let own = |executable: &str, name: &str, application, hidden| RegisteredGame {
			executable: executable.into(),
			name: name.into(),
			application,
			hidden,
			last_played: None,
		};
		let hidden = [own("usr/bin/other", "Other game", Some(model::Id(8)), true)];
		assert_eq!(
			id(choose(&games, &hidden, &paths, None)),
			Some(model::Id(7))
		);
		let renamed = [own(
			"elsewhere/scanned",
			"Renamed",
			Some(model::Id(7)),
			false,
		)];
		let found = choose(&games, &renamed, &paths[1..], None).unwrap();
		assert_eq!((found.name.as_str(), found.renamed), ("Renamed", true));
		// A recorded detection keeps Discord's name and is still not "renamed".
		let mut recorded = vec![];
		let scanned = choose(&games, &recorded, &paths[1..], None).unwrap();
		model::registered_games::record(&mut recorded, &scanned, 1);
		let found = choose(&games, &recorded, &paths[1..], None).unwrap();
		assert_eq!(found, scanned);
		recorded[0].hidden = true;
		assert!(choose(&games, &recorded, &paths[1..], None).is_none());
		// A manually added executable is detected under its own name, without an application.
		let added = [own("opt/tools/mine.x86_64", "My game", None, false)];
		let found = choose(&games, &added, &["/opt/tools/Mine.x86_64".to_owned()], None).unwrap();
		assert_eq!((found.name.as_str(), found.application), ("My game", None));
		let activity = rpc::ActivityFields::default()
			.into_activity(Id(0), found.name)
			.unwrap();
		assert!(
			serde_json::to_value(&activity)
				.unwrap()
				.get("application_id")
				.is_none()
		);
		assert_eq!(display_activity(&activity).image, None);

		// Bare-name records written before Windows scans reported paths: a real detection
		// and a manual game still match, a same-named program in another directory does not.
		let nested = Index::new(
			&discord_api::detectable::decode(
				br#"[{"id":"9","name":"Green Hell","executables":[{"name":"green hell/gh.exe"}]}]"#,
			)
			.unwrap(),
		);
		let legacy = [
			own("gh.exe", "Green Hell", Some(model::Id(9)), false),
			own("mine.exe", "My game", None, false),
		];
		let run = |path: &str| choose(&nested, &legacy, &[path.to_owned()], None);
		assert!(run(r"C:\Program Files\GitHub CLI\gh.exe").is_none());
		assert_eq!(
			run(r"D:\Steam\steamapps\common\Green Hell\GH.exe")
				.unwrap()
				.executable,
			"gh.exe"
		);
		assert_eq!(run(r"D:\Games\Mine.exe").unwrap().name, "My game");
		// A game hidden under its old bare name and added again by path is shared again.
		let readded = [
			own("mine.exe", "My game", None, true),
			own("d:/games/mine.exe", "Mine again", None, false),
		];
		let found = choose(&nested, &readded, &[r"D:\Games\Mine.exe".to_owned()], None);
		assert_eq!(found.unwrap().name, "Mine again");

		let (activity, _) = watch::channel(Vec::new());
		let (report, _) = watch::channel(Ok(Vec::new()));
		let scanned = rpc::ActivityFields::default()
			.into_activity(model::Id(7), "Scanned game".into())
			.unwrap();
		let mut values = std::array::from_fn(|_| None);
		publish(
			&values,
			&Some(scanned.clone()),
			&activity,
			&report,
			&egui::Context::default(),
		);
		assert_eq!(*activity.borrow(), vec![scanned.clone()]);
		// A connected client knows more than a process name and leads.
		let connected = rpc::ActivityFields {
			details: Some("Ranked match".into()),
			..Default::default()
		}
		.into_activity(model::Id(9), "Connected game".into())
		.unwrap();
		values[0] = Some((Instant::now(), connected.clone()));
		publish(
			&values,
			&Some(scanned.clone()),
			&activity,
			&report,
			&egui::Context::default(),
		);
		assert_eq!(*activity.borrow(), vec![connected.clone(), scanned.clone()]);
		let music = rpc::ActivityFields {
			kind: 2,
			..Default::default()
		}
		.into_activity(model::Id(10), "Music".into())
		.unwrap();
		values[1] = Some((Instant::now(), music.clone()));
		assert_eq!(
			selected_activities(&values, Some(&scanned)),
			vec![connected, scanned.clone(), music.clone()]
		);
		values[0] = None;
		assert_eq!(
			selected_activities(&values, Some(&scanned)),
			vec![scanned.clone(), music.clone()]
		);
		assert_eq!(selected_activities(&values, None), vec![music]);
		values[1] = None;
		publish(
			&values,
			&Some(scanned.clone()),
			&activity,
			&report,
			&egui::Context::default(),
		);
		assert_eq!(*activity.borrow(), vec![scanned]);

		{
			let (activity, _) = watch::channel(Vec::new());
			let (report, _) = watch::channel(Ok(Vec::new()));
			let mut values = std::array::from_fn(|_| None);
			let first = rpc::ActivityFields::default()
				.into_activity(model::Id(7), "First game".into())
				.unwrap();
			let second = rpc::ActivityFields::default()
				.into_activity(model::Id(8), "Second game".into())
				.unwrap();
			values[0] = Some((Instant::now(), first.clone()));
			values[1] = Some((Instant::now() + Duration::from_millis(1), second.clone()));
			publish(
				&values,
				&None,
				&activity,
				&report,
				&egui::Context::default(),
			);
			assert_eq!(*activity.borrow(), vec![second, first.clone()]);
			values[1] = None;
			publish(
				&values,
				&None,
				&activity,
				&report,
				&egui::Context::default(),
			);
			assert_eq!(*activity.borrow(), vec![first]);
			let first = values[0].as_mut().unwrap();
			first.1.details = Some("  Next beatmap  ".into());
			first.1.state = Some(" ".into());
			first.1.assets = Some(rpc::Assets {
				large_image: Some("99".into()),
				..Default::default()
			});
			publish(
				&values,
				&None,
				&activity,
				&report,
				&egui::Context::default(),
			);
			let display = report.borrow().as_ref().unwrap()[0].clone();
			assert!(display.valid());
			assert_eq!(display.summary(), "Playing First game");
			assert_eq!(display.details.as_deref(), Some("Next beatmap"));
			assert!(display.state.is_none());
			assert_eq!(
				display.image,
				Some(model::ActivityImage::Asset {
					application: model::Id(7),
					asset: model::Id(99),
				})
			);
			values[0] = None;
			publish(
				&values,
				&None,
				&activity,
				&report,
				&egui::Context::default(),
			);
			assert!(activity.borrow().is_empty());
			assert_eq!(*report.borrow(), Ok(Vec::new()));
		}
	}

	#[test]
	fn several_apps_merge_newest_first_without_duplicates() {
		let app = |id: u64, name: &str, kind: u8| {
			rpc::ActivityFields {
				kind,
				..Default::default()
			}
			.into_activity(Id(id), name.into())
			.unwrap()
		};
		let now = Instant::now();
		let names = |clients: &[Activity], scanned: Option<&Activity>| {
			let mut values: [_; MAX_CLIENTS] = std::array::from_fn(|_| None);
			for (slot, activity) in clients.iter().enumerate() {
				let at = now + Duration::from_secs(slot as u64);
				values[slot] = Some((at, activity.clone()));
			}
			selected_activities(&values, scanned)
				.into_iter()
				.map(|activity| activity.name)
				.collect::<Vec<_>>()
		};
		// Two windows of one editor share an application; the newest one is kept.
		let clients = [
			app(1, "Editor, first window", 0),
			app(2, "Old music", 2),
			app(3, "Game", 0),
			app(1, "Editor", 0),
			app(4, "Music", 2),
		];
		let scanned = app(9, "Scanned game", 0);
		assert_eq!(
			names(&clients, Some(&scanned)),
			["Editor", "Game", "Scanned game", "Music"]
		);
		// Detection may know a connected game by another application id.
		for duplicate in [app(3, "Game (detected)", 0), app(9, "GAME", 0)] {
			assert_eq!(
				names(&clients, Some(&duplicate)),
				["Editor", "Game", "Music"]
			);
		}
		// The oldest apps and detection give way at the cap; listening keeps its own row.
		let mut clients: Vec<_> = (1..=7).map(|id| app(id, &format!("App {id}"), 0)).collect();
		clients.push(app(8, "Music", 2));
		assert_eq!(
			names(&clients, Some(&scanned)),
			["App 7", "App 6", "App 5", "App 4", "App 3", "Music"]
		);
	}

	#[tokio::test]
	async fn disable_and_sender_close_cancel_the_session_and_clear_latest() {
		use std::sync::atomic::{AtomicUsize, Ordering};
		struct Running(Arc<AtomicUsize>);
		impl Drop for Running {
			fn drop(&mut self) {
				self.0.fetch_sub(1, Ordering::SeqCst);
			}
		}
		let (enabled, receiver) = watch::channel(false);
		let (activity, mut changes) = watch::channel(Vec::new());
		let (report, _) = watch::channel(Ok(Vec::new()));
		let running = Arc::new(AtomicUsize::new(0));
		let count = running.clone();
		let worker = tokio::spawn(async move {
			run_enabled(
				receiver,
				&activity,
				&report,
				&egui::Context::default(),
				|| async {
					count.fetch_add(1, Ordering::SeqCst);
					let _running = Running(count.clone());
					activity.send_replace(vec![
						rpc::ActivityFields::default()
							.into_activity(model::Id(7), "Synthetic game".into())
							.unwrap(),
					]);
					std::future::pending().await
				},
			)
			.await;
		});
		tokio::task::yield_now().await;
		assert_eq!(running.load(Ordering::SeqCst), 0);
		for stop_with_drop in [false, true] {
			enabled.send(true).unwrap();
			timeout(Duration::from_secs(2), async {
				loop {
					changes.changed().await.unwrap();
					if !changes.borrow_and_update().is_empty() {
						break;
					}
				}
			})
			.await
			.unwrap();
			assert_eq!(running.load(Ordering::SeqCst), 1);
			if stop_with_drop {
				break;
			}
			enabled.send(false).unwrap();
			timeout(Duration::from_secs(2), async {
				loop {
					changes.changed().await.unwrap();
					if changes.borrow_and_update().is_empty() {
						break;
					}
				}
			})
			.await
			.unwrap();
			assert_eq!(running.load(Ordering::SeqCst), 0);
		}
		drop(enabled);
		timeout(Duration::from_secs(2), worker)
			.await
			.unwrap()
			.unwrap();
		assert!(changes.borrow().is_empty());
		assert_eq!(running.load(Ordering::SeqCst), 0);
	}

	#[test]
	fn choice_survives_late_load_and_failed_load_never_enables_sharing() {
		let mut settings = crate::toggle_setting::Settings::default();
		settings.restore(Err(local_store::StoreError::Unavailable));
		assert!(!settings.enabled);
		assert!(settings.failed);
		settings.observe(true);
		settings.restore(Ok(false));
		assert!(settings.enabled && settings.dirty && !settings.failed);
		settings.saving = true;
		settings.dirty = false;
		settings.observe(false);
		assert!(settings.dirty && settings.saving && !settings.enabled);
	}

	#[tokio::test]
	async fn custom_presence_cancels_stale_artwork_and_stop_clears() {
		let service = Offline {
			release: Some(Arc::new(Notify::new())),
			..Offline::default()
		};
		let started = service.started.clone();
		let mut request = extensions::CustomRichPresence {
			application_id: "7".into(),
			name: "Custom game".into(),
			large_image: Some(extensions::RichPresenceImage {
				key: "map".into(),
				text: None,
				url: None,
			}),
			..Default::default()
		};
		let (send, receive) = watch::channel(Some(request.clone()));
		let (output, mut results) = watch::channel(Ok(None));
		let worker = tokio::spawn(custom::run(receive, output, service));
		timeout(Duration::from_secs(2), started.notified())
			.await
			.unwrap();
		// Metadata never completes: a newer request must cancel it and publish without artwork.
		request.large_image = None;
		request.name = "Latest custom game".into();
		send.send_replace(Some(request));
		timeout(Duration::from_secs(2), results.changed())
			.await
			.unwrap()
			.unwrap();
		assert_eq!(
			results
				.borrow_and_update()
				.as_ref()
				.unwrap()
				.as_ref()
				.unwrap()
				.name,
			"Latest custom game"
		);
		send.send_replace(None);
		timeout(Duration::from_secs(2), results.changed())
			.await
			.unwrap()
			.unwrap();
		assert_eq!(*results.borrow_and_update(), Ok(None));
		drop(send);
		timeout(Duration::from_secs(2), worker)
			.await
			.unwrap()
			.unwrap();
	}
}
