//! Credential-free release updates. Work and filesystem access stay off the UI thread.
use eframe::egui;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
	io::Write,
	path::{Path, PathBuf},
	sync::{
		Arc,
		atomic::{AtomicBool, AtomicU64, Ordering},
		mpsc,
	},
	time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::runtime::Runtime;
use ui::updates::UpdateStatus;

#[path = "updater_delta.rs"]
mod delta;
#[path = "updater_install.rs"]
mod install;

const RELEASES: &str = "https://api.github.com/repos/ViceVerse-cz/Serein/releases";
const MAX_METADATA: usize = 2 * 1024 * 1024;
const MAX_DOWNLOAD: u64 = 512 * 1024 * 1024;
const CHECK_INTERVAL: Duration = Duration::from_secs(60 * 60);
const LOG_RELEASES: usize = 30;
/// Widest nightly discovery window: paging stops once a nightly candidate is
/// found, a short page ends the list, or this many releases were scanned.
const DISCOVERY_RELEASES: usize = 100;
/// Entries shown in the update log: newer releases first, or the running
/// build and the two releases before it when already up to date.
const SHOWN_RELEASES: usize = 3;
/// Largest persisted update cache (update-cache.json).
const MAX_CACHE_BYTES: usize = 256 * 1024;
const LOG_NOTES: usize = 16 * 1024;
const LOG_ITEMS: usize = 60;

#[derive(Clone, Deserialize, Serialize)]
struct Asset {
	name: String,
	browser_download_url: String,
	size: u64,
}
#[derive(Clone, Deserialize)]
struct Release {
	tag_name: String,
	draft: bool,
	prerelease: bool,
	assets: Vec<Asset>,
	#[serde(default)]
	published_at: Option<String>,
	#[serde(default)]
	body: Option<String>,
}
#[derive(Clone, Deserialize, Serialize)]
struct Package {
	version: String,
	// `None` on an installation with no in-app installer: the version is still reported,
	// but there is nothing here to download.
	archive: Option<Asset>,
	checksums: Option<Asset>,
	zsync: Option<Asset>,
}
struct Staged {
	directory: PathBuf,
	installation: PathBuf,
}
enum Outcome {
	Checked(Option<Package>, Vec<ui::updates::LogEntry>),
	Cached(Option<Box<UpdateCache>>),
	Downloaded(Staged),
	Prepared(install::Prepared),
	Cleaned,
}
struct Job {
	receiver: mpsc::Receiver<Result<Outcome, String>>,
	cancel: Arc<AtomicBool>,
	progress: Arc<AtomicU64>,
	total: u64,
}
pub struct Updater {
	demo: bool,
	channel: Option<bool>,
	next_check: Instant,
	/// Unix seconds when a check was last attempted, including failed ones;
	/// persisted in the cache so the one-minute manual gap survives restarts.
	last_attempted_at: Option<u64>,
	cache_path: Option<PathBuf>,
	restored: bool,
	job: Option<Job>,
	package: Option<Package>,
	staged: Option<Staged>,
	cleanup_pending: Option<Staged>,
	status: UpdateStatus,
	armed: bool,
	helper: Option<install::Prepared>,
	close_requested: bool,
	auto_download: bool,
	demo_available: bool,
	demo_ready: bool,
	log: Option<Vec<ui::updates::LogEntry>>,
}
impl Updater {
	pub fn new(demo: bool, cache_path: Option<PathBuf>) -> Self {
		Self {
			demo,
			channel: None,
			next_check: Instant::now(),
			last_attempted_at: None,
			cache_path,
			restored: false,
			job: None,
			package: None,
			staged: None,
			cleanup_pending: None,
			status: UpdateStatus::NotChecked,
			armed: false,
			helper: None,
			close_requested: false,
			auto_download: false,
			demo_available: false,
			demo_ready: false,
			log: None,
		}
	}

	/// Returns true only when a prepared restart should enter the normal close/draft gate.
	pub fn sync(
		&mut self,
		ctx: &egui::Context,
		runtime: &Runtime,
		view: &mut ui::updates::Updates,
		enabled: bool,
	) -> bool {
		let check = std::mem::take(&mut view.check_requested);
		let download = std::mem::take(&mut view.download_requested);
		let restart = std::mem::take(&mut view.restart_requested);
		if self.demo {
			if self.channel != Some(view.nightly) {
				self.demo_available = false;
				self.demo_ready = false;
			}
			self.channel = Some(view.nightly);
			if check {
				self.demo_available = true;
				view.log = demo_log();
				self.status = UpdateStatus::DemoAvailable;
			}
			if download && self.demo_available {
				self.demo_ready = true;
				self.status = UpdateStatus::DemoReady;
			}
			if restart && self.demo_ready {
				self.status = UpdateStatus::DemoRestart;
			}
			view.status.clone_from(&self.status);
			view.available = self.demo_available;
			view.ready = self.demo_ready;
			view.busy = false;
			view.progress = None;
			view.supported = true;
			return false;
		}
		let supported = (cfg!(any(target_os = "macos", windows)) && !install::nix_session())
			|| install::appimage_session();
		view.supported = supported;
		view.flatpak = install::flatpak_session();
		view.linux_update_cmd = install::linux_package_manager_update_command().map(str::to_owned);
		if !enabled {
			if let Some(job) = &self.job {
				job.cancel.store(true, Ordering::Relaxed);
			}
			view.busy = self.job.is_some();
			view.available = false;
			view.ready = false;
			view.progress = None;
			view.status = if cfg!(debug_assertions) {
				UpdateStatus::DebugDisabled
			} else {
				UpdateStatus::PreferencesRequired
			};
			return false;
		}
		if self.channel != Some(view.nightly) {
			if let Some(job) = &self.job {
				job.cancel.store(true, Ordering::Relaxed);
			}
			self.channel = Some(view.nightly);
			self.package = None;
			self.auto_download = false;
			self.cancel_restart();
			self.discard_stage();
			self.next_check = Instant::now();
			self.last_attempted_at = None;
			self.status = UpdateStatus::ChannelNotChecked;
			view.log.clear();
			if !self.restored {
				self.restored = true;
				if let Some(path) = self.cache_path.clone() {
					self.start(runtime, ctx, 0, move |_, _| async move {
						let loaded = tokio::task::spawn_blocking(move || load_cache(&path))
							.await
							.ok()
							.flatten()
							.map(Box::new);
						Ok(Outcome::Cached(loaded))
					});
				}
			}
		}
		if let Some(job) = &self.job {
			match job.receiver.try_recv() {
				Ok(result) => {
					let cancelled = job.cancel.load(Ordering::Relaxed);
					self.job = None;
					if cancelled {
						match result {
							Ok(Outcome::Downloaded(stage)) => {
								self.cleanup_pending = Some(stage);
							}
							Ok(Outcome::Prepared(helper)) => {
								self.helper = Some(helper);
							}
							_ => {}
						}
					} else {
						match result {
							Ok(Outcome::Checked(package, log)) => {
								self.log = Some(log);
								self.status = package_status(&package);
								self.package = package;
								self.auto_download = true;
							}
							Ok(Outcome::Cached(loaded)) => {
								if let Some(cache) = loaded {
									self.apply_cache(*cache);
								}
							}
							Ok(Outcome::Downloaded(stage)) => {
								self.staged = Some(stage);
								self.status = UpdateStatus::Downloaded;
							}
							Ok(Outcome::Cleaned) => {}
							Ok(Outcome::Prepared(helper)) => {
								self.helper = Some(helper);
								self.armed = true;
								self.close_requested = true;
								self.status = UpdateStatus::Ready;
							}
							Err(error) => {
								self.auto_download = false;
								self.status = UpdateStatus::Failed(error);
								self.next_check = Instant::now() + CHECK_INTERVAL;
							}
						}
					}
				}
				Err(mpsc::TryRecvError::Disconnected) => {
					self.job = None;
					self.status = UpdateStatus::WorkerStopped;
				}
				Err(mpsc::TryRecvError::Empty) => {}
			}
		}
		if self.job.is_none() {
			if let Some(stage) = self.cleanup_pending.take() {
				let helper = self.helper.take();
				self.start(runtime, ctx, 0, move |_, _| async move {
					tokio::task::spawn_blocking(move || {
						if let Some(helper) = helper {
							helper.stop();
						}
						install::cleanup(&stage.directory);
					})
					.await
					.map_err(|_| "Could not clear old update storage.".to_owned())?;
					Ok(Outcome::Cleaned)
				});
			} else if restart && self.staged.is_some() && !self.armed {
				let stage = self.staged.as_ref().expect("checked stage");
				let directory = stage.directory.clone();
				let installation = stage.installation.clone();
				let version = self.package.as_ref().map(|p| p.version.clone());
				let old_helper = self.helper.take();
				self.start(runtime, ctx, 0, move |cancel, _| async move {
					let helper = tokio::task::spawn_blocking(move || {
						if let Some(helper) = old_helper {
							helper.stop();
						}
						if cancel.load(Ordering::Relaxed) {
							return Err("Update cancelled.".into());
						}
						install::prepare_restart(
							&directory,
							&installation,
							version.as_deref(),
							&cancel,
						)
					})
					.await
					.map_err(|_| "Could not prepare the update restart.".to_owned())??;
					Ok(Outcome::Prepared(helper))
				});
				self.status = UpdateStatus::Preparing;
			} else if supported
				&& (download || (view.auto_update && self.auto_download))
				&& self.package.is_some()
				&& self.staged.is_none()
			{
				let package = self.package.as_ref().expect("checked package").clone();
				let total = package
					.archive
					.as_ref()
					.expect("a supported platform's checked package has a downloadable archive")
					.size;
				self.auto_download = false;
				self.status = UpdateStatus::Downloading(package.version.clone());
				self.start(runtime, ctx, total, move |cancel, progress| {
					download_package(package, cancel, progress)
				});
			} else if self.staged.is_none() && (check || Instant::now() >= self.next_check) {
				if check
					&& self
						.last_attempted_at
						.is_some_and(|last| unix_now().saturating_sub(last) < 60)
				{
					self.status = UpdateStatus::RateLimited;
				} else {
					self.last_attempted_at = Some(unix_now());
					self.next_check = Instant::now() + CHECK_INTERVAL;
					let nightly = view.nightly;
					let cache_path = self.cache_path.clone();
					self.start(runtime, ctx, 0, move |cancel, _| async move {
						check_release(nightly, cancel, cache_path)
							.await
							.map(|(package, log)| Outcome::Checked(package, log))
					});
					self.status = UpdateStatus::Checking;
				}
			}
		}
		view.busy = self.job.is_some();
		view.progress = self.job.as_ref().filter(|job| job.total > 0).map(|job| {
			(job.progress.load(Ordering::Relaxed) as f64 / job.total as f64).min(1.0) as f32
		});
		view.available = self.package.is_some()
			|| self.staged.is_some()
			|| self.job.as_ref().is_some_and(|job| job.total > 0);
		view.ready = self.staged.is_some() && self.job.is_none();
		view.status.clone_from(&self.status);
		if let Some(log) = self.log.take() {
			view.log = log;
		}
		if self.job.is_some() {
			ctx.request_repaint_after(Duration::from_millis(200));
		} else if self.staged.is_none() {
			ctx.request_repaint_after(
				self.next_check
					.saturating_duration_since(Instant::now())
					.max(Duration::from_secs(1)),
			);
		}
		std::mem::take(&mut self.close_requested)
	}
	fn start<F, Fut>(&mut self, runtime: &Runtime, ctx: &egui::Context, total: u64, work: F)
	where
		F: FnOnce(Arc<AtomicBool>, Arc<AtomicU64>) -> Fut + Send + 'static,
		Fut: std::future::Future<Output = Result<Outcome, String>> + Send + 'static,
	{
		let (sender, receiver) = mpsc::sync_channel(1);
		let cancel = Arc::new(AtomicBool::new(false));
		let progress = Arc::new(AtomicU64::new(0));
		let worker_cancel = Arc::clone(&cancel);
		let worker_progress = Arc::clone(&progress);
		let ctx = ctx.clone();
		runtime.spawn(async move {
			let result = work(worker_cancel, worker_progress).await;
			if let Err(mpsc::SendError(result)) = sender.send(result) {
				tokio::task::spawn_blocking(move || match result {
					Ok(Outcome::Downloaded(stage)) => install::cleanup(&stage.directory),
					Ok(Outcome::Prepared(helper)) => helper.stop(),
					_ => {}
				});
			}
			ctx.request_repaint();
		});
		self.job = Some(Job {
			receiver,
			cancel,
			progress,
			total,
		});
	}
	fn discard_stage(&mut self) {
		if let Some(stage) = self.staged.take() {
			self.cleanup_pending = Some(stage);
		}
	}

	/// Replay a persisted successful check, unless the channel changed while
	/// it loaded. An offer that is no longer newer than this build (for
	/// example it was just installed) is dropped and rechecked immediately
	/// instead of honoring the stored hour, so the log is rebuilt for the
	/// running build. A still-valid offer honors the hour from the stored
	/// check time, not from this launch.
	fn apply_cache(&mut self, cache: UpdateCache) {
		if self.channel != Some(cache.nightly) {
			return;
		}
		let current = semver::Version::parse(env!("CARGO_PKG_VERSION")).ok();
		let newer = |version: &str| {
			current.as_ref().is_some_and(|current| {
				semver::Version::parse(version).is_ok_and(|parsed| &parsed > current)
			})
		};
		let stale_offer = cache
			.package
			.as_ref()
			.is_some_and(|package| !newer(&package.version));
		// The cached log was derived relative to the build that fetched it;
		// a different running build must refresh immediately (keeping the
		// attempt time below) instead of honoring the stored hour.
		let build_changed = cache.build_version != env!("CARGO_PKG_VERSION");
		self.package = cache.package.filter(|package| newer(&package.version));
		// Only download automatically from a same-build cache whose
		// successful check is still within its hour; an expired or
		// build-relative offer must refresh first, even though it remains
		// visible (and due) below.
		self.auto_download = self.package.is_some()
			&& !build_changed
			&& cache.checked_at.saturating_add(CHECK_INTERVAL.as_secs()) > unix_now();
		self.last_attempted_at = Some(if cache.attempted_at > 0 {
			cache.attempted_at
		} else {
			cache.checked_at
		});
		self.next_check = if stale_offer || build_changed {
			Instant::now()
		} else {
			instant_at(cache.checked_at.saturating_add(CHECK_INTERVAL.as_secs()))
		};
		self.status = package_status(&self.package);
		self.log = Some(
			cache
				.log
				.into_iter()
				.map(|entry| ui::updates::LogEntry {
					version: entry.version,
					date: entry.date,
					sections: entry.sections,
				})
				.collect(),
		);
	}
	pub fn cancel_restart(&mut self) {
		self.armed = false;
		self.close_requested = false;
		if let Some(job) = &self.job {
			job.cancel.store(true, Ordering::Relaxed);
		}
	}

	/// Called only during the application's approved shutdown, after draft/close gates.
	pub fn finish_restart(&mut self) -> Result<bool, String> {
		if self.demo || !self.armed {
			return Ok(false);
		}
		let handing_off = self.staged.is_some();
		if handing_off {
			std::fs::write(
				&self
					.helper
					.as_ref()
					.ok_or("No update helper is ready.")?
					.marker,
				[],
			)
			.map_err(|_| "Could not hand off the update to the installer.".to_owned())?;
			self.staged = None; // The helper owns cleanup after this handoff.
			self.helper = None;
		}
		self.armed = false;
		Ok(handing_off)
	}
}
impl Drop for Updater {
	fn drop(&mut self) {
		if let Some(job) = &self.job {
			job.cancel.store(true, Ordering::Relaxed);
		}
		let helper = self.helper.take();
		let stage = self.staged.take().or_else(|| self.cleanup_pending.take());
		if helper.is_some() || stage.is_some() {
			std::thread::spawn(move || {
				if let Some(helper) = helper {
					helper.stop();
				}
				if let Some(stage) = stage {
					install::cleanup(&stage.directory);
				}
			});
		}
	}
}

#[derive(Serialize, Deserialize)]
struct CachedLogEntry {
	version: String,
	date: String,
	sections: Vec<(String, Vec<String>)>,
}
#[derive(Serialize, Deserialize)]
struct UpdateCache {
	checked_at: u64,
	#[serde(default)]
	attempted_at: u64,
	/// Build that derived the package and log; empty in caches written
	/// before this was recorded, which therefore always refresh.
	#[serde(default)]
	build_version: String,
	nightly: bool,
	package: Option<Package>,
	log: Vec<CachedLogEntry>,
}
fn unix_now() -> u64 {
	SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map(|elapsed| elapsed.as_secs())
		.unwrap_or(0)
}
fn instant_at(unix_secs: u64) -> Instant {
	Instant::now() + Duration::from_secs(unix_secs.saturating_sub(unix_now()))
}
fn expected_asset_url(tag: &str, name: &str) -> String {
	format!("https://github.com/ViceVerse-cz/Serein/releases/download/{tag}/{name}")
}
fn cached_asset_is_valid(asset: &Asset, tag: &str) -> bool {
	asset.size > 0
		&& asset.size <= MAX_DOWNLOAD
		&& asset.browser_download_url == expected_asset_url(tag, &asset.name)
}
/// A persisted package is only replayed after passing the same name, URL and
/// size checks select_release applies to a fresh response.
fn cached_package_is_valid(package: &Package) -> bool {
	let tag = format!("v{}", package.version);
	let Some(version) = release_version(&tag) else {
		return false;
	};
	if version.to_string() != package.version {
		return false;
	}
	let Some(archive) = &package.archive else {
		// An archive-free offer only exists where this installation has no
		// in-app installer; anywhere else a fresh response always carries one.
		return asset_name(&tag).is_none()
			&& package.checksums.is_none()
			&& package.zsync.is_none();
	};
	if asset_name(&tag).as_ref() != Some(&archive.name) || !cached_asset_is_valid(archive, &tag) {
		return false;
	}
	let Some(checksums) = &package.checksums else {
		return false;
	};
	if checksums.name != "SHA256SUMS.txt"
		|| checksums.size > 64 * 1024
		|| !cached_asset_is_valid(checksums, &tag)
	{
		return false;
	}
	match &package.zsync {
		None => true,
		Some(zsync) => {
			archive.name.ends_with(".AppImage")
				&& zsync.name == format!("{}.zsync", archive.name)
				&& zsync.size <= delta::MAX_CONTROL as u64
				&& cached_asset_is_valid(zsync, &tag)
		}
	}
}
fn cached_log_is_valid(log: &[CachedLogEntry]) -> bool {
	log.len() <= SHOWN_RELEASES
		&& log.iter().all(|entry| {
			semver::Version::parse(&entry.version).is_ok()
				&& entry.date.len() <= 10
				&& entry
					.date
					.bytes()
					.all(|byte| byte.is_ascii_digit() || byte == b'-')
				&& entry.sections.len() <= LOG_ITEMS
				&& entry
					.sections
					.iter()
					.map(|(_, items)| items.len())
					.sum::<usize>()
					<= LOG_ITEMS
				&& entry.sections.iter().all(|(heading, items)| {
					heading.len() <= LOG_NOTES && items.iter().all(|item| item.len() <= LOG_NOTES)
				})
		})
}
/// The cache to persist at a check attempt: the previous successful payload
/// carried over unchanged with a fresh attempt time, or a blank payload
/// when there is no usable cache for this channel.
fn cache_with_attempt(
	existing: Option<UpdateCache>,
	nightly: bool,
	attempted_at: u64,
) -> UpdateCache {
	match existing {
		Some(mut cache) if cache.nightly == nightly => {
			cache.attempted_at = attempted_at;
			cache
		}
		_ => UpdateCache {
			checked_at: 0,
			attempted_at,
			build_version: env!("CARGO_PKG_VERSION").into(),
			nightly,
			package: None,
			log: Vec::new(),
		},
	}
}
fn load_cache(path: &Path) -> Option<UpdateCache> {
	let metadata = std::fs::metadata(path).ok()?;
	if metadata.len() > MAX_CACHE_BYTES as u64 {
		return None;
	}
	let cache: UpdateCache = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
	(cache.checked_at <= unix_now().saturating_add(CHECK_INTERVAL.as_secs())
		&& cache.attempted_at <= unix_now().saturating_add(CHECK_INTERVAL.as_secs())
		&& cache.package.as_ref().is_none_or(cached_package_is_valid)
		&& cached_log_is_valid(&cache.log))
	.then_some(cache)
}
fn write_cache(path: &Path, cache: &UpdateCache) {
	let Ok(bytes) = serde_json::to_vec(cache) else {
		return;
	};
	if bytes.len() > MAX_CACHE_BYTES {
		return;
	}
	// Unique per write: two processes can share this path (direct macOS
	// launches are not single-instance excluded), and a shared partial
	// file could interleave and publish corrupt JSON.
	let nanos = SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map(|elapsed| elapsed.as_nanos())
		.unwrap_or(0);
	let partial = path.with_extension(format!("json.partial-{}-{nanos}", std::process::id()));
	let mut options = std::fs::OpenOptions::new();
	options.write(true).create_new(true);
	#[cfg(unix)]
	std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
	let written = options
		.open(&partial)
		.and_then(|mut file| file.write_all(&bytes).and_then(|()| file.sync_all()))
		.and_then(|()| std::fs::rename(&partial, path));
	if written.is_err() {
		let _ = std::fs::remove_file(&partial);
	}
}
fn package_status(package: &Option<Package>) -> UpdateStatus {
	package.as_ref().map_or_else(
		|| UpdateStatus::UpToDate,
		|p| {
			if install::flatpak_session() {
				UpdateStatus::AvailableFlatpak(p.version.clone())
			} else if install::nix_session() {
				UpdateStatus::AvailableNix(p.version.clone())
			} else if let Some(cmd) = install::linux_package_manager_update_command() {
				UpdateStatus::AvailableCommand {
					version: p.version.clone(),
					command: cmd.to_owned(),
				}
			} else {
				UpdateStatus::Available(p.version.clone())
			}
		},
	)
}
fn client() -> Result<wreq::Client, String> {
	wreq::Client::builder()
		.https_only(true)
		.no_proxy()
		.user_agent(concat!("Serein/", env!("CARGO_PKG_VERSION")))
		.connect_timeout(Duration::from_secs(10))
		.read_timeout(Duration::from_secs(30))
		.timeout(Duration::from_secs(600))
		.redirect(wreq::redirect::Policy::custom(|attempt| {
			if attempt.previous.len() < 5
				&& url::Url::parse(&attempt.uri.to_string()).is_ok_and(|url| trusted_url(&url))
			{
				attempt.follow()
			} else {
				attempt.error("Untrusted update redirect")
			}
		}))
		.build()
		.map_err(|_| "Could not initialize secure update transport.".into())
}
fn trusted_url(url: &url::Url) -> bool {
	url.scheme() == "https"
		&& url.port_or_known_default() == Some(443)
		&& url.username().is_empty()
		&& url.password().is_none()
		&& url.fragment().is_none()
		&& matches!(
			url.host_str(),
			Some(
				"api.github.com"
					| "github.com"
					| "release-assets.githubusercontent.com"
					| "objects.githubusercontent.com"
			)
		)
}
async fn response(client: &wreq::Client, url: &str) -> Result<wreq::Response, String> {
	if !url::Url::parse(url).is_ok_and(|url| trusted_url(&url)) {
		return Err("The release contains an untrusted download address.".into());
	}
	let response = client
		.get(url)
		.header(wreq::header::ACCEPT, "application/vnd.github+json")
		.send()
		.await
		.map_err(|_| "Could not reach GitHub. Check your connection and try again.".to_owned())?;
	match response.status().as_u16() {
		200 => Ok(response),
		403 | 429 => Err("GitHub's update limit was reached. Try again later.".into()),
		404 => Err("No published release is available on this channel yet.".into()),
		_ => Err("GitHub could not provide the update. Try again later.".into()),
	}
}
async fn bounded_body(
	client: &wreq::Client,
	url: &str,
	limit: usize,
	cancel: &AtomicBool,
) -> Result<Vec<u8>, String> {
	let response = response(client, url).await?;
	if response
		.content_length()
		.is_some_and(|length| length > limit as u64)
	{
		return Err("Release metadata exceeds the size limit.".into());
	}
	let mut body = Vec::new();
	let mut response_body = std::pin::pin!(response.bytes_stream());
	while let Some(chunk) = futures_util::StreamExt::next(&mut response_body)
		.await
		.transpose()
		.map_err(|_| "The update response was interrupted.".to_owned())?
	{
		if cancel.load(Ordering::Relaxed) {
			return Err("Update cancelled.".into());
		}
		if chunk.len() > limit.saturating_sub(body.len()) {
			return Err("Release metadata exceeds the size limit.".into());
		}
		body.extend_from_slice(&chunk);
	}
	Ok(body)
}
fn release_version(tag: &str) -> Option<semver::Version> {
	if tag.len() > 96
		|| !tag
			.bytes()
			.all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b))
	{
		return None;
	}
	semver::Version::parse(tag.strip_prefix('v')?).ok()
}
fn asset_name(tag: &str) -> Option<String> {
	if cfg!(all(
		target_os = "linux",
		any(target_arch = "x86_64", target_arch = "aarch64")
	)) {
		let arch = if cfg!(target_arch = "aarch64") {
			"ARM64"
		} else {
			"X64"
		};
		return install::appimage_session().then(|| format!("serein-{tag}-Linux-{arch}.AppImage"));
	}
	let os = if cfg!(target_os = "macos") {
		"macOS"
	} else if cfg!(windows) {
		"Windows"
	} else {
		return None;
	};
	let arch = if cfg!(target_arch = "aarch64") {
		"ARM64"
	} else if cfg!(target_arch = "x86_64") {
		"X64"
	} else {
		return None;
	};
	Some(format!("serein-{tag}-{os}-{arch}.zip"))
}
fn on_channel(release: &Release, version: &semver::Version, nightly: bool) -> bool {
	let is_nightly = version.pre.as_str().starts_with("nightly.");
	!release.draft
		&& ((nightly && release.prerelease && is_nightly)
			|| (!nightly && !release.prerelease && version.pre.is_empty()))
}
/// The newest on-channel releases newer than the running build, notes
/// reduced to plain bullets; when already on the newest release, the
/// running build and the releases before it instead, so the log is never
/// empty for a build that has a release entry.
fn release_log(
	releases: &[Release],
	nightly: bool,
	current: &semver::Version,
) -> Vec<ui::updates::LogEntry> {
	let mut entries = releases
		.iter()
		.filter_map(|release| {
			let version = release_version(&release.tag_name)?;
			on_channel(release, &version, nightly).then_some((version, release))
		})
		.collect::<Vec<_>>();
	entries.sort_by(|a, b| b.0.cmp(&a.0));
	// A release published mid-paging shifts later pages by one, so the same
	// release can be collected twice; keep one log row per version.
	entries.dedup_by(|a, b| a.0 == b.0);
	let newer = entries
		.iter()
		.filter(|(version, _)| version > current)
		.take(SHOWN_RELEASES)
		.collect::<Vec<_>>();
	let shown = if newer.is_empty() {
		entries
			.iter()
			.filter(|(version, _)| version <= current)
			.take(SHOWN_RELEASES)
			.collect::<Vec<_>>()
	} else {
		newer
	};
	shown
		.into_iter()
		.map(|(version, release)| ui::updates::LogEntry {
			version: version.to_string(),
			date: release
				.published_at
				.as_deref()
				.and_then(|date| date.get(..10))
				.filter(|date| date.bytes().all(|b| b.is_ascii_digit() || b == b'-'))
				.unwrap_or_default()
				.to_owned(),
			sections: release_notes(release.body.as_deref().unwrap_or_default()),
		})
		.collect()
}
/// Release-please markdown to `(heading, bullets)`: links keep their text, commit hashes go.
fn release_notes(body: &str) -> Vec<(String, Vec<String>)> {
	let body = body
		.get(..body.floor_char_boundary(LOG_NOTES))
		.unwrap_or(body);
	let mut sections: Vec<(String, Vec<String>)> = Vec::new();
	let mut items = 0;
	for line in body.lines().map(str::trim) {
		if let Some(heading) = line.strip_prefix("### ") {
			sections.push((plain_markdown(heading), Vec::new()));
		} else if let Some(item) = line.strip_prefix("* ").or_else(|| line.strip_prefix("- ")) {
			let item = plain_markdown(item);
			if item.is_empty() || items == LOG_ITEMS {
				continue;
			}
			items += 1;
			if sections.is_empty() {
				sections.push((String::new(), Vec::new()));
			}
			sections.last_mut().expect("pushed").1.push(item);
		}
	}
	sections.retain(|(_, items)| !items.is_empty());
	sections
}
fn plain_markdown(text: &str) -> String {
	let mut out = String::with_capacity(text.len());
	let mut rest = text;
	while let Some(open) = rest.find('[') {
		let Some(mid) = rest[open..].find("](").map(|i| open + i) else {
			break;
		};
		let Some(close) = rest[mid..].find(')').map(|i| mid + i) else {
			break;
		};
		out.push_str(&rest[..open]);
		out.push_str(&rest[open + 1..mid]);
		rest = &rest[close + 1..];
	}
	out.push_str(rest);
	let mut out = out.replace("**", "").replace('`', "");
	// Release-please closes every bullet with its commit, ` (abc1234)` once unlinked.
	if out.ends_with(')')
		&& let Some(start) = out.rfind(" (")
		&& out[start + 2..out.len() - 1]
			.bytes()
			.all(|b| b.is_ascii_hexdigit())
	{
		out.truncate(start);
	}
	out.trim().to_owned()
}
fn select_release(
	releases: Vec<Release>,
	nightly: bool,
	current: &semver::Version,
) -> Result<Option<Package>, String> {
	if releases.len() > DISCOVERY_RELEASES {
		return Err("The release list exceeds its limit.".into());
	}
	let candidate = releases
		.into_iter()
		.filter_map(|release| {
			let version = release_version(&release.tag_name)?;
			on_channel(&release, &version, nightly).then_some((version, release))
		})
		.max_by(|a, b| a.0.cmp(&b.0));
	let Some((version, release)) = candidate else {
		return Err("No published release is available on this channel yet.".into());
	};
	// Channel changes never silently downgrade an installed build.
	if version <= *current {
		return Ok(None);
	}
	if release.assets.len() > 32 {
		return Err("The release contains too many assets.".into());
	}
	// No in-app installer for this installation: still report the newer version so the
	// UI can show it, but there is no asset to look up or download.
	let Some(wanted) = asset_name(&release.tag_name) else {
		return Ok(Some(Package {
			version: version.to_string(),
			archive: None,
			checksums: None,
			zsync: None,
		}));
	};
	let find = |name: &str| -> Result<Asset, String> {
		let mut found = release.assets.iter().filter(|asset| asset.name == name);
		let asset = found
			.next()
			.ok_or_else(|| format!("This release has no {name} package. Try a later release."))?;
		if found.next().is_some()
			|| asset.size == 0
			|| asset.size > MAX_DOWNLOAD
			|| asset.browser_download_url.len() > 4096
		{
			return Err("The release asset metadata is invalid.".into());
		}
		let expected = format!(
			"https://github.com/ViceVerse-cz/Serein/releases/download/{}/{name}",
			release.tag_name
		);
		if asset.browser_download_url != expected {
			return Err("The asset is not from the Serein release repository.".into());
		}
		Ok(asset.clone())
	};
	let archive = find(&wanted)?;
	let checksums = find("SHA256SUMS.txt")?;
	let zsync = wanted
		.ends_with(".AppImage")
		.then(|| find(&format!("{wanted}.zsync")).ok())
		.flatten()
		.filter(|asset| asset.size <= delta::MAX_CONTROL as u64);
	if checksums.size > 64 * 1024 {
		return Err("The checksum list exceeds its size limit.".into());
	}
	Ok(Some(Package {
		version: version.to_string(),
		archive: Some(archive),
		checksums: Some(checksums),
		zsync,
	}))
}
/// Collect newest-first releases in `LOG_RELEASES`-sized pages until `want`
/// on-channel candidates were scanned, so update discovery is not bounded by
/// the page size (or the changelog cap built on it). Every response keeps
/// the `MAX_METADATA` bound, and scanning stops after `DISCOVERY_RELEASES`
/// releases: the window the single-page request used to cover.
async fn collect_pages<F, Fut>(
	mut fetch: F,
	nightly: bool,
	want: usize,
) -> Result<Vec<Release>, String>
where
	F: FnMut(String) -> Fut,
	Fut: std::future::Future<Output = Result<Vec<u8>, String>>,
{
	let mut releases = Vec::new();
	let mut candidates = std::collections::HashSet::new();
	let mut page = 1usize;
	loop {
		// Keep `per_page` constant: GitHub defines pages by the requested size,
		// so shrinking it would re-request earlier releases instead of advancing.
		let endpoint = format!("{RELEASES}?per_page={LOG_RELEASES}&page={page}");
		let mut parsed: Vec<Release> = serde_json::from_slice(&fetch(endpoint).await?)
			.map_err(|_| "GitHub returned invalid release metadata.".to_owned())?;
		parsed.truncate(DISCOVERY_RELEASES - releases.len());
		// Count distinct versions: a release published mid-paging shifts
		// later pages and can repeat a candidate, which must not satisfy
		// the stop condition early.
		for release in &parsed {
			if release_version(&release.tag_name)
				.is_some_and(|version| on_channel(release, &version, nightly))
			{
				candidates.insert(release.tag_name.clone());
			}
		}
		let short = parsed.len() < LOG_RELEASES;
		releases.extend(parsed);
		if candidates.len() >= want || short || releases.len() >= DISCOVERY_RELEASES {
			return Ok(releases);
		}
		page += 1;
	}
}
async fn check_release(
	nightly: bool,
	cancel: Arc<AtomicBool>,
	cache_path: Option<PathBuf>,
) -> Result<(Option<Package>, Vec<ui::updates::LogEntry>), String> {
	let client = client()?;
	let current = semver::Version::parse(env!("CARGO_PKG_VERSION"))
		.map_err(|_| "This build has an invalid version.".to_owned())?;
	let attempted_at = unix_now();
	if let Some(path) = &cache_path {
		// Record the attempt before fetching, so the one-minute manual gap
		// survives a restart even when this request fails. The previous
		// successful payload is carried over unchanged.
		let cache = cache_with_attempt(load_cache(path), nightly, attempted_at);
		let path = path.clone();
		tokio::task::spawn_blocking(move || write_cache(&path, &cache))
			.await
			.ok();
	}
	let client_ref = &client;
	let flag = &cancel;
	let mut fetch = |endpoint: String| async move {
		bounded_body(client_ref, &endpoint, MAX_METADATA, flag).await
	};
	// Nightly selection and log both come from the paged collection.
	// Production selection comes from /latest alone; paged history below
	// only feeds the log, so a newer stable in history is never offered
	// unless /latest says so, and a full history window cannot turn a good
	// /latest response into an error.
	let (releases, package) = if nightly {
		let releases = collect_pages(&mut fetch, true, 1).await?;
		let package = select_release(releases.clone(), true, &current)?;
		(releases, package)
	} else {
		let body = fetch(format!("{RELEASES}/latest")).await?;
		let latest: Release = serde_json::from_slice(&body)
			.map_err(|_| "GitHub returned invalid release metadata.".to_owned())?;
		let package = select_release(vec![latest.clone()], false, &current)?;
		// Best-effort surrounding stable history for the log, fetched whether
		// or not an update is available; /latest above already decided the
		// package, so a history failure only shortens the log.
		let releases = match collect_pages(&mut fetch, false, SHOWN_RELEASES).await {
			Ok(mut history) if !history.is_empty() => {
				if !history
					.iter()
					.any(|release| release.tag_name == latest.tag_name)
				{
					history.push(latest);
				}
				history
			}
			_ => vec![latest],
		};
		(releases, package)
	};
	let log = release_log(&releases, nightly, &current);
	if let Some(path) = cache_path {
		let now = unix_now();
		let cache = UpdateCache {
			checked_at: now,
			attempted_at,
			build_version: env!("CARGO_PKG_VERSION").into(),
			nightly,
			package: package.clone(),
			log: log
				.iter()
				.map(|entry| CachedLogEntry {
					version: entry.version.clone(),
					date: entry.date.clone(),
					sections: entry.sections.clone(),
				})
				.collect(),
		};
		tokio::task::spawn_blocking(move || write_cache(&path, &cache))
			.await
			.ok();
	}
	Ok((package, log))
}
fn demo_log() -> Vec<ui::updates::LogEntry> {
	[
		(
			"99.0.0",
			"2026-09-30",
			"Message search filters",
			"Fixed voice reconnects after sleep",
		),
		(
			"98.2.0",
			"2026-09-20",
			"Forum gallery view",
			"Reply previews keep their attachment icon",
		),
		(
			"97.0.0",
			"2026-09-10",
			"Tray unread badge",
			"Settings keeps its scroll position",
		),
	]
	.into_iter()
	.map(|(version, date, feature, fix)| ui::updates::LogEntry {
		version: version.into(),
		date: date.into(),
		sections: vec![
			(
				"Features".into(),
				vec![format!("Synthetic preview: {feature}")],
			),
			(
				"Bug Fixes".into(),
				vec![format!("Synthetic preview: {fix}")],
			),
		],
	})
	.collect()
}
fn checksum(body: &[u8], name: &str) -> Result<[u8; 32], String> {
	let body = std::str::from_utf8(body).map_err(|_| "The checksum file is invalid.".to_owned())?;
	let mut result = None;
	for line in body.lines() {
		let mut fields = line.split_whitespace();
		let (Some(hash), Some(file)) = (fields.next(), fields.next()) else {
			continue;
		};
		if file
			.trim_start_matches('*')
			.strip_prefix("./")
			.unwrap_or(file.trim_start_matches('*'))
			!= name
		{
			continue;
		}
		if result.is_some()
			|| fields.next().is_some()
			|| hash.len() != 64
			|| !hash.bytes().all(|b| b.is_ascii_hexdigit())
		{
			return Err("The package checksum is invalid or duplicated.".into());
		}
		let mut bytes = [0; 32];
		for (i, byte) in bytes.iter_mut().enumerate() {
			*byte = u8::from_str_radix(&hash[i * 2..i * 2 + 2], 16)
				.map_err(|_| "Invalid checksum.".to_owned())?;
		}
		result = Some(bytes);
	}
	result.ok_or_else(|| "The release has no checksum for this package.".into())
}
async fn download_package(
	package: Package,
	cancel: Arc<AtomicBool>,
	progress: Arc<AtomicU64>,
) -> Result<Outcome, String> {
	// Only reachable on a platform with an in-app installer; `select_release` only omits
	// these when there is nothing to download, and that path never reaches this function.
	let archive = package
		.archive
		.ok_or("This platform cannot install updates in-app.")?;
	let checksums = package
		.checksums
		.ok_or("This platform cannot install updates in-app.")?;
	let client = client()?;
	let checksum_body =
		bounded_body(&client, &checksums.browser_download_url, 64 * 1024, &cancel).await?;
	let expected = checksum(&checksum_body, &archive.name)?;
	let stage = tokio::task::spawn_blocking(install::create_stage)
		.await
		.map_err(|_| "Could not prepare update storage.".to_owned())??;
	let directory = stage.directory.clone();
	let result = async {
		let reused = if let Some(control) = package.zsync.filter(|_| install::appimage_session()) {
			delta::download(
				&client,
				&archive,
				&control,
				&checksum_body,
				&stage,
				&cancel,
				&progress,
			)
			.await
			.is_ok()
		} else {
			false
		};
		if cancel.load(Ordering::Relaxed) {
			return Err("Update cancelled.".into());
		}
		if !reused {
			let partial = directory.join("package.zip");
			match tokio::fs::remove_file(&partial).await {
				Ok(()) => {}
				Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
				Err(_) => return Err("Could not discard the partial update.".into()),
			}
			progress.store(0, Ordering::Relaxed);
			download_full(&client, &archive, &directory, &expected, &cancel, &progress).await?;
		}
		let path = directory.clone();
		let installation = stage.installation.clone();
		tokio::task::spawn_blocking(move || install::unpack(&path, &installation, &cancel))
			.await
			.map_err(|_| "Could not unpack the update.".to_owned())??;
		Ok(())
	}
	.await;
	match result {
		Ok(()) => Ok(Outcome::Downloaded(stage)),
		Err(error) => {
			tokio::task::spawn_blocking(move || install::cleanup(&directory))
				.await
				.ok();
			Err(error)
		}
	}
}

async fn download_full(
	client: &wreq::Client,
	archive: &Asset,
	directory: &std::path::Path,
	expected: &[u8; 32],
	cancel: &AtomicBool,
	progress: &AtomicU64,
) -> Result<(), String> {
	use tokio::io::AsyncWriteExt;
	let response = response(client, &archive.browser_download_url).await?;
	if response
		.content_length()
		.is_some_and(|size| size != archive.size)
	{
		return Err("The package size does not match its release metadata.".into());
	}
	let mut file = tokio::fs::OpenOptions::new()
		.write(true)
		.create_new(true)
		.open(directory.join("package.zip"))
		.await
		.map_err(|_| "Could not create the update download.".to_owned())?;
	let mut hasher = Sha256::new();
	let mut received = 0_u64;
	let mut response_body = std::pin::pin!(response.bytes_stream());
	while let Some(chunk) = futures_util::StreamExt::next(&mut response_body)
		.await
		.transpose()
		.map_err(|_| "The update download was interrupted.".to_owned())?
	{
		if cancel.load(Ordering::Relaxed) {
			return Err("Update cancelled.".into());
		}
		received = received
			.checked_add(chunk.len() as u64)
			.ok_or("Update size overflow.")?;
		if received > archive.size || received > MAX_DOWNLOAD {
			return Err("The downloaded package exceeds its size limit.".into());
		}
		file.write_all(&chunk)
			.await
			.map_err(|_| "Could not write the update. Check available disk space.".to_owned())?;
		hasher.update(&chunk);
		progress.store(received, Ordering::Relaxed);
	}
	if received != archive.size || hasher.finalize().as_slice() != expected.as_slice() {
		return Err("The update checksum or length did not match. Nothing was installed.".into());
	}
	file.sync_all()
		.await
		.map_err(|_| "Could not save the update package.".to_owned())?;
	drop(file);
	Ok(())
}

/// Offline checks used by the explicit demo debug path, never by release startup.
#[cfg(feature = "demo")]
pub fn debug_check() -> Result<(), String> {
	delta::debug_check()?;
	let stable = release_version("v1.2.3").ok_or("stable version")?;
	let nightly = release_version("v1.2.3-nightly.9.1").ok_or("nightly version")?;
	if nightly >= stable || release_version("v1.2.3/../../bad").is_some() {
		return Err("Version ordering or tag validation failed.".into());
	}
	for address in [
		"http://github.com/x",
		"https://github.com.evil.test/x",
		"https://user@github.com/x",
	] {
		if trusted_url(&url::Url::parse(address).map_err(|_| "URL parse")?) {
			return Err("Untrusted origin accepted.".into());
		}
	}
	let hash = "00".repeat(32);
	if checksum(format!("{hash}  ./package.zip\n").as_bytes(), "package.zip")? != [0; 32]
		|| checksum(
			format!("{hash}  ./package.zip\n{hash}  ./package.zip\n").as_bytes(),
			"package.zip",
		)
		.is_ok()
	{
		return Err("Checksum validation failed.".into());
	}
	let notes = release_notes(
		"## [1.0.0](https://x) (2026-09-28)\n\n### Features\n\n* **voice:** add preview by [@a](https://x) in [#457](https://x) ([f15eac0](https://x))\n",
	);
	if notes
		!= [(
			"Features".to_owned(),
			vec!["voice: add preview by @a in #457".to_owned()],
		)] {
		return Err(format!("Release notes parsed as {notes:?}."));
	}
	install::debug_check()
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::sync::Mutex;

	#[test]
	fn manual_rate_limit_is_reported_as_a_status_without_starting_a_worker() {
		let mut updater = Updater::new(false, None);
		let ctx = egui::Context::default();
		let runtime = tokio::runtime::Builder::new_current_thread()
			.build()
			.unwrap();
		let mut view = ui::updates::Updates {
			check_requested: true,
			..Default::default()
		};
		updater.channel = Some(view.nightly);
		updater.last_attempted_at = Some(u64::MAX);

		assert!(!updater.sync(&ctx, &runtime, &mut view, true));
		assert_eq!(view.status, UpdateStatus::RateLimited);
		assert!(updater.job.is_none());
		assert!(!view.busy);
	}

	fn release_json(index: usize, nightly: bool) -> String {
		let (tag, prerelease) = if nightly {
			(format!("v1.0.0-nightly.{index}.1"), true)
		} else {
			(format!("v1.0.{index}"), false)
		};
		format!(r#"{{"tag_name":"{tag}","draft":false,"prerelease":{prerelease},"assets":[]}}"#)
	}

	fn page_json(total: usize, nightly_at: Option<usize>, per_page: usize, page: usize) -> Vec<u8> {
		let start = (page - 1) * per_page;
		let content = (start..(start + per_page).min(total))
			.map(|index| release_json(index, nightly_at == Some(index)))
			.collect::<Vec<_>>()
			.join(",");
		format!("[{content}]").into_bytes()
	}

	async fn collect(
		total: usize,
		nightly_at: Option<usize>,
	) -> (Vec<Release>, Vec<(usize, usize)>) {
		let requests = Mutex::new(Vec::new());
		let releases = collect_pages(
			|endpoint| {
				let requests = &requests;
				async move {
					let url = url::Url::parse(&endpoint).unwrap();
					let params: std::collections::HashMap<_, _> =
						url.query_pairs().into_owned().collect();
					let per_page: usize = params["per_page"].parse().unwrap();
					let page: usize = params["page"].parse().unwrap();
					requests.lock().unwrap().push((per_page, page));
					Ok(page_json(total, nightly_at, per_page, page))
				}
			},
			true,
			1,
		)
		.await
		.unwrap();
		let requests = requests.into_inner().unwrap();
		(releases, requests)
	}

	#[tokio::test]
	async fn nightly_candidate_on_second_page_is_not_missed() {
		// Thirty non-nightly releases precede the newest nightly and more follow
		// it: stopping at the first full page without a nightly strands the update.
		let (releases, requests) = collect(90, Some(30)).await;
		assert_eq!(requests, [(30, 1), (30, 2)]);
		assert_eq!(releases.len(), 60);
		assert!(releases.iter().any(|release| {
			release_version(&release.tag_name)
				.is_some_and(|version| on_channel(release, &version, true))
		}));
	}

	#[tokio::test]
	async fn paging_stops_at_first_page_short_page_and_discovery_cap() {
		let (releases, requests) = collect(90, Some(0)).await;
		assert_eq!(requests, [(30, 1)]);
		assert_eq!(releases.len(), 30);

		let (releases, requests) = collect(35, None).await;
		assert_eq!(requests, [(30, 1), (30, 2)]);
		assert_eq!(releases.len(), 35);
		assert!(matches!(
			select_release(releases, true, &semver::Version::parse("0.1.0").unwrap()),
			Err(error) if error == "No published release is available on this channel yet."
		));

		let (releases, requests) = collect(150, None).await;
		assert_eq!(requests, [(30, 1), (30, 2), (30, 3), (30, 4)]);
		assert_eq!(releases.len(), DISCOVERY_RELEASES);
	}

	#[tokio::test]
	async fn nightly_in_last_discovery_page_is_found_without_duplicates() {
		let (releases, requests) = collect(150, Some(95)).await;
		assert_eq!(requests, [(30, 1), (30, 2), (30, 3), (30, 4)]);
		assert_eq!(releases.len(), DISCOVERY_RELEASES);
		assert_eq!(releases[95].tag_name, "v1.0.0-nightly.95.1");
		let tags: std::collections::HashSet<_> = releases.iter().map(|r| &r.tag_name).collect();
		assert_eq!(tags.len(), releases.len());
	}

	#[test]
	fn release_log_shows_newer_releases_then_falls_back_to_current() {
		fn release(tag: &str, prerelease: bool) -> Release {
			Release {
				tag_name: tag.to_owned(),
				draft: false,
				prerelease,
				assets: Vec::new(),
				published_at: None,
				body: Some("### Features\n\n* item\n".to_owned()),
			}
		}
		let nightlies: Vec<Release> = (1..=5)
			.map(|index| release(&format!("v1.0.0-nightly.{index}.1"), true))
			.collect();
		fn versions(log: &[ui::updates::LogEntry]) -> Vec<String> {
			log.iter().map(|entry| entry.version.clone()).collect()
		}
		let current = semver::Version::parse("1.0.0-nightly.3.1").unwrap();
		assert_eq!(
			versions(&release_log(&nightlies, true, &current)),
			["1.0.0-nightly.5.1", "1.0.0-nightly.4.1"]
		);
		let current = semver::Version::parse("1.0.0-nightly.5.1").unwrap();
		assert_eq!(
			versions(&release_log(&nightlies, true, &current)),
			[
				"1.0.0-nightly.5.1",
				"1.0.0-nightly.4.1",
				"1.0.0-nightly.3.1"
			]
		);
		let current = semver::Version::parse("1.0.0-nightly.4.1").unwrap();
		assert_eq!(
			versions(&release_log(&nightlies, true, &current)),
			["1.0.0-nightly.5.1"]
		);
		// A release published mid-paging can be collected twice; the log
		// keeps one row per version.
		let mut duplicated = nightlies.clone();
		duplicated.push(nightlies[4].clone());
		let current = semver::Version::parse("1.0.0-nightly.5.1").unwrap();
		assert_eq!(
			versions(&release_log(&duplicated, true, &current)),
			[
				"1.0.0-nightly.5.1",
				"1.0.0-nightly.4.1",
				"1.0.0-nightly.3.1"
			]
		);
	}

	#[test]
	fn update_cache_round_trips_and_rejects_tampered_entries() {
		let path = std::env::temp_dir().join(format!(
			"serein-update-cache-test-{}.json",
			std::process::id()
		));
		let _ = std::fs::remove_file(&path);
		let cache = UpdateCache {
			checked_at: unix_now(),
			attempted_at: unix_now(),
			build_version: env!("CARGO_PKG_VERSION").into(),
			nightly: true,
			package: None,
			log: vec![CachedLogEntry {
				version: "1.0.0-nightly.5.1".into(),
				date: "2026-12-10".into(),
				sections: vec![("Features".into(), vec!["item".into()])],
			}],
		};
		write_cache(&path, &cache);
		let loaded = load_cache(&path).expect("written cache loads");
		assert_eq!(loaded.nightly, cache.nightly);
		assert_eq!(loaded.log.len(), 1);
		assert_eq!(loaded.log[0].version, cache.log[0].version);

		let long = UpdateCache {
			checked_at: unix_now(),
			attempted_at: unix_now(),
			build_version: env!("CARGO_PKG_VERSION").into(),
			nightly: true,
			package: None,
			log: vec![CachedLogEntry {
				version: "1.0.0-nightly.5.1".into(),
				date: "2026-12-10".into(),
				sections: vec![("Features".into(), vec!["x".repeat(5000)])],
			}],
		};
		write_cache(&path, &long);
		assert!(
			load_cache(&path).is_some(),
			"a bullet fresh parsing can produce must survive the cache"
		);
		let mut tampered = UpdateCache {
			checked_at: unix_now(),
			attempted_at: unix_now(),
			build_version: env!("CARGO_PKG_VERSION").into(),
			nightly: true,
			package: Some(Package {
				version: "1.0.0-nightly.9.1".into(),
				archive: Some(Asset {
					name: "evil.zip".into(),
					browser_download_url: "https://github.com/evil/evil.zip".into(),
					size: 1,
				}),
				checksums: None,
				zsync: None,
			}),
			log: Vec::new(),
		};
		write_cache(&path, &tampered);
		assert!(load_cache(&path).is_none(), "foreign package URL rejected");

		tampered.package = None;
		tampered.checked_at = unix_now() + 24 * 3600;
		write_cache(&path, &tampered);
		assert!(
			load_cache(&path).is_none(),
			"far-future check time rejected"
		);
		let _ = std::fs::remove_file(&path);
	}

	fn page_json_mixed(total: usize, stable_at: &[usize], per_page: usize, page: usize) -> Vec<u8> {
		let start = (page - 1) * per_page;
		let content = (start..(start + per_page).min(total))
			.map(|index| release_json(index, !stable_at.contains(&index)))
			.collect::<Vec<_>>()
			.join(",");
		format!("[{content}]").into_bytes()
	}

	#[tokio::test]
	async fn production_history_collects_surrounding_stable_releases() {
		let requests = Mutex::new(Vec::new());
		let releases = collect_pages(
			|endpoint| {
				let requests = &requests;
				async move {
					let url = url::Url::parse(&endpoint).unwrap();
					let params: std::collections::HashMap<_, _> =
						url.query_pairs().into_owned().collect();
					let per_page: usize = params["per_page"].parse().unwrap();
					let page: usize = params["page"].parse().unwrap();
					requests.lock().unwrap().push((per_page, page));
					Ok(page_json_mixed(90, &[0, 40, 80], per_page, page))
				}
			},
			false,
			SHOWN_RELEASES,
		)
		.await
		.unwrap();
		assert_eq!(requests.into_inner().unwrap(), [(30, 1), (30, 2), (30, 3)]);
		let current = semver::Version::parse("1.0.80").unwrap();
		let versions: Vec<String> = release_log(&releases, false, &current)
			.into_iter()
			.map(|entry| entry.version)
			.collect();
		assert_eq!(versions, ["1.0.80", "1.0.40", "1.0.0"]);
	}

	#[tokio::test]
	async fn production_history_paging_counts_distinct_versions() {
		// A publish between page requests shifts later pages by one, so page 2
		// repeats page 1 last stable release; counting occurrences would stop
		// before the third distinct stable release is scanned.
		let requests = Mutex::new(Vec::new());
		let releases = collect_pages(
			|endpoint| {
				let requests = &requests;
				async move {
					let url = url::Url::parse(&endpoint).unwrap();
					let params: std::collections::HashMap<_, _> =
						url.query_pairs().into_owned().collect();
					let per_page: usize = params["per_page"].parse().unwrap();
					let page: usize = params["page"].parse().unwrap();
					requests.lock().unwrap().push((per_page, page));
					let start = (page - 1) * per_page - usize::from(page > 1);
					let end = (start + per_page).min(90);
					let content = (start..end)
						.map(|index| release_json(index, ![0, 29, 80].contains(&index)))
						.collect::<Vec<_>>()
						.join(",");
					Ok(format!("[{content}]").into_bytes())
				}
			},
			false,
			SHOWN_RELEASES,
		)
		.await
		.unwrap();
		assert_eq!(requests.into_inner().unwrap(), [(30, 1), (30, 2), (30, 3)]);
		let current = semver::Version::parse("1.0.80").unwrap();
		let versions: Vec<String> = release_log(&releases, false, &current)
			.into_iter()
			.map(|entry| entry.version)
			.collect();
		assert_eq!(versions, ["1.0.80", "1.0.29", "1.0.0"]);
	}

	#[test]
	fn apply_cache_drops_offers_not_newer_than_the_running_build() {
		let mut updater = Updater::new(false, None);
		updater.channel = Some(true);
		updater.apply_cache(UpdateCache {
			checked_at: unix_now() - 7200,
			attempted_at: unix_now() - 7200,
			build_version: env!("CARGO_PKG_VERSION").into(),
			nightly: true,
			package: Some(Package {
				version: "0.0.1".into(),
				archive: None,
				checksums: None,
				zsync: None,
			}),
			log: Vec::new(),
		});
		assert!(updater.package.is_none());
		assert_eq!(updater.status, UpdateStatus::UpToDate);
		assert!(updater.next_check <= Instant::now());

		updater.apply_cache(UpdateCache {
			checked_at: unix_now(),
			attempted_at: unix_now(),
			build_version: env!("CARGO_PKG_VERSION").into(),
			nightly: true,
			package: Some(Package {
				version: "999.0.0".into(),
				archive: None,
				checksums: None,
				zsync: None,
			}),
			log: Vec::new(),
		});
		assert!(updater.package.is_some());
		let due = updater.next_check;
		assert!(due > Instant::now() && due <= Instant::now() + CHECK_INTERVAL);

		// An expired but still-newer offer stays visible and due, but must not
		// be downloaded before the refresh it is waiting for.
		updater.apply_cache(UpdateCache {
			checked_at: unix_now() - 7200,
			attempted_at: unix_now() - 7200,
			build_version: env!("CARGO_PKG_VERSION").into(),
			nightly: true,
			package: Some(Package {
				version: "999.0.0".into(),
				archive: None,
				checksums: None,
				zsync: None,
			}),
			log: Vec::new(),
		});
		assert!(updater.package.is_some());
		assert!(!updater.auto_download);
		assert!(updater.next_check <= Instant::now());

		// A cache derived by a different build refreshes immediately but
		// keeps its attempt time for the manual-check gap.
		let attempted = unix_now() - 30;
		updater.apply_cache(UpdateCache {
			checked_at: unix_now() - 60,
			attempted_at: attempted,
			build_version: "0.0.0-other".into(),
			nightly: true,
			package: None,
			log: Vec::new(),
		});
		assert!(updater.package.is_none());
		assert!(updater.next_check <= Instant::now());
		assert_eq!(updater.last_attempted_at, Some(attempted));
	}

	#[test]
	fn attempt_recording_preserves_the_successful_payload() {
		let existing = UpdateCache {
			checked_at: 100,
			attempted_at: 100,
			build_version: "1.0.0".into(),
			nightly: true,
			package: None,
			log: vec![CachedLogEntry {
				version: "1.0.0-nightly.5.1".into(),
				date: "2026-12-10".into(),
				sections: Vec::new(),
			}],
		};
		let updated = cache_with_attempt(Some(existing), true, 200);
		assert_eq!(updated.checked_at, 100);
		assert_eq!(updated.attempted_at, 200);
		assert_eq!(updated.build_version, "1.0.0");
		assert_eq!(updated.log.len(), 1);
		let switched = cache_with_attempt(Some(updated), false, 300);
		assert_eq!(switched.checked_at, 0);
		assert_eq!(switched.attempted_at, 300);
		assert!(!switched.nightly);
		assert!(switched.log.is_empty());
	}
}
