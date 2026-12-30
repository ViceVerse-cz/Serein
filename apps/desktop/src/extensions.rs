//! Bounded extension work. No package IO or Wasm runs on the UI thread.
use std::{
	collections::VecDeque,
	fs::{self, File, OpenOptions},
	io::{Cursor, Read, Write},
	net::{IpAddr, Ipv4Addr},
	path::{Path, PathBuf},
	sync::{
		Arc,
		atomic::{AtomicU64, Ordering},
		mpsc::{self, Receiver},
	},
	time::Duration,
};

use extensions::{
	Capability, Catalog, CatalogEntry, ExtensionKind, Invocation, Manifest, Output, Package,
	Preview, Surface, Theme,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Generated from `extensions/` and pinned to a merged commit by the catalog workflow.
const CATALOG_URL: &str =
	"https://raw.githubusercontent.com/ViceVerse-cz/Serein/main/extensions/catalog.json";
const MAX_PACKAGE: usize = 16 * 1024 * 1024;
const MAX_RECORD: usize = MAX_PACKAGE + 64 * 1024;
const MAX_CATALOG: usize = 1024 * 1024;
const MAX_STORAGE: usize = 1024 * 1024;
/// Byte budget for serialized package records in each independent installation scope.
const MAX_SCOPE_BYTES: u64 = 128 * 1024 * 1024;
/// Bounds directory enumeration independently of the byte budget.
const MAX_SCOPE_ENTRIES: usize = 1024;
/// Includes one interrupted removal per installed package and theme marker scratch space.
const MAX_SCOPE_RECOVERY_ENTRIES: usize = 2 * MAX_SCOPE_ENTRIES + 2;
const MAX_ACCOUNTS: usize = 8;
const MAX_QUEUE: usize = 4;

/// Marks a run whose web responses could not be delivered: the original input and the stored
/// data no longer fit beside even an error answer. Either the requesting run saved too much,
/// and then neither its data nor its requests are kept, or the data grew before a response
/// arrived. The plugin stays enabled; the bridge shows `extensions-ui-web-response-did-not-fit`.
pub(crate) const RESPONSE_DID_NOT_FIT: &str = "web response did not fit";

/// Which optional snapshots a run's input left out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Omitted {
	messaging_settings: bool,
	guild_folders: bool,
	queries: bool,
}

impl Omitted {
	/// The snapshots `invocation` carries.
	fn present(invocation: &Invocation) -> Self {
		Self {
			messaging_settings: invocation.messaging_settings.is_some(),
			guild_folders: invocation.guild_folders.is_some(),
			queries: invocation.queries.is_some(),
		}
	}
	/// The snapshots of `before` that `after` lost.
	fn lost(before: Self, after: Self) -> Self {
		Self {
			messaging_settings: before.messaging_settings && !after.messaging_settings,
			guild_folders: before.guild_folders && !after.guild_folders,
			queries: before.queries && !after.queries,
		}
	}
	/// Leaves the same snapshots out of `invocation`, so a later run sees what this one saw.
	pub fn apply(self, invocation: &mut Invocation) {
		if self.messaging_settings {
			invocation.messaging_settings = None;
		}
		if self.guild_folders {
			invocation.guild_folders = None;
		}
		if self.queries {
			invocation.queries = None;
		}
	}
}

pub(crate) fn trim_extended_input(invocation: &mut Invocation, limit: usize) -> bool {
	let fits = |invocation: &Invocation| {
		serde_json::to_vec(invocation).is_ok_and(|wire| wire.len() <= limit)
	};
	if fits(invocation) {
		return true;
	}
	let mut dropped = 0;
	let mut drop_snapshot = |invocation: &mut Invocation| {
		match dropped {
			0 => invocation.messaging_settings = None,
			1 => invocation.guild_folders = None,
			2 => invocation.queries = None,
			_ => return false,
		}
		dropped += 1;
		true
	};
	// A web response's run first loses what the requesting run lost, so both see one input.
	let response = invocation.fetch_result.take();
	while !fits(invocation) && drop_snapshot(invocation) {}
	invocation.fetch_result = response;
	// A response that does not fit beside that input arrives as `too_large` instead.
	if !fits(invocation)
		&& let Some(result) = &mut invocation.fetch_result
		&& result.error.is_none()
	{
		replace_with_too_large(result);
	}
	while !fits(invocation) && drop_snapshot(invocation) {}
	fits(invocation)
}

fn replace_with_too_large(result: &mut extensions::FetchResult) {
	result.status = None;
	result.content_type = None;
	result.body = String::new();
	result.error = Some(extensions::FetchError::TooLarge);
}

/// Runs the plugin. A response within its byte limit can still cost more fuel, memory or call
/// stack (deep nesting) to decode than one run has. That is the site's doing, so the plugin is
/// told `too_large` instead of failing and being disabled. The failed run had no effect.
fn invoke_with_response(
	package: &extensions::Package,
	invocation: &mut Invocation,
) -> Result<extensions::Output, extensions::Error> {
	let outcome = extensions::invoke(package, invocation);
	if matches!(
		outcome,
		Err(extensions::Error::Fuel | extensions::Error::Memory | extensions::Error::Stack)
	) && let Some(result) = &mut invocation.fetch_result
		&& result.error.is_none()
	{
		replace_with_too_large(result);
		return extensions::invoke(package, invocation);
	}
	outcome
}

/// Every way a request can fail. An answer that does not fit becomes `too_large`, but an error
/// is delivered as it is, so the plugin must have room for whichever is longest.
const FETCH_ERRORS: [extensions::FetchError; 6] = [
	extensions::FetchError::Unavailable,
	extensions::FetchError::TimedOut,
	extensions::FetchError::TooLarge,
	extensions::FetchError::NotText,
	extensions::FetchError::Blocked,
	extensions::FetchError::Cancelled,
];

/// The error whose answer takes the most room.
fn longest_fetch_error() -> extensions::FetchError {
	// A new variant fails to compile here; list it in `FETCH_ERRORS` too.
	match extensions::FetchError::Unavailable {
		extensions::FetchError::Unavailable
		| extensions::FetchError::TimedOut
		| extensions::FetchError::TooLarge
		| extensions::FetchError::NotText
		| extensions::FetchError::Blocked
		| extensions::FetchError::Cancelled => {}
	}
	FETCH_ERRORS
		.into_iter()
		.max_by_key(|error| serde_json::to_vec(error).map_or(usize::MAX, |wire| wire.len()))
		.unwrap_or(extensions::FetchError::Unavailable)
}

/// Whether every request's answer can reach the plugin: the run that asked, with the storage it
/// leaves behind, must still fit `limit` beside the longest error answer for each request.
pub(crate) fn results_fit(
	invocation: &Invocation,
	storage: Option<&str>,
	fetches: &[extensions::FetchRequest],
	limit: usize,
) -> bool {
	let error = longest_fetch_error();
	fetches.iter().all(|request| {
		let mut probe = invocation.clone();
		if let Some(storage) = storage {
			probe.storage = Some(storage.to_owned());
		}
		probe.fetch_result = Some(Box::new(extensions::FetchResult {
			request_id: request.request_id.clone(),
			status: None,
			content_type: None,
			body: String::new(),
			error: Some(error),
		}));
		trim_extended_input(&mut probe, limit)
	})
}

#[derive(Clone)]
pub enum InstallSource {
	Bundled {
		bytes: &'static [u8],
		sha256: String,
		manifest: Manifest,
	},
	Catalog(CatalogEntry),
	Local {
		path: PathBuf,
		sha256: String,
		manifest: Manifest,
	},
}

pub enum Job {
	EditTheme {
		id: String,
		preview: bool,
	},
	SaveTheme {
		package: Box<Package>,
	},
	ExportTheme {
		package: Box<Package>,
		path: PathBuf,
	},
	SelectTheme {
		id: Option<String>,
	},
	Load {
		account: Option<String>,
	},
	RefreshCatalog,
	Preview {
		id: String,
		preview: Preview,
	},
	InspectImport {
		path: PathBuf,
	},
	Enable {
		source: Box<InstallSource>,
		grants: Vec<Capability>,
		account: Option<String>,
	},
	Disable {
		id: String,
		kind: ExtensionKind,
		account: Option<String>,
	},
	Invoke {
		id: String,
		account: String,
		invocation: Invocation,
	},
	Logout {
		account: String,
	},
}

#[derive(Clone)]
pub struct Starter {
	pub source: InstallSource,
	pub theme: Option<Theme>,
	pub description: &'static str,
	pub download_bytes: u64,
}

pub(crate) fn starters() -> Result<Vec<Starter>, String> {
	let packages: &[(&'static [u8], &'static str)] = &[
		#[cfg(any(test, feature = "demo"))]
		(
			include_bytes!(
				"../../../extensions/plugins/packages/message-delete-protector.serein-extension"
			),
			"Keep messages already seen in this session visible in red after deletion. Cleared when disabled or signed out.",
		),
		#[cfg(any(test, feature = "demo"))]
		(
			include_bytes!("../../../extensions/plugins/packages/clear-urls.serein-extension"),
			"Automatically removes tracking elements from URLs you send. Available on all platforms.",
		),
		#[cfg(any(test, feature = "demo"))]
		(
			include_bytes!(
				"../../../extensions/plugins/packages/copy-emoji-markdown.serein-extension"
			),
			"Copy emojis as formatted strings like <:blobcatcozy:1026533070955872337> from the emoji picker and reactions.",
		),
		#[cfg(any(test, feature = "demo"))]
		(
			include_bytes!(
				"../../../extensions/plugins/packages/anonymise-file-names.serein-extension"
			),
			"Gives files you attach a random name so the original file name is never sent. Available on all platforms.",
		),
		#[cfg(any(test, feature = "demo"))]
		(
			include_bytes!(
				"../../../extensions/plugins/packages/reverse-image-search.serein-extension"
			),
			"Search any image with Google Lens, Bing, Yandex, TinEye or SauceNAO from its right-click menu.",
		),
		#[cfg(any(test, feature = "demo"))]
		(
			include_bytes!(
				"../../../extensions/plugins/packages/thinner-dark-text.serein-extension"
			),
			"Draws light text on dark backgrounds without thickening its edges, closer to a web browser.",
		),
		#[cfg(any(test, feature = "demo"))]
		(
			include_bytes!("../../../extensions/plugins/packages/light-text.serein-extension"),
			"Draws regular text with a lighter face of the font when it has one, in light and dark mode.",
		),
		#[cfg(any(test, feature = "demo"))]
		(
			include_bytes!("../../../extensions/themes/ocean.serein-extension"),
			"Deep blue surfaces with a bright ocean accent.",
		),
		#[cfg(any(test, feature = "demo"))]
		(
			include_bytes!("../../../extensions/themes/midnight.serein-extension"),
			"Inky midnight surfaces with a vivid violet accent.",
		),
		#[cfg(any(test, feature = "demo"))]
		(
			include_bytes!("../../../extensions/themes/rose.serein-extension"),
			"Soft rose surfaces with a warm pink accent.",
		),
		#[cfg(any(test, feature = "demo"))]
		(
			include_bytes!("../../../extensions/themes/forest.serein-extension"),
			"Calm forest greens and fresh leafy accents.",
		),
		#[cfg(any(test, feature = "demo"))]
		(
			include_bytes!("../../../extensions/themes/latte.serein-extension"),
			"Warm coffee tones and a creamy caramel accent.",
		),
		#[cfg(any(test, feature = "demo"))]
		(
			include_bytes!("../../../extensions/themes/golden.serein-extension"),
			"Warm charcoal and gold, with rounded, roomy controls.",
		),
		#[cfg(any(test, feature = "demo"))]
		(
			include_bytes!("../../../extensions/themes/katana.serein-extension"),
			"Katana's dark charcoal surfaces and sharp red accents. Light mode uses built-in colors.",
		),
		#[cfg(any(test, feature = "demo"))]
		(
			include_bytes!("../../../extensions/themes/obsidian.serein-extension"),
			"Obsidian violet surfaces and lavender accents in light and dark.",
		),
		#[cfg(any(test, feature = "demo"))]
		(
			include_bytes!("../../../extensions/themes/teal.serein-extension"),
			"Cool blue-green surfaces with fresh teal accents.",
		),
	];
	packages
		.iter()
		.copied()
		.map(|(bytes, description)| {
			let package = extensions::parse_package(bytes).map_err(|error| error.to_string())?;
			Ok(Starter {
				source: InstallSource::Bundled {
					bytes,
					sha256: digest(bytes),
					manifest: package.manifest,
				},
				theme: package.theme,
				description,
				download_bytes: bytes.len() as u64,
			})
		})
		.collect()
}

/// Offline debug smoke check of the exact starter packages embedded in the app.
#[cfg(feature = "demo")]
pub fn demo_check_examples() -> Result<bool, String> {
	let starters = starters()?;
	if starters.len() != 16
		|| starters
			.iter()
			.filter(|entry| entry.theme.is_some())
			.count()
			!= 9
	{
		return Err("Expected seven starter plugins and nine themes".into());
	}
	let gate = Gate {
		epoch: 0,
		generation: Arc::new(AtomicU64::new(0)),
		wake_cancel: Arc::new(tokio::sync::Notify::new()),
	};
	let mut activated = false;
	for starter in starters {
		let InstallSource::Bundled {
			bytes,
			sha256,
			manifest,
		} = starter.source
		else {
			return Err("Starter source must be bundled".into());
		};
		if digest(bytes) != sha256 || bytes.len() as u64 != starter.download_bytes {
			return Err("Starter checksum or byte length changed".into());
		}
		let package = extensions::parse_package(bytes).map_err(|error| error.to_string())?;
		if package.manifest != manifest {
			return Err("Starter manifest changed".into());
		}
		let mut stored = Stored {
			local_theme: false,
			grants: manifest.capabilities.clone(),
			package,
			reviewed: true,
			sha256,
			download_bytes: starter.download_bytes,
		};
		let summary = stored.summary(&gate, None, true);
		if let Some(error) = summary.error {
			return Err(error);
		}
		if manifest.kind == ExtensionKind::Plugin {
			let tweak = |tweak| summary.interface_tweaks == [tweak];
			let ok = match manifest.id.as_str() {
				"message-delete-protector" => summary.preserve_deleted_messages,
				"clear-urls" => tweak(extensions::InterfaceTweak::CleanOutgoingLinks),
				"copy-emoji-markdown" => tweak(extensions::InterfaceTweak::CopyEmojiMarkup),
				"anonymise-file-names" => tweak(extensions::InterfaceTweak::AnonymousUploadNames),
				"reverse-image-search" => tweak(extensions::InterfaceTweak::ReverseImageSearch),
				"thinner-dark-text" => tweak(extensions::InterfaceTweak::ThinDarkText),
				"light-text" => tweak(extensions::InterfaceTweak::LightText),
				_ => false,
			};
			if !ok {
				return Err("Bundled plugin did not activate".into());
			}
			activated = true;
			stored.grants.clear();
			let denied = stored.summary(&gate, None, true);
			if denied.preserve_deleted_messages
				|| denied.image_sharing
				|| !denied.interface_tweaks.is_empty()
				|| denied.error.is_none()
			{
				return Err("Plugin activation must require explicit permission".into());
			}
		} else if summary.preserve_deleted_messages
			|| summary.image_sharing
			|| summary.theme.is_none()
		{
			return Err("Theme starter must only supply a valid palette".into());
		}
	}
	let root = std::env::temp_dir().join(format!("serein-theme-check-{}", std::process::id()));
	fs::create_dir(&root).map_err(|_| "Cannot create isolated theme check directory")?;
	let result = (|| {
		for starter in self::starters()?
			.into_iter()
			.filter(|entry| entry.theme.is_some())
			.take(2)
		{
			enable(&root, starter.source, Vec::new(), None, &gate)?;
		}
		let installed = load(&root, None, &gate)?;
		assert_eq!(installed.len(), 2, "installing retains previous presets");
		let id = installed
			.iter()
			.find(|entry| !entry.active_theme)
			.unwrap()
			.manifest
			.id
			.clone();
		run(
			&root,
			Job::SelectTheme {
				id: Some(id.clone()),
			},
			&gate,
		)?;
		let reloaded = load(&root, None, &gate)?;
		assert_eq!(
			reloaded
				.iter()
				.find(|entry| entry.active_theme)
				.unwrap()
				.manifest
				.id,
			id
		);
		run(&root, Job::SelectTheme { id: None }, &gate)?;
		let reloaded = load(&root, None, &gate)?;
		assert_eq!(reloaded.len(), 2, "built-in presets keep installed themes");
		assert!(reloaded.iter().all(|entry| !entry.active_theme));
		Ok(activated)
	})();
	let cleanup =
		fs::remove_dir_all(&root).map_err(|_| "Cannot remove isolated theme check directory");
	cleanup?;
	result
}

#[derive(Clone)]
pub struct InstalledExtension {
	pub background_image: Option<Arc<eframe::egui::ColorImage>>,
	pub cover_image: Option<Arc<eframe::egui::ColorImage>>,
	pub local_theme: bool,
	pub active_theme: bool,
	pub manifest: Manifest,
	pub theme: Option<Theme>,
	pub reviewed: bool,
	pub sha256: String,
	pub download_bytes: u64,
	pub error: Option<String>,
	pub preserve_deleted_messages: bool,
	pub image_sharing: bool,
	pub rich_presence: Option<Box<extensions::CustomRichPresence>>,
	/// Interface tweaks the granted activation action switched on.
	pub interface_tweaks: Vec<extensions::InterfaceTweak>,
	/// Interface tree the granted plugin last returned, replacing the main panes while set.
	pub interface_ui: Option<extensions::InterfaceUi>,
	/// Start screen the granted plugin last restated this session: `Some(None)` cleared it and
	/// `None` means it restated nothing, so a saved one stays.
	pub start_screen: Option<Option<extensions::StartScreen>>,
}

pub enum Event {
	ThemeSelected {
		id: Option<String>,
		background_image: Option<Arc<eframe::egui::ColorImage>>,
	},
	EditTheme {
		package: Box<Package>,
		image: Option<Arc<eframe::egui::ColorImage>>,
		cover: Option<Arc<eframe::egui::ColorImage>>,
		local_theme: bool,
		preview: bool,
	},
	ThemeExported,
	Loaded {
		catalog: Option<Catalog>,
		installed: Vec<InstalledExtension>,
		starters: Vec<Starter>,
	},
	Catalog(Catalog),
	Preview {
		id: String,
		image: Option<eframe::egui::ColorImage>,
	},
	Imported {
		manifest: Manifest,
		source: InstallSource,
		download_bytes: u64,
	},
	Enabled(InstalledExtension),
	Disabled(String),
	Invoked {
		id: String,
		output: Output,
		/// Snapshots the worker left out of this run's input to make room for storage.
		omitted: Omitted,
	},
	LoggedOut,
}

/// A single worker exists only while a job runs. Queued jobs and results have fixed limits.
pub struct ExtensionHost {
	root: PathBuf,
	generation: Arc<AtomicU64>,
	wake_cancel: Arc<tokio::sync::Notify>,
	queue: VecDeque<(u64, Job)>,
	next_token: u64,
	active: Option<(u64, Receiver<Result<Event, String>>)>,
	context: Option<eframe::egui::Context>,
}

impl ExtensionHost {
	pub fn new(root: PathBuf) -> Self {
		Self {
			root,
			generation: Arc::new(AtomicU64::new(0)),
			wake_cancel: Arc::new(tokio::sync::Notify::new()),
			queue: VecDeque::new(),
			next_token: 0,
			active: None,
			context: None,
		}
	}

	pub fn cancel(&mut self) {
		self.generation.fetch_add(1, Ordering::AcqRel);
		self.wake_cancel.notify_waiters();
		self.queue
			.retain(|(_, job)| matches!(job, Job::Disable { .. } | Job::Logout { .. }));
	}

	pub fn submit(&mut self, job: Job, context: &eframe::egui::Context) -> Result<u64, String> {
		if matches!(job, Job::Disable { .. } | Job::Logout { .. }) {
			self.cancel();
		}
		if self.queue.len() >= MAX_QUEUE {
			return Err("Extensions are busy; try again after the current operation".into());
		}
		validate_job(&job)?;
		self.context = Some(context.clone());
		let token = self.next_token;
		self.next_token = self.next_token.wrapping_add(1);
		self.queue.push_back((token, job));
		self.start_next();
		Ok(token)
	}

	pub fn busy(&self) -> bool {
		self.active.is_some() || !self.queue.is_empty()
	}

	pub fn poll(&mut self) -> Option<(u64, Result<Event, String>)> {
		let (token, receiver) = self.active.as_ref()?;
		let token = *token;
		let result = receiver.try_recv();
		match result {
			Ok(result) => {
				self.active = None;
				self.start_next();
				Some((token, result))
			}
			Err(mpsc::TryRecvError::Empty) => None,
			Err(mpsc::TryRecvError::Disconnected) => {
				self.active = None;
				self.start_next();
				Some((token, Err("Extension worker stopped unexpectedly".into())))
			}
		}
	}

	fn start_next(&mut self) {
		if self.active.is_some() {
			return;
		}
		let Some((token, job)) = self.queue.pop_front() else {
			return;
		};
		let (sender, receiver) = mpsc::sync_channel(1);
		let root = self.root.clone();
		let generation = if matches!(job, Job::Disable { .. } | Job::Logout { .. }) {
			Arc::new(AtomicU64::new(0))
		} else {
			self.generation.clone()
		};
		let gate = Gate {
			epoch: generation.load(Ordering::Acquire),
			generation,
			wake_cancel: self.wake_cancel.clone(),
		};
		let context = self.context.clone();
		self.active = Some((token, receiver));
		if std::thread::Builder::new()
			.name("serein-extension".into())
			.spawn(move || {
				let result = run(&root, job, &gate);
				let _ = sender.send(result);
				if let Some(context) = context {
					context.request_repaint();
				}
			})
			.is_err()
		{
			// The disconnected receiver reports the failure through the ordinary error UI.
			if let Some(context) = &self.context {
				context.request_repaint();
			}
		}
	}
}

impl Drop for ExtensionHost {
	fn drop(&mut self) {
		self.cancel();
	}
}

struct Gate {
	epoch: u64,
	generation: Arc<AtomicU64>,
	wake_cancel: Arc<tokio::sync::Notify>,
}
impl Gate {
	/// A gate no job cancellation reaches, for device files written outside the job queue.
	fn detached() -> Self {
		Self {
			epoch: 0,
			generation: Arc::new(AtomicU64::new(0)),
			wake_cancel: Arc::new(tokio::sync::Notify::new()),
		}
	}
	fn check(&self) -> Result<(), String> {
		if self.epoch == self.generation.load(Ordering::Acquire) {
			Ok(())
		} else {
			Err("Extension operation cancelled".into())
		}
	}
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stored {
	#[serde(default)]
	local_theme: bool,
	package: Package,
	grants: Vec<Capability>,
	reviewed: bool,
	sha256: String,
	download_bytes: u64,
}

impl Stored {
	/// Builds the installed entry by running the activation action, if any, with saved storage,
	/// and records what its granted output switched on.
	fn summary(&self, gate: &Gate, storage: Option<String>, active: bool) -> InstalledExtension {
		let activation = self
			.package
			.manifest
			.actions
			.iter()
			.find(|action| action.surface == Surface::Activation);
		let mut result = activation.map_or(Ok(extensions::Output::default()), |action| {
			validate_grants(&self.package.manifest, &self.grants)?;
			gate.check()?;
			let output = extensions::invoke(
				&self.package,
				&Invocation {
					action: action.id.clone(),
					storage,
					..Default::default()
				},
			)
			.map_err(|error| error.to_string())?;
			gate.check()?;
			if output.preserve_deleted_messages
				&& !self.grants.contains(&Capability::DeletedMessages)
			{
				return Err("Deleted message access was not granted".into());
			}
			if output.image_sharing && !self.grants.contains(&Capability::ImageSharing) {
				return Err("Image sharing access was not granted".into());
			}
			if output.interface_tweaks.is_some()
				&& !self.grants.contains(&Capability::InterfaceTweaks)
			{
				return Err("Interface tweaks were not granted".into());
			}
			if output.interface_ui.is_some() && !self.grants.contains(&Capability::InterfaceUi) {
				return Err("Interface replacement was not granted".into());
			}
			if output.start_screen.is_some() && !self.grants.contains(&Capability::StartScreen) {
				return Err("Start screen customization was not granted".into());
			}
			Ok(output)
		});
		let background_image = if active {
			match package_background(&self.package) {
				Ok(image) => image,
				Err(error) => {
					result = Err(error);
					None
				}
			}
		} else {
			None
		};
		let cover_image = match package_cover(&self.package) {
			Ok(image) => image,
			Err(error) => {
				result = Err(error);
				None
			}
		};
		InstalledExtension {
			background_image,
			cover_image,
			local_theme: self.local_theme,
			active_theme: self.package.manifest.kind == ExtensionKind::Theme,
			manifest: self.package.manifest.clone(),
			theme: self.package.theme.clone().or_else(|| {
				result
					.as_ref()
					.ok()
					.and_then(|output| output.appearance.clone())
			}),
			reviewed: self.reviewed,
			sha256: self.sha256.clone(),
			download_bytes: self.download_bytes,
			image_sharing: result.as_ref().is_ok_and(|output| output.image_sharing),
			rich_presence: result
				.as_ref()
				.ok()
				.and_then(|output| match &output.rich_presence {
					Some(extensions::RichPresenceUpdate::Set { presence }) => {
						Some(presence.clone())
					}
					_ => None,
				}),
			interface_tweaks: result
				.as_ref()
				.ok()
				.and_then(|output| output.interface_tweaks.clone())
				.unwrap_or_default(),
			interface_ui: result
				.as_ref()
				.ok()
				.and_then(|output| output.interface_ui.clone()),
			start_screen: result
				.as_ref()
				.ok()
				.and_then(|output| output.start_screen.clone()),
			// Current protector packages have a no-op activation; consent still opts in.
			preserve_deleted_messages: activation.is_some()
				&& result.is_ok()
				&& self.grants.contains(&Capability::DeletedMessages),
			error: result.err(),
		}
	}
}

/// Rejects a job whose IDs, account or invocation fail the host's limits before it reaches
/// the worker, so a malformed request never runs plugin code.
fn validate_job(job: &Job) -> Result<(), String> {
	match job {
		Job::Invoke {
			id,
			account,
			invocation,
		} => {
			valid_id(id)?;
			if !account.is_empty() {
				account_key(account)?;
			}
			let event_bytes = if let Some(event) = &invocation.message_event {
				event.validate().map_err(|error| error.to_string())?;
				event
					.channel_id
					.len()
					.saturating_add(event.message_id.len())
					.saturating_add(event.author_id.as_ref().map_or(0, String::len))
					.saturating_add(event.content.as_ref().map_or(0, String::len))
			} else {
				0
			};
			if invocation.values.len() > 64
				|| invocation
					.action
					.len()
					.saturating_add(invocation.selected_message.as_ref().map_or(0, String::len))
					.saturating_add(
						invocation
							.selected_message_ref
							.as_ref()
							.map_or(0, |reference| reference.bytes()),
					)
					.saturating_add(
						invocation
							.menu_target
							.as_ref()
							.map_or(0, |target| target.bytes()),
					)
					.saturating_add(invocation.composer.as_ref().map_or(0, String::len))
					.saturating_add(invocation.storage.as_ref().map_or(0, String::len))
					.saturating_add(event_bytes)
					.saturating_add(
						invocation
							.app
							.as_ref()
							.map_or(0, |app| app.bytes().unwrap_or(usize::MAX)),
					)
					.saturating_add(
						invocation
							.values
							.iter()
							.map(|(key, value)| key.len().saturating_add(value.len()))
							.sum::<usize>(),
					)
					> 256 * 1024
			{
				return Err("Plugin input exceeds 256 KiB".into());
			}
		}
		Job::Preview { id, preview, .. } => {
			valid_id(id)?;
			preview.validate().map_err(|e| e.to_string())?;
		}
		Job::SelectTheme { id: Some(id) } | Job::Disable { id, .. } | Job::EditTheme { id, .. } => {
			valid_id(id)?
		}
		Job::SaveTheme { package } | Job::ExportTheme { package, .. } => {
			if package.manifest.kind != ExtensionKind::Theme {
				return Err("Theme editor only accepts themes".into());
			}
			package.validate().map_err(|error| error.to_string())?;
			if let Job::ExportTheme { path, .. } = job
				&& path.as_os_str().len() > 4096
			{
				return Err("Export path is too long".into());
			}
		}
		Job::Enable { grants, .. } if grants.len() > extensions::MAX_CAPABILITIES => {
			return Err("Invalid plugin grants".into());
		}
		Job::InspectImport { path } if path.as_os_str().len() > 4096 => {
			return Err("Import path is too long".into());
		}
		_ => {}
	}
	Ok(())
}

/// Runs one validated job on the worker thread and returns its event; the gate aborts work
/// that a newer job or logout made stale.
fn run(root: &Path, job: Job, gate: &Gate) -> Result<Event, String> {
	gate.check()?;
	match job {
		Job::EditTheme { id, preview } => {
			valid_id(&id)?;
			let directory = root.join("themes").join(&id);
			if directory.with_extension("disabled").exists() {
				return Err("Theme cleanup is pending".into());
			}
			let (package, local_theme) = if directory.exists() {
				let stored = read_stored(&directory.join("package.json"))?;
				(stored.package, stored.local_theme)
			} else {
				let starter = starters()?
					.into_iter()
					.find(|starter| {
						matches!(&starter.source, InstallSource::Bundled { manifest, .. }
						if manifest.id == id && manifest.kind == ExtensionKind::Theme)
					})
					.ok_or("Theme is not available locally")?;
				let InstallSource::Bundled { bytes, .. } = starter.source else {
					return Err("Theme is not bundled".into());
				};
				(
					extensions::parse_package(bytes).map_err(|error| error.to_string())?,
					false,
				)
			};
			if package.manifest.id != id || package.manifest.kind != ExtensionKind::Theme {
				return Err("Theme does not match the requested package".into());
			}
			let image = package_background(&package)?;
			let cover = package_cover(&package)?;
			gate.check()?;
			Ok(Event::EditTheme {
				local_theme,
				preview,
				package: Box::new(package),
				image,
				cover,
			})
		}
		Job::SaveTheme { package } => {
			let bytes = encode_theme(&package)?;
			let _ = package_cover(&package)?;
			let directory = root.join("themes").join(&package.manifest.id);
			if directory.exists() && !read_stored(&directory.join("package.json"))?.local_theme {
				return Err(
					"This theme belongs to another package; duplicate it before saving".into(),
				);
			}
			let stored = Stored {
				package: *package,
				grants: Vec::new(),
				reviewed: false,
				local_theme: true,
				sha256: digest(&bytes),
				download_bytes: bytes.len() as u64,
			};
			install_stored(root, stored, None, gate).map(Event::Enabled)
		}
		Job::ExportTheme { package, path } => {
			let bytes = encode_theme(&package)?;
			// Reject invalid images before creating or replacing the user's export.
			let _ = package_background(&package)?;
			let _ = package_cover(&package)?;
			export_theme(&path, &bytes, gate)?;
			Ok(Event::ThemeExported)
		}
		Job::SelectTheme { id } => {
			let parent = root.join("themes");
			let mut background_image = None;
			if let Some(id) = &id {
				valid_id(id)?;
				let stored = read_stored(&parent.join(id).join("package.json"))?;
				if stored.package.manifest.id != *id
					|| stored.package.manifest.kind != ExtensionKind::Theme
					|| parent.join(id).with_extension("disabled").exists()
				{
					return Err("Theme is not installed".into());
				}
				background_image = package_background(&stored.package)?;
				atomic_write(&parent.join("active.json"), id.as_bytes(), gate)?;
			} else {
				remove_file(&parent.join("active.json"))?;
			}
			Ok(Event::ThemeSelected {
				id,
				background_image,
			})
		}
		Job::Load { account } => Ok(Event::Loaded {
			catalog: read_bounded(&root.join("catalog.json"), MAX_CATALOG)
				.ok()
				.and_then(|bytes| extensions::parse_catalog(&bytes).ok()),
			starters: starters()?,
			installed: load(root, account.as_deref(), gate)?,
		}),
		Job::RefreshCatalog => {
			let bytes = download(CATALOG_URL, MAX_CATALOG, gate, Duration::from_secs(15))?;
			cache_catalog(root, &bytes, gate).map(Event::Catalog)
		}
		Job::Preview { id, preview } => {
			let image = load_preview(&preview, gate);
			Ok(Event::Preview { id, image })
		}
		Job::InspectImport { path } => {
			let bytes = read_bounded(&path, MAX_PACKAGE)?;
			let package = extensions::parse_package(&bytes).map_err(|e| e.to_string())?;
			let manifest = package.manifest;
			Ok(Event::Imported {
				source: InstallSource::Local {
					path,
					sha256: digest(&bytes),
					manifest: manifest.clone(),
				},
				manifest,
				download_bytes: bytes.len() as u64,
			})
		}
		Job::Enable {
			source,
			grants,
			account,
		} => enable(root, *source, grants, account.as_deref(), gate).map(Event::Enabled),
		Job::Disable { id, kind, account } => {
			let scope = scope(root, kind, account.as_deref())?;
			disable(&scope, &id, gate)?;
			Ok(Event::Disabled(id))
		}
		Job::Invoke {
			id,
			account,
			mut invocation,
		} => {
			let directory = scope(
				root,
				ExtensionKind::Plugin,
				(!account.is_empty()).then_some(account.as_str()),
			)?
			.join(&id);
			if directory.with_extension("disabled").exists() {
				return Err("Plugin is disabled".into());
			}
			let stored = read_stored(&directory.join("package.json"))?;
			if stored.package.manifest.id != id
				|| stored.package.manifest.kind != ExtensionKind::Plugin
			{
				return Err("Installed plugin identity changed".into());
			}
			if invocation.selected_message.is_some()
				&& !stored.grants.contains(&Capability::SelectedMessage)
				|| invocation.composer.is_some() && !stored.grants.contains(&Capability::Composer)
				|| invocation.hook == Some(extensions::Hook::Draft)
					&& !(stored.grants.contains(&Capability::Composer)
						&& stored.grants.contains(&Capability::ComposerStatus))
				|| invocation.message_event.is_some()
					&& !stored.grants.contains(&Capability::MessageEvents)
				|| invocation.message_event.as_ref().is_some_and(|event| {
					event.kind == extensions::MessageEventKind::Shown
						&& !stored.grants.contains(&Capability::MessageAlternatives)
				})
				|| invocation.app_event.is_some() && !stored.grants.contains(&Capability::AppEvents)
				|| invocation.menu_target.is_some()
					&& !stored.grants.contains(&Capability::ContextMenus)
				|| invocation.fetch_result.is_some()
					&& !stored.grants.contains(&Capability::Network)
			{
				return Err("Plugin access was not granted".into());
			}
			if let Some(app) = &invocation.app {
				let mut granted = stored.package.manifest.clone();
				granted.capabilities.clone_from(&stored.grants);
				app.validate(&granted).map_err(|error| error.to_string())?;
			}
			invocation.storage = if stored.grants.contains(&Capability::Storage)
				&& directory.join("data.json").exists()
			{
				Some(
					String::from_utf8(read_bounded(&directory.join("data.json"), MAX_STORAGE)?)
						.map_err(|_| "Plugin data is invalid")?,
				)
			} else {
				None
			};
			// The runtime adds `,"host":` and the host description to the same input.
			let host = serde_json::to_vec(&extensions::HostInfo::current())
				.map_or(usize::MAX, |wire| wire.len() + r#","host":"#.len());
			let limit = extensions::MAX_IO_BYTES.saturating_sub(host);
			let snapshots = Omitted::present(&invocation);
			if !trim_extended_input(&mut invocation, limit) {
				return Err(if invocation.fetch_result.is_some() {
					RESPONSE_DID_NOT_FIT
				} else {
					"Plugin input exceeds 256 KiB"
				}
				.into());
			}
			gate.check()?;
			let mut output = invoke_with_response(&stored.package, &mut invocation)
				.map_err(|e| e.to_string())?;
			gate.check()?;
			if output.rich_presence.is_some() && !stored.grants.contains(&Capability::RichPresence)
			{
				return Err("Rich presence access was not granted".into());
			}
			if output.interface_tweaks.is_some()
				&& !stored.grants.contains(&Capability::InterfaceTweaks)
			{
				return Err("Interface tweaks were not granted".into());
			}
			if output.interface_ui.is_some() && !stored.grants.contains(&Capability::InterfaceUi) {
				return Err("Interface replacement was not granted".into());
			}
			if output.start_screen.is_some() && !stored.grants.contains(&Capability::StartScreen) {
				return Err("Start screen customization was not granted".into());
			}
			if output.local_message.is_some() && !stored.grants.contains(&Capability::LocalMessages)
			{
				return Err("Local message previews were not granted".into());
			}
			if !output.background_effects.is_empty()
				&& !stored.grants.contains(&Capability::BackgroundEffects)
			{
				return Err("Background changes were not granted".into());
			}
			if !output.alternatives.is_empty()
				&& !stored.grants.contains(&Capability::MessageAlternatives)
			{
				return Err("Message alternatives were not granted".into());
			}
			if output.composer_status.is_some()
				&& !stored.grants.contains(&Capability::ComposerStatus)
			{
				return Err("Composer status was not granted".into());
			}
			if !output.fetches.is_empty() && !stored.grants.contains(&Capability::Network) {
				return Err("Network access was not granted".into());
			}
			if let Some(data) = &output.storage
				&& (!stored.grants.contains(&Capability::Storage) || data.len() > MAX_STORAGE)
			{
				return Err("Plugin data exceeds its granted storage budget".into());
			}
			// Requests whose answers could never be delivered do not start, and the result that
			// crowded them out is discarded whole, its storage included.
			if !results_fit(
				&invocation,
				output.storage.as_deref(),
				&output.fetches,
				limit,
			) {
				return Err(RESPONSE_DID_NOT_FIT.into());
			}
			if let Some(data) = output.storage.take() {
				atomic_write(&directory.join("data.json"), data.as_bytes(), gate)?;
			}
			let omitted = Omitted::lost(snapshots, Omitted::present(&invocation));
			Ok(Event::Invoked {
				id,
				output,
				omitted,
			})
		}
		Job::Logout { account } => {
			let directory = scope(root, ExtensionKind::Plugin, Some(&account))?;
			// The tombstone survives failed deletion and is retried before the next load.
			if directory.exists() {
				atomic_write(&directory.with_extension("disabled"), b"", gate)?;
				remove_owned_directory(&directory)?;
				remove_file(&directory.with_extension("disabled"))?;
			}
			Ok(Event::LoggedOut)
		}
	}
}

fn cache_catalog(root: &Path, bytes: &[u8], gate: &Gate) -> Result<Catalog, String> {
	let catalog = extensions::parse_catalog(bytes).map_err(|error| error.to_string())?;
	fs::create_dir_all(root).map_err(|_| "Cannot create catalog directory")?;
	atomic_write(&root.join("catalog.json"), bytes, gate)?;
	Ok(catalog)
}

fn enable(
	root: &Path,
	source: InstallSource,
	grants: Vec<Capability>,
	account: Option<&str>,
	gate: &Gate,
) -> Result<InstalledExtension, String> {
	let (bytes, manifest, sha256, reviewed) = match source {
		InstallSource::Bundled {
			bytes,
			manifest,
			sha256,
		} => (bytes.to_vec(), manifest, sha256, true),
		InstallSource::Catalog(entry) => {
			let bytes = download(
				&entry.release_url,
				MAX_PACKAGE,
				gate,
				Duration::from_secs(60),
			)?;
			if bytes.len() as u64 != entry.download_bytes {
				return Err("Extension download size changed".into());
			}
			(bytes, entry.manifest, entry.sha256, true)
		}
		InstallSource::Local {
			path,
			sha256,
			manifest,
		} => (read_bounded(&path, MAX_PACKAGE)?, manifest, sha256, false),
	};
	if !digest(&bytes).eq_ignore_ascii_case(&sha256) {
		return Err("Extension package checksum changed; inspect the release again".into());
	}
	let package = extensions::parse_package(&bytes).map_err(|e| e.to_string())?;
	if package.manifest != manifest {
		return Err("Package does not match the reviewed manifest".into());
	}
	if reviewed {
		let path = manifest_scope(root, &package.manifest, account)?
			.join(&package.manifest.id)
			.join("package.json");
		if path.exists() {
			let existing = read_stored(&path)?;
			if existing.local_theme || !existing.reviewed {
				return Err("A catalog update cannot replace a local or imported package".into());
			}
		}
	}
	let stored = Stored {
		local_theme: false,
		package,
		grants,
		reviewed,
		sha256: sha256.to_ascii_lowercase(),
		download_bytes: bytes.len() as u64,
	};
	install_stored(root, stored, account, gate)
}

fn encode_theme(package: &Package) -> Result<Vec<u8>, String> {
	if package.manifest.kind != ExtensionKind::Theme {
		return Err("Theme editor only accepts themes".into());
	}
	package.validate().map_err(|error| error.to_string())?;
	let bytes = serde_json::to_vec(package).map_err(|_| "Cannot encode theme package")?;
	if bytes.len() > MAX_PACKAGE {
		return Err("Theme package exceeds 16 MiB".into());
	}
	Ok(bytes)
}

/// Installs or replaces a validated package without changing its storage scope.
fn install_stored(
	root: &Path,
	stored: Stored,
	account: Option<&str>,
	gate: &Gate,
) -> Result<InstalledExtension, String> {
	validate_grants(&stored.package.manifest, &stored.grants)?;
	let parent = manifest_scope(root, &stored.package.manifest, account)?;
	let directory = parent.join(&stored.package.manifest.id);
	if parent.with_extension("disabled").exists() {
		return Err("Account extension cleanup is incomplete; reopen Extensions to retry".into());
	}
	if stored.package.manifest.kind == ExtensionKind::Plugin
		&& !parent.exists()
		&& count_directories(&root.join("accounts"), MAX_ACCOUNTS * 4 + 1)? >= MAX_ACCOUNTS
	{
		return Err("Extension storage is full; log out an old account first".into());
	}
	let updating_theme = stored.reviewed
		&& stored.package.manifest.kind == ExtensionKind::Theme
		&& directory.join("package.json").exists();
	let activate = !updating_theme
		|| read_bounded(&parent.join("active.json"), 64)
			.is_ok_and(|id| id == stored.package.manifest.id.as_bytes());
	let mut summary = stored.summary(gate, activation_storage(&stored, &directory)?, true);
	summary.active_theme = stored.package.manifest.kind == ExtensionKind::Theme && activate;
	if !activate {
		summary.background_image = None;
	}
	if let Some(error) = &summary.error {
		return Err(error.clone());
	}
	let record = serde_json::to_vec(&stored).map_err(|_| "Cannot encode extension package")?;
	if record.len() > MAX_RECORD {
		return Err("Extension package exceeds storage budget".into());
	}
	check_scope_budget(
		&parent,
		&stored.package.manifest.id,
		record.len() as u64,
		summary.active_theme,
	)?;
	gate.check()?;
	fs::create_dir_all(&directory).map_err(|_| "Cannot create extension directory")?;
	atomic_write(&directory.join("package.json"), &record, gate)?;
	remove_file(&directory.with_extension("disabled"))?;
	if stored.package.manifest.kind == ExtensionKind::Theme && activate {
		atomic_write(
			&parent.join("active.json"),
			stored.package.manifest.id.as_bytes(),
			gate,
		)?;
	}
	Ok(summary)
}

fn validate_grants(manifest: &Manifest, grants: &[Capability]) -> Result<(), String> {
	if grants.len() != manifest.capabilities.len()
		|| manifest
			.capabilities
			.iter()
			.any(|cap| !grants.contains(cap))
	{
		return Err("Confirm every requested capability before enabling this extension".into());
	}
	Ok(())
}

fn manifest_scope(
	root: &Path,
	manifest: &Manifest,
	account: Option<&str>,
) -> Result<PathBuf, String> {
	manifest.validate().map_err(|error| error.to_string())?;
	if manifest.kind == ExtensionKind::Plugin && account.is_none() {
		return Err("Select an account before enabling plugins".into());
	}
	scope(root, manifest.kind, account)
}

fn scope(root: &Path, kind: ExtensionKind, account: Option<&str>) -> Result<PathBuf, String> {
	match kind {
		ExtensionKind::Theme => Ok(root.join("themes")),
		ExtensionKind::Plugin => match account {
			Some(account) => Ok(root.join("accounts").join(account_key(account)?)),
			None => Err("Select an account before enabling plugins".into()),
		},
	}
}

pub(crate) fn account_key(account: &str) -> Result<String, String> {
	if account.is_empty() || account.len() > 128 {
		return Err("Invalid extension account scope".into());
	}
	Ok(digest(account.as_bytes()))
}

fn valid_id(id: &str) -> Result<(), String> {
	if !extensions::valid_id(id) {
		return Err("Invalid extension identifier".into());
	}
	Ok(())
}

/// Loads every installed theme and plugin for the account, retrying unfinished cleanup and
/// recording a per-extension error instead of failing the whole load.
fn load(
	root: &Path,
	account: Option<&str>,
	gate: &Gate,
) -> Result<Vec<InstalledExtension>, String> {
	cleanup(&root.join("accounts"), MAX_ACCOUNTS * 4 + 1, gate)?;
	let mut scopes = vec![(root.join("themes"), ExtensionKind::Theme)];
	if let Some(account) = account {
		scopes.push((
			scope(root, ExtensionKind::Plugin, Some(account))?,
			ExtensionKind::Plugin,
		));
	}
	let mut installed = Vec::new();
	for (parent, kind) in scopes {
		let cleanup_error = cleanup(&parent, MAX_SCOPE_RECOVERY_ENTRIES, gate).err();
		let mut active_theme = None;
		if kind == ExtensionKind::Theme && parent.join("active.json").exists() {
			let active = String::from_utf8(read_bounded(&parent.join("active.json"), 64)?)
				.map_err(|_| "Invalid active theme")?;
			valid_id(&active)?;
			active_theme = Some(active);
		}
		if !parent.exists() {
			continue;
		}
		let scope_start = installed.len();
		for (index, entry) in fs::read_dir(&parent)
			.map_err(|_| "Cannot read extensions")?
			.enumerate()
		{
			if index >= MAX_SCOPE_RECOVERY_ENTRIES {
				return Err("Too many entries in extension storage".into());
			}
			let entry = entry.map_err(|_| "Cannot read extension entry")?;
			if entry
				.file_type()
				.map_err(|_| "Cannot read extension entry")?
				.is_dir()
			{
				let id = entry.file_name().to_string_lossy().into_owned();
				valid_id(&id)?;
				let package_path = entry.path().join("package.json");
				if !package_path.exists() {
					remove_owned_directory(&entry.path())?;
					continue;
				}
				if installed.len() - scope_start >= MAX_SCOPE_ENTRIES {
					return Err("Too many installed extension packages".into());
				}
				let stored = read_stored(&package_path).and_then(|stored| {
					if entry.path().with_extension("disabled").exists() {
						return Err(cleanup_error.clone().unwrap_or_else(|| {
							"Extension is disabled; cleanup needs retrying".into()
						}));
					}
					if stored.package.manifest.id != id || stored.package.manifest.kind != kind {
						return Err("Installed extension identity changed".into());
					}
					Ok(stored)
				});
				remove_file(&entry.path().join("package.partial"))?;
				remove_file(&entry.path().join("data.partial"))?;
				installed.push(match stored {
					Ok(stored) => match activation_storage(&stored, &entry.path()) {
						Ok(storage) => {
							let mut summary = stored.summary(
								gate,
								storage,
								kind == ExtensionKind::Theme
									&& active_theme.as_deref() == Some(id.as_str()),
							);
							summary.active_theme = kind == ExtensionKind::Theme
								&& active_theme.as_deref() == Some(id.as_str());
							summary
						}
						Err(error) => {
							let mut summary = stored.summary(gate, None, false);
							summary.theme = None;
							summary.preserve_deleted_messages = false;
							summary.image_sharing = false;
							summary.rich_presence = None;
							summary.interface_tweaks.clear();
							summary.interface_ui = None;
							summary.start_screen = None;
							summary.error = Some(error);
							summary
						}
					},
					Err(error) => InstalledExtension {
						background_image: None,
						cover_image: None,
						local_theme: false,
						active_theme: false,
						manifest: Manifest {
							api_version: extensions::API_VERSION,
							id: id.clone(),
							name: id,
							version: "invalid".into(),
							author: "Unknown".into(),
							license: "Unknown".into(),
							source: "https://github.com/ViceVerse-cz/rustcord".into(),
							kind,
							capabilities: Vec::new(),
							actions: Vec::new(),
							network_hosts: Vec::new(),
						},
						theme: None,
						reviewed: false,
						sha256: String::new(),
						download_bytes: 0,
						error: Some(error),
						preserve_deleted_messages: false,
						image_sharing: false,
						rich_presence: None,
						interface_tweaks: Vec::new(),
						interface_ui: None,
						start_screen: None,
					},
				});
			}
		}
	}
	Ok(installed)
}

fn activation_storage(stored: &Stored, directory: &Path) -> Result<Option<String>, String> {
	let path = directory.join("data.json");
	if stored.grants.contains(&Capability::Storage) && path.exists() {
		String::from_utf8(read_bounded(&path, MAX_STORAGE)?)
			.map(Some)
			.map_err(|_| "Plugin data is invalid".into())
	} else {
		Ok(None)
	}
}

fn read_stored(path: &Path) -> Result<Stored, String> {
	let bytes = read_bounded(path, MAX_RECORD)?;
	let stored: Stored =
		serde_json::from_slice(&bytes).map_err(|_| "Installed extension metadata is invalid")?;
	if stored.sha256.len() != 64
		|| !stored.sha256.bytes().all(|b| b.is_ascii_hexdigit())
		|| stored.download_bytes == 0
		|| stored.download_bytes > MAX_PACKAGE as u64
	{
		return Err("Installed extension fingerprint is invalid".into());
	}
	stored.package.validate().map_err(|e| e.to_string())?;
	validate_grants(&stored.package.manifest, &stored.grants)?;
	Ok(stored)
}

fn disable(parent: &Path, id: &str, gate: &Gate) -> Result<(), String> {
	valid_id(id)?;
	if !parent.exists() {
		return Ok(());
	}
	let directory = parent.join(id);
	atomic_write(&directory.with_extension("disabled"), b"", gate)?;
	remove_owned_directory(&directory)?;
	if parent.join("active.json").exists()
		&& read_bounded(&parent.join("active.json"), 64)? == id.as_bytes()
	{
		remove_file(&parent.join("active.json"))?;
	}
	remove_file(&directory.with_extension("disabled"))
}

/// Completes pending removals and discards partial writes, up to `entries` directory entries.
fn cleanup(parent: &Path, entries: usize, gate: &Gate) -> Result<(), String> {
	if !parent.exists() {
		return Ok(());
	}
	for entry in fs::read_dir(parent)
		.map_err(|_| "Cannot inspect extension cleanup")?
		.take(entries)
	{
		gate.check()?;
		let entry = entry.map_err(|_| "Cannot inspect extension cleanup")?;
		if entry
			.path()
			.extension()
			.is_some_and(|extension| extension == "disabled")
		{
			let id = entry
				.path()
				.file_stem()
				.ok_or("Invalid cleanup marker")?
				.to_string_lossy()
				.into_owned();
			valid_id(&id)?;
			remove_owned_directory(&parent.join(&id))?;
			remove_file(&entry.path())?;
		} else if entry
			.path()
			.extension()
			.is_some_and(|extension| extension == "partial")
		{
			remove_file(&entry.path())?;
		}
	}
	Ok(())
}

/// Checks the projected scope size. An over-budget legacy scope may still shrink in place.
fn check_scope_budget(
	parent: &Path,
	id: &str,
	bytes: u64,
	activates_theme: bool,
) -> Result<(), String> {
	let mut others = 0u64;
	let mut replaced = None;
	let mut entries = 0;
	match fs::read_dir(parent) {
		Ok(directory) => {
			for entry in directory {
				entries += 1;
				if entries > MAX_SCOPE_ENTRIES {
					return Err("Too many entries in extension storage".into());
				}
				let entry = entry.map_err(|_| "Cannot inspect extension budget")?;
				if !entry
					.file_type()
					.map_err(|_| "Cannot inspect extension budget")?
					.is_dir()
				{
					continue;
				}
				let size = match fs::symlink_metadata(entry.path().join("package.json")) {
					Ok(metadata) if metadata.is_file() => metadata.len(),
					Ok(_) => return Err("Invalid extension package record".into()),
					Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
					Err(_) => return Err("Cannot inspect extension budget".into()),
				};
				if entry.file_name() == id {
					replaced = Some(size);
				} else {
					others = others.saturating_add(size);
				}
			}
		}
		Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
		Err(_) => return Err("Cannot inspect extension budget".into()),
	}
	// Charge persistent entries that this write adds, including activation on replacement.
	// Keep a spare slot for a pending removal; the recovery scan also handles legacy scopes
	// and multiple interrupted removals.
	let added = usize::from(replaced.is_none())
		+ usize::from(activates_theme && !parent.join("active.json").exists());
	if added != 0 && entries + added >= MAX_SCOPE_ENTRIES {
		return Err("Too many entries in extension storage".into());
	}
	if others.saturating_add(bytes) > MAX_SCOPE_BYTES && replaced.is_none_or(|size| size < bytes) {
		return Err("Extension storage is full; remove an extension first".into());
	}
	Ok(())
}

/// Counts directories during a bounded account-scope scan.
fn count_directories(path: &Path, entries: usize) -> Result<usize, String> {
	if !path.exists() {
		return Ok(0);
	}
	let mut count = 0;
	for entry in fs::read_dir(path)
		.map_err(|_| "Cannot inspect extension budget")?
		.take(entries)
	{
		if entry
			.map_err(|_| "Cannot inspect extension budget")?
			.file_type()
			.map_err(|_| "Cannot inspect extension budget")?
			.is_dir()
		{
			count += 1;
		}
	}
	Ok(count)
}

pub(crate) fn read_bounded(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
	let file = File::open(path).map_err(|_| "Cannot read extension file")?;
	if !file
		.metadata()
		.map_err(|_| "Cannot inspect extension file")?
		.is_file()
	{
		return Err("Extension package must be a regular file".into());
	}
	let mut bytes = Vec::new();
	file.take(limit as u64 + 1)
		.read_to_end(&mut bytes)
		.map_err(|_| "Cannot read extension file")?;
	if bytes.len() > limit {
		return Err("Extension file exceeds its byte budget".into());
	}
	Ok(bytes)
}

fn export_theme(path: &Path, bytes: &[u8], gate: &Gate) -> Result<(), String> {
	gate.check()?;
	let mut nonce = [0; 16];
	getrandom::fill(&mut nonce).map_err(|_| "Cannot prepare theme export")?;
	let temporary = path.with_extension(format!("{}.partial", digest(&nonce)));
	let mut file = OpenOptions::new()
		.write(true)
		.create_new(true)
		.open(&temporary)
		.map_err(|_| "Cannot create theme export")?;
	let result = (|| {
		file.write_all(bytes)
			.map_err(|_| "Cannot write theme export")?;
		file.sync_all().map_err(|_| "Cannot finish theme export")?;
		drop(file);
		gate.check()?;
		fs::rename(&temporary, path).map_err(|_| "Cannot replace theme export".to_owned())
	})();
	if result.is_err() {
		let _ = remove_file(&temporary);
	}
	result
}

fn atomic_write(path: &Path, bytes: &[u8], gate: &Gate) -> Result<(), String> {
	gate.check()?;
	let temporary = path.with_extension("partial");
	let result: Result<(), String> = (|| {
		let mut options = OpenOptions::new();
		options.write(true).create(true).truncate(true);
		#[cfg(unix)]
		{
			use std::os::unix::fs::OpenOptionsExt;
			options.mode(0o600);
		}
		let mut file = options
			.open(&temporary)
			.map_err(|_| "Cannot write extension data")?;
		file.write_all(bytes)
			.map_err(|_| "Cannot write extension data")?;
		file.sync_all()
			.map_err(|_| "Cannot finish extension data")?;
		drop(file);
		gate.check()?;
		fs::rename(&temporary, path).map_err(|_| "Cannot replace extension data".to_owned())
	})();
	if result.is_err() {
		let _ = remove_file(&temporary);
	}
	result
}

/// Atomically replaces, or with `None` removes, a device-level file beside the extension
/// directories, outside the job queue and its cancellation.
pub(crate) fn write_device_file(path: &Path, bytes: Option<&[u8]>) -> Result<(), String> {
	let Some(bytes) = bytes else {
		return remove_file(path);
	};
	if let Some(parent) = path.parent() {
		fs::create_dir_all(parent).map_err(|_| "Cannot create extension directory")?;
	}
	atomic_write(path, bytes, &Gate::detached())
}

fn remove_file(path: &Path) -> Result<(), String> {
	match fs::remove_file(path) {
		Ok(()) => Ok(()),
		Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
		Err(_) => Err("Extension cleanup failed; retry or reopen Extensions".into()),
	}
}

fn remove_owned_directory(path: &Path) -> Result<(), String> {
	match fs::symlink_metadata(path) {
		Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
		Err(_) => return Err("Cannot inspect extension cleanup path".into()),
		Ok(metadata) if metadata.file_type().is_symlink() => {
			return Err("Extension directory cannot be a symbolic link".into());
		}
		Ok(_) => {}
	}
	fs::remove_dir_all(path).map_err(|_| "Extension cleanup failed; it will retry on launch".into())
}

fn load_preview(preview: &Preview, gate: &Gate) -> Option<eframe::egui::ColorImage> {
	gate.check().ok()?;
	preview.validate().ok()?;
	let bytes = if let Some(bytes) = cached_preview(&preview.sha256) {
		bytes
	} else {
		download(
			&preview.url,
			preview.download_bytes as usize,
			gate,
			Duration::from_secs(5),
		)
		.ok()?
	};
	gate.check().ok()?;
	let image = decode_preview(&bytes, preview)?;
	gate.check().ok()?;
	remember_preview(&preview.sha256, bytes);
	Some(image)
}

// Verified thumbnail bytes from this session: at most 32 previews or 4 MiB, whichever
// fills first. Scrolling the gallery re-decodes instead of re-downloading.
const MAX_CACHED_PREVIEWS: usize = 32;
const MAX_CACHED_PREVIEW_BYTES: usize = 4 * 1024 * 1024;
static PREVIEW_CACHE: std::sync::Mutex<VecDeque<(String, Vec<u8>)>> =
	std::sync::Mutex::new(VecDeque::new());

fn cached_preview(sha256: &str) -> Option<Vec<u8>> {
	let mut cache = PREVIEW_CACHE.lock().ok()?;
	let index = cache
		.iter()
		.position(|(hash, _)| hash.eq_ignore_ascii_case(sha256))?;
	// Most recently used previews move to the back so eviction drops stale ones first.
	let entry = cache.remove(index)?;
	let bytes = entry.1.clone();
	cache.push_back(entry);
	Some(bytes)
}

fn remember_preview(sha256: &str, bytes: Vec<u8>) {
	if bytes.is_empty() || bytes.len() > extensions::MAX_PREVIEW_BYTES {
		return;
	}
	let Ok(mut cache) = PREVIEW_CACHE.lock() else {
		return;
	};
	cache.retain(|(hash, _)| !hash.eq_ignore_ascii_case(sha256));
	cache.push_back((sha256.to_ascii_lowercase(), bytes));
	while cache.len() > MAX_CACHED_PREVIEWS
		|| cache.iter().map(|(_, bytes)| bytes.len()).sum::<usize>() > MAX_CACHED_PREVIEW_BYTES
	{
		cache.pop_front();
	}
}

pub fn read_background(path: &Path) -> Result<(Vec<u8>, eframe::egui::ColorImage), String> {
	let bytes = read_bounded(path, extensions::MAX_BACKGROUND_BYTES)?;
	let image = decode_background(&bytes)?;
	Ok((bytes, image))
}

pub fn read_cover(path: &Path) -> Result<(Vec<u8>, eframe::egui::ColorImage), String> {
	let bytes = read_bounded(path, extensions::MAX_BACKGROUND_BYTES)?;
	let image = decode_cover(&bytes)?;
	Ok((bytes, image))
}

fn decode_cover(bytes: &[u8]) -> Result<eframe::egui::ColorImage, String> {
	if bytes.len() > extensions::MAX_BACKGROUND_BYTES {
		return Err("Cover image exceeds 2 MiB".into());
	}
	let image = decode_static_image(bytes, 4_000_000)
		.ok_or("Choose a static PNG or JPEG within 4096 pixels per edge and 4 million pixels")?
		.thumbnail(640, 360)
		.into_rgba8();
	Ok(eframe::egui::ColorImage::from_rgba_unmultiplied(
		[image.width() as usize, image.height() as usize],
		image.as_raw(),
	))
}

fn package_cover(package: &Package) -> Result<Option<Arc<eframe::egui::ColorImage>>, String> {
	if package.cover_image.is_empty() {
		Ok(None)
	} else {
		decode_cover(&package.cover_image).map(|image| Some(Arc::new(image)))
	}
}

pub fn decode_background(bytes: &[u8]) -> Result<eframe::egui::ColorImage, String> {
	if bytes.len() > extensions::MAX_BACKGROUND_BYTES {
		return Err("Background image exceeds 2 MiB".into());
	}
	let image = decode_static_image(bytes, 4_000_000)
		.ok_or("Choose a static PNG or JPEG within 4096 pixels per edge and 4 million pixels")?
		.into_rgba8();
	Ok(eframe::egui::ColorImage::from_rgba_unmultiplied(
		[image.width() as usize, image.height() as usize],
		image.as_raw(),
	))
}

fn package_background(package: &Package) -> Result<Option<Arc<eframe::egui::ColorImage>>, String> {
	if package.background_image.is_empty() {
		Ok(None)
	} else {
		decode_background(&package.background_image).map(|image| Some(Arc::new(image)))
	}
}

fn decode_static_image(bytes: &[u8], max_pixels: u64) -> Option<image::DynamicImage> {
	use image::ImageDecoder;
	let format = image::guess_format(bytes).ok()?;
	if !matches!(format, image::ImageFormat::Png | image::ImageFormat::Jpeg) {
		return None;
	}
	let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
	let mut limits = image::Limits::default();
	limits.max_image_width = Some(4096);
	limits.max_image_height = Some(4096);
	limits.max_alloc = Some(32 * 1024 * 1024);
	reader.limits(limits);
	let decoder = reader.into_decoder().ok()?;
	let (width, height) = decoder.dimensions();
	if width == 0
		|| height == 0
		|| width > 4096
		|| height > 4096
		|| u64::from(width) * u64::from(height) > max_pixels
		|| decoder.total_bytes() > 32 * 1024 * 1024
	{
		return None;
	}
	image::DynamicImage::from_decoder(decoder).ok()
}

fn decode_preview(bytes: &[u8], preview: &Preview) -> Option<eframe::egui::ColorImage> {
	if bytes.len() > extensions::MAX_PREVIEW_BYTES
		|| bytes.len() as u64 != preview.download_bytes
		|| !digest(bytes).eq_ignore_ascii_case(&preview.sha256)
	{
		return None;
	}
	let mut image = decode_static_image(bytes, 4 * 1024 * 1024)?;
	if image.width() > 640 || image.height() > 360 {
		image = image.thumbnail(640, 360);
	}
	let image = image.into_rgba8();
	Some(eframe::egui::ColorImage::from_rgba_unmultiplied(
		[image.width() as usize, image.height() as usize],
		image.as_raw(),
	))
}

fn digest(bytes: &[u8]) -> String {
	format!("{:x}", Sha256::digest(bytes))
}

fn download(raw: &str, limit: usize, gate: &Gate, timeout: Duration) -> Result<Vec<u8>, String> {
	tokio::runtime::Builder::new_current_thread()
		.enable_all()
		.build()
		.map_err(|_| "Extension downloader unavailable")?
		.block_on(async {
			tokio::select! {
				biased;
				_ = gate.wake_cancel.notified() => Err("Extension operation cancelled".into()),
				result = tokio::time::timeout(timeout, download_https(raw, limit, gate)) => result.map_err(|_| "Extension download timed out")?,
			}
		})
}

async fn download_https(raw: &str, limit: usize, gate: &Gate) -> Result<Vec<u8>, String> {
	let mut url = url::Url::parse(raw).map_err(|_| "Invalid extension download URL")?;
	for _ in 0..6 {
		gate.check()?;
		let host = url.host_str().ok_or("Invalid extension download host")?;
		if url.scheme() != "https"
			|| !url.username().is_empty()
			|| url.password().is_some()
			|| url.port_or_known_default() != Some(443)
			|| !host.contains('.')
		{
			return Err("Extensions require credential-free public HTTPS URLs".into());
		}
		let addresses: Vec<_> = tokio::net::lookup_host((host, 443))
			.await
			.map_err(|_| "Extension download DNS failed")?
			.take(16)
			.collect();
		if addresses.is_empty() || addresses.iter().any(|address| !public_ip(address.ip())) {
			return Err("Extension downloads cannot access private networks".into());
		}
		// Pin the validated DNS result; redirects receive a fresh validation and client.
		let client = wreq::Client::builder()
			.no_proxy()
			.no_gzip()
			.redirect(wreq::redirect::Policy::none())
			.resolve_to_addrs(host.to_owned(), addresses.iter().copied())
			.timeout(Duration::from_secs(30))
			.build()
			.map_err(|_| "Extension downloader unavailable")?;
		let response = client
			.get(url.as_str())
			.header(wreq::header::ACCEPT_ENCODING, "identity")
			.send()
			.await
			.map_err(|_| "Extension download failed")?;
		if response.status().is_redirection() {
			let location = response
				.headers()
				.get(wreq::header::LOCATION)
				.and_then(|v| v.to_str().ok())
				.ok_or("Invalid extension redirect")?;
			url = url
				.join(location)
				.map_err(|_| "Invalid extension redirect")?;
			continue;
		}
		if response.status() != wreq::StatusCode::OK {
			return Err(
				"Extension download unavailable; refresh the catalog or use a local package".into(),
			);
		}
		if response
			.content_length()
			.is_some_and(|size| size > limit as u64)
			|| response
				.headers()
				.get(wreq::header::CONTENT_ENCODING)
				.is_some_and(|encoding| encoding != "identity")
		{
			return Err("Extension download size or encoding is unsupported".into());
		}
		let mut bytes = Vec::new();
		let mut response_body = std::pin::pin!(response.bytes_stream());
		while let Some(chunk) = futures_util::StreamExt::next(&mut response_body)
			.await
			.transpose()
			.map_err(|_| "Extension download interrupted")?
		{
			gate.check()?;
			if bytes.len().saturating_add(chunk.len()) > limit {
				return Err("Extension download exceeds its byte budget".into());
			}
			bytes.extend_from_slice(&chunk);
		}
		return Ok(bytes);
	}
	Err("Too many extension download redirects".into())
}

pub(crate) fn public_ip(ip: IpAddr) -> bool {
	match ip {
		IpAddr::V4(ip) => {
			let [a, b, _, _] = ip.octets();
			!ip.is_private()
				&& !ip.is_loopback()
				&& !ip.is_link_local()
				&& !ip.is_broadcast()
				&& !ip.is_documentation()
				&& !ip.is_multicast()
				&& a != 0
				&& a < 240
				&& !(a == 100 && (64..=127).contains(&b))
				&& !(a == 198 && (b == 18 || b == 19))
				&& !(a == 192 && b == 0)
				&& !(a == 192 && b == 88 && ip.octets()[2] == 99)
				&& ip != Ipv4Addr::UNSPECIFIED
		}
		IpAddr::V6(ip) => {
			let segments = ip.segments();
			// 6to4 can embed a private IPv4 address; 3fff::/20 is for documentation.
			segments[0] & 0xe000 == 0x2000
				&& segments[0] != 0x2002
				&& !(segments[0] == 0x3fff && segments[1] < 0x1000)
				&& !(segments[0] == 0x2001 && (segments[1] == 0xdb8 || segments[1] < 0x200))
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn extended_input_is_trimmed_after_storage_is_loaded() {
		let mut invocation = Invocation {
			action: "run".into(),
			storage: Some("stored state".into()),
			queries: Some(Box::default()),
			..Default::default()
		};
		let mut without_extended = invocation.clone();
		without_extended.queries = None;
		let limit = serde_json::to_vec(&without_extended).unwrap().len();
		assert!(trim_extended_input(&mut invocation, limit));
		assert!(invocation.queries.is_none());
		assert_eq!(invocation.storage.as_deref(), Some("stored state"));
	}

	/// A run whose saved data leaves no room for the longest error answer starts no requests.
	#[test]
	fn requests_need_room_for_their_answers_beside_saved_data() {
		let invocation = Invocation {
			action: "run".into(),
			..Default::default()
		};
		let fetches = [extensions::FetchRequest {
			request_id: "r".into(),
			method: extensions::FetchMethod::Get,
			url: "https://example.org/".into(),
			headers: std::collections::BTreeMap::new(),
			body: None,
		}];
		let fits = |storage: &str| {
			results_fit(
				&invocation,
				Some(storage),
				&fetches,
				extensions::MAX_IO_BYTES,
			)
		};
		// The data alone fits the input, but not beside a `too_large` answer.
		let mut probe = invocation.clone();
		let mut storage = "s".repeat(extensions::MAX_IO_BYTES);
		while {
			probe.storage = Some(storage.clone());
			!trim_extended_input(&mut probe, extensions::MAX_IO_BYTES)
		} {
			storage.pop();
		}
		assert!(!fits(&storage));
		// The most data that still fits beside a `too_large` answer leaves no room for the
		// longer `unavailable` one, which the offline app and failed lookups deliver as it is.
		let answer = |storage: &str, error| {
			let mut probe = invocation.clone();
			probe.storage = Some(storage.to_owned());
			probe.fetch_result = Some(Box::new(extensions::FetchResult {
				request_id: "r".into(),
				status: None,
				content_type: None,
				body: String::new(),
				error: Some(error),
			}));
			trim_extended_input(&mut probe, extensions::MAX_IO_BYTES)
		};
		while !answer(&storage, extensions::FetchError::TooLarge) {
			storage.pop();
		}
		assert!(!answer(&storage, extensions::FetchError::Unavailable));
		assert!(!fits(&storage));
		storage.truncate(storage.len() - 2);
		assert!(answer(&storage, extensions::FetchError::Unavailable));
		assert!(fits(&storage));
		// A run without requests saves whatever fits its own budget.
		assert!(results_fit(
			&invocation,
			Some(&"s".repeat(extensions::MAX_IO_BYTES)),
			&[],
			extensions::MAX_IO_BYTES
		));
	}

	/// A response small enough to deliver but too costly to decode reaches the plugin as
	/// `too_large`; it must not fail the run, which would disable the plugin.
	#[test]
	fn responses_that_exhaust_fuel_arrive_as_too_large() {
		let mut package = extensions::parse_package(include_bytes!(
			"../../../examples/extensions/packages/message-counter.serein-extension"
		))
		.unwrap();
		package.manifest.capabilities.push(Capability::Network);
		package.manifest.network_hosts = vec!["api.example.com".into()];
		let mut invocation = Invocation {
			action: "show".into(),
			fetch_result: Some(Box::new(extensions::FetchResult {
				request_id: "r".into(),
				status: Some(200),
				content_type: None,
				body: r#"{"k":"v"},"#.repeat(9_000),
				error: None,
			})),
			..Default::default()
		};
		assert!(matches!(
			extensions::invoke(&package, &invocation),
			Err(extensions::Error::Fuel)
		));
		assert!(invoke_with_response(&package, &mut invocation).is_ok());
		let result = invocation.fetch_result.unwrap();
		assert_eq!(result.error, Some(extensions::FetchError::TooLarge));
		assert!(result.body.is_empty());
	}

	/// A web response that no longer fits once stored data is loaded reaches the plugin as
	/// `too_large` instead of failing, and disabling, the plugin.
	#[test]
	fn oversized_web_responses_arrive_as_too_large() {
		let mut invocation = Invocation {
			action: "run".into(),
			storage: Some("s".repeat(100 * 1024)),
			queries: Some(Box::default()),
			fetch_result: Some(Box::new(extensions::FetchResult {
				request_id: "r".into(),
				status: Some(200),
				content_type: None,
				body: "b".repeat(extensions::MAX_FETCH_RESPONSE_BYTES),
				error: None,
			})),
			..Default::default()
		};
		assert!(trim_extended_input(
			&mut invocation,
			extensions::MAX_IO_BYTES
		));
		let result = invocation.fetch_result.unwrap();
		assert_eq!(result.error, Some(extensions::FetchError::TooLarge));
		assert!(result.body.is_empty());
		assert_eq!(invocation.storage.map(|data| data.len()), Some(100 * 1024));
		assert!(invocation.queries.is_some());
		// A small response keeps its body when the input it repeats needed trimming anyway.
		let mut trimmed = Invocation {
			storage: Some("s".repeat(200 * 1024)),
			guild_folders: Some(Box::new(extensions::GuildFoldersSnapshot {
				folders: vec![
					extensions::GuildFolderInput {
						id: None,
						guild_ids: vec!["1".repeat(19); 8],
						name: None,
						color: None,
					};
					400
				],
				version: 1,
			})),
			fetch_result: Some(Box::new(extensions::FetchResult {
				request_id: "r".into(),
				status: Some(200),
				content_type: None,
				body: "{}".into(),
				error: None,
			})),
			..Default::default()
		};
		let before = Omitted::present(&trimmed);
		let mut retained = trimmed.clone();
		assert!(trim_extended_input(&mut trimmed, extensions::MAX_IO_BYTES));
		assert!(trimmed.guild_folders.is_none());
		// The response's run is built from a copy the worker never trimmed; it loses the same.
		let omitted = Omitted::lost(before, Omitted::present(&trimmed));
		omitted.apply(&mut retained);
		assert!(retained.guild_folders.is_none());
		assert_eq!(Omitted::present(&retained), Omitted::present(&trimmed));
		assert_eq!(trimmed.fetch_result.unwrap().body, "{}");
		// A failure already reported keeps its reason.
		let mut failed = Invocation {
			storage: Some("s".repeat(250 * 1024)),
			fetch_result: Some(Box::new(extensions::FetchResult {
				request_id: "r".into(),
				status: None,
				content_type: None,
				body: String::new(),
				error: Some(extensions::FetchError::Blocked),
			})),
			..Default::default()
		};
		trim_extended_input(&mut failed, extensions::MAX_IO_BYTES);
		assert_eq!(
			failed.fetch_result.unwrap().error,
			Some(extensions::FetchError::Blocked)
		);
	}

	struct Profile(PathBuf);
	impl Profile {
		fn new() -> Self {
			let mut nonce = [0; 16];
			getrandom::fill(&mut nonce).unwrap();
			let path =
				std::env::temp_dir().join(format!("serein-extension-test-{}", digest(&nonce)));
			fs::create_dir(&path).unwrap();
			Self(path)
		}
	}
	impl Drop for Profile {
		fn drop(&mut self) {
			fs::remove_dir_all(&self.0).unwrap();
		}
	}
	fn gate() -> Gate {
		Gate::detached()
	}

	fn theme(id: &str) -> Package {
		Package {
			manifest: Manifest {
				api_version: 1,
				id: id.into(),
				name: id.into(),
				version: "1.0.0".into(),
				author: "Synthetic test".into(),
				license: "MIT".into(),
				source: "https://github.com/ViceVerse-cz/rustcord".into(),
				kind: ExtensionKind::Theme,
				capabilities: Vec::new(),
				actions: Vec::new(),
				network_hosts: Vec::new(),
			},
			theme: Some(Theme::default()),
			background_image: Vec::new(),
			cover_image: Vec::new(),
			wasm: Vec::new(),
		}
	}
	fn source(profile: &Profile, package: &Package) -> InstallSource {
		let bytes = serde_json::to_vec(package).unwrap();
		let path = profile.0.join(format!("{}.json", package.manifest.id));
		fs::write(&path, &bytes).unwrap();
		InstallSource::Local {
			path,
			sha256: digest(&bytes),
			manifest: package.manifest.clone(),
		}
	}

	/// Small packages remain installable, replaceable and visible past the old 40-entry cap.
	#[test]
	fn small_extensions_install_and_reload_past_the_old_count_limit() {
		let profile = Profile::new();
		let root = profile.0.join("extensions");
		for index in 0..41 {
			let package = theme(&format!("theme-{index}"));
			enable(&root, source(&profile, &package), Vec::new(), None, &gate()).unwrap();
		}
		let mut replacement = theme("theme-0");
		replacement.manifest.version = "1.0.1".into();
		enable(
			&root,
			source(&profile, &replacement),
			Vec::new(),
			None,
			&gate(),
		)
		.unwrap();
		assert_eq!(load(&root, None, &gate()).unwrap().len(), 41);
		let stored = read_stored(&root.join("themes/theme-0/package.json")).unwrap();
		assert_eq!(stored.package.manifest.version, "1.0.1");
	}

	/// A full scope rejects new packages without blocking an equal-size update.
	#[test]
	fn a_full_scope_allows_replacement_but_not_growth() {
		let profile = Profile::new();
		let root = profile.0.join("extensions");
		let package = theme("first");
		enable(&root, source(&profile, &package), Vec::new(), None, &gate()).unwrap();
		let themes = root.join("themes");
		let size = fs::metadata(themes.join("first/package.json"))
			.unwrap()
			.len();
		let padding = themes.join("synthetic-padding");
		fs::create_dir(&padding).unwrap();
		// Sparse fixture: only metadata is read by the admission check.
		File::create(padding.join("package.json"))
			.unwrap()
			.set_len(MAX_SCOPE_BYTES - size)
			.unwrap();
		enable(&root, source(&profile, &package), Vec::new(), None, &gate()).unwrap();
		let extra = theme("extra");
		let error = enable(&root, source(&profile, &extra), Vec::new(), None, &gate())
			.err()
			.expect("a new record must exceed the budget");
		assert_eq!(
			error,
			"Extension storage is full; remove an extension first"
		);
		assert!(!themes.join("extra").exists());
	}

	/// Legacy over-budget scopes may shrink but a rejected growth must not replace the record.
	#[test]
	fn an_over_budget_scope_accepts_equal_or_smaller_replacements() {
		let profile = Profile::new();
		let root = profile.0.join("extensions");
		let mut package = theme("first");
		let install =
			|package: &Package| enable(&root, source(&profile, package), Vec::new(), None, &gate());
		install(&package).unwrap();
		let themes = root.join("themes");
		let path = themes.join("first/package.json");
		let before = fs::read(&path).unwrap();
		let padding = themes.join("synthetic-padding");
		fs::create_dir(&padding).unwrap();
		File::create(padding.join("package.json"))
			.unwrap()
			.set_len(MAX_SCOPE_BYTES)
			.unwrap();
		install(&package).unwrap();
		package.manifest.name.push_str(" grows");
		assert!(install(&package).is_err());
		assert_eq!(fs::read(&path).unwrap(), before);
		package.manifest.name = "A".into();
		install(&package).unwrap();
		assert_eq!(read_stored(&path).unwrap().package.manifest.name, "A");
	}

	/// Activation cannot add a marker to a saturated scope, and legacy overflow recovers.
	#[test]
	fn scope_reopens_after_an_interrupted_disable_at_the_entry_limit() {
		let profile = Profile::new();
		let root = profile.0.join("extensions");
		let package = theme("first");
		let install = || enable(&root, source(&profile, &package), Vec::new(), None, &gate());
		install().unwrap();
		let themes = root.join("themes");
		fs::remove_file(themes.join("active.json")).unwrap();
		for index in 0..MAX_SCOPE_ENTRIES - 1 {
			File::create(themes.join(format!("padding-{index}"))).unwrap();
		}
		assert!(install().is_err());
		assert!(!themes.join("active.json").exists());
		fs::write(themes.join("first.disabled"), b"").unwrap();
		assert!(load(&root, None, &gate()).unwrap().is_empty());
		assert!(!themes.join("first.disabled").exists());
		assert!(!themes.join("first").exists());
	}

	fn message_event_job() -> Job {
		Job::Invoke {
			id: "message-counter".into(),
			account: "account".into(),
			invocation: Invocation {
				action: "message-event".into(),
				message_event: Some(Box::new(extensions::MessageEvent {
					kind: extensions::MessageEventKind::Create,
					channel_id: "1".into(),
					message_id: "2".into(),
					author_id: Some("3".into()),
					content: Some("Synthetic message".into()),
				})),
				..Default::default()
			},
		}
	}

	#[test]
	fn bundled_themes_open_without_installing_and_preserve_preview_intent() {
		let profile = Profile::new();
		let root = profile.0.join("extensions");
		for starter in starters().unwrap() {
			let InstallSource::Bundled { manifest, .. } = starter.source else {
				unreachable!()
			};
			let result = run(
				&root,
				Job::EditTheme {
					id: manifest.id.clone(),
					preview: true,
				},
				&gate(),
			);
			if manifest.kind == ExtensionKind::Theme {
				let Event::EditTheme {
					package,
					local_theme,
					preview,
					..
				} = result.unwrap()
				else {
					panic!("expected theme")
				};
				assert_eq!(package.manifest.id, manifest.id);
				assert!(package.theme.is_some());
				assert!(preview && !local_theme);
			} else {
				assert!(result.is_err());
			}
		}
		assert!(!root.exists(), "preview must not install a theme");
		let original = extensions::parse_package(include_bytes!(
			"../../../extensions/themes/ocean.serein-extension"
		))
		.unwrap();
		let directory = root.join("themes").join(&original.manifest.id);
		fs::create_dir_all(&directory).unwrap();
		fs::write(directory.join("package.json"), b"invalid").unwrap();
		assert!(
			run(
				&root,
				Job::EditTheme {
					id: original.manifest.id,
					preview: false
				},
				&gate()
			)
			.is_err(),
			"do not hide a corrupt installed package behind the bundled original"
		);
	}

	#[test]
	fn message_event_jobs_validate_fields_and_count_payload_bytes_before_queueing() {
		let profile = Profile::new();
		let mut host = ExtensionHost::new(profile.0.join("extensions"));
		for invalid_id in [true, false] {
			let mut job = message_event_job();
			let Job::Invoke { invocation, .. } = &mut job else {
				unreachable!()
			};
			if invalid_id {
				invocation.message_event.as_mut().unwrap().channel_id = "invalid".into();
			} else {
				invocation.storage =
					Some("x".repeat(extensions::MAX_IO_BYTES - invocation.action.len()));
			}
			assert!(host.submit(job, &eframe::egui::Context::default()).is_err());
			assert!(!host.busy());
		}
		assert!(!host.root.exists());
	}

	#[test]
	fn message_event_worker_requires_grants_serializes_storage_and_rejects_cancelled_jobs() {
		let profile = Profile::new();
		let root = profile.0.join("extensions");
		let package = extensions::parse_package(include_bytes!(
			"../../../examples/extensions/packages/message-counter.serein-extension"
		))
		.unwrap();
		enable(
			&root,
			source(&profile, &package),
			package.manifest.capabilities.clone(),
			Some("account"),
			&gate(),
		)
		.unwrap();
		let directory = scope(&root, ExtensionKind::Plugin, Some("account"))
			.unwrap()
			.join(&package.manifest.id);
		let package_path = directory.join("package.json");
		let mut stored = read_stored(&package_path).unwrap();
		stored
			.grants
			.retain(|grant| *grant != Capability::MessageEvents);
		fs::write(&package_path, serde_json::to_vec(&stored).unwrap()).unwrap();
		assert!(run(&root, message_event_job(), &gate()).is_err());
		assert!(!directory.join("data.json").exists());
		stored.grants.push(Capability::MessageEvents);
		fs::write(&package_path, serde_json::to_vec(&stored).unwrap()).unwrap();

		let mut host = ExtensionHost::new(root.clone());
		let context = eframe::egui::Context::default();
		let first = host.submit(message_event_job(), &context).unwrap();
		let mut second_job = message_event_job();
		let Job::Invoke { invocation, .. } = &mut second_job else {
			unreachable!()
		};
		// The worker must reload committed storage rather than use the queued snapshot.
		invocation.storage = Some(r#"{"create":99,"update":0,"delete":0}"#.into());
		let second = host.submit(second_job, &context).unwrap();
		let deadline = std::time::Instant::now() + Duration::from_secs(10);
		let mut completed = Vec::new();
		while host.busy() {
			if let Some((token, result)) = host.poll() {
				let Event::Invoked { output, .. } = result.unwrap() else {
					panic!("expected message event result")
				};
				assert!(output.storage.is_none() && output.panel.is_empty());
				completed.push(token);
			}
			assert!(
				std::time::Instant::now() < deadline,
				"extension worker timed out"
			);
			std::thread::sleep(Duration::from_millis(1));
		}
		assert_eq!(completed, [first, second]);
		let data = fs::read(directory.join("data.json")).unwrap();
		assert_eq!(
			serde_json::from_slice::<serde_json::Value>(&data).unwrap(),
			serde_json::json!({ "create": 2, "update": 0, "delete": 0 })
		);
		let cancelled = gate();
		cancelled.generation.fetch_add(1, Ordering::Release);
		assert!(run(&root, message_event_job(), &cancelled).is_err());
		assert_eq!(fs::read(directory.join("data.json")).unwrap(), data);
		assert!(!directory.join("data.partial").exists());
	}

	#[test]
	fn local_theme_cover_survives_edit_without_another_copy() {
		let profile = Profile::new();
		let root = profile.0.join("extensions");
		let mut package = theme("local-cover");
		package.cover_image = include_bytes!("../../../extensions/previews/ocean.png").to_vec();
		let Event::Enabled(first) = run(
			&root,
			Job::SaveTheme {
				package: Box::new(package),
			},
			&gate(),
		)
		.unwrap() else {
			panic!("theme save did not install");
		};
		assert!(first.local_theme && first.cover_image.is_some());
		let Event::EditTheme {
			mut package,
			local_theme,
			cover,
			..
		} = run(
			&root,
			Job::EditTheme {
				id: "local-cover".into(),
				preview: false,
			},
			&gate(),
		)
		.unwrap()
		else {
			panic!("installed theme did not open");
		};
		assert!(local_theme && cover.is_some());
		package.manifest.name = "Updated cover".into();
		let Event::Enabled(updated) = run(&root, Job::SaveTheme { package }, &gate()).unwrap()
		else {
			panic!("theme edit did not save");
		};
		assert_eq!(updated.manifest.id, "local-cover");
		assert_eq!(updated.manifest.name, "Updated cover");
		assert!(updated.cover_image.is_some());
		assert_eq!(
			count_directories(&root.join("themes"), MAX_SCOPE_ENTRIES).unwrap(),
			1
		);

		let imported = source(&profile, &theme("imported"));
		enable(&root, imported, Vec::new(), None, &gate()).unwrap();
		assert!(
			run(
				&root,
				Job::SaveTheme {
					package: Box::new(theme("imported"))
				},
				&gate()
			)
			.is_err()
		);
	}

	#[test]
	fn catalog_cache_is_bounded_and_does_not_change_installed_themes() {
		let profile = Profile::new();
		let bytes = include_bytes!("../../../extensions/catalog.json");
		let catalog = cache_catalog(&profile.0, bytes, &gate()).unwrap();
		let entries = catalog.entries.len();
		assert!(entries > 0);
		atomic_write(
			&profile.0.join("catalog.json"),
			&serde_json::to_vec(&catalog).unwrap(),
			&gate(),
		)
		.unwrap();
		let installed = enable(
			&profile.0,
			source(&profile, &theme("local")),
			Vec::new(),
			None,
			&gate(),
		)
		.unwrap();
		let Event::Loaded {
			catalog,
			installed: reloaded,
			..
		} = run(&profile.0, Job::Load { account: None }, &gate()).unwrap()
		else {
			panic!("expected load")
		};
		assert_eq!(catalog.unwrap().entries.len(), entries);
		assert_eq!(reloaded[0].sha256, installed.sha256);
		assert!(reloaded[0].active_theme);
		cache_catalog(&profile.0, br#"{"api_version":1,"entries":[]}"#, &gate()).unwrap();
		let Event::Loaded {
			catalog, installed, ..
		} = run(&profile.0, Job::Load { account: None }, &gate()).unwrap()
		else {
			panic!("expected load")
		};
		assert!(catalog.unwrap().entries.is_empty());
		assert!(installed[0].active_theme);
		for invalid in [b"invalid".to_vec(), vec![b' '; MAX_CATALOG + 1]] {
			cache_catalog(&profile.0, bytes, &gate()).unwrap();
			assert!(cache_catalog(&profile.0, &invalid, &gate()).is_err());
			assert_eq!(fs::read(profile.0.join("catalog.json")).unwrap(), bytes);
			fs::write(profile.0.join("catalog.json"), &invalid).unwrap();
			let Event::Loaded {
				catalog, installed, ..
			} = run(&profile.0, Job::Load { account: None }, &gate()).unwrap()
			else {
				panic!("expected load")
			};
			assert!(catalog.is_none());
			assert!(installed[0].active_theme);
		}
	}

	#[test]
	fn reviewed_theme_updates_preserve_selection_and_reject_local_collisions() {
		let profile = Profile::new();
		let themes: Vec<_> = starters()
			.unwrap()
			.into_iter()
			.filter(|entry| entry.theme.is_some())
			.take(2)
			.collect();
		let first = enable(
			&profile.0,
			themes[0].source.clone(),
			Vec::new(),
			None,
			&gate(),
		)
		.unwrap();
		let second = enable(
			&profile.0,
			themes[1].source.clone(),
			Vec::new(),
			None,
			&gate(),
		)
		.unwrap();
		let updated = enable(
			&profile.0,
			themes[0].source.clone(),
			Vec::new(),
			None,
			&gate(),
		)
		.unwrap();
		assert!(!updated.active_theme);
		assert_eq!(
			load(&profile.0, None, &gate())
				.unwrap()
				.iter()
				.find(|entry| entry.active_theme)
				.unwrap()
				.manifest
				.id,
			second.manifest.id
		);
		run(&profile.0, Job::SelectTheme { id: None }, &gate()).unwrap();
		enable(
			&profile.0,
			themes[0].source.clone(),
			Vec::new(),
			None,
			&gate(),
		)
		.unwrap();
		assert!(
			load(&profile.0, None, &gate())
				.unwrap()
				.iter()
				.all(|entry| !entry.active_theme)
		);
		let local = source(&profile, &theme(&first.manifest.id));
		enable(&profile.0, local, Vec::new(), None, &gate()).unwrap();
		assert!(
			enable(
				&profile.0,
				themes[0].source.clone(),
				Vec::new(),
				None,
				&gate()
			)
			.is_err()
		);
	}

	#[test]
	fn theme_install_select_disable_restart_and_checksum() {
		let profile = Profile::new();
		let root = profile.0.join("extensions");
		let first = source(&profile, &theme("first"));
		let enabled = enable(&root, first.clone(), Vec::new(), None, &gate()).unwrap();
		let original = fs::read(profile.0.join("first.json")).unwrap();
		assert_eq!(enabled.sha256, digest(&original));
		assert_eq!(enabled.download_bytes, original.len() as u64);
		let reloaded = load(&root, None, &gate()).unwrap();
		assert_eq!(reloaded[0].sha256, enabled.sha256);
		assert_eq!(reloaded[0].download_bytes, enabled.download_bytes);
		assert_eq!(load(&root, None, &gate()).unwrap()[0].manifest.id, "first");
		let second = source(&profile, &theme("second"));
		enable(&root, second, Vec::new(), None, &gate()).unwrap();
		assert!(root.join("themes/first").exists());
		let installed = load(&root, None, &gate()).unwrap();
		assert_eq!(installed.len(), 2);
		assert_eq!(
			installed
				.iter()
				.find(|entry| entry.active_theme)
				.unwrap()
				.manifest
				.id,
			"second"
		);
		run(
			&root,
			Job::SelectTheme {
				id: Some("first".into()),
			},
			&gate(),
		)
		.unwrap();
		assert_eq!(
			load(&root, None, &gate())
				.unwrap()
				.iter()
				.find(|entry| entry.active_theme)
				.unwrap()
				.manifest
				.id,
			"first"
		);
		run(&root, Job::SelectTheme { id: None }, &gate()).unwrap();
		assert!(
			load(&root, None, &gate())
				.unwrap()
				.iter()
				.all(|entry| !entry.active_theme)
		);
		disable(&root.join("themes"), "second", &gate()).unwrap();
		assert_eq!(load(&root, None, &gate()).unwrap().len(), 1);
		assert!(!root.join("themes/second").exists());
		assert!(!root.join("themes/active.json").exists());
		if let InstallSource::Local { path, .. } = &first {
			fs::write(path, b"{}").unwrap();
		}
		assert!(enable(&root, first, Vec::new(), None, &gate()).is_err());
		assert!(
			profile.0.join("first.json").exists(),
			"The user's imported original survives disable"
		);
	}

	#[test]
	fn cleanup_retries_tombstones_and_accounts_remain_isolated() {
		let profile = Profile::new();
		let root = profile.0.join("extensions");
		let first = scope(&root, ExtensionKind::Plugin, Some("account-one")).unwrap();
		let second = scope(&root, ExtensionKind::Plugin, Some("account-two")).unwrap();
		fs::create_dir_all(first.join("plugin")).unwrap();
		fs::create_dir_all(second.join("plugin")).unwrap();
		fs::write(first.join("plugin/data.json"), b"private-one").unwrap();
		fs::write(second.join("plugin/data.json"), b"private-two").unwrap();
		fs::write(first.with_extension("disabled"), b"").unwrap();
		cleanup(&root.join("accounts"), MAX_ACCOUNTS * 4 + 1, &gate()).unwrap();
		assert!(!first.exists());
		assert_eq!(
			fs::read(second.join("plugin/data.json")).unwrap(),
			b"private-two"
		);
		fs::write(second.join("plugin.disabled"), b"").unwrap();
		fs::write(second.join("orphan.partial"), b"unfinished").unwrap();
		cleanup(&second, MAX_SCOPE_ENTRIES, &gate()).unwrap();
		assert!(!second.join("plugin").exists());
		assert!(!second.join("orphan.partial").exists());
		assert!(scope(&root, ExtensionKind::Plugin, None).is_err());
		assert!(disable(&second, "../outside", &gate()).is_err());
	}

	#[test]
	fn invalid_package_remains_disableable_and_cancel_preserves_cleanup() {
		let profile = Profile::new();
		let root = profile.0.join("extensions");
		let directory = scope(&root, ExtensionKind::Plugin, Some("account")).unwrap();
		fs::create_dir_all(directory.join("broken")).unwrap();
		fs::write(directory.join("broken/package.json"), b"invalid").unwrap();
		let loaded = load(&root, Some("account"), &gate()).unwrap();
		assert_eq!(loaded.len(), 1);
		assert!(loaded[0].error.is_some());
		disable(&directory, "broken", &gate()).unwrap();
		let mut host = ExtensionHost::new(root);
		host.queue.push_back((0, Job::RefreshCatalog));
		host.queue.push_back((
			1,
			Job::Logout {
				account: "account".into(),
			},
		));
		host.cancel();
		assert_eq!(host.queue.len(), 1);
		assert!(matches!(host.queue.front(), Some((1, Job::Logout { .. }))));
		let cancelled = gate();
		cancelled.generation.fetch_add(1, Ordering::Release);
		assert!(atomic_write(&profile.0.join("cancelled.json"), b"no", &cancelled).is_err());
		assert!(!profile.0.join("cancelled.json").exists());
	}

	#[test]
	fn shop_preview_checks_hash_size_format_and_decode_bounds() {
		fn encoded(width: u32, height: u32, format: image::ImageFormat) -> Vec<u8> {
			let mut output = Cursor::new(Vec::new());
			image::DynamicImage::new_rgb8(width, height)
				.write_to(&mut output, format)
				.unwrap();
			output.into_inner()
		}
		fn metadata(bytes: &[u8]) -> Preview {
			Preview {
				url: "https://example.org/preview.png".into(),
				sha256: digest(bytes),
				download_bytes: bytes.len() as u64,
			}
		}
		for format in [image::ImageFormat::Png, image::ImageFormat::Jpeg] {
			let bytes = encoded(1280, 720, format);
			let mut preview = metadata(&bytes);
			assert_eq!(
				decode_preview(&bytes, &preview).unwrap().resolution(),
				[640, 360]
			);
			preview.sha256 = "0".repeat(64);
			assert!(decode_preview(&bytes, &preview).is_none());
			preview = metadata(&bytes);
			preview.download_bytes += 1;
			assert!(decode_preview(&bytes, &preview).is_none());
		}
		for (width, height) in [(4097, 1), (2049, 2048)] {
			let bytes = encoded(width, height, image::ImageFormat::Png);
			assert!(decode_preview(&bytes, &metadata(&bytes)).is_none());
		}
		let gif = encoded(1, 1, image::ImageFormat::Gif);
		assert!(decode_preview(&gif, &metadata(&gif)).is_none());
		let too_large = vec![0; extensions::MAX_PREVIEW_BYTES + 1];
		assert!(decode_preview(&too_large, &metadata(&too_large)).is_none());
		let cancelled = gate();
		cancelled.generation.fetch_add(1, Ordering::Release);
		assert!(load_preview(&metadata(b"bad"), &cancelled).is_none());
	}

	#[test]
	fn byte_limits_and_private_download_destinations_fail_closed() {
		let profile = Profile::new();
		let file = profile.0.join("large.json");
		fs::write(&file, b"12345").unwrap();
		assert!(read_bounded(&file, 4).is_err());
		for ip in [
			"127.0.0.1",
			"10.0.0.1",
			"192.168.0.1",
			"169.254.169.254",
			"100.64.0.1",
			"0.0.0.0",
			"::1",
			"fc00::1",
			"fe80::1",
			"::ffff:127.0.0.1",
			"2001:db8::1",
			"2002:7f00:1::1",
			"3fff::1",
			"192.88.99.1",
		] {
			assert!(!public_ip(ip.parse().unwrap()), "{ip}");
		}
		for ip in ["1.1.1.1", "2606:4700:4700::1111"] {
			assert!(public_ip(ip.parse().unwrap()), "{ip}");
		}
		let cancelled = gate();
		cancelled.generation.fetch_add(1, Ordering::Release);
		assert!(
			download(
				"https://github.com/example",
				100,
				&cancelled,
				Duration::from_secs(60)
			)
			.is_err()
		);
	}
}
