//! Credential-free release updates. Work and filesystem access stay off the UI thread.
use eframe::egui;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
	path::PathBuf,
	sync::{
		Arc,
		atomic::{AtomicBool, AtomicU64, Ordering},
		mpsc,
	},
	time::{Duration, Instant},
};
use tokio::runtime::Runtime;

#[path = "updater_delta.rs"]
mod delta;
#[path = "updater_install.rs"]
mod install;
#[path = "updater_paging.rs"]
mod paging;

const RELEASES: &str = "https://api.github.com/repos/ViceVerse-cz/Serein/releases";
const METADATA_LIMIT_ERROR: &str = "Release metadata exceeds the size limit.";
const MAX_DOWNLOAD: u64 = 512 * 1024 * 1024;
const CHECK_INTERVAL: Duration = Duration::from_secs(60 * 60);
const LOG_RELEASES: usize = 30;
const LOG_NOTES: usize = 16 * 1024;
const LOG_ITEMS: usize = 60;

#[derive(Clone, Deserialize)]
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
#[derive(Clone)]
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
	last_check: Option<Instant>,
	job: Option<Job>,
	package: Option<Package>,
	staged: Option<Staged>,
	cleanup_pending: Option<Staged>,
	status: String,
	armed: bool,
	helper: Option<install::Prepared>,
	close_requested: bool,
	auto_download: bool,
	demo_available: bool,
	demo_ready: bool,
	log: Option<Vec<ui::updates::LogEntry>>,
}
impl Updater {
	pub fn new(demo: bool) -> Self {
		Self {
			demo,
			channel: None,
			next_check: Instant::now(),
			last_check: None,
			job: None,
			package: None,
			staged: None,
			cleanup_pending: None,
			status: "Updates have not been checked yet.".into(),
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
				self.status =
					"Synthetic preview: Serein 99.0.0 is available. No network request was made."
						.into();
			}
			if download && self.demo_available {
				self.demo_ready = true;
				self.status =
					"Synthetic preview: update ready to restart. No files were downloaded.".into();
			}
			if restart && self.demo_ready {
				self.status =
					"Synthetic preview: restart simulated. No installation was changed.".into();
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
				"Update checks are disabled in debug builds."
			} else {
				"Load update preferences or choose your update settings to enable checking."
			}
			.into();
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
			self.last_check = None;
			self.status = "Updates have not been checked on this channel yet.".into();
			view.log.clear();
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
								self.status = package.as_ref().map_or_else(
									|| "Serein is up to date on this channel.".into(),
									|p| {
										if install::flatpak_session() {
											format!(
												"Serein {} is available. Update with `flatpak update` or your Software center.",
												p.version,
											)
										} else if install::nix_session() {
											format!(
												"Serein {} is available. Update it through Nix.",
												p.version,
											)
										} else if let Some(cmd) =
											install::linux_package_manager_update_command()
										{
											format!(
												"Serein {} is available. Run `{cmd}` to update.",
												p.version,
											)
										} else {
											format!("Serein {} is available.", p.version)
										}
									},
								);
								self.package = package;
								self.auto_download = true;
							}
							Ok(Outcome::Downloaded(stage)) => {
								self.staged = Some(stage);
								self.status =
									"Update downloaded and verified. Restart when you are ready."
										.into();
							}
							Ok(Outcome::Cleaned) => {}
							Ok(Outcome::Prepared(helper)) => {
								self.helper = Some(helper);
								self.armed = true;
								self.close_requested = true;
								self.status =
									"Update ready. Close Serein to install and restart.".into();
							}
							Err(error) => {
								self.auto_download = false;
								self.status = error;
								self.next_check = Instant::now() + CHECK_INTERVAL;
							}
						}
					}
				}
				Err(mpsc::TryRecvError::Disconnected) => {
					self.job = None;
					self.status = "The update worker stopped. Please try again.".into();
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
						install::prepare_restart(&directory, &installation, version.as_deref())
					})
					.await
					.map_err(|_| "Could not prepare the update restart.".to_owned())??;
					Ok(Outcome::Prepared(helper))
				});
				self.status = "Preparing to restart…".into();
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
				self.status = format!("Downloading Serein {}…", package.version);
				self.start(runtime, ctx, total, move |cancel, progress| {
					download_package(package, cancel, progress)
				});
			} else if self.staged.is_none() && (check || Instant::now() >= self.next_check) {
				if check
					&& self
						.last_check
						.is_some_and(|last| last.elapsed() < Duration::from_secs(60))
				{
					self.status = "Please wait one minute between update checks.".into();
				} else {
					self.last_check = Some(Instant::now());
					self.next_check = Instant::now() + CHECK_INTERVAL;
					let nightly = view.nightly;
					self.start(runtime, ctx, 0, move |cancel, _| async move {
						check_release(nightly, cancel)
							.await
							.map(|(package, log)| Outcome::Checked(package, log))
					});
					self.status = "Checking for updates…".into();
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
			let result = work(worker_cancel, worker_progress)
				.await
				.map_err(|error| format!("Update failed: {error}"));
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
async fn response(
	client: &wreq::Client,
	url: &str,
	diagnostic: Option<(&'static str, &'static str)>,
) -> Result<wreq::Response, String> {
	if !url::Url::parse(url).is_ok_and(|url| trusted_url(&url)) {
		if let Some((channel, endpoint)) = diagnostic {
			updater_diagnostic(
				diagnostics::Level::Warn,
				"request_error",
				channel,
				endpoint,
				None,
				"untrusted_address",
				None,
				0,
				0,
				false,
			);
		}
		return Err("The release contains an untrusted download address.".into());
	}
	let response = client
		.get(url)
		.header(wreq::header::ACCEPT, "application/vnd.github+json")
		.send()
		.await
		.map_err(|_| {
			if let Some((channel, endpoint)) = diagnostic {
				updater_diagnostic(
					diagnostics::Level::Warn,
					"request_error",
					channel,
					endpoint,
					None,
					"network",
					None,
					0,
					0,
					false,
				);
			}
			"Could not reach GitHub. Check your connection and try again.".to_owned()
		})?;
	let status = response.status().as_u16();
	let content_length = response.content_length();
	let channel_endpoint = diagnostic.unwrap_or(("unknown", "unlabelled"));
	match response.status().as_u16() {
		200 => {
			if diagnostic.is_some() {
				updater_diagnostic(
					diagnostics::Level::Info,
					"response",
					channel_endpoint.0,
					channel_endpoint.1,
					Some(status),
					"none",
					content_length,
					0,
					0,
					false,
				);
			}
			Ok(response)
		}
		403 | 429 => {
			if diagnostic.is_some() {
				updater_diagnostic(
					diagnostics::Level::Warn,
					"response",
					channel_endpoint.0,
					channel_endpoint.1,
					Some(status),
					"http_status",
					content_length,
					0,
					0,
					false,
				);
			}
			Err("GitHub's update limit was reached. Try again later.".into())
		}
		404 => {
			if diagnostic.is_some() {
				updater_diagnostic(
					diagnostics::Level::Warn,
					"response",
					channel_endpoint.0,
					channel_endpoint.1,
					Some(status),
					"http_status",
					content_length,
					0,
					0,
					false,
				);
			}
			Err("No published release is available on this channel yet.".into())
		}
		_ => {
			if diagnostic.is_some() {
				updater_diagnostic(
					diagnostics::Level::Warn,
					"response",
					channel_endpoint.0,
					channel_endpoint.1,
					Some(status),
					"http_status",
					content_length,
					0,
					0,
					false,
				);
			}
			Err("GitHub could not provide the update. Try again later.".into())
		}
	}
}
async fn bounded_body(
	client: &wreq::Client,
	url: &str,
	limit: usize,
	cancel: &AtomicBool,
) -> Result<Vec<u8>, String> {
	bounded_body_diagnostic(client, url, limit, cancel, None, "unlabelled").await
}
async fn bounded_body_diagnostic(
	client: &wreq::Client,
	url: &str,
	limit: usize,
	cancel: &AtomicBool,
	channel: Option<&'static str>,
	endpoint: &'static str,
) -> Result<Vec<u8>, String> {
	let diagnostic = channel.map(|channel| (channel, endpoint));
	let response = response(client, url, diagnostic).await?;
	let status = response.status().as_u16();
	let content_length = response.content_length();
	if let Some(channel) = channel {
		updater_bounds(channel, endpoint, content_length, limit as u64, 0);
	}
	if response
		.content_length()
		.is_some_and(|length| length > limit as u64)
	{
		if let Some(channel) = channel {
			updater_diagnostic(
				diagnostics::Level::Warn,
				"body_error",
				channel,
				endpoint,
				Some(status),
				"content_length_limit",
				content_length,
				limit as u64,
				0,
				true,
			);
		}
		return Err(METADATA_LIMIT_ERROR.into());
	}
	let mut body = Vec::new();
	let mut response_body = std::pin::pin!(response.bytes_stream());
	loop {
		let chunk = match futures_util::StreamExt::next(&mut response_body).await {
			Some(Ok(chunk)) => chunk,
			Some(Err(_)) => {
				if let Some(channel) = channel {
					updater_diagnostic(
						diagnostics::Level::Warn,
						"body_error",
						channel,
						endpoint,
						Some(status),
						"read",
						content_length,
						limit as u64,
						body.len() as u64,
						false,
					);
				}
				return Err("The update response was interrupted.".to_owned());
			}
			None => break,
		};
		if cancel.load(Ordering::Relaxed) {
			if let Some(channel) = channel {
				updater_diagnostic(
					diagnostics::Level::Info,
					"body_error",
					channel,
					endpoint,
					Some(status),
					"cancelled",
					content_length,
					limit as u64,
					body.len() as u64,
					false,
				);
			}
			return Err("Update cancelled.".into());
		}
		if chunk.len() > limit.saturating_sub(body.len()) {
			if let Some(channel) = channel {
				updater_diagnostic(
					diagnostics::Level::Warn,
					"body_error",
					channel,
					endpoint,
					Some(status),
					"body_limit",
					content_length,
					limit as u64,
					body.len() as u64 + chunk.len() as u64,
					true,
				);
			}
			return Err(METADATA_LIMIT_ERROR.into());
		}
		body.extend_from_slice(&chunk);
	}
	if let Some(channel) = channel {
		updater_bounds(
			channel,
			endpoint,
			content_length,
			limit as u64,
			body.len() as u64,
		);
	}
	Ok(body)
}

/// Diagnostics intentionally accept only fixed labels and numeric protocol metadata.
#[allow(clippy::too_many_arguments)]
fn updater_diagnostic(
	level: diagnostics::Level,
	label: &'static str,
	channel: &'static str,
	endpoint: &'static str,
	status: Option<u16>,
	error: &'static str,
	content_length: Option<u64>,
	limit: u64,
	bytes: u64,
	truncated: bool,
) {
	diagnostics::record_fields(
		diagnostics::Category::App,
		level,
		label,
		&[
			("channel", channel.into()),
			("endpoint", endpoint.into()),
			("error", error.into()),
		],
	);
	if let Some(status) = status {
		diagnostics::record_fields(
			diagnostics::Category::App,
			level,
			"response_status",
			&[
				("channel", channel.into()),
				("endpoint", endpoint.into()),
				("status", status.into()),
			],
		);
	}
	diagnostics::record_fields(
		diagnostics::Category::App,
		level,
		"response_content_length",
		&[
			("channel", channel.into()),
			("endpoint", endpoint.into()),
			("content_length", content_length.unwrap_or(0).into()),
			("has_content_length", content_length.is_some().into()),
		],
	);
	if truncated {
		diagnostics::record_fields(
			diagnostics::Category::App,
			diagnostics::Level::Warn,
			"response_truncated",
			&[
				("channel", channel.into()),
				("endpoint", endpoint.into()),
				("bytes", bytes.into()),
				("limit", limit.into()),
			],
		);
	}
	if limit > 0 {
		updater_bounds(channel, endpoint, content_length, limit, bytes);
	}
}

fn updater_bounds(
	channel: &'static str,
	endpoint: &'static str,
	content_length: Option<u64>,
	limit: u64,
	bytes: u64,
) {
	diagnostics::record_fields(
		diagnostics::Category::App,
		diagnostics::Level::Debug,
		"response_bounds",
		&[
			("channel", channel.into()),
			("endpoint", endpoint.into()),
			("limit", limit.into()),
			("bytes", bytes.into()),
		],
	);
	diagnostics::record_fields(
		diagnostics::Category::App,
		diagnostics::Level::Debug,
		"response_content_length",
		&[
			("channel", channel.into()),
			("endpoint", endpoint.into()),
			("content_length", content_length.unwrap_or(0).into()),
			("has_content_length", content_length.is_some().into()),
		],
	);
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
	if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
		return install::appimage_session().then(|| format!("serein-{tag}-Linux-X64.AppImage"));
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
/// Releases between the running build and the newest one, notes reduced to plain bullets.
fn release_log(
	releases: &[Release],
	nightly: bool,
	current: &semver::Version,
) -> Vec<ui::updates::LogEntry> {
	let mut entries = releases
		.iter()
		.filter_map(|release| {
			let version = release_version(&release.tag_name)?;
			(version > *current && on_channel(release, &version, nightly))
				.then_some((version, release))
		})
		.collect::<Vec<_>>();
	entries.sort_by(|a, b| b.0.cmp(&a.0));
	entries
		.into_iter()
		.take(LOG_RELEASES)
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
	if releases.len() > 100 {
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
async fn fetch_releases(
	client: &wreq::Client,
	nightly: bool,
	cancel: &AtomicBool,
) -> Result<Vec<Release>, String> {
	let channel = if nightly { "nightly" } else { "production" };
	let endpoint_type = if nightly {
		"release_list"
	} else {
		"latest_release"
	};
	collect_releases(nightly, cancel, |endpoint, limit| async move {
		bounded_body_diagnostic(
			client,
			&endpoint,
			limit,
			cancel,
			Some(channel),
			endpoint_type,
		)
		.await
	})
	.await
}

async fn collect_releases<F, Fut>(
	nightly: bool,
	cancel: &AtomicBool,
	mut fetch: F,
) -> Result<Vec<Release>, String>
where
	F: FnMut(String, usize) -> Fut,
	Fut: std::future::Future<Output = Result<Vec<u8>, String>>,
{
	let channel = if nightly { "nightly" } else { "production" };
	let endpoint_type = if nightly {
		"release_list"
	} else {
		"latest_release"
	};
	let mut pages = paging::Pages::new();
	let mut releases = Vec::new();
	loop {
		if cancel.load(Ordering::Relaxed) {
			return Err("Update cancelled.".into());
		}
		let (per_page, page, limit) = pages.request();
		let endpoint = if nightly {
			format!("{RELEASES}?per_page={per_page}&page={page}")
		} else {
			format!("{RELEASES}/latest")
		};
		let limit = if nightly {
			limit
		} else {
			paging::SINGLE_RELEASE_BYTES
		};
		let body = match fetch(endpoint, limit).await {
			Ok(body) => body,
			Err(error) if nightly && error == METADATA_LIMIT_ERROR && pages.retry_smaller() => {
				continue;
			}
			Err(error) => return Err(error),
		};
		let next = if nightly {
			serde_json::from_slice::<Vec<Release>>(&body)
		} else {
			serde_json::from_slice::<Release>(&body).map(|r| vec![r])
		}
		.map_err(|_| {
			updater_diagnostic(
				diagnostics::Level::Warn,
				"metadata_error",
				channel,
				endpoint_type,
				None,
				"parse",
				None,
				0,
				0,
				false,
			);
			"GitHub returned invalid release metadata.".to_owned()
		})?;
		if !nightly {
			return Ok(next);
		}
		let done = pages
			.accept(next.len(), body.len())
			.map_err(str::to_owned)?;
		releases.extend(next);
		if done {
			return Ok(releases);
		}
	}
}

async fn check_release(
	nightly: bool,
	cancel: Arc<AtomicBool>,
) -> Result<(Option<Package>, Vec<ui::updates::LogEntry>), String> {
	let client = client()?;
	let releases = fetch_releases(&client, nightly, &cancel).await?;
	let channel = if nightly { "nightly" } else { "production" };
	let endpoint_type = if nightly {
		"release_list"
	} else {
		"latest_release"
	};
	let current = semver::Version::parse(env!("CARGO_PKG_VERSION"))
		.map_err(|_| "This build has an invalid version.".to_owned())?;
	let log = release_log(&releases, nightly, &current);
	let selected = select_release(releases, nightly, &current);
	let selection = if matches!(selected, Ok(Some(_))) {
		"selected"
	} else if matches!(selected, Ok(None)) {
		"current"
	} else {
		"rejected"
	};
	updater_diagnostic(
		diagnostics::Level::Info,
		"release_selection",
		channel,
		endpoint_type,
		None,
		selection,
		None,
		0,
		0,
		false,
	);
	selected.map(|package| (package, log))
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
	let response = response(client, &archive.browser_download_url, None).await?;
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
mod metadata_tests {
	use super::*;
	use std::sync::Mutex;

	fn fixture(index: usize, body_size: usize) -> String {
		format!(
			"{{\"tag_name\":\"v1.0.0-nightly.{index}.1\",\"draft\":false,\"prerelease\":true,\"assets\":[],\"body\":\"{}\"}}",
			"x".repeat(body_size)
		)
	}

	#[tokio::test]
	async fn pages_large_release_list_and_splits_an_oversized_later_page() {
		let requests = Mutex::new(Vec::new());
		let cancel = AtomicBool::new(false);
		let releases = collect_releases(true, &cancel, |url, limit| {
			let requests = &requests;
			async move {
				let url = url::Url::parse(&url).unwrap();
				let params: std::collections::HashMap<_, _> =
					url.query_pairs().into_owned().collect();
				let size: usize = params["per_page"].parse().unwrap();
				let page: usize = params["page"].parse().unwrap();
				requests.lock().unwrap().push((size, page));
				let start = (page - 1) * size;
				let content = (start..(start + size).min(64))
					// Page one succeeds; page two exceeds 8 MiB and must be split.
					.map(|i| {
						fixture(
							i + 1,
							if (20..27).contains(&i) {
								1_300_000
							} else {
								500
							},
						)
					})
					.collect::<Vec<_>>()
					.join(",");
				let bytes = format!("[{content}]").into_bytes();
				if bytes.len() > limit {
					Err(METADATA_LIMIT_ERROR.into())
				} else {
					Ok(bytes)
				}
			}
		})
		.await
		.unwrap();
		assert_eq!(releases.len(), 64);
		for (index, release) in releases.iter().enumerate() {
			assert_eq!(release.tag_name, format!("v1.0.0-nightly.{}.1", index + 1));
		}
		let requests = requests.lock().unwrap();
		assert_eq!(requests[0], (20, 1));
		assert_eq!(requests[1], (20, 2));
		assert_eq!(requests[2], (10, 3));
		assert_eq!(requests[3], (5, 5));
		assert!(requests.len() < 60);
	}

	#[tokio::test]
	async fn large_single_release_does_not_force_one_hundred_requests() {
		let requests = Mutex::new(0);
		let cancel = AtomicBool::new(false);
		let releases = collect_releases(true, &cancel, |url, limit| {
			let requests = &requests;
			async move {
				*requests.lock().unwrap() += 1;
				let url = url::Url::parse(&url).unwrap();
				let params: std::collections::HashMap<_, _> =
					url.query_pairs().into_owned().collect();
				let size: usize = params["per_page"].parse().unwrap();
				let page: usize = params["page"].parse().unwrap();
				let start = (page - 1) * size;
				let content = (start..(start + size).min(100))
					.map(|i| fixture(i + 1, if i == 0 { 2_500_000 } else { 10 }))
					.collect::<Vec<_>>()
					.join(",");
				let bytes = format!("[{content}]").into_bytes();
				if bytes.len() > limit {
					Err(METADATA_LIMIT_ERROR.into())
				} else {
					Ok(bytes)
				}
			}
		})
		.await
		.unwrap();
		assert_eq!(releases.len(), 100);
		assert_eq!(*requests.lock().unwrap(), 5);
		for (i, release) in releases.iter().enumerate() {
			assert_eq!(release.tag_name, format!("v1.0.0-nightly.{}.1", i + 1));
		}
	}

	#[tokio::test]
	async fn production_uses_single_release_bound_and_propagates_failures() {
		let cancel = AtomicBool::new(false);
		let production = collect_releases(false, &cancel, |url, limit| async move {
			assert!(url.ends_with("/releases/latest"));
			assert_eq!(limit, paging::SINGLE_RELEASE_BYTES);
			Ok(br#"{"tag_name":"v1.0.0","draft":false,"prerelease":false,"assets":[]}"#.to_vec())
		})
		.await
		.unwrap();
		assert_eq!(production.len(), 1);
		assert!(!production[0].prerelease);
		// A single Production release may exceed the old 2 MiB list limit.
		let large = collect_releases(false, &cancel, |_, limit| async move {
			let body = format!(
				"{{\"tag_name\":\"v1.0.0\",\"draft\":false,\"prerelease\":false,\"assets\":[],\"body\":\"{}\"}}",
				"x".repeat(2 * 1024 * 1024)
			).into_bytes();
			assert!(body.len() <= limit);
			Ok(body)
		}).await.unwrap();
		assert_eq!(large.len(), 1);
		let result = collect_releases(false, &cancel, |_, _| async {
			Err("No published release is available on this channel yet.".into())
		})
		.await;
		assert!(result.err().unwrap().contains("No published release"));
		assert!(
			collect_releases(false, &cancel, |_, _| async { Ok(b"invalid".to_vec()) })
				.await
				.is_err()
		);
		cancel.store(true, Ordering::Relaxed);
		assert!(
			collect_releases(true, &cancel, |_, _| async { panic!("cancelled request") })
				.await
				.is_err()
		);
	}

	#[test]
	fn channel_selection_never_downgrades_and_respects_channel() {
		let make = |tag: &str, prerelease| Release {
			tag_name: tag.into(),
			draft: false,
			prerelease,
			assets: vec![],
			published_at: None,
			body: None,
		};
		let releases = vec![make("v1.0.0", false), make("v1.0.0-nightly.2.1", true)];
		let current = semver::Version::parse("1.0.0").unwrap();
		assert!(
			select_release(releases.clone(), false, &current)
				.unwrap()
				.is_none()
		);
		assert!(select_release(releases, true, &current).unwrap().is_none());
	}
}
