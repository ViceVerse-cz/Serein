//! Offline translation: released Firefox model downloads plus local fxtranslate jobs.
//!
//! One worker fetches the released-model catalog and downloads/removes language packages;
//! another translates queued message text without touching the network. Models live under
//! `<data_dir>/translation/models`, the catalog response cache is bounded to 2 MiB, and
//! message translations stay session-only in `ui::translation`.
use eframe::egui;
use futures_util::StreamExt;
use std::{
	collections::BTreeSet,
	fs::{self, File},
	io::Write,
	path::{Path, PathBuf},
	sync::{Arc, Mutex, mpsc},
	time::{Duration, Instant, SystemTime},
};
use translation::{
	Catalog, MAX_CATALOG_BYTES, MAX_INPUT_BYTES, ModelRecord, ModelStore, Package, Pair,
	catalog::{load_cache, save_cache},
};

const CATALOG_MAX_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const MAX_QUEUED_JOBS: usize = 16;
const MAX_QUEUED_RESULTS: usize = 64;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const READ_TIMEOUT: Duration = Duration::from_secs(30);
const FETCH_TIMEOUT: Duration = Duration::from_secs(60);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Default)]
pub struct Shared {
	snapshot: Mutex<ui::translation::CatalogSnapshot>,
	catalog: Mutex<Option<Arc<Catalog>>>,
	results: Mutex<std::collections::VecDeque<ui::translation::TranslationResult>>,
}

enum ModelRequest {
	Refresh,
	SetTarget(String),
	Install { language: String, target: String },
	Remove { language: String, target: String },
}

pub struct Translation {
	demo: bool,
	shared: Arc<Shared>,
	models: Option<mpsc::SyncSender<ModelRequest>>,
	jobs: Option<mpsc::SyncSender<ui::translation::TranslateRequest>>,
	target_sent: String,
	demo_ready: bool,
}

impl Translation {
	pub fn start(ctx: &egui::Context) -> Self {
		let shared = Arc::new(Shared::default());
		let Some(root) = local_store::data_dir()
			.ok()
			.map(|root| root.join("translation"))
		else {
			*shared.snapshot.lock().unwrap() = ui::translation::CatalogSnapshot {
				revision: 1,
				error: true,
				loading: false,
				..Default::default()
			};
			return Self {
				demo: false,
				shared,
				models: None,
				jobs: None,
				target_sent: String::new(),
				demo_ready: false,
			};
		};
		let (model_tx, model_rx) = mpsc::sync_channel(8);
		let (job_tx, job_rx) = mpsc::sync_channel(MAX_QUEUED_JOBS);
		let worker_root = root.clone();
		let worker_shared = shared.clone();
		let wake = ctx.clone();
		let _ = std::thread::Builder::new()
			.name("serein-translation-models".into())
			.spawn(move || model_worker(worker_root, worker_shared, model_rx, wake));
		let worker_shared = shared.clone();
		let wake = ctx.clone();
		let _ = std::thread::Builder::new()
			.name("serein-translation-engine".into())
			.spawn(move || translation_worker(root.join("models"), worker_shared, job_rx, wake));
		Self {
			demo: false,
			shared,
			models: Some(model_tx),
			jobs: Some(job_tx),
			target_sent: String::new(),
			demo_ready: false,
		}
	}

	#[cfg(feature = "demo")]
	pub fn demo() -> Self {
		Self {
			demo: true,
			shared: Arc::new(Shared::default()),
			models: None,
			jobs: None,
			target_sent: "en".into(),
			demo_ready: false,
		}
	}

	#[cfg(not(feature = "demo"))]
	pub fn demo() -> Self {
		Self::start(&egui::Context::default())
	}

	pub fn sync(&mut self, ctx: &egui::Context, ui: &mut ui::MessagingUi) {
		if self.demo {
			self.sync_demo(ui);
			ctx.request_repaint_after(Duration::from_millis(250));
			return;
		}
		let snapshot = {
			let current = self.shared.snapshot.lock().unwrap();
			(current.revision != ui.translation.revision).then(|| current.clone())
		};
		if let Some(snapshot) = snapshot {
			ui.apply_translation_snapshot(snapshot);
		}
		let results: Vec<_> = {
			let mut queue = self.shared.results.lock().unwrap();
			queue.drain(..).collect()
		};
		for result in results {
			ui.apply_translation_result(result);
		}

		let target = ui.translation_target_tag();
		if target != self.target_sent
			&& let Some(sender) = &self.models
			&& sender
				.try_send(ModelRequest::SetTarget(target.clone()))
				.is_ok()
		{
			self.target_sent = target;
		}
		if std::mem::take(&mut ui.translation.refresh_request)
			&& let Some(sender) = &self.models
			&& sender.try_send(ModelRequest::Refresh).is_err()
		{
			ui.translation.refresh_request = true;
		}
		if let Some(language) = ui.translation.install_request.take() {
			let target = ui.translation_target_tag();
			let sent = self.models.as_ref().is_some_and(|sender| {
				sender
					.try_send(ModelRequest::Install {
						language: language.clone(),
						target,
					})
					.is_ok()
			});
			if !sent {
				ui.translation.install_request = Some(language);
			}
		}
		if let Some(language) = ui.translation.remove_request.take() {
			let target = ui.translation_target_tag();
			let sent = self.models.as_ref().is_some_and(|sender| {
				sender
					.try_send(ModelRequest::Remove {
						language: language.clone(),
						target,
					})
					.is_ok()
			});
			if !sent {
				ui.translation.remove_request = Some(language);
			}
		}
		let requests = std::mem::take(&mut ui.translation.translate_requests);
		for request in requests {
			let sent = self
				.jobs
				.as_ref()
				.is_some_and(|sender| sender.try_send(request.clone()).is_ok());
			if !sent {
				ui.fail_translation_request(request.id, ui::translation::TranslationFailure::Busy);
			}
		}
	}

	fn sync_demo(&mut self, ui: &mut ui::MessagingUi) {
		if !self.demo_ready {
			self.demo_ready = true;
			let snapshot = demo_snapshot();
			*self.shared.snapshot.lock().unwrap() = snapshot.clone();
			ui.apply_translation_snapshot(snapshot);
		}
		let _ = std::mem::take(&mut ui.translation.refresh_request);
		if let Some(language) = ui.translation.install_request.take() {
			// Fixture-only: show the language as downloaded immediately.
			let mut snapshot = self.shared.snapshot.lock().unwrap().clone();
			if let Some(package) = snapshot
				.packages
				.iter_mut()
				.find(|package| package.tag == language)
			{
				package.status = ui::translation::PackageStatus::Downloaded;
				snapshot.revision = snapshot.revision.wrapping_add(1);
			}
			*self.shared.snapshot.lock().unwrap() = snapshot.clone();
			ui.apply_translation_snapshot(snapshot);
		}
		if let Some(language) = ui.translation.remove_request.take() {
			let mut snapshot = self.shared.snapshot.lock().unwrap().clone();
			if let Some(package) = snapshot
				.packages
				.iter_mut()
				.find(|package| package.tag == language)
			{
				package.status = ui::translation::PackageStatus::NotDownloaded;
				snapshot.revision = snapshot.revision.wrapping_add(1);
			}
			*self.shared.snapshot.lock().unwrap() = snapshot.clone();
			ui.apply_translation_snapshot(snapshot);
		}
		for request in std::mem::take(&mut ui.translation.translate_requests) {
			ui.apply_translation_result(ui::translation::TranslationResult {
				request: request.id,
				channel: request.channel,
				message: request.message,
				outcome: ui::translation::TranslationOutcome::Done {
					source: "es".into(),
					source_name: "Español".into(),
					target_name: "English".into(),
					text: format!("Demo translation: {}", request.text),
					truncated: false,
				},
			});
		}
	}
}

fn create_private_dir(path: &Path) -> std::io::Result<()> {
	#[cfg(unix)]
	{
		use std::os::unix::fs::DirBuilderExt;
		fs::DirBuilder::new()
			.recursive(true)
			.mode(0o700)
			.create(path)
	}
	#[cfg(not(unix))]
	{
		fs::create_dir_all(path)
	}
}

fn http_client(timeout: Duration) -> Result<wreq::Client, String> {
	// The first frame publishes the configured route; wait briefly so a saved proxy or relay is
	// applied before model metadata is fetched.
	let started = Instant::now();
	while !client_core::network_bypass::current().ready
		&& started.elapsed() < Duration::from_secs(5)
	{
		std::thread::sleep(Duration::from_millis(50));
	}
	client_core::network_bypass::apply_to_builder(wreq::Client::builder())
		.redirect(wreq::redirect::Policy::none())
		.connect_timeout(CONNECT_TIMEOUT)
		.read_timeout(READ_TIMEOUT)
		.timeout(timeout)
		.build()
		.map_err(|error| error.to_string())
}

struct ModelWorker {
	root: PathBuf,
	catalog_path: PathBuf,
	store: ModelStore,
	catalog: Option<Arc<Catalog>>,
	target: String,
	failed: BTreeSet<String>,
	active: Option<ui::translation::DownloadProgress>,
	runtime: tokio::runtime::Runtime,
}

impl ModelWorker {
	fn new(root: PathBuf) -> Option<Self> {
		create_private_dir(&root.join("models")).ok()?;
		create_private_dir(&root.join("downloads")).ok()?;
		ModelStore::new(root.join("models")).clear_partials();
		// Isolated workers never resume a stale partial file; clear files left by a crash.
		if let Ok(entries) = fs::read_dir(root.join("downloads")) {
			for entry in entries.flatten().take(64) {
				if entry.file_type().is_ok_and(|kind| kind.is_file()) {
					let _ = fs::remove_file(entry.path());
				}
			}
		}
		let runtime = tokio::runtime::Builder::new_current_thread()
			.enable_all()
			.build()
			.ok()?;
		Some(Self {
			catalog_path: root.join("catalog.json"),
			store: ModelStore::new(root.join("models")),
			root,
			catalog: None,
			target: String::new(),
			failed: BTreeSet::new(),
			active: None,
			runtime,
		})
	}

	fn publish(&self, shared: &Shared, wake: &egui::Context, loading: bool, error: bool) {
		let mut snapshot = shared.snapshot.lock().unwrap();
		let revision = snapshot.revision.wrapping_add(1);
		let packages = self
			.catalog
			.as_ref()
			.map(|catalog| self.packages(catalog))
			.unwrap_or_default();
		let languages = self
			.catalog
			.as_ref()
			.map(|catalog| {
				catalog
					.languages()
					.iter()
					.map(|language| ui::translation::LanguageOption {
						tag: language.tag.clone(),
						name: language.name.clone(),
					})
					.collect()
			})
			.unwrap_or_default();
		*snapshot = ui::translation::CatalogSnapshot {
			revision,
			loading,
			error,
			target: self.target.clone(),
			languages,
			packages,
			total_bytes: self.store.total_bytes(),
			active: self.active.clone(),
		};
		drop(snapshot);
		wake.request_repaint();
	}

	fn packages(&self, catalog: &Catalog) -> Vec<ui::translation::PackageView> {
		let mut packages = Vec::new();
		for language in catalog.languages() {
			if language.tag == self.target {
				continue;
			}
			let Some(package) = catalog.package(&self.target, &language.tag) else {
				continue;
			};
			// `Downloaded` means the current-target package is complete (drives auto-retry).
			// Partially installed pairs keep the language visible and deletable via `Failed`.
			let complete = package
				.pairs
				.iter()
				.all(|pair| self.store.pair_is_installed(pair));
			let installed_any = catalog
				.pairs()
				.iter()
				.filter(|pair| pair.source == language.tag || pair.target == language.tag)
				.any(|pair| self.store.pair_is_installed(pair));
			let status = if self
				.active
				.as_ref()
				.is_some_and(|active| active.language == language.tag)
			{
				ui::translation::PackageStatus::Downloading
			} else if complete {
				ui::translation::PackageStatus::Downloaded
			} else if installed_any || self.failed.contains(&language.tag) {
				ui::translation::PackageStatus::Failed
			} else {
				ui::translation::PackageStatus::NotDownloaded
			};
			packages.push(ui::translation::PackageView {
				tag: language.tag.clone(),
				name: language.name.clone(),
				bytes: package.download_size,
				status,
			});
		}
		packages
	}

	fn set_catalog(&mut self, catalog: Catalog, shared: &Shared) {
		let catalog = Arc::new(catalog);
		*shared.catalog.lock().unwrap() = Some(catalog.clone());
		self.catalog = Some(catalog);
	}

	fn fetch_catalog(&mut self) -> Result<(Catalog, Vec<u8>), String> {
		let client = http_client(FETCH_TIMEOUT)?;
		self.runtime.block_on(async {
			let response = client
				.get(translation::RECORDS_URL)
				.header(wreq::header::ACCEPT, "application/json")
				.header(wreq::header::ACCEPT_ENCODING, "identity")
				.send()
				.await
				.map_err(|error| format!("catalog request failed: {error}"))?;
			if response.status() != wreq::StatusCode::OK {
				return Err(format!("catalog request returned {}", response.status()));
			}
			if response
				.headers()
				.get(wreq::header::CONTENT_ENCODING)
				.is_some_and(|value| value != "identity")
			{
				return Err("catalog response has unexpected content encoding".into());
			}
			if response
				.headers()
				.get(wreq::header::CONTENT_LENGTH)
				.and_then(|value| value.to_str().ok())
				.and_then(|value| value.parse::<usize>().ok())
				.is_some_and(|length| length > MAX_CATALOG_BYTES)
			{
				return Err("catalog response exceeds the size limit".into());
			}
			let mut body = Vec::new();
			let mut stream = std::pin::pin!(response.bytes_stream());
			while let Some(chunk) = stream.next().await {
				let chunk = chunk.map_err(|error| format!("catalog read failed: {error}"))?;
				if body.len().saturating_add(chunk.len()) > MAX_CATALOG_BYTES {
					return Err("catalog response exceeds the size limit".into());
				}
				body.extend_from_slice(&chunk);
			}
			let text =
				String::from_utf8(body.clone()).map_err(|_| "catalog response is not UTF-8")?;
			let catalog = Catalog::parse(&text).map_err(|error| error.to_string())?;
			if catalog.is_empty() {
				return Err("translation model catalog is empty".into());
			}
			Ok((catalog, body))
		})
	}

	fn refresh(&mut self, shared: &Shared, wake: &egui::Context, force: bool) {
		let fresh = self
			.catalog_path
			.metadata()
			.ok()
			.and_then(|meta| meta.modified().ok())
			.and_then(|modified| SystemTime::now().duration_since(modified).ok())
			.is_some_and(|age| age < CATALOG_MAX_AGE);
		if !force && fresh && self.catalog.is_some() {
			self.publish(shared, wake, false, false);
			return;
		}
		self.publish(shared, wake, true, false);
		match self.fetch_catalog() {
			Ok((catalog, body)) => {
				let _ = save_cache(&self.catalog_path, &body);
				self.set_catalog(catalog, shared);
				self.publish(shared, wake, false, false);
			}
			Err(_) => {
				diagnostics::record(
					diagnostics::Category::App,
					diagnostics::Level::Warn,
					"translation model catalog fetch failed",
				);
				if self.catalog.is_none() {
					self.publish(shared, wake, false, true);
				} else {
					self.publish(shared, wake, false, false);
				}
			}
		}
	}
}

async fn download_record(
	client: &wreq::Client,
	record: &ModelRecord,
	path: &Path,
	mut on_progress: impl FnMut(u64),
) -> Result<(), String> {
	let response = client
		.get(record.url())
		.header(wreq::header::ACCEPT_ENCODING, "identity")
		.send()
		.await
		.map_err(|error| format!("download failed: {error}"))?;
	if response.status() != wreq::StatusCode::OK {
		return Err(format!("download returned {}", response.status()));
	}
	if response
		.headers()
		.get(wreq::header::CONTENT_ENCODING)
		.is_some_and(|value| value != "identity")
	{
		return Err("download has unexpected content encoding".into());
	}
	if response
		.headers()
		.get(wreq::header::CONTENT_LENGTH)
		.and_then(|value| value.to_str().ok())
		.and_then(|value| value.parse::<u64>().ok())
		.is_some_and(|length| length != record.download_size)
	{
		return Err("download size mismatch".into());
	}
	let mut file = File::create(path).map_err(|error| error.to_string())?;
	let mut total = 0u64;
	let mut stream = std::pin::pin!(response.bytes_stream());
	while let Some(chunk) = stream.next().await {
		let chunk = chunk.map_err(|error| format!("download read failed: {error}"))?;
		total = total.saturating_add(chunk.len() as u64);
		if total > record.download_size {
			return Err("download exceeds recorded size".into());
		}
		file.write_all(&chunk).map_err(|error| error.to_string())?;
		on_progress(total);
	}
	if total != record.download_size {
		return Err("download truncated".into());
	}
	file.sync_all().map_err(|error| error.to_string())?;
	Ok(())
}

fn model_worker(
	root: PathBuf,
	shared: Arc<Shared>,
	requests: mpsc::Receiver<ModelRequest>,
	wake: egui::Context,
) {
	let Some(mut worker) = ModelWorker::new(root) else {
		*shared.snapshot.lock().unwrap() = ui::translation::CatalogSnapshot {
			revision: 1,
			error: true,
			loading: false,
			..Default::default()
		};
		wake.request_repaint();
		return;
	};
	if let Some(cached) = load_cache(&worker.catalog_path) {
		worker.set_catalog(cached, &shared);
		worker.publish(&shared, &wake, true, false);
	} else {
		worker.publish(&shared, &wake, true, false);
	}
	worker.refresh(&shared, &wake, false);
	while let Ok(request) = requests.recv() {
		match request {
			ModelRequest::Refresh => {
				worker.refresh(&shared, &wake, true);
			}
			ModelRequest::SetTarget(target) => {
				let target = worker
					.catalog
					.as_ref()
					.and_then(|catalog| catalog.resolve(&target))
					.unwrap_or(target);
				if worker.target != target {
					worker.failed.clear();
					worker.target = target;
				}
				worker.publish(&shared, &wake, false, worker.catalog.is_none());
			}
			ModelRequest::Install { language, target } => {
				worker.install(&shared, &wake, &language, &target);
			}
			ModelRequest::Remove { language, target } => {
				worker.remove(&shared, &wake, &language, &target);
			}
		}
	}
}

impl ModelWorker {
	fn install(&mut self, shared: &Shared, wake: &egui::Context, language: &str, target: &str) {
		if self.active.is_some() {
			return;
		}
		let Some(catalog) = self.catalog.clone() else {
			self.failed.insert(language.to_owned());
			self.publish(shared, wake, false, false);
			return;
		};
		let target = catalog.resolve(target).unwrap_or_else(|| target.to_owned());
		if self.target != target {
			self.target = target.clone();
			self.failed.clear();
		}
		let Some(package) = catalog.package(&target, language) else {
			self.failed.insert(language.to_owned());
			self.publish(shared, wake, false, false);
			return;
		};
		let language = package.language.tag.clone();
		self.failed.remove(&language);
		let total = package.download_size;
		let mut received: u64 = package
			.pairs
			.iter()
			.flat_map(|pair| pair.files.iter())
			.filter(|record| self.store.is_file_cached(record))
			.map(|record| record.download_size)
			.sum();
		self.active = Some(ui::translation::DownloadProgress {
			language: language.clone(),
			received,
			total,
		});
		self.publish(shared, wake, false, false);
		let result = self.download_package(shared, wake, &catalog, &package, &mut received);
		if result.is_ok() {
			for pair in &package.pairs {
				self.store.prune_superseded(pair);
			}
		}
		self.active = None;
		if let Err(error) = result {
			let _ = error;
			self.failed.insert(language.clone());
			diagnostics::record(
				diagnostics::Category::App,
				diagnostics::Level::Warn,
				"translation model download failed",
			);
		}
		self.publish(shared, wake, false, false);
	}

	fn download_package(
		&mut self,
		shared: &Shared,
		wake: &egui::Context,
		_catalog: &Catalog,
		package: &Package,
		received: &mut u64,
	) -> Result<(), String> {
		let downloads = self.root.join("downloads");
		create_private_dir(&downloads).map_err(|error| error.to_string())?;
		let client = http_client(DOWNLOAD_TIMEOUT)?;
		for pair in &package.pairs {
			for record in &pair.files {
				if self.store.is_file_cached(record) {
					continue;
				}
				let temp = downloads.join(&record.name);
				let _ = fs::remove_file(&temp);
				let base = *received;
				let mut last = Instant::now();
				let result = self.runtime.block_on(download_record(
					&client,
					record,
					&temp,
					|file_received| {
						let total_received = base.saturating_add(file_received);
						if last.elapsed() >= Duration::from_millis(150) {
							last = Instant::now();
							let mut snapshot = shared.snapshot.lock().unwrap();
							if let Some(active) = snapshot.active.as_mut() {
								active.received = total_received;
							}
							snapshot.revision = snapshot.revision.wrapping_add(1);
							drop(snapshot);
							wake.request_repaint();
						}
					},
				));
				if let Err(error) = result {
					let _ = fs::remove_file(&temp);
					return Err(error);
				}
				let installed = File::open(&temp)
					.map_err(|error| error.to_string())
					.and_then(|file| {
						self.store
							.install(record, file)
							.map(|_| ())
							.map_err(|error| error.to_string())
					});
				let _ = fs::remove_file(&temp);
				installed?;
				*received = base.saturating_add(record.download_size);
				if let Some(active) = self.active.as_mut() {
					active.received = *received;
				}
			}
			// Record this pair's manifest now so a later pair's failure cannot strand it.
			let _ = self.store.commit_manifest(pair);
		}
		Ok(())
	}

	fn remove(&mut self, shared: &Shared, wake: &egui::Context, language: &str, target: &str) {
		if self.active.is_some() {
			return;
		}
		let Some(catalog) = self.catalog.clone() else {
			return;
		};
		let target = catalog.resolve(target).unwrap_or_else(|| target.to_owned());
		if self.target != target {
			self.target = target;
			self.failed.clear();
		}
		let language = catalog
			.resolve(language)
			.unwrap_or_else(|| language.to_owned());
		// Pairs of other fully-installed current-target packages must survive: deleting a
		// hub language (e.g. English) would otherwise delete pivot legs they need.
		let installed = self.store.installed_pairs();
		let mut protected: std::collections::BTreeSet<(String, String)> =
			std::collections::BTreeSet::new();
		for other in catalog.languages() {
			if other.tag == language {
				continue;
			}
			// Protect only pairs another language depends on: those in its package for
			// some target it is actually installed for. A package counts as installed
			// when at least one of its pairs is on disk (covers target switches where
			// the other language's current-target package is incomplete), and only its
			// installed pairs are protected — ordinary deletion proceeds otherwise.
			for target in catalog.languages() {
				let Some(package) = catalog.package(&target.tag, &other.tag) else {
					continue;
				};
				if package
					.pairs
					.iter()
					.any(|pair| self.store.pair_is_installed(pair))
				{
					for pair in &package.pairs {
						if self.store.pair_is_installed(pair) {
							protected.insert((pair.source.clone(), pair.target.clone()));
						}
					}
				}
			}
		}
		let mut pairs: Vec<(String, String)> = catalog
			.pairs()
			.iter()
			.filter(|pair| {
				(pair.source == language || pair.target == language)
					&& !protected.contains(&(pair.source.clone(), pair.target.clone()))
			})
			.map(|pair| (pair.source.clone(), pair.target.clone()))
			.collect();
		// Orphaned on-disk pairs (removed from the catalog) naming this language go too.
		for installed_pair in &installed {
			if (installed_pair.0 == language || installed_pair.1 == language)
				&& !protected.contains(installed_pair)
				&& !pairs.contains(installed_pair)
			{
				pairs.push(installed_pair.clone());
			}
		}
		let mut failed_remove = false;
		for (source, target_lang) in pairs {
			if self.store.remove_pair(&source, &target_lang).is_err() {
				failed_remove = true;
			}
		}
		if failed_remove {
			diagnostics::record(
				diagnostics::Category::App,
				diagnostics::Level::Warn,
				"translation model removal failed",
			);
		}
		self.failed.remove(&language);
		self.publish(shared, wake, false, false);
	}
}

fn translation_worker(
	store_root: PathBuf,
	shared: Arc<Shared>,
	jobs: mpsc::Receiver<ui::translation::TranslateRequest>,
	wake: egui::Context,
) {
	let store = ModelStore::new(store_root);
	while let Ok(job) = jobs.recv() {
		let outcome = translate_job(&store, &shared, &job);
		let mut queue = shared.results.lock().unwrap();
		if queue.len() >= MAX_QUEUED_RESULTS {
			queue.pop_front();
		}
		queue.push_back(ui::translation::TranslationResult {
			request: job.id,
			channel: job.channel,
			message: job.message,
			outcome,
		});
		drop(queue);
		wake.request_repaint();
	}
}

fn translate_job(
	store: &ModelStore,
	shared: &Shared,
	job: &ui::translation::TranslateRequest,
) -> ui::translation::TranslationOutcome {
	use ui::translation::{TranslationFailure, TranslationOutcome};
	let catalog = shared.catalog.lock().unwrap().clone();
	let Some(catalog) = catalog else {
		return TranslationOutcome::Failed(TranslationFailure::CatalogUnavailable);
	};
	let Some(target) = catalog.resolve(&job.target) else {
		return TranslationOutcome::Failed(TranslationFailure::UnsupportedLanguage);
	};
	let Some(source_tag) = translation::detect::detect_tag(&job.text) else {
		return TranslationOutcome::Failed(TranslationFailure::UnsupportedLanguage);
	};
	let Some(source) = catalog.resolve(&source_tag) else {
		return TranslationOutcome::Failed(TranslationFailure::UnsupportedLanguage);
	};
	let target_name = catalog
		.language(&target)
		.map(|language| language.name.clone())
		.unwrap_or_else(|| target.clone());
	if source == target {
		return TranslationOutcome::SameLanguage {
			language_name: target_name,
		};
	}
	let source_name = catalog
		.language(&source)
		.map(|language| language.name.clone())
		.unwrap_or_else(|| source.clone());
	let Some(route) = catalog.route(&source, &target) else {
		return TranslationOutcome::Failed(TranslationFailure::NoRoute);
	};
	let pairs: Vec<Option<&Pair>> = route
		.pairs()
		.into_iter()
		.map(|(source, target)| catalog.pair(&source, &target))
		.collect();
	let missing = pairs
		.iter()
		.flatten()
		.any(|pair| store.pair_files_any_version(pair).is_none());
	if missing {
		let bytes = catalog
			.package(&target, &source)
			.map(|package| package.download_size)
			.unwrap_or(0);
		return TranslationOutcome::Missing {
			language: source,
			language_name: source_name,
			bytes,
		};
	}
	let loaded = match translation::LoadedRoute::load(&catalog, store, &route) {
		Ok(loaded) => loaded,
		Err(_) => {
			// A file may have been removed between the checks and load.
			let bytes = catalog
				.package(&target, &source)
				.map(|package| package.download_size)
				.unwrap_or(0);
			let still_missing = pairs
				.iter()
				.flatten()
				.any(|pair| store.pair_files_any_version(pair).is_none());
			if still_missing {
				return TranslationOutcome::Missing {
					language: source,
					language_name: source_name,
					bytes,
				};
			}
			return TranslationOutcome::Failed(TranslationFailure::Engine);
		}
	};
	let input = job.text.len().min(MAX_INPUT_BYTES);
	let mut end = input;
	while !job.text.is_char_boundary(end) {
		end -= 1;
	}
	let result = loaded.translate(&job.text[..end]);
	TranslationOutcome::Done {
		source,
		source_name,
		target_name,
		text: result.text,
		truncated: result.truncated || end < job.text.len(),
	}
}

/// Captures synthetic `--demo` frames for UI evidence after a short warmup.
#[cfg(feature = "demo")]
pub struct EvidenceCapture {
	output: PathBuf,
	started: Instant,
	requested: bool,
	screenshot: Option<std::sync::mpsc::Receiver<Arc<egui::ColorImage>>>,
	writer: Option<std::thread::JoinHandle<Result<(), String>>>,
}

#[cfg(feature = "demo")]
impl EvidenceCapture {
	/// `--demo-translation-evidence=<path>` saves one native framebuffer capture and exits.
	pub fn from_args() -> Option<Self> {
		let output = std::env::args().find_map(|arg| {
			arg.strip_prefix("--demo-translation-evidence=")
				.filter(|path| !path.is_empty())
				.map(PathBuf::from)
		})?;
		Some(Self {
			output,
			started: Instant::now(),
			requested: false,
			screenshot: None,
			writer: None,
		})
	}

	pub fn tick(&mut self, ctx: &egui::Context) {
		if self.writer.is_none()
			&& self.requested
			&& let Some(image) = self.screenshot.as_ref().and_then(|rx| rx.try_recv().ok())
		{
			let output = self.output.clone();
			self.writer = Some(std::thread::spawn(move || {
				if image.resolution()[0] > 4096 || image.resolution()[1] > 4096 {
					return Err("Screenshot exceeds the 4096-pixel dimension limit".into());
				}
				let bytes: Vec<u8> = image
					.pixels()
					.iter()
					.flat_map(|pixel| pixel.to_srgba_unmultiplied())
					.collect();
				let image = image::RgbaImage::from_raw(
					image.resolution()[0] as u32,
					image.resolution()[1] as u32,
					bytes,
				)
				.ok_or("Invalid screenshot pixel count")?;
				if let Some(parent) = output.parent() {
					std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
				}
				image
					.save_with_format(&output, image::ImageFormat::Png)
					.map_err(|error| error.to_string())?;
				Ok(())
			}));
		}
		if self
			.writer
			.as_ref()
			.is_some_and(|writer| writer.is_finished())
		{
			match self.writer.take().unwrap().join() {
				Ok(Ok(())) => println!(
					"Saved offline translation evidence: {}",
					self.output.display()
				),
				Ok(Err(error)) => eprintln!("Offline screenshot save failed: {error}"),
				Err(_) => eprintln!("Offline screenshot writer failed"),
			}
			ctx.send_viewport_cmd(egui::ViewportCommand::Close);
			return;
		}
		if self.started.elapsed() > Duration::from_secs(20) {
			eprintln!("Native screenshot callback did not complete within 20 seconds");
			ctx.send_viewport_cmd(egui::ViewportCommand::Close);
			return;
		}
		if !self.requested && self.started.elapsed() >= Duration::from_secs(4) {
			self.requested = true;
			let (send, receive) = std::sync::mpsc::sync_channel(1);
			self.screenshot = Some(receive);
			let wake = ctx.clone();
			ctx.request_screenshot(move |image| {
				let _ = send.try_send(image);
				wake.request_repaint();
			});
		}
		ctx.request_repaint_after(Duration::from_millis(100));
	}
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DemoSnapshotMode {
	Normal,
	Missing,
	Downloading,
}

fn demo_snapshot_mode() -> DemoSnapshotMode {
	if std::env::args().any(|arg| arg == "--demo-translation-downloading") {
		DemoSnapshotMode::Downloading
	} else if std::env::args().any(|arg| arg == "--demo-translation-missing") {
		DemoSnapshotMode::Missing
	} else {
		DemoSnapshotMode::Normal
	}
}

fn demo_snapshot() -> ui::translation::CatalogSnapshot {
	let mode = demo_snapshot_mode();
	use ui::translation::{LanguageOption, PackageStatus, PackageView};
	let languages = [
		("en", "English"),
		("es", "Español"),
		("fr", "Français"),
		("de", "Deutsch"),
	];
	let es_status = match mode {
		DemoSnapshotMode::Missing => PackageStatus::NotDownloaded,
		DemoSnapshotMode::Downloading => PackageStatus::Downloading,
		DemoSnapshotMode::Normal => PackageStatus::Downloaded,
	};
	let packages = vec![
		PackageView {
			tag: "es".into(),
			name: "Español".into(),
			bytes: 45_600_000,
			status: es_status,
		},
		PackageView {
			tag: "fr".into(),
			name: "Français".into(),
			bytes: 46_100_000,
			status: PackageStatus::NotDownloaded,
		},
		PackageView {
			tag: "de".into(),
			name: "Deutsch".into(),
			bytes: 44_800_000,
			status: PackageStatus::NotDownloaded,
		},
	];
	ui::translation::CatalogSnapshot {
		revision: 1,
		loading: false,
		error: false,
		target: "en".into(),
		languages: languages
			.iter()
			.map(|(tag, name)| LanguageOption {
				tag: (*tag).into(),
				name: (*name).into(),
			})
			.collect(),
		packages,
		total_bytes: 64_000_000,
		active: (mode == DemoSnapshotMode::Downloading).then(|| {
			ui::translation::DownloadProgress {
				language: "es".into(),
				received: 18_240_000,
				total: 45_600_000,
			}
		}),
	}
}
