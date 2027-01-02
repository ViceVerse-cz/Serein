//! Maps the bounded extension worker to native UI requests; no plugin runs here.
use crate::extensions::{Event, ExtensionHost, InstallSource, InstalledExtension, Job, Starter};
use client_core::State;
use eframe::egui;
use extensions::{
	ActionResult, AppEventKind, Capability, CatalogEntry, ExtensionKind, Invocation, Manifest,
	MessageEvent, Surface,
};
use std::{
	collections::{BTreeMap, BTreeSet, VecDeque},
	path::PathBuf,
	sync::{Arc, mpsc},
	time::{Duration, Instant},
};
use ui::{ExtensionContext, ExtensionEntry, ExtensionRequest, RunKey};

struct Pending {
	catalog: bool,
	theme_save: bool,
	generation: u64,
	cleanup: bool,
	reconcile: bool,
	preview: Option<(String, String)>,
	invocation: Option<(String, Invocation, ExtensionContext)>,
	tick: Option<String>,
}
impl Pending {
	fn reactive(&self) -> bool {
		self.invocation.as_ref().is_some_and(|(_, input, _)| {
			input.message_event.is_some() || input.app_event.is_some() || input.hook.is_some()
		})
	}
}

struct TickSchedule {
	enabled_at: Instant,
	next_due: Instant,
	paused: bool,
}

struct Transition {
	from: extensions::Theme,
	to: extensions::Theme,
	start: Instant,
	duration: Duration,
}

const TRANSITION_REPAINT_MS: u64 = 33;

fn blend_theme(from: &extensions::Theme, to: &extensions::Theme, t: f64) -> extensions::Theme {
	extensions::Theme {
		light: blend_palette(&from.light, &to.light, t),
		dark: blend_palette(&from.dark, &to.dark, t),
		style: to.style,
	}
}

fn blend_palette(
	from: &extensions::ThemePalette,
	to: &extensions::ThemePalette,
	t: f64,
) -> extensions::ThemePalette {
	let mut colors = to.colors.clone();
	for (key, to_value) in &to.colors {
		if let Some(from_value) = from.colors.get(key)
			&& let Some(blended) = lerp_hex(from_value, to_value, t)
		{
			colors.insert(key.clone(), blended);
		}
	}
	let backdrop = match (&from.backdrop, &to.backdrop) {
		(Some(from_stops), Some(to_stops)) => Some([
			lerp_hex(&from_stops[0], &to_stops[0], t).unwrap_or_else(|| to_stops[0].clone()),
			lerp_hex(&from_stops[1], &to_stops[1], t).unwrap_or_else(|| to_stops[1].clone()),
		]),
		_ => to.backdrop.clone(),
	};
	extensions::ThemePalette {
		background: to.background,
		colors,
		backdrop,
	}
}

fn lerp_hex(from: &str, to: &str, t: f64) -> Option<String> {
	let from = parse_rgb_hex(from)?;
	let to = parse_rgb_hex(to)?;
	let channel = |a: u8, b: u8| {
		(f64::from(a) + (f64::from(b) - f64::from(a)) * t)
			.round()
			.clamp(0.0, 255.0) as u8
	};
	Some(format!(
		"#{:02x}{:02x}{:02x}",
		channel(from[0], to[0]),
		channel(from[1], to[1]),
		channel(from[2], to[2]),
	))
}

fn parse_rgb_hex(text: &str) -> Option<[u8; 3]> {
	let text = text.strip_prefix('#')?;
	if text.len() != 6 || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
		return None;
	}
	let byte = |i: usize| u8::from_str_radix(&text[i..i + 2], 16).ok();
	Some([byte(0)?, byte(2)?, byte(4)?])
}

const MAX_MESSAGE_EVENTS: usize = 32;
/// Deleted messages remembered by ID, so a stale search result cannot send their text.
const MAX_RECENT_DELETIONS: usize = 1024;
const MAX_MESSAGE_EVENT_BYTES: usize = 64 * 1024;
const MESSAGE_EVENT_INTERVAL: Duration = Duration::from_millis(100);
const DRAFT_STATUS_DELAY: Duration = Duration::from_millis(250);

/// `interface` is the plugin's last restated interface; with the invocation it picks the
/// channel directory's focus server.
fn attach_app_data(
	invocation: &mut Invocation,
	state: &State,
	messaging: &ui::MessagingUi,
	manifest: &Manifest,
	interface: Option<&extensions::InterfaceUi>,
) {
	let focus = crate::extension_app::focus_guild(state, invocation, interface);
	invocation.app = crate::extension_app::snapshot(state, messaging, manifest, focus);
	invocation.queries = crate::extension_app::query_snapshot(state, manifest);
	invocation.messaging_settings =
		crate::extension_app::messaging_settings_snapshot(state, manifest);
	invocation.guild_folders = crate::extension_app::guild_folders_snapshot(state, manifest);
	crate::extensions::trim_extended_input(invocation, extensions::MAX_IO_BYTES - 8 * 1024);
}

enum ReactiveEvent {
	Message(MessageEvent),
	App(AppEventKind),
	ActionResult(ActionResult),
	Draft,
}
impl ReactiveEvent {
	fn available(&self, state: &State) -> bool {
		match self {
			Self::Message(_) => crate::extension_events::available(state),
			Self::App(_) | Self::ActionResult(_) => crate::extension_app::available(state),
			Self::Draft => state
				.selected
				.is_some_and(|channel| state.can_send(channel)),
		}
	}
}
struct QueuedEvent {
	id: String,
	action: String,
	context: ExtensionContext,
	event: ReactiveEvent,
}
impl QueuedEvent {
	fn is_shown(&self) -> bool {
		let ReactiveEvent::Message(event) = &self.event else {
			return false;
		};
		event.kind == extensions::MessageEventKind::Shown
	}
	fn bytes(&self) -> usize {
		std::mem::size_of::<Self>()
			+ self.id.len()
			+ self.action.len()
			+ self.context.draft.as_ref().map_or(0, String::len)
			+ match &self.event {
				ReactiveEvent::App(_) | ReactiveEvent::Draft => 0,
				ReactiveEvent::ActionResult(result) => result.request_id.len(),
				ReactiveEvent::Message(event) => {
					event.channel_id.len()
						+ event.message_id.len()
						+ event.author_id.as_ref().map_or(0, String::len)
						+ event.content.as_ref().map_or(0, String::len)
				}
			}
	}
}
type PickedBackground = (Vec<u8>, Arc<egui::ColorImage>);

enum ThemePickerResult {
	Image(Result<Option<PickedBackground>, String>),
	Cover(Result<Option<PickedBackground>, String>),
	Export(Option<PathBuf>, Box<extensions::Package>),
}
#[derive(Default)]
pub struct Bridge {
	rich_presence_changed: bool,
	host: Option<ExtensionHost>,
	scope: Option<(u64, Option<String>)>,
	pending: BTreeMap<u64, Pending>,
	installed: Vec<InstalledExtension>,
	catalog_page: Option<ExtensionKind>,
	catalog_refresh_pending: bool,
	starters: BTreeMap<String, Starter>,
	disabled: BTreeSet<String>,
	catalog: BTreeMap<String, CatalogEntry>,
	imported: Option<InstallSource>,
	picker: Option<mpsc::Receiver<Option<PathBuf>>>,
	theme_picker: Option<mpsc::Receiver<ThemePickerResult>>,
	theme_preview: Option<(Box<extensions::Theme>, Option<Arc<egui::ColorImage>>)>,
	message_events: VecDeque<QueuedEvent>,
	message_event_at: Option<Instant>,
	message_events_dropped: bool,
	shown_channel: Option<model::Id>,
	shown_seen: BTreeMap<String, BTreeMap<model::Id, u64>>,
	draft_status_input: Option<ExtensionContext>,
	draft_status_due: Option<Instant>,
	draft_status_completed: BTreeSet<String>,
	app_key: Option<crate::extension_app::ChangeKey>,
	extended_key: Option<u64>,
	app_context_changed: bool,
	data_changes: crate::extension_data_events::Changes,
	data_key: Option<crate::extension_data_events::DataKey>,
	connection_observed: bool,
	connection_interrupted: bool,
	ticks: BTreeMap<String, TickSchedule>,
	transitions: BTreeMap<String, Transition>,
	start_screen: crate::extension_start_screen::DeviceStartScreen,
	/// Whether `installed` holds the current account scope's plugins yet.
	start_screen_loaded: bool,
	/// The interface last handed to the UI, so an unchanged tree is not re-published
	/// (deep-copied) every frame.
	published_interface: Option<ui::PluginInterface>,
	/// Web requests of `network` plugins. Each keeps the input to re-run its action with, the
	/// context, and the settings page load that started it, if any.
	fetches: crate::plugin_fetch::Fetcher<(Invocation, ExtensionContext, Option<u64>)>,
	/// Pending jobs that were running when access changed: their output may not start requests.
	access_stale: std::collections::BTreeSet<u64>,
	/// Pending runs the user has started again since; only the newest one may send or answer.
	superseded: std::collections::BTreeSet<u64>,
	/// Chosen messages, as (channel, message) IDs, that outstanding work still runs on: running
	/// requests per message. Search can choose a message outside the open conversation, whose
	/// timeline never records its deletion, so the bridge watches deletions of these itself.
	fetch_refs: BTreeMap<(String, String), usize>,
	/// Watched chosen messages that were deleted. Kept until no work refers to them, never
	/// evicted while it does.
	deleted_messages: std::collections::BTreeSet<(String, String)>,
	/// The latest deleted messages, as (channel, message), oldest first: search and pins still list
	/// one deleted before the click, and its text must not leave the device.
	recent_deletions: VecDeque<(model::Id, model::Id)>,
	/// Pending jobs a plugin settings page started, with the page load they answer.
	settings_jobs: BTreeMap<u64, u64>,
}
impl Bridge {
	fn tick_pending(&self, generation: u64, id: &str) -> bool {
		self.pending
			.values()
			.any(|pending| pending.generation == generation && pending.tick.as_deref() == Some(id))
	}
	pub fn take_rich_presence_change(&mut self) -> bool {
		std::mem::take(&mut self.rich_presence_changed)
	}

	/// Deterministic precedence for the bounded installed set. Disabled/failed plugins never publish.
	pub fn rich_presence(&self) -> Option<&extensions::CustomRichPresence> {
		self.installed
			.iter()
			.filter(|entry| entry.error.is_none() && !self.disabled.contains(&entry.manifest.id))
			.filter(|entry| {
				entry
					.manifest
					.capabilities
					.contains(&Capability::RichPresence)
			})
			.filter(|entry| entry.rich_presence.is_some())
			.min_by_key(|entry| &entry.manifest.id)
			.and_then(|entry| entry.rich_presence.as_deref())
	}

	/// Interface tweaks requested by enabled, working plugins that declare the capability.
	pub fn interface_tweaks(&self) -> BTreeSet<extensions::InterfaceTweak> {
		self.installed
			.iter()
			.filter(|entry| entry.error.is_none() && !self.disabled.contains(&entry.manifest.id))
			.filter(|entry| {
				entry
					.manifest
					.capabilities
					.contains(&Capability::InterfaceTweaks)
			})
			.flat_map(|entry| entry.interface_tweaks.iter().copied())
			.collect()
	}

	/// The interface the enabled granted plugin with the lowest id last returned, with its
	/// owning plugin id. Disabled, failed and ungranted plugins never publish.
	pub fn plugin_interface(&self) -> Option<ui::PluginInterface> {
		self.installed
			.iter()
			.filter(|entry| entry.error.is_none() && !self.disabled.contains(&entry.manifest.id))
			.filter(|entry| {
				entry
					.manifest
					.capabilities
					.contains(&Capability::InterfaceUi)
			})
			.filter_map(|entry| entry.interface_ui.as_ref().map(|tree| (entry, tree)))
			.min_by_key(|(entry, _)| &entry.manifest.id)
			.map(|(entry, tree)| ui::PluginInterface {
				plugin: entry.manifest.id.clone(),
				tree: tree.clone(),
			})
	}

	/// The start screen the enabled granted plugin with the lowest id last set, kept on this
	/// device so it shows before any account loads, with its frames decoded for playback.
	pub fn start_screen(&self) -> Option<Arc<ui::DecodedStartScreen>> {
		self.start_screen.current()
	}
	/// Reconciles the device start screen with the account's working, granted plugins once
	/// their installed list has loaded.
	fn refresh_start_screen(&mut self) {
		let Some((_, Some(account))) = &self.scope else {
			return;
		};
		if !self.start_screen_loaded {
			return;
		}
		let plugins = self
			.installed
			.iter()
			.filter(|entry| entry.error.is_none() && !self.disabled.contains(&entry.manifest.id))
			.filter(|entry| {
				entry
					.manifest
					.capabilities
					.contains(&Capability::StartScreen)
			})
			.map(|entry| (entry.manifest.id.as_str(), &entry.start_screen));
		self.start_screen.reconcile(account, plugins);
	}

	pub fn data_changed(&mut self, mut changes: crate::extension_data_events::Changes) {
		if let Some(connected) = changes.connection() {
			self.observe_connection(connected, &mut changes);
		}
		self.data_changes.merge(changes);
	}
	fn observe_connection(
		&mut self,
		connected: bool,
		changes: &mut crate::extension_data_events::Changes,
	) {
		if connected {
			if self.connection_interrupted {
				changes.recovered();
			}
			self.connection_observed = true;
			self.connection_interrupted = false;
		} else if self.connection_observed {
			self.connection_interrupted = true;
		}
	}
	/// Notes deleted messages in any channel, so work on one of them is dropped.
	pub fn messages_deleted(
		&mut self,
		messaging: &mut ui::MessagingUi,
		channel: model::Id,
		ids: &[model::Id],
	) {
		self.forget_unwatched_deletions(messaging);
		self.recent_deletions
			.extend(ids.iter().map(|id| (channel, *id)));
		let excess = self
			.recent_deletions
			.len()
			.saturating_sub(MAX_RECENT_DELETIONS);
		self.recent_deletions.drain(..excess);
		let channel = channel.to_string();
		for id in ids {
			let key = (channel.clone(), id.to_string());
			// A finished answer on the message may still wait for other windows to close.
			let dropped = messaging
				.extensions
				.drop_held(|_, _, input| chosen_key(input).is_some_and(|chosen| chosen == key));
			if note_lost(messaging, &dropped) {
				messaging.extensions.notify(
					ui::design::Level::Warning,
					ui::i18n::translate("extensions-ui-chosen-message-deleted"),
				);
			}
			if self.watches(messaging, &key) {
				self.deleted_messages.insert(key);
			}
		}
	}
	/// Whether a click not yet handled, a pending run or a running request works on chosen
	/// message `key`.
	fn watches(&self, messaging: &ui::MessagingUi, key: &(String, String)) -> bool {
		self.fetch_refs.contains_key(key)
			|| messaging.extensions.requests.iter().any(|request| {
				matches!(request, ExtensionRequest::Invoke { invocation, .. }
					if chosen_key(invocation).is_some_and(|chosen| &chosen == key))
			})
			|| self.pending.values().any(|pending| {
				pending
					.invocation
					.as_ref()
					.and_then(|(_, input, _)| chosen_key(input))
					.is_some_and(|chosen| &chosen == key)
			})
	}
	/// Forgets every watched and deleted message, as when the account changes.
	fn forget_messages(&mut self) {
		self.fetch_refs.clear();
		self.deleted_messages.clear();
		self.recent_deletions.clear();
	}
	/// Drops deletion records nothing refers to any more.
	fn forget_unwatched_deletions(&mut self, messaging: &ui::MessagingUi) {
		if self.fetches.is_idle() {
			// Cancelled requests never report back, so an idle fetcher owes nothing.
			self.fetch_refs.clear();
		}
		let deleted = std::mem::take(&mut self.deleted_messages);
		self.deleted_messages = deleted
			.into_iter()
			.filter(|key| self.watches(messaging, key))
			.collect();
	}
	/// Whether the message `input` ran on was deleted, in any channel, while work on it was
	/// outstanding or recently before.
	fn chosen_message_deleted(&self, input: &Invocation) -> bool {
		chosen_key(input).is_some_and(|key| {
			let recent = |(channel, id): &(model::Id, model::Id)| {
				key.0.parse() == Ok(channel.0) && key.1.parse() == Ok(id.0)
			};
			self.deleted_messages.contains(&key) || self.recent_deletions.iter().any(recent)
		})
	}
	/// Counts `count` more running requests on the chosen message of `input`.
	fn watch_requests(&mut self, input: &Invocation, count: usize) {
		if let Some(key) = chosen_key(input)
			&& count > 0
		{
			*self.fetch_refs.entry(key).or_default() += count;
		}
	}
	/// One request on the chosen message of `input` has reported back.
	fn request_reported(&mut self, input: &Invocation) {
		if let Some(key) = chosen_key(input)
			&& let Some(count) = self.fetch_refs.get_mut(&key)
		{
			*count -= 1;
			if *count == 0 {
				self.fetch_refs.remove(&key);
			}
		}
	}
	/// Lets run `token` of plugin `id` replace earlier runs of the same thing: their requests
	/// stop, answers still waiting for a window go, and runs still working are marked.
	fn supersede(&mut self, messaging: &mut ui::MessagingUi, id: &str, run: &RunKey, token: u64) {
		self.fetches
			.cancel_where(|plugin, earlier| plugin == id && earlier == run);
		messaging
			.extensions
			.drop_held(|plugin, earlier, _| plugin == id && earlier == run);
		messaging.extensions.forget_lost(id, run);
		let pending = &self.pending;
		self.superseded.retain(|token| pending.contains_key(token));
		let earlier = pending.iter().filter(|(earlier, pending)| {
			**earlier != token
				&& pending
					.invocation
					.as_ref()
					.is_some_and(|(plugin, input, _)| {
						plugin == id
							&& user_run(input)
							&& RunKey::new(input, self.settings_jobs.get(earlier).copied()) == *run
					})
		});
		self.superseded.extend(earlier.map(|(token, _)| *token));
	}
	/// Whether the chosen message of `input` is gone.
	fn chosen_message_gone(&self, state: &State, input: &Invocation) -> bool {
		input.selected_message_ref.is_some()
			&& (self.chosen_message_deleted(input) || !chosen_message_current(state, input))
	}
	/// Whether a finished run that asks for requests (`fetching`) or answers one is out of date,
	/// so nothing of it may be sent or shown. Says why unless a newer run answers instead.
	fn discards_finished(
		&mut self,
		state: &State,
		messaging: &mut ui::MessagingUi,
		(id, input, from_settings): (&str, &Invocation, Option<u64>),
		fetching: bool,
		superseded: bool,
		access_stale: bool,
	) -> bool {
		let responding = input.fetch_result.is_some();
		if !fetching && !responding {
			return false;
		}
		if superseded {
			return true;
		}
		// Requests of a run whose message is gone are refused where they would start.
		let deleted = responding && self.chosen_message_gone(state, input);
		if access_stale || deleted {
			self.report_discarded(messaging, id, input, from_settings, deleted);
		}
		access_stale || deleted
	}
	/// Says that an answer of the run of `input` was discarded; see [`Self::report_lost`].
	fn report_discarded(
		&mut self,
		messaging: &mut ui::MessagingUi,
		id: &str,
		input: &Invocation,
		from_settings: Option<u64>,
		deleted: bool,
	) {
		let message = if deleted {
			"extensions-ui-chosen-message-deleted"
		} else {
			"extensions-ui-result-discarded-access"
		};
		let run = RunKey::new(input, from_settings);
		self.report_lost(messaging, id, run, ui::i18n::translate(message));
	}
	/// Says that a run lost an answer: in the window or page waiting for it, or in a notice, and
	/// only once for all of the run's answers. A settings page the user left is not mentioned.
	fn report_lost(
		&mut self,
		messaging: &mut ui::MessagingUi,
		id: &str,
		run: RunKey,
		message: String,
	) {
		let left_page = run.load.is_some() && messaging.extensions.settings_load(id) != run.load;
		let last = !self.fetches.owes(id, &run);
		if !left_page && messaging.extensions.note_lost(id, &run) {
			if messaging.extensions.awaits_result(id, &run) {
				messaging.extensions.report_error(message);
			} else {
				messaging
					.extensions
					.notify(ui::design::Level::Warning, message);
			}
		}
		if last {
			messaging.extensions.settle_click(id, &run);
			messaging.extensions.forget_lost(id, &run);
		}
	}
	/// Forgets the pending jobs a cancelled plugin host never finishes, except clean-up, and
	/// returns the user's runs among them. A window no longer waits for a click among those.
	fn drop_pending(&mut self, messaging: &mut ui::MessagingUi) -> Vec<(String, RunKey)> {
		let runs: Vec<_> = self
			.pending
			.iter()
			.filter(|(_, pending)| !pending.cleanup)
			.filter_map(|(token, pending)| {
				let (id, input, _) = pending.invocation.as_ref()?;
				let load = self.settings_jobs.get(token).copied();
				user_run(input).then(|| (id.clone(), RunKey::new(input, load)))
			})
			.collect();
		self.pending.retain(|_, pending| pending.cleanup);
		for (id, run) in &runs {
			if !self.fetches.owes(id, run) {
				messaging.extensions.settle_click(id, run);
			}
		}
		runs
	}
	/// Permission changes retire copied app data and proposals before any further delivery.
	pub fn access_changed(&mut self, messaging: &mut ui::MessagingUi) {
		self.app_context_changed = true;
		// Only requests whose input was copied under the old access are lost; delivery checks
		// the conversation and draft of the others again.
		let owed = self.fetches.cancel_access_bound();
		let pending = &self.pending;
		self.access_stale
			.retain(|token| pending.contains_key(token));
		self.access_stale.extend(
			self.pending
				.iter()
				.filter(|(_, pending)| {
					pending
						.invocation
						.as_ref()
						.is_some_and(|(_, input, _)| access_bound(input))
				})
				.map(|(token, _)| *token),
		);
		let installed = &self.installed;
		let held = messaging.extensions.drop_held(|id, _, input| {
			access_bound(input)
				|| installed.iter().any(|entry| {
					entry.manifest.id == id
						&& crate::extension_app::uses_app(&entry.manifest.capabilities)
				})
		});
		// Runs whose loss the user was already told about do not say so again.
		let mut lost = false;
		let mut waiting = false;
		for (id, run) in &owed {
			let left_page =
				run.load.is_some() && messaging.extensions.settings_load(id) != run.load;
			if !left_page && messaging.extensions.note_lost(id, run) {
				lost = true;
				waiting |= messaging.extensions.awaits_result(id, run);
			}
		}
		lost |= note_lost(messaging, &held);
		// A click not yet handled holds a message copied under the old access; a `network` plugin
		// could still send its text.
		let mut clicks = Vec::new();
		messaging.extensions.requests.retain(|request| {
			let ExtensionRequest::Invoke { id, invocation, .. } = request else {
				return true;
			};
			// Context-menu actions never send requests, so their clicks stay.
			let drop = access_bound(invocation)
				&& invocation.menu_target.is_none()
				&& installed.iter().any(|entry| {
					entry.manifest.id == *id
						&& entry.manifest.capabilities.contains(&Capability::Network)
				});
			if drop {
				clicks.push((id.clone(), RunKey::new(invocation, None)));
			}
			!drop
		});
		lost |= note_lost(messaging, &clicks);
		self.message_events.clear();
		// Cancelled below without an outcome, so a run something waits for, or that prepares a
		// web response's answer, is reported here.
		let mut cut_off = Vec::new();
		for (token, pending) in &self.pending {
			let Some((id, input, _)) = &pending.invocation else {
				continue;
			};
			if pending.cleanup || self.superseded.contains(token) || !user_run(input) {
				continue;
			}
			let load = self.settings_jobs.get(token).copied();
			let left_page = load.is_some() && messaging.extensions.settings_load(id) != load;
			let run = RunKey::new(input, load);
			let waits = messaging.extensions.awaits_result(id, &run)
				|| messaging.extensions.clicked(id, &run);
			if waits || input.fetch_result.is_some() && !left_page {
				cut_off.push((id.clone(), run, waits));
			}
		}
		let cancelling = self.pending.values().any(|pending| {
			pending
				.invocation
				.as_ref()
				.is_some_and(|(_, input, _)| input.app.is_some() || input.app_event.is_some())
		});
		if cancelling {
			if let Some(host) = &mut self.host {
				host.cancel();
			}
			self.drop_pending(messaging);
			for (id, run, waits) in cut_off {
				if messaging.extensions.note_lost(&id, &run) {
					lost = true;
					waiting |= waits;
				}
			}
		}
		if lost {
			report_access_loss(messaging, waiting);
		}
		for entry in &self.installed {
			if crate::extension_app::uses_app(&entry.manifest.capabilities) {
				self.shown_seen.remove(&entry.manifest.id);
				messaging.extensions.remove_runtime(&entry.manifest.id);
				// The removed status must be requested again under the new access.
				self.draft_status_completed.remove(&entry.manifest.id);
			}
		}
	}
	fn scope_current(&self, state: &State) -> bool {
		self.scope.as_ref().is_some_and(|(generation, account)| {
			*generation == state.generation
				&& state.user.as_ref().is_some_and(|user| {
					account.as_deref().and_then(|id| id.parse::<u64>().ok()) == Some(user.id.0)
				})
		})
	}
	fn app_events(&mut self, state: &State, messaging: &ui::MessagingUi) {
		if self.scope_current(state) && crate::extension_app::available(state) {
			let mut changes = Default::default();
			self.observe_connection(state.gateway_connected, &mut changes);
			self.data_changes.merge(changes);
		}
		if !self.scope_current(state)
			|| !crate::extension_app::available(state)
			|| !self.installed.iter().any(|entry| {
				entry.error.is_none()
					&& !self.disabled.contains(&entry.manifest.id)
					&& entry.manifest.capabilities.contains(&Capability::AppEvents)
			}) {
			self.app_key = None;
			self.extended_key = None;
			self.data_changes = Default::default();
			self.data_key = None;
			return;
		}
		let data_key = crate::extension_data_events::DataKey::capture(state);
		if let Some(old) = &self.data_key {
			self.data_changes.merge(data_key.changed(old));
		}
		self.data_key = Some(data_key);
		let changes = std::mem::take(&mut self.data_changes);
		let key = crate::extension_app::ChangeKey::capture(state, messaging);
		let invalidated = std::mem::take(&mut self.app_context_changed);
		let extended = self.installed.iter().any(|entry| {
			entry.error.is_none()
				&& !self.disabled.contains(&entry.manifest.id)
				&& entry.manifest.capabilities.iter().any(|capability| {
					matches!(
						capability,
						Capability::DataQueries
							| Capability::MessagingSettings
							| Capability::GuildFolders
					)
				})
		});
		let next_extended_key = extended.then(|| crate::extension_app::extended_change_key(state));
		let extended_changed = next_extended_key.is_some()
			&& self.extended_key.is_some()
			&& next_extended_key != self.extended_key;
		self.extended_key = next_extended_key;
		let event = self
			.app_key
			.as_ref()
			.map_or(Some(AppEventKind::Ready), |old| {
				key.changed(old)
					.or_else(|| (invalidated || extended_changed).then_some(AppEventKind::Context))
			});
		self.app_key = Some(key);
		for entry in &self.installed {
			if entry.error.is_some()
				|| self.disabled.contains(&entry.manifest.id)
				|| !entry.manifest.capabilities.contains(&Capability::AppEvents)
			{
				continue;
			}
			let Some(action) = entry
				.manifest
				.actions
				.iter()
				.find(|a| a.surface == Surface::AppEvent)
			else {
				continue;
			};
			let detailed = entry
				.manifest
				.capabilities
				.contains(&Capability::DataEvents);
			let mut kinds = [None; 16];
			kinds[0] = event;
			for (index, kind) in changes.kinds(&entry.manifest.capabilities).enumerate() {
				if detailed {
					kinds[index + 1] = Some(kind);
				} else {
					kinds[0] = kinds[0].or(Some(AppEventKind::Context));
					break;
				}
			}
			for kind in kinds.into_iter().flatten() {
				// Coalesce invalidation hints, never copied data. Old observers retain one latest event.
				self.message_events.retain(|event| {
					event.id != entry.manifest.id
						|| !matches!(event.event, ReactiveEvent::App(old) if !detailed || old == kind)
				});
				let queued = QueuedEvent {
					id: entry.manifest.id.clone(),
					action: action.id.clone(),
					context: ExtensionContext::capture(state, false),
					event: ReactiveEvent::App(kind),
				};
				if self.message_events.len() >= MAX_MESSAGE_EVENTS
					|| self
						.message_events
						.iter()
						.map(QueuedEvent::bytes)
						.sum::<usize>()
						+ queued.bytes()
						> MAX_MESSAGE_EVENT_BYTES
				{
					self.message_events_dropped = true;
				} else {
					self.message_events.push_back(queued);
				}
			}
		}
	}
	fn subscribes(&self, entry: &InstalledExtension) -> bool {
		entry.error.is_none()
			&& !self.disabled.contains(&entry.manifest.id)
			&& entry
				.manifest
				.capabilities
				.contains(&Capability::MessageEvents)
			&& entry
				.manifest
				.actions
				.iter()
				.any(|action| action.surface == Surface::MessageEvent)
	}
	pub fn has_message_events(&self, state: &State) -> bool {
		self.installed.iter().any(|entry| self.subscribes(entry))
			&& crate::extension_events::available(state)
			&& self.scope_current(state)
	}
	pub fn message_event(&mut self, state: &State, event: MessageEvent) {
		if !self.has_message_events(state) || event.validate().is_err() {
			return;
		}
		let shown = shown_signature(&event);
		for entry in &self.installed {
			if !self.subscribes(entry) {
				continue;
			}
			if let Some((message, signature)) = shown
				&& (!entry
					.manifest
					.capabilities
					.contains(&Capability::MessageAlternatives)
					|| self
						.shown_seen
						.get(&entry.manifest.id)
						.and_then(|seen| seen.get(&message))
						== Some(&signature)
					|| self.message_events.iter().any(|queued| {
						queued.id == entry.manifest.id
							&& matches!(&queued.event, ReactiveEvent::Message(other) if other == &event)
					})
					|| self.pending.values().any(|pending| {
						pending
							.invocation
							.as_ref()
							.is_some_and(|(id, input, context)| {
								id == &entry.manifest.id
									&& context.is_current(state)
									&& input.message_event.as_deref() == Some(&event)
							})
					})) {
				continue;
			}
			let action = entry
				.manifest
				.actions
				.iter()
				.find(|action| action.surface == Surface::MessageEvent)
				.unwrap();
			let queued = QueuedEvent {
				id: entry.manifest.id.clone(),
				action: action.id.clone(),
				context: ExtensionContext::capture(state, false),
				event: ReactiveEvent::Message(event.clone()),
			};
			// Viewport events retry when seen again, so they may fill only half the queue and
			// leave room for live changes that cannot be replayed.
			let mut bytes = queued.bytes();
			let (mut shown_count, mut shown_bytes) = (0, queued.bytes());
			for event in &self.message_events {
				bytes += event.bytes();
				if event.is_shown() {
					shown_count += 1;
					shown_bytes += event.bytes();
				}
			}
			if self.message_events.len() >= MAX_MESSAGE_EVENTS
				|| bytes > MAX_MESSAGE_EVENT_BYTES
				|| shown.is_some()
					&& (shown_count >= MAX_MESSAGE_EVENTS / 2
						|| shown_bytes > MAX_MESSAGE_EVENT_BYTES / 2)
			{
				self.message_events_dropped |= shown.is_none();
				continue;
			}
			self.message_events.push_back(queued);
		}
	}

	/// Queues viewport events only for explicitly granted alternatives providers.
	fn shown_events(&mut self, state: &State, messaging: &mut ui::MessagingUi) {
		let shown = messaging.take_shown_messages();
		if self.shown_channel != state.selected {
			self.shown_seen.clear();
			self.shown_channel = state.selected;
		}
		if shown.is_empty() || !self.has_message_events(state) {
			return;
		}
		for id in shown {
			if let Some(event) = crate::extension_events::shown(state, id) {
				self.message_event(state, event);
			}
		}
	}
	pub fn cancel_stale_message_events(&mut self, state: &State) {
		let available = self.scope_current(state);
		self.message_events.retain(|event| {
			available && event.event.available(state) && event.context.is_current(state)
		});
		if self.pending.values().any(|pending| {
			pending.reactive()
				&& pending
					.invocation
					.as_ref()
					.is_some_and(|(_, input, context)| {
						!available
							|| input.hook != Some(extensions::Hook::Draft)
								&& !context.is_current(state)
							|| input.message_event.is_some()
								&& !crate::extension_events::available(state)
							|| input.app_event.is_some() && !crate::extension_app::available(state)
					})
		}) && let Some(host) = &mut self.host
		{
			host.cancel();
		}
	}
	pub fn cleanup_pending(&self) -> bool {
		// Start-screen writes are waited out too, so closing cannot cut one short.
		self.pending.values().any(|pending| pending.cleanup) || self.start_screen.pending()
	}
	/// Drops account-scoped plugin state, including queued events, presence and interface tweaks,
	/// and logs the plugin host out of the account's data.
	pub fn logout(&mut self, ctx: &egui::Context) -> Result<(), String> {
		self.message_events.clear();
		self.app_key = None;
		self.app_context_changed = false;
		self.data_changes = Default::default();
		self.data_key = None;
		self.connection_observed = false;
		self.connection_interrupted = false;
		for entry in &mut self.installed {
			entry.preserve_deleted_messages = false;
			entry.image_sharing = false;
			entry.rich_presence = None;
			entry.interface_tweaks.clear();
			entry.interface_ui = None;
			entry.start_screen = None;
		}
		// Ending the session removes the account's plugins, and with them their start screen.
		if let Some((_, Some(account))) = &self.scope {
			self.start_screen.release_account(account);
		}
		self.picker = None;
		self.theme_picker = None;
		self.theme_preview = None;
		self.ticks.clear();
		self.transitions.clear();
		self.fetches.cancel_all();
		self.forget_messages();
		self.pending.retain(|_, pending| pending.cleanup);
		if let Some(host) = &mut self.host {
			host.cancel();
			if let Some((generation, Some(account))) = &self.scope {
				let token = host.submit(
					Job::Logout {
						account: account.clone(),
					},
					ctx,
				)?;
				self.pending.insert(
					token,
					Pending {
						catalog: false,
						theme_save: false,
						generation: *generation,
						cleanup: true,
						reconcile: false,
						preview: None,
						invocation: None,
						tick: None,
					},
				);
			}
		}
		Ok(())
	}
	/// Runs one frame of plugin coordination: handles worker results and UI requests, publishes
	/// host state such as interface tweaks, and schedules reactive events and ticks.
	pub fn tick(
		&mut self,
		state: &mut State,
		messaging: &mut ui::MessagingUi,
		ctx: &egui::Context,
		runtime: &tokio::runtime::Runtime,
		window: &Arc<winit::window::Window>,
		demo: bool,
	) {
		let account = state
			.user
			.as_ref()
			.filter(|_| state.demo || state.auth == client_core::auth::AuthState::Authenticated)
			.map(|u| u.id.0.to_string());
		// Before anything can start a web request or deliver a response.
		self.fetches.offline = demo;
		self.fetches.poll(runtime.handle());
		// A settings page the user left takes no answer, so its requests give their slots back.
		self.fetches.cancel_where(|id, run| {
			run.load.is_some() && messaging.extensions.settings_load(id) != run.load
		});
		if self.fetches.is_idle() {
			// Cancelled requests never report back, so an idle fetcher owes nothing.
			self.fetch_refs.clear();
			if self.pending.is_empty() {
				messaging.extensions.forget_all_lost();
			}
		}
		if self.host.is_none() {
			let root = if demo {
				Some(std::env::temp_dir().join("serein-extension-demo"))
			} else {
				local_store::data_dir()
					.ok()
					.map(|root| root.join("extensions"))
			};
			let Some(root) = root else {
				messaging.extensions.notify(
					ui::design::Level::Error,
					"Application data directory is unavailable.",
				);
				return;
			};
			self.start_screen = crate::extension_start_screen::DeviceStartScreen::load(&root, ctx);
			self.host = Some(ExtensionHost::new(root));
		}
		let scope = (state.generation, account.clone());
		if self.scope.as_ref() != Some(&scope) {
			self.message_events.clear();
			self.draft_status_input = None;
			self.draft_status_due = None;
			self.draft_status_completed.clear();
			self.app_key = None;
			self.app_context_changed = false;
			self.data_changes = Default::default();
			self.data_key = None;
			self.connection_observed = false;
			self.connection_interrupted = false;
			self.message_events_dropped = false;
			self.shown_seen.clear();
			self.shown_channel = None;
			state.set_preserve_deleted_messages(false);
			self.cancel_previews(messaging);
			self.host.as_mut().unwrap().cancel();
			self.pending.retain(|_, pending| pending.cleanup);
			self.picker = None;
			self.theme_picker = None;
			self.theme_preview = None;
			self.ticks.clear();
			self.transitions.clear();
			// A new account scope never inherits the previous one's requests.
			self.fetches.cancel_all();
			self.imported = None;
			self.start_screen_loaded = false;
			self.installed.clear();
			self.disabled.clear();
			messaging.extensions.reset_runtime();
			self.forget_messages();
			self.scope = Some(scope);
			self.submit(
				Job::Load {
					account: account.clone(),
				},
				None,
				state.generation,
				ctx,
				messaging,
			);
			self.entries(messaging);
		}
		if self.pending.values().any(|pending| {
			pending
				.invocation
				.as_ref()
				.is_some_and(|(_, input, context)| {
					// Draft results are checked again on delivery. Let the bounded call
					// finish rather than canceling and reloading the whole plugin host.
					input.hook != Some(extensions::Hook::Draft)
						&& (!context.is_current(state)
							|| input.message_event.is_some()
								&& !crate::extension_events::available(state))
				})
		}) {
			self.cancel_previews(messaging);
			self.host.as_mut().unwrap().cancel();
			// The notice below also covers responses these runs are still due.
			let runs = self.drop_pending(messaging);
			let untold = note_lost(messaging, &runs) || runs.is_empty();
			self.message_events.clear();
			self.submit(
				Job::Load {
					account: account.clone(),
				},
				None,
				state.generation,
				ctx,
				messaging,
			);
			if untold {
				messaging.extensions.notify(
					ui::design::Level::Warning,
					ui::i18n::translate("extensions-ui-result-discarded"),
				);
			}
		}
		while let Some((token, outcome)) = self.host.as_mut().unwrap().poll() {
			let pending = self.pending.remove(&token);
			let access_stale = self.access_stale.remove(&token);
			let superseded = self.superseded.remove(&token);
			let from_settings = self.settings_jobs.remove(&token);
			if pending
				.as_ref()
				.is_none_or(|p| p.generation != state.generation)
			{
				// Whatever dropped the job already reported a response that did not fit. A cancelled
				// job's own error still shows: a first run cut off may have no other notice.
				if let Err(error) = outcome
					&& error != crate::extensions::RESPONSE_DID_NOT_FIT
				{
					messaging.extensions.notify(ui::design::Level::Error, error);
				}
				continue;
			}
			if let Some((id, sha256)) = pending.as_ref().and_then(|p| p.preview.as_ref()) {
				if self
					.catalog
					.get(id)
					.and_then(|e| e.preview.as_ref())
					.is_some_and(|p| p.sha256 == *sha256)
				{
					let image = match outcome {
						Ok(Event::Preview {
							id: returned,
							image,
						}) if returned == *id => image,
						_ => None,
					};
					messaging.extensions.receive_preview(id.clone(), image);
				} else if !self
					.pending
					.values()
					.any(|p| p.preview.as_ref().is_some_and(|(next, _)| next == id))
					&& !messaging.extensions.requests.iter().any(
						|request| matches!(request, ExtensionRequest::Preview { id: next } if next == id),
					) {
					messaging.extensions.retry_preview(id);
				}
				continue;
			}
			match outcome {
				// The newer run answers instead.
				Err(error) if superseded && error == crate::extensions::RESPONSE_DID_NOT_FIT => {}
				Err(error) if error == crate::extensions::RESPONSE_DID_NOT_FIT => {
					// Only this response is lost; the plugin keeps working.
					let message = ui::i18n::translate("extensions-ui-web-response-did-not-fit");
					// Nothing of a discarded first run was kept, so its toggle keeps its old state.
					if let Some((id, invocation, _)) = pending
						.as_ref()
						.and_then(|pending| pending.invocation.as_ref())
						&& invocation.fetch_result.is_none()
					{
						messaging.extensions.revert_composer_toggle(id, invocation);
					}
					if let Some((id, input, _)) = pending
						.as_ref()
						.and_then(|pending| pending.invocation.as_ref())
					{
						let run = RunKey::new(input, from_settings);
						self.report_lost(messaging, id, run, message);
					}
				}
				Err(error) => {
					if let Some((id, invocation, context)) = pending
						.as_ref()
						.and_then(|pending| pending.invocation.as_ref())
						&& invocation.hook == Some(extensions::Hook::Draft)
					{
						if context.is_current(state) && ReactiveEvent::Draft.available(state) {
							self.draft_status_completed.insert(id.clone());
							messaging.extensions.set_composer_status(id, None, context);
							messaging.extensions.notify(ui::design::Level::Error, error);
						}
						continue;
					}
					if let Some(id) = pending.as_ref().and_then(|pending| pending.tick.as_ref()) {
						if let Some(schedule) = self.ticks.get_mut(id) {
							schedule.paused = true;
						}
						// A failed plugin's interface changes end with it, like any other error.
						if let Some(entry) = self
							.installed
							.iter_mut()
							.find(|entry| entry.manifest.id == *id)
						{
							entry.interface_tweaks.clear();
						}
						messaging.extensions.notify(
							ui::design::Level::Warning,
							format!(
								"{id} animation paused after a failed tick; disable and re-enable it to retry. {error}"
							),
						);
						continue;
					}
					if let Some((id, _, _)) = pending.as_ref().and_then(|p| p.invocation.as_ref()) {
						self.disabled.insert(id.clone());
						self.fetches.cancel(id);
						self.refresh_start_screen();
						self.apply_theme(ctx);
						self.entries(messaging);
					}
					if pending.as_ref().is_some_and(|pending| pending.catalog) {
						messaging.extensions.notify(
							ui::design::Level::Warning,
							format!("Catalog refresh failed; keeping saved packages. {error}"),
						);
					} else {
						messaging.extensions.report_error(error);
					}
					if pending.is_some_and(|p| p.reconcile) {
						self.submit(
							Job::Load {
								account: account.clone(),
							},
							None,
							state.generation,
							ctx,
							messaging,
						);
					}
				}
				Ok(Event::Loaded {
					catalog,
					installed,
					starters,
				}) => {
					if let Some(catalog) = catalog {
						self.catalog = catalog
							.entries
							.into_iter()
							.filter(|entry| entry.manifest.id != "emoji-sticker-images")
							.map(|entry| (entry.manifest.id.clone(), entry))
							.collect();
					}
					self.starters = starters
						.into_iter()
						.map(|entry| (source_id(&entry.source).to_owned(), entry))
						.collect();
					self.disabled = installed
						.iter()
						.filter(|e| e.error.is_some())
						.map(|e| e.manifest.id.clone())
						.collect();
					if let Some(error) = installed.iter().find_map(|e| e.error.as_ref()) {
						messaging
							.extensions
							.notify(ui::design::Level::Error, error.clone());
					}
					for entry in &self.installed {
						if !installed.iter().any(|loaded| {
							loaded.manifest.id == entry.manifest.id
								&& loaded.sha256 == entry.sha256
								&& loaded.error.is_none()
						}) {
							self.fetches.cancel(&entry.manifest.id);
						}
					}
					self.installed = installed;
					messaging.extensions.reset_composer_toggles();
					self.start_screen_loaded = true;
					self.refresh_start_screen();
					self.apply_theme(ctx);
					self.entries(messaging);
				}
				Ok(Event::Catalog(catalog)) => {
					self.catalog = catalog
						.entries
						.into_iter()
						.filter(|entry| entry.manifest.id != "emoji-sticker-images")
						.map(|entry| (entry.manifest.id.clone(), entry))
						.collect();
					self.entries(messaging);
				}
				Ok(Event::Imported {
					manifest,
					source,
					download_bytes,
				}) => {
					let sha256 = source_hash(&source).to_owned();
					self.imported = Some(source);
					messaging.extensions.offer_import(ExtensionEntry {
						cover_image: None,
						local_theme: false,
						manifest,
						description: String::new(),
						preview: None,
						theme_preview: None,
						sha256,
						reviewed: false,
						download_bytes,
						enabled: false,
						update_available: false,
						update_manifest: None,
						cleanup_pending: false,
					});
					messaging.extensions.notify(
						ui::design::Level::Info,
						"Package inspected. Review its source and capabilities before enabling.",
					);
				}
				Ok(Event::ThemeSelected {
					id,
					background_image,
				}) => {
					self.theme_preview = None;
					for entry in &mut self.installed {
						entry.active_theme = id.as_deref() == Some(entry.manifest.id.as_str());
						entry.background_image = if entry.active_theme {
							background_image.clone()
						} else {
							None
						};
					}
					self.apply_theme(ctx);
					self.entries(messaging);
				}
				Ok(Event::Enabled(installed)) => {
					self.app_key = None;
					self.ticks.remove(&installed.manifest.id);
					self.transitions.remove(&installed.manifest.id);
					self.shown_seen.remove(&installed.manifest.id);
					self.draft_status_completed.remove(&installed.manifest.id);
					self.message_events
						.retain(|event| event.id != installed.manifest.id);
					if pending.as_ref().is_some_and(|p| p.theme_save) {
						self.theme_preview = None;
						messaging.extensions.theme_saved(&installed.manifest.id);
					}
					messaging.extensions.remove_runtime(&installed.manifest.id);
					let theme = installed.active_theme;
					if theme {
						for old in &mut self.installed {
							old.active_theme = false;
							old.background_image = None;
						}
					}
					self.installed
						.retain(|old| old.manifest.id != installed.manifest.id);
					self.disabled.remove(&installed.manifest.id);
					self.fetches.cancel(&installed.manifest.id);
					self.installed.push(installed);
					self.refresh_start_screen();
					self.imported = None;
					self.apply_theme(ctx);
					self.entries(messaging);
					messaging
						.extensions
						.notify(ui::design::Level::Success, "Extension enabled.");
				}
				Ok(Event::Disabled(id)) => {
					self.ticks.remove(&id);
					self.transitions.remove(&id);
					self.draft_status_completed.remove(&id);
					let theme = self.installed.iter().any(|entry| {
						entry.manifest.id == id && entry.manifest.kind == ExtensionKind::Theme
					});
					self.installed.retain(|entry| entry.manifest.id != id);
					self.disabled.remove(&id);
					self.fetches.cancel(&id);
					self.refresh_start_screen();
					messaging.extensions.remove_runtime(&id);
					self.apply_theme(ctx);
					self.entries(messaging);
					// The gallery reports the outcome; an open theme editor is a different task.
					if !messaging.extensions.editing_theme() {
						messaging.extensions.notify(
							ui::design::Level::Success,
							if theme {
								"Theme removed."
							} else {
								"Disabled. Downloaded code and extension data were removed."
							},
						);
					}
				}
				Ok(Event::Invoked { id, output, .. })
					if pending
						.as_ref()
						.is_some_and(|pending| pending.tick.as_deref() == Some(id.as_str())) =>
				{
					let now = Instant::now();
					if let Some(schedule) = self.ticks.get_mut(&id) {
						schedule.next_due =
							now + Duration::from_millis(extensions::TICK_MIN_INTERVAL_MS);
					}
					if !self.disabled.contains(&id)
						&& let Some(appearance) = &output.appearance
					{
						let displayed = self.blended_theme(&id);
						if let Some(installed) = self
							.installed
							.iter_mut()
							.find(|entry| entry.manifest.id == id)
						{
							let from = displayed
								.or_else(|| installed.theme.clone())
								.unwrap_or_else(|| appearance.clone());
							self.transitions.insert(
								id.clone(),
								Transition {
									from,
									to: appearance.clone(),
									start: now,
									duration: Duration::from_millis(
										extensions::TICK_MIN_INTERVAL_MS,
									),
								},
							);
							installed.theme = Some(appearance.clone());
							self.apply_theme(ctx);
						}
					}
				}
				Ok(Event::Invoked {
					id,
					mut output,
					omitted,
				}) => {
					if let Some((id, input, _)) = pending
						.as_ref()
						.and_then(|pending| pending.invocation.as_ref())
						&& self.discards_finished(
							state,
							messaging,
							(id, input, from_settings),
							!output.fetches.is_empty(),
							superseded,
							access_stale,
						) {
						continue;
					}
					if let Some((requested, mut invocation, context)) =
						pending.and_then(|p| p.invocation)
						&& requested == id
						&& !self.disabled.contains(&id)
						&& self.installed.iter().any(|e| e.manifest.id == id)
					{
						// A response's run gets the input this run actually received.
						omitted.apply(&mut invocation);
						if context.is_current(state)
							&& crate::extension_events::available(state)
							&& alternative_origin_current(state, &invocation)
							&& let Some((message, signature)) = invocation
								.message_event
								.as_deref()
								.and_then(shown_signature)
						{
							let seen = self.shown_seen.entry(id.clone()).or_default();
							if seen.len() >= 4096 {
								seen.pop_first();
							}
							seen.insert(message, signature);
						}
						self.apply_invoked(
							ctx,
							state,
							messaging,
							&id,
							&mut output,
							(invocation, context.clone(), from_settings),
						);
						if let Some(preview) = output.local_message.take() {
							apply_local_message_preview(state, &context, preview);
						}
					}
				}
				Ok(Event::EditTheme {
					package,
					image,
					cover,
					local_theme,
					preview,
				}) => messaging.extensions.receive_theme_edit(
					package,
					image,
					cover,
					local_theme,
					preview,
				),
				Ok(Event::ThemeExported) => messaging
					.extensions
					.notify(ui::design::Level::Success, "Theme exported."),
				Ok(Event::LoggedOut | Event::Preview { .. }) => {}
			}
		}
		if let Some(error) = self.start_screen.poll() {
			messaging.extensions.notify(ui::design::Level::Error, error);
		}
		if let Some(receiver) = &self.picker {
			match receiver.try_recv() {
				Ok(path) => {
					self.picker = None;
					if let Some(path) = path {
						self.submit(
							Job::InspectImport { path },
							None,
							state.generation,
							ctx,
							messaging,
						);
					}
				}
				Err(mpsc::TryRecvError::Disconnected) => {
					self.picker = None;
					messaging
						.extensions
						.notify(ui::design::Level::Info, "Extension file selection ended.");
				}
				Err(mpsc::TryRecvError::Empty) => {}
			}
		}
		if let Some(receiver) = &self.theme_picker {
			match receiver.try_recv() {
				Ok(result) => {
					self.theme_picker = None;
					match result {
						ThemePickerResult::Image(Ok(Some((bytes, image)))) => {
							messaging.extensions.receive_theme_image(bytes, image)
						}
						ThemePickerResult::Cover(Ok(Some((bytes, image)))) => {
							messaging.extensions.receive_theme_cover(bytes, image)
						}
						ThemePickerResult::Image(Err(error)) => {
							messaging.extensions.report_error(error)
						}
						ThemePickerResult::Cover(Err(error)) => {
							messaging.extensions.report_error(error)
						}
						ThemePickerResult::Export(Some(path), package) => self.submit(
							Job::ExportTheme { path, package },
							None,
							state.generation,
							ctx,
							messaging,
						),
						_ => {}
					}
				}
				Err(mpsc::TryRecvError::Disconnected) => {
					self.theme_picker = None;
					messaging
						.extensions
						.report_error("Theme file selection ended.".into());
				}
				Err(mpsc::TryRecvError::Empty) => {}
			}
		}
		for request in std::mem::take(&mut messaging.extensions.requests) {
			self.cancel_background_for_request(&request, messaging);
			match request {
				ExtensionRequest::PreviewTheme { theme, image } => {
					self.theme_preview = theme.map(|theme| (theme, image));
					self.apply_theme(ctx);
				}
				ExtensionRequest::EditTheme { id, preview } => self.submit(
					Job::EditTheme { id, preview },
					None,
					state.generation,
					ctx,
					messaging,
				),
				ExtensionRequest::SaveTheme { package } => self.submit(
					Job::SaveTheme { package },
					None,
					state.generation,
					ctx,
					messaging,
				),
				ExtensionRequest::PickThemeImage if self.theme_picker.is_none() => {
					let (send, receive) = mpsc::sync_channel(1);
					let future = platform::save::theme_background_source(window.clone());
					let ctx = ctx.clone();
					runtime.spawn(async move {
						let result = if let Some(path) = future.await {
							tokio::task::spawn_blocking(move || {
								crate::extensions::read_background(&path)
									.map(|(bytes, image)| Some((bytes, Arc::new(image))))
							})
							.await
							.unwrap_or_else(|_| Err("Background image worker failed.".into()))
						} else {
							Ok(None)
						};
						let _ = send.send(ThemePickerResult::Image(result));
						ctx.request_repaint();
					});
					self.theme_picker = Some(receive);
				}
				ExtensionRequest::PickThemeCover if self.theme_picker.is_none() => {
					let (send, receive) = mpsc::sync_channel(1);
					let future = platform::save::theme_cover_source(window.clone());
					let ctx = ctx.clone();
					runtime.spawn(async move {
						let result = if let Some(path) = future.await {
							tokio::task::spawn_blocking(move || {
								crate::extensions::read_cover(&path)
									.map(|(bytes, image)| Some((bytes, Arc::new(image))))
							})
							.await
							.unwrap_or_else(|_| Err("Cover image worker failed.".into()))
						} else {
							Ok(None)
						};
						let _ = send.send(ThemePickerResult::Cover(result));
						ctx.request_repaint();
					});
					self.theme_picker = Some(receive);
				}
				ExtensionRequest::ExportTheme { package } if self.theme_picker.is_none() => {
					let (send, receive) = mpsc::sync_channel(1);
					let future = platform::save::theme_destination(
						window.clone(),
						&format!("{}.serein-extension", package.manifest.id),
					);
					let ctx = ctx.clone();
					runtime.spawn(async move {
						let _ = send.send(ThemePickerResult::Export(future.await, package));
						ctx.request_repaint();
					});
					self.theme_picker = Some(receive);
				}
				ExtensionRequest::PickThemeImage
				| ExtensionRequest::PickThemeCover
				| ExtensionRequest::ExportTheme { .. } => {}
				ExtensionRequest::SelectTheme { id } => {
					self.submit(
						Job::SelectTheme { id },
						None,
						state.generation,
						ctx,
						messaging,
					);
				}
				ExtensionRequest::RefreshCatalog => {
					self.submit(Job::RefreshCatalog, None, state.generation, ctx, messaging);
				}
				ExtensionRequest::Preview { id } => {
					if self.picker.is_some()
						|| self
							.pending
							.values()
							.any(|pending| pending.preview.is_none())
					{
						messaging.extensions.retry_preview(&id);
						continue;
					}
					if let Some(preview) = self
						.catalog
						.get(&id)
						.and_then(|entry| entry.preview.clone())
					{
						self.submit(
							Job::Preview { id, preview },
							None,
							state.generation,
							ctx,
							messaging,
						);
					} else {
						messaging.extensions.receive_preview(id, None);
					}
				}
				ExtensionRequest::Import if self.picker.is_none() => {
					let (send, receive) = mpsc::sync_channel(1);
					let future = platform::save::extension_source(window.clone());
					let ctx = ctx.clone();
					runtime.spawn(async move {
						let _ = send.send(future.await);
						ctx.request_repaint();
					});
					self.picker = Some(receive);
				}
				ExtensionRequest::Import => {}
				ExtensionRequest::Enable {
					id,
					grants,
					sha256,
					reviewed,
				} => {
					self.message_events.retain(|event| event.id != id);
					let source = self.source_for(&id, &sha256, reviewed);
					if let Some(source) = source {
						self.submit(
							Job::Enable {
								source: Box::new(source),
								grants,
								account: account.clone(),
							},
							None,
							state.generation,
							ctx,
							messaging,
						);
					} else {
						messaging.extensions.notify(
							ui::design::Level::Warning,
							"Refresh the catalog or import this package again.",
						);
					}
				}
				ExtensionRequest::Disable { id } => {
					self.message_events.retain(|event| event.id != id);
					if let Some(entry) = self.installed.iter().find(|e| e.manifest.id == id) {
						let kind = entry.manifest.kind;
						self.cancel_previews(messaging);
						self.drop_pending(messaging);
						messaging.extensions.remove_runtime(&id);
						self.disabled.insert(id.clone());
						self.fetches.cancel(&id);
						self.refresh_start_screen();
						self.apply_theme(ctx);
						self.entries(messaging);
						self.submit(
							Job::Disable {
								id,
								kind,
								account: account.clone(),
							},
							None,
							state.generation,
							ctx,
							messaging,
						);
					}
				}
				ExtensionRequest::Invoke {
					id,
					mut invocation,
					mut context,
				} => {
					if !context.is_current(state)
						|| self.disabled.contains(&id)
						|| !self.installed.iter().any(|e| e.manifest.id == id)
						|| account.is_none()
					{
						// The plugin never sees this click, so a toggle keeps its old state.
						messaging
							.extensions
							.revert_composer_toggle(&id, &invocation);
						continue;
					}
					let entry = self.installed.iter().find(|e| e.manifest.id == id).unwrap();
					let manifest = &entry.manifest;
					attach_app_data(
						&mut invocation,
						state,
						messaging,
						manifest,
						entry.interface_ui.as_ref(),
					);
					if crate::extension_app::uses_app(&manifest.capabilities)
						|| manifest.capabilities.contains(&Capability::LocalMessages)
					{
						// App snapshots and proposals belong to the conversation that produced them.
						context.app_wide = false;
						context.channel = state.selected;
					}
					// Read now: the user may switch settings pages before the result arrives.
					let from_settings = messaging.extensions.settings_load(&id);
					let run = RunKey::new(&invocation, from_settings);
					let plugin = id.clone();
					let pending = Some((id.clone(), invocation.clone(), context));
					if let Some(token) = self.submit_token(
						Job::Invoke {
							id,
							account: account.clone().unwrap(),
							invocation,
						},
						pending,
						state.generation,
						ctx,
						messaging,
					) {
						if let Some(load) = from_settings {
							self.track_settings_job(token, load);
						}
						// An earlier run's late response would show an old answer or replay a
						// toggle's old state.
						self.supersede(messaging, &plugin, &run, token);
					} else {
						// The click never ran, so its window waits for nothing.
						messaging.extensions.settle_click(&plugin, &run);
					}
				}
				ExtensionRequest::ActionResult {
					id,
					result,
					mut context,
				} => {
					let Some(entry) = self.installed.iter().find(|entry| {
						entry.manifest.id == id
							&& entry.error.is_none()
							&& !self.disabled.contains(&id)
							&& entry
								.manifest
								.capabilities
								.contains(&Capability::ActionFeedback)
					}) else {
						continue;
					};
					let Some(action) = entry
						.manifest
						.actions
						.iter()
						.find(|action| action.surface == Surface::AppEvent)
					else {
						continue;
					};
					context.app_wide = true;
					context.channel = None;
					let queued = QueuedEvent {
						id,
						action: action.id.clone(),
						context,
						event: ReactiveEvent::ActionResult(result),
					};
					if self.message_events.len() >= MAX_MESSAGE_EVENTS
						|| self
							.message_events
							.iter()
							.map(QueuedEvent::bytes)
							.sum::<usize>()
							+ queued.bytes()
							> MAX_MESSAGE_EVENT_BYTES
					{
						self.message_events_dropped = true;
					} else {
						self.message_events.push_back(queued);
					}
				}
			}
		}
		// Only now, so a click handled above replaces a run before its requests are sent.
		self.fetches.launch();
		state.set_preserve_deleted_messages(
			account.is_some()
				&& self.installed.iter().any(|entry| {
					entry.error.is_none()
						&& !self.disabled.contains(&entry.manifest.id)
						&& entry.preserve_deleted_messages
				}),
		);
		messaging.set_interface_tweaks(self.interface_tweaks());
		let interface = self.plugin_interface();
		if interface != self.published_interface {
			self.published_interface = interface.clone();
			messaging.set_plugin_interface(interface);
		}
		let max_texture = ctx.input(|input| input.max_texture_side);
		if self
			.installed
			.iter()
			.filter_map(|entry| entry.background_image.as_ref())
			.any(|image| image.resolution().iter().any(|side| *side > max_texture))
		{
			messaging.extensions.notify(ui::design::Level::Warning, format!(
				"This device supports background images up to {max_texture} pixels per edge. Choose a smaller image."
			));
		}
		messaging.extensions.busy = self.picker.is_some()
			|| self.theme_picker.is_some()
			|| self.pending.values().any(|pending| {
				pending.preview.is_none()
					&& !pending.catalog
					&& !pending.reactive()
					&& pending.tick.is_none()
			});
		messaging.extensions.catalog_refreshing =
			self.pending.values().any(|pending| pending.catalog);
		if self.refresh_catalog_on_open(
			messaging.extension_settings_page(),
			messaging.extensions.busy || messaging.extensions.catalog_refreshing,
		) {
			self.submit(Job::RefreshCatalog, None, state.generation, ctx, messaging);
			messaging.extensions.catalog_refreshing = true;
		}
		if !self.host.as_ref().unwrap().busy() {
			self.pending.retain(|_, pending| pending.cleanup);
		}
		self.app_events(state, messaging);
		self.shown_events(state, messaging);
		self.queue_draft_status(ctx, state, messaging, Instant::now());
		let available = self.scope_current(state);
		let installed = &self.installed;
		let disabled = &self.disabled;
		self.message_events.retain(|event| {
			available
				&& event.event.available(state)
				&& event.context.is_current(state)
				&& !disabled.contains(&event.id)
				&& installed
					.iter()
					.any(|entry| entry.manifest.id == event.id && entry.error.is_none())
		});
		if std::mem::take(&mut self.message_events_dropped) {
			messaging.extensions.notify(
				ui::design::Level::Warning,
				"Some plugin events were skipped because the event queue was full.",
			);
		}
		// A web response runs before queued events; it waits in the fetcher, never dropped,
		// until the plugin host is free. One whose conversation or draft changed is discarded
		// without running the plugin.
		while available
			&& !self.host.as_ref().unwrap().busy()
			&& let Some(account) = &account
			&& let Some(done) = self.fetches.next()
		{
			let (mut invocation, context, from_settings) = done.context;
			let deleted = self.chosen_message_gone(state, &invocation);
			self.request_reported(&invocation);
			// The copied app data or chosen message must still be what the user can see.
			if self.disabled.contains(&done.id)
				|| !context.is_current(state)
				|| invocation.app.is_some() && !crate::extension_app::available(state)
				|| deleted
				// A settings page shows a response only while the same load still waits for it.
				|| from_settings.is_some()
					&& messaging
						.extensions
						.settings_load(&done.id)
						!= from_settings
				|| !self
					.installed
					.iter()
					.any(|entry| entry.manifest.id == done.id && entry.error.is_none())
			{
				self.report_discarded(messaging, &done.id, &invocation, from_settings, deleted);
				continue;
			}
			invocation.fetch_result = Some(Box::new(done.result));
			// The second run answers the same settings page load as the first.
			if let Some(token) = self.submit_token(
				Job::Invoke {
					id: done.id.clone(),
					account: account.clone(),
					invocation: invocation.clone(),
				},
				Some((done.id, invocation, context)),
				state.generation,
				ctx,
				messaging,
			) && let Some(load) = from_settings
			{
				self.track_settings_job(token, load);
			}
		}
		if !self.message_events.is_empty() {
			let wait = self.message_event_at.map_or(Duration::ZERO, |at| {
				MESSAGE_EVENT_INTERVAL.saturating_sub(at.elapsed())
			});
			if wait.is_zero() && !self.host.as_ref().unwrap().busy() {
				let queued = self.message_events.pop_front().unwrap();
				if let Some(account) = &account {
					let mut invocation = Invocation {
						action: queued.action,
						..Default::default()
					};
					let feedback = matches!(&queued.event, ReactiveEvent::ActionResult(_));
					match queued.event {
						ReactiveEvent::Message(event) => {
							invocation.message_event = Some(Box::new(event))
						}
						ReactiveEvent::Draft => {
							invocation.hook = Some(extensions::Hook::Draft);
							invocation.composer.clone_from(&queued.context.draft);
						}
						ReactiveEvent::App(kind) => {
							invocation.app_event = Some(kind);
							let entry = self
								.installed
								.iter()
								.find(|e| e.manifest.id == queued.id)
								.unwrap();
							attach_app_data(
								&mut invocation,
								state,
								messaging,
								&entry.manifest,
								entry.interface_ui.as_ref(),
							);
						}
						ReactiveEvent::ActionResult(result) => {
							invocation.app_event = Some(AppEventKind::Context);
							invocation.action_result = Some(Box::new(result));
							let entry = self
								.installed
								.iter()
								.find(|e| e.manifest.id == queued.id)
								.unwrap();
							attach_app_data(
								&mut invocation,
								state,
								messaging,
								&entry.manifest,
								entry.interface_ui.as_ref(),
							);
						}
					}
					let pending = Some((
						queued.id.clone(),
						invocation.clone(),
						if feedback {
							ExtensionContext::capture(state, false)
						} else {
							queued.context
						},
					));
					self.submit(
						Job::Invoke {
							id: queued.id,
							account: account.clone(),
							invocation,
						},
						pending,
						state.generation,
						ctx,
						messaging,
					);
					self.message_event_at = Some(Instant::now());
				}
			} else if !wait.is_zero() {
				ctx.request_repaint_after(wait);
			}
		}
		self.schedule_ticks(&account, state.generation, ctx, messaging);
	}

	/// Debounces draft work, shares the reactive queue and gives foreground work priority.
	fn queue_draft_status(
		&mut self,
		ctx: &egui::Context,
		state: &State,
		messaging: &mut ui::MessagingUi,
		now: Instant,
	) {
		let enabled = |entry: &InstalledExtension| {
			entry.error.is_none()
				&& !self.disabled.contains(&entry.manifest.id)
				&& entry
					.manifest
					.capabilities
					.contains(&Capability::ComposerStatus)
		};
		if !self.scope_current(state)
			|| !ReactiveEvent::Draft.available(state)
			|| !self.installed.iter().any(|entry| {
				enabled(entry)
					&& entry
						.manifest
						.actions
						.iter()
						.any(|action| action.surface == Surface::Draft)
			}) {
			self.draft_status_input = None;
			self.draft_status_due = None;
			self.draft_status_completed.clear();
			messaging.extensions.clear_composer_status();
			return;
		}
		if self
			.draft_status_input
			.as_ref()
			.is_none_or(|input| !input.is_current(state))
		{
			self.draft_status_input = Some(ExtensionContext::capture(state, true));
			self.draft_status_due = Some(now + DRAFT_STATUS_DELAY);
			self.draft_status_completed.clear();
			messaging.extensions.clear_composer_status();
			self.message_events
				.retain(|queued| !matches!(queued.event, ReactiveEvent::Draft));
		}
		let due = self.draft_status_due.unwrap_or(now);
		if now < due {
			ctx.request_repaint_after(due - now);
			return;
		}
		let Some(context) = self.draft_status_input.as_ref() else {
			return;
		};
		let mut bytes = self
			.message_events
			.iter()
			.map(QueuedEvent::bytes)
			.sum::<usize>();
		for entry in self.installed.iter().filter(|entry| enabled(entry)) {
			let Some(action) = entry
				.manifest
				.actions
				.iter()
				.find(|action| action.surface == Surface::Draft)
			else {
				continue;
			};
			let id = &entry.manifest.id;
			if self.draft_status_completed.contains(id)
				|| self.message_events.iter().any(|queued| {
					queued.id == *id
						&& matches!(queued.event, ReactiveEvent::Draft)
						&& queued.context.is_current(state)
				})
				|| self.pending.values().any(|pending| {
					pending
						.invocation
						.as_ref()
						.is_some_and(|(running, input, context)| {
							running == id
								&& input.hook == Some(extensions::Hook::Draft)
								&& context.is_current(state)
						})
				}) {
				continue;
			}
			let event = QueuedEvent {
				id: id.clone(),
				action: action.id.clone(),
				context: context.clone(),
				event: ReactiveEvent::Draft,
			};
			let size = event.bytes();
			if size > MAX_MESSAGE_EVENT_BYTES {
				self.draft_status_completed.insert(id.clone());
				messaging.extensions.notify(
					ui::design::Level::Warning,
					"The composer draft is too large for a plugin status.",
				);
				continue;
			}
			if self.message_events.len() >= MAX_MESSAGE_EVENTS
				|| bytes + size > MAX_MESSAGE_EVENT_BYTES
			{
				ctx.request_repaint_after(MESSAGE_EVENT_INTERVAL);
				return;
			}
			self.message_events.push_back(event);
			bytes += size;
		}
		self.draft_status_due = None;
	}
	fn schedule_ticks(
		&mut self,
		account: &Option<String>,
		generation: u64,
		ctx: &egui::Context,
		messaging: &mut ui::MessagingUi,
	) {
		let Some(account) = account else {
			self.ticks.clear();
			self.transitions.clear();
			return;
		};
		let now = Instant::now();
		let active: BTreeSet<String> = self
			.installed
			.iter()
			.filter(|entry| {
				entry.error.is_none()
					&& !self.disabled.contains(&entry.manifest.id)
					&& entry
						.manifest
						.actions
						.iter()
						.any(|action| action.surface == Surface::Tick)
			})
			.map(|entry| entry.manifest.id.clone())
			.collect();
		self.ticks.retain(|id, _| active.contains(id));
		self.transitions.retain(|id, _| active.contains(id));
		for id in &active {
			self.ticks.entry(id.clone()).or_insert(TickSchedule {
				enabled_at: now,
				next_due: now,
				paused: false,
			});
		}

		if self.host.as_ref().is_some_and(|host| !host.busy()) {
			let due = active.iter().find(|id| {
				self.ticks
					.get(*id)
					.is_some_and(|schedule| !schedule.paused && now >= schedule.next_due)
					&& !self.tick_pending(generation, id)
			});
			if let Some(id) = due.cloned()
				&& let Some(action) = self
					.installed
					.iter()
					.find(|entry| entry.manifest.id == id)
					.and_then(|entry| {
						entry
							.manifest
							.actions
							.iter()
							.find(|action| action.surface == Surface::Tick)
					})
					.map(|action| action.id.clone())
			{
				let elapsed = now
					.saturating_duration_since(self.ticks[&id].enabled_at)
					.as_millis()
					.min(u128::from(u64::MAX)) as u64;
				let job = Job::Invoke {
					id: id.clone(),
					account: account.clone(),
					invocation: Invocation {
						action,
						tick_ms: Some(elapsed),
						..Default::default()
					},
				};
				match self.host.as_mut().unwrap().submit(job, ctx) {
					Ok(token) => {
						self.pending.insert(
							token,
							Pending {
								catalog: false,
								theme_save: false,
								generation,
								cleanup: false,
								reconcile: false,
								preview: None,
								invocation: None,
								tick: Some(id),
							},
						);
					}
					Err(error) => {
						self.ticks.get_mut(&id).unwrap().paused = true;
						messaging.extensions.notify(ui::design::Level::Warning, format!(
							"{id} animation paused because its tick could not start; disable and re-enable it to retry. {error}"
						));
					}
				}
			}
		}

		let easing = self
			.transitions
			.values()
			.any(|transition| now < transition.start + transition.duration);
		if easing {
			self.apply_theme(ctx);
			ctx.request_repaint_after(Duration::from_millis(TRANSITION_REPAINT_MS));
		} else if self.host.as_ref().is_some_and(|host| !host.busy())
			&& let Some(wait) = self
				.ticks
				.iter()
				.filter(|(id, schedule)| !schedule.paused && !self.tick_pending(generation, id))
				.map(|(_, schedule)| schedule.next_due.saturating_duration_since(now))
				.min()
		{
			ctx.request_repaint_after(wait);
		}
	}
	fn refresh_catalog_on_open(&mut self, page: Option<ExtensionKind>, busy: bool) -> bool {
		if page != self.catalog_page {
			self.catalog_refresh_pending = page.is_some();
		}
		self.catalog_page = page;
		if self.catalog_refresh_pending && !busy {
			self.catalog_refresh_pending = false;
			return true;
		}
		false
	}

	fn cancel_background_for_request(
		&mut self,
		request: &ExtensionRequest,
		messaging: &mut ui::MessagingUi,
	) {
		if !matches!(
			request,
			ExtensionRequest::Preview { .. } | ExtensionRequest::ActionResult { .. }
		) && !self.pending.is_empty()
			&& self
				.pending
				.values()
				.all(|pending| pending.preview.is_some() || pending.catalog || pending.reactive())
		{
			self.cancel_previews(messaging);
			self.host.as_mut().unwrap().cancel();
			self.pending.clear();
		}
	}

	fn cancel_previews(&self, messaging: &mut ui::MessagingUi) {
		for (id, _) in self
			.pending
			.values()
			.filter_map(|pending| pending.preview.as_ref())
		{
			messaging.extensions.retry_preview(id);
		}
	}
	fn submit(
		&mut self,
		job: Job,
		invocation: Option<(String, Invocation, ExtensionContext)>,
		generation: u64,
		ctx: &egui::Context,
		messaging: &mut ui::MessagingUi,
	) {
		self.submit_token(job, invocation, generation, ctx, messaging);
	}
	/// Remembers that job `token` answers settings page load `load`.
	fn track_settings_job(&mut self, token: u64, load: u64) {
		let pending = &self.pending;
		self.settings_jobs
			.retain(|token, _| pending.contains_key(token));
		self.settings_jobs.insert(token, load);
	}
	/// Submits a job and returns its token, or `None` when the host refused it.
	fn submit_token(
		&mut self,
		job: Job,
		invocation: Option<(String, Invocation, ExtensionContext)>,
		generation: u64,
		ctx: &egui::Context,
		messaging: &mut ui::MessagingUi,
	) -> Option<u64> {
		let preview = match &job {
			Job::Preview { id, preview, .. } => Some((id.clone(), preview.sha256.clone())),
			_ => None,
		};
		let cleanup = matches!(job, Job::Disable { .. } | Job::Logout { .. });
		let theme_save = matches!(job, Job::SaveTheme { .. });
		let catalog = matches!(job, Job::RefreshCatalog);
		let reconcile =
			cleanup || theme_save || matches!(job, Job::Enable { .. } | Job::SelectTheme { .. });
		match self.host.as_mut().unwrap().submit(job, ctx) {
			Ok(token) => {
				self.pending.insert(
					token,
					Pending {
						catalog,
						theme_save,
						cleanup,
						reconcile,
						preview,
						generation,
						invocation,
						tick: None,
					},
				);
				Some(token)
			}
			Err(error) => {
				if let Some((id, _)) = preview {
					messaging.extensions.receive_preview(id, None);
				} else {
					messaging.extensions.report_error(error);
				}
				None
			}
		}
	}
	fn source_for(&self, id: &str, sha256: &str, reviewed: bool) -> Option<InstallSource> {
		self.starters
			.get(id)
			.filter(|entry| reviewed && source_hash(&entry.source) == sha256)
			.map(|entry| entry.source.clone())
			.or_else(|| {
				self.catalog
					.get(id)
					.filter(|entry| reviewed && entry.sha256 == sha256)
					.cloned()
					.map(InstallSource::Catalog)
			})
			.or_else(|| {
				self.imported
					.as_ref()
					.filter(|source| {
						!reviewed && source_id(source) == id && source_hash(source) == sha256
					})
					.cloned()
			})
	}

	fn entries(&self, messaging: &mut ui::MessagingUi) {
		messaging.extensions.active_theme = self
			.installed
			.iter()
			.find(|entry| entry.active_theme && !self.disabled.contains(&entry.manifest.id))
			.map(|entry| entry.manifest.id.clone());
		let mut entries: BTreeMap<String, ExtensionEntry> = self
			.catalog
			.iter()
			.map(|(id, entry)| {
				(
					id.clone(),
					ExtensionEntry {
						manifest: entry.manifest.clone(),
						description: entry.description.clone(),
						preview: entry.preview.clone(),
						theme_preview: None,
						cover_image: None,
						local_theme: false,
						sha256: entry.sha256.clone(),
						reviewed: true,
						download_bytes: entry.download_bytes,
						enabled: false,
						update_available: false,
						update_manifest: None,
						cleanup_pending: false,
					},
				)
			})
			.collect();
		for (id, starter) in &self.starters {
			if entries.contains_key(id) {
				continue;
			}
			let InstallSource::Bundled {
				manifest, sha256, ..
			} = &starter.source
			else {
				continue;
			};
			entries.insert(
				id.clone(),
				ExtensionEntry {
					manifest: manifest.clone(),
					description: starter.description.into(),
					preview: None,
					theme_preview: starter.theme.clone(),
					cover_image: None,
					local_theme: false,
					sha256: sha256.clone(),
					reviewed: true,
					download_bytes: starter.download_bytes,
					enabled: false,
					update_available: false,
					update_manifest: None,
					cleanup_pending: false,
				},
			);
		}
		for installed in &self.installed {
			let available = entries.get(&installed.manifest.id).filter(|entry| {
				!installed.local_theme
					&& installed.reviewed
					&& entry.manifest.kind == installed.manifest.kind
			});
			let update = available.filter(|entry| {
				entry.manifest.version != installed.manifest.version
					|| !entry.sha256.eq_ignore_ascii_case(&installed.sha256)
			});
			let entry = ExtensionEntry {
				manifest: installed.manifest.clone(),
				description: available.map_or_else(String::new, |entry| entry.description.clone()),
				preview: available.and_then(|entry| entry.preview.clone()),
				theme_preview: installed.theme.clone(),
				cover_image: installed.cover_image.clone(),
				local_theme: installed.local_theme,
				sha256: available
					.map_or_else(|| installed.sha256.clone(), |entry| entry.sha256.clone()),
				reviewed: available.map_or(installed.reviewed, |entry| entry.reviewed),
				download_bytes: available
					.map_or(installed.download_bytes, |entry| entry.download_bytes),
				enabled: !self.disabled.contains(&installed.manifest.id),
				cleanup_pending: self.disabled.contains(&installed.manifest.id),
				update_available: update.is_some(),
				update_manifest: update.map(|entry| entry.manifest.clone()),
			};
			entries.insert(installed.manifest.id.clone(), entry);
		}
		messaging
			.extensions
			.set_entries(entries.into_values().collect());
	}
	fn blended_theme(&self, id: &str) -> Option<extensions::Theme> {
		let transition = self.transitions.get(id)?;
		let t = if transition.duration.is_zero() {
			1.0
		} else {
			(Instant::now()
				.saturating_duration_since(transition.start)
				.as_secs_f64()
				/ transition.duration.as_secs_f64())
			.clamp(0.0, 1.0)
		};
		Some(blend_theme(&transition.from, &transition.to, t))
	}
	/// Applies one plugin invocation result the host accepted: its theme, presence,
	/// tweaks, restated interface tree, device start screen and granted background
	/// changes, and shows a result window only when a foreground action has something to display.
	fn apply_invoked(
		&mut self,
		ctx: &egui::Context,
		state: &State,
		messaging: &mut ui::MessagingUi,
		id: &str,
		output: &mut extensions::Output,
		// The input, its context, and whether a plugin settings page started this run; that
		// run's requests answer only that page.
		invocation: (Invocation, ExtensionContext, Option<u64>),
	) {
		let (invocation, context, from_settings) = invocation;
		if invocation.hook == Some(extensions::Hook::Draft) {
			if context.is_current(state) && ReactiveEvent::Draft.available(state) {
				self.draft_status_completed.insert(id.to_owned());
				messaging.extensions.set_composer_status(
					id,
					output.composer_status.take(),
					&context,
				);
			}
			return;
		}
		let fetches = std::mem::take(&mut output.fetches);
		// A run that only starts requests shows nothing yet. The response's run updates a
		// result or settings page waiting for it, and otherwise shows nothing when empty.
		// A run for an earlier load of a settings page leaves the newer load alone.
		let stale_page =
			from_settings.is_some() && messaging.extensions.settings_load(id) != from_settings;
		let run = RunKey::new(&invocation, from_settings);
		let responding = invocation.fetch_result.is_some();
		let networked = responding || !fetches.is_empty();
		let awaited = responding && !stale_page && messaging.extensions.awaits_result(id, &run);
		let mut fetching = !fetches.is_empty() || invocation.fetch_result.is_some() && !awaited;
		let mut dropped = false;
		let mut message_gone = false;
		// Nobody would see the answers for a settings page the user left, so nothing is sent.
		if !fetches.is_empty()
			&& !stale_page
			&& context.is_current(state)
			&& let Some(installed) = self.installed.iter().find(|entry| entry.manifest.id == id)
		{
			// Each response re-runs the requesting action with its original input and context.
			let repaint = ctx.clone();
			// The chosen message is gone, so its text must not leave the device any more: deleted
			// while this run worked, or before the click and still listed, as in search results.
			let deleted = self.chosen_message_gone(state, &invocation);
			let admitted = if deleted {
				0
			} else {
				self.fetches.start(
					crate::plugin_fetch::Asker {
						id,
						group: &run,
						access_bound: access_bound(&invocation),
					},
					&installed.manifest.network_hosts,
					fetches,
					|| (invocation.clone(), context.clone(), from_settings),
					move || repaint.request_repaint(),
				)
			};
			self.watch_requests(&invocation, admitted);
			// Every request was dropped, so nothing will answer a page or window waiting here.
			if admitted == 0 {
				fetching = invocation.fetch_result.is_some() && !awaited;
				dropped = true;
				message_gone = deleted;
				let message = ui::i18n::translate(if deleted {
					"extensions-ui-chosen-message-deleted"
				} else {
					"extensions-ui-web-requests-busy"
				});
				if from_settings.is_some() || awaited {
					messaging.extensions.report_error(message);
				} else {
					messaging
						.extensions
						.notify(ui::design::Level::Warning, message);
				}
			}
		}
		if context.is_current(state)
			&& let Some(appearance) = &output.appearance
		{
			self.transitions.remove(id);
			if let Some(installed) = self
				.installed
				.iter_mut()
				.find(|entry| entry.manifest.id == id)
			{
				installed.theme = Some(appearance.clone());
			}
			self.apply_theme(ctx);
		}
		if context.is_current(state)
			&& let Some(update) = &output.rich_presence
			&& let Some(installed) = self
				.installed
				.iter_mut()
				.find(|entry| entry.manifest.id == id)
		{
			self.rich_presence_changed = true;
			installed.rich_presence = match update {
				extensions::RichPresenceUpdate::Set { presence } => Some(presence.clone()),
				extensions::RichPresenceUpdate::Clear => None,
			};
		}
		if let Some(tweaks) = &output.interface_tweaks
			&& let Some(installed) = self
				.installed
				.iter_mut()
				.find(|entry| entry.manifest.id == id)
		{
			installed.interface_tweaks.clone_from(tweaks);
		}
		// Every result restates the plugin's interface: a tree replaces the one shown, and
		// its absence restores the normal layout.
		if let Some(installed) = self
			.installed
			.iter_mut()
			.find(|entry| entry.manifest.id == id)
		{
			installed.interface_ui.clone_from(&output.interface_ui);
		}
		// Omitted keeps the device start screen; `null` clears this plugin's.
		if let Some(start) = output.start_screen.take()
			&& let Some(installed) = self
				.installed
				.iter_mut()
				.find(|entry| entry.manifest.id == id)
		{
			installed.start_screen = Some(start);
			self.refresh_start_screen();
		}
		if !output.background_effects.is_empty() {
			messaging
				.extensions
				.queue_background_effects(id, &context, &output.background_effects);
		}
		let has_alternatives = !output.alternatives.is_empty();
		if has_alternatives
			&& context.is_current(state)
			&& crate::extension_events::available(state)
			&& alternative_origin_current(state, &invocation)
		{
			let alternatives = std::mem::take(&mut output.alternatives)
				.into_iter()
				.filter_map(|item| {
					let channel = model::Id(item.channel_id.parse().ok()?);
					let id = model::Id(item.message_id.parse().ok()?);
					let message = crate::extension_events::loaded_text(state, id)?;
					(message.channel == channel).then(|| {
						(
							id,
							channel,
							std::sync::Arc::from(message.content.as_str()),
							item,
						)
					})
				});
			for message in messaging
				.extensions
				.set_message_alternatives(id, alternatives)
			{
				for seen in self.shown_seen.values_mut() {
					seen.remove(&message);
				}
			}
		}
		// A row click, local preview, message alternative, composer toggle or web request with
		// nothing to review updates in place instead of opening the result window.
		let is_toggle = self.installed.iter().any(|entry| {
			entry.manifest.id == id
				&& entry
					.manifest
					.actions
					.iter()
					.any(|action| action.id == invocation.action && action.toggle)
		});
		let in_place = invocation.action == extensions::INTERFACE_CLICK_ACTION
			|| output.local_message.is_some()
			|| has_alternatives
			|| is_toggle;
		let empty =
			output.panel.is_empty() && output.effects.is_empty() && output.replacement.is_none();
		// A waiting result or settings page gets the response's result, unless the result is
		// empty while more responses are due, or changed things in place: then its window closes.
		let more_due = self.fetches.owes(id, &run);
		let more_coming = awaited && more_due;
		if awaited && empty && in_place && !more_coming {
			messaging.extensions.close_result(id, &run);
		}
		// An empty run whose requests were all dropped has already reported that.
		// Without web requests, a run whose settings dialog was closed still opens its result.
		let left_page = stale_page && (networked || messaging.extensions.settings_load(id).is_some())
				// Nor does the waiting panel of a run started elsewhere take over a settings page;
				// its answer opens once that closes.
				|| networked
					&& !responding
					&& from_settings.is_none()
					&& messaging.extensions.settings_load(id).is_some();
		// Nothing of a run on a deleted message is shown: neither its waiting panel nor the private
		// message its caller would add, which may quote the deleted text.
		if message_gone || networked && stale_page {
			output.local_message = None;
		}
		let silent_result = left_page
			|| message_gone
			|| empty
				&& (dropped
					|| (in_place || fetching) && !awaited
					|| awaited && (in_place || more_coming));
		if invocation.message_event.is_none() && invocation.app_event.is_none() && !silent_result {
			let (id, output) = (id.to_owned(), output.clone());
			if responding {
				messaging.extensions.present_response(
					id,
					invocation,
					context,
					output,
					from_settings,
					state,
				);
			} else {
				messaging
					.extensions
					.present_output(id, invocation, context, output, state);
			}
		}
		if !more_due {
			messaging.extensions.settle_click(id, &run);
			messaging.extensions.forget_lost(id, &run);
		}
	}
	fn apply_theme(&self, ctx: &egui::Context) {
		// Explicit theme first, then enabled plugin appearances in stable ID order.
		let mut entries: Vec<_> = self
			.installed
			.iter()
			.filter(|entry| {
				entry.error.is_none()
					&& !self.disabled.contains(&entry.manifest.id)
					&& entry.theme.is_some()
					&& (entry.manifest.kind == ExtensionKind::Plugin
						|| entry.active_theme && self.theme_preview.is_none())
			})
			.collect();
		entries.sort_by_key(|entry| {
			(
				entry.manifest.kind == ExtensionKind::Plugin,
				&entry.manifest.id,
			)
		});
		let mut appearance = self
			.theme_preview
			.as_ref()
			.map_or_else(extensions::Theme::default, |(theme, _)| (**theme).clone());
		for entry in &entries {
			let blended = self.blended_theme(&entry.manifest.id);
			appearance.overlay(
				blended
					.as_ref()
					.unwrap_or_else(|| entry.theme.as_ref().unwrap()),
			);
		}
		ui::design::set_extension_theme(
			(!entries.is_empty() || self.theme_preview.is_some()).then_some(&appearance),
		);
		ui::design::set_background_image(
			ctx,
			self.theme_preview.as_ref().map_or_else(
				|| {
					entries
						.iter()
						.find(|entry| entry.active_theme)
						.and_then(|entry| entry.background_image.clone())
				},
				|(_, image)| image.clone(),
			),
		);
		ui::design::apply(ctx);
	}
}
fn source_id(source: &InstallSource) -> &str {
	match source {
		InstallSource::Catalog(entry) => &entry.manifest.id,
		InstallSource::Local { manifest, .. } | InstallSource::Bundled { manifest, .. } => {
			&manifest.id
		}
	}
}

fn source_hash(source: &InstallSource) -> &str {
	match source {
		InstallSource::Catalog(entry) => &entry.sha256,
		InstallSource::Local { sha256, .. } | InstallSource::Bundled { sha256, .. } => sha256,
	}
}

/// Adds a preview only to the active conversation and unchanged action context.
fn apply_local_message_preview(
	state: &mut State,
	context: &ExtensionContext,
	preview: extensions::LocalMessage,
) {
	if context.is_current(state)
		&& let Some(channel) = context.channel
		&& (preview.channel_id.is_empty()
			|| preview.channel_id.parse::<u64>().ok() == Some(channel.0))
	{
		state.push_local_message(channel, preview.content);
	}
}

fn shown_signature(event: &MessageEvent) -> Option<(model::Id, u64)> {
	use std::hash::{DefaultHasher, Hash, Hasher};
	if event.kind != extensions::MessageEventKind::Shown {
		return None;
	}
	let mut signature = DefaultHasher::new();
	event.content.hash(&mut signature);
	Some((
		model::Id(event.message_id.parse().ok()?),
		signature.finish(),
	))
}

/// Whether the user started the run of `input`, rather than an event or a draft hook.
fn user_run(input: &Invocation) -> bool {
	input.message_event.is_none() && input.app_event.is_none() && input.hook.is_none()
}

/// Whether `input` holds app data, a message or a menu target copied under the user's current
/// access, unlike the user's own draft, form values and the plugin's storage.
fn access_bound(input: &Invocation) -> bool {
	input.app.is_some()
		|| input.queries.is_some()
		|| input.messaging_settings.is_some()
		|| input.guild_folders.is_some()
		|| input.selected_message.is_some()
		|| input.selected_message_ref.is_some()
		|| input.menu_target.is_some()
		|| input.message_event.is_some()
		|| input.app_event.is_some()
		|| input.action_result.is_some()
}

/// The (channel, message) IDs of the message a message action ran on.
fn chosen_key(input: &Invocation) -> Option<(String, String)> {
	input
		.selected_message_ref
		.as_ref()
		.map(|reference| (reference.channel_id.clone(), reference.message_id.clone()))
}

/// Notes that `runs` lost an answer and returns whether any of them has to say so.
fn note_lost(messaging: &mut ui::MessagingUi, runs: &[(String, RunKey)]) -> bool {
	runs.iter().fold(false, |say, (id, run)| {
		messaging.extensions.note_lost(id, run) || say
	})
}

/// Says that an access change discarded web requests: in the window or page `waiting` for them,
/// or as a notice when none is open.
fn report_access_loss(messaging: &mut ui::MessagingUi, waiting: bool) {
	let message = ui::i18n::translate("extensions-ui-result-discarded-access");
	if waiting {
		messaging.extensions.report_error(message);
	} else {
		messaging
			.extensions
			.notify(ui::design::Level::Warning, message);
	}
}

/// The message a message action ran on has not been deleted in the open conversation
/// meanwhile. Deletions elsewhere are checked by `Bridge::chosen_message_deleted`;
/// alternatives are checked again against the loaded message before they apply.
fn chosen_message_current(state: &State, input: &Invocation) -> bool {
	input
		.selected_message_ref
		.as_ref()
		.and_then(|reference| reference.message_id.parse().ok())
		.is_some_and(|id| !state.timeline.is_deleted(model::Id(id)))
}

/// Discards late results if their triggering message changed, was deleted or left scope.
fn alternative_origin_current(state: &State, input: &Invocation) -> bool {
	let matches = || {
		if let Some(event) = &input.message_event {
			let id = model::Id(event.message_id.parse().ok()?);
			let message = crate::extension_events::loaded_text(state, id)?;
			return Some(event.content.as_deref()? == message.content);
		}
		let reference = input.selected_message_ref.as_ref()?;
		let id = model::Id(reference.message_id.parse().ok()?);
		let message = crate::extension_events::loaded_text(state, id)?;
		Some(input.selected_message.as_deref()? == message.display_text())
	};
	matches().unwrap_or(false)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn tick_pending_tracks_the_current_job_and_color_blending_is_continuous() {
		let mut bridge = Bridge::default();
		bridge.pending.insert(
			1,
			Pending {
				catalog: false,
				theme_save: false,
				generation: 7,
				cleanup: false,
				reconcile: false,
				preview: None,
				invocation: None,
				tick: Some("rainbow".into()),
			},
		);
		assert!(bridge.tick_pending(7, "rainbow"));
		assert!(!bridge.tick_pending(8, "rainbow"));
		assert_eq!(
			lerp_hex("#000000", "#ffffff", 0.5).as_deref(),
			Some("#808080")
		);
	}

	fn message_events_fixture() -> (Bridge, State, MessageEvent) {
		let state = test_support::demo_state();
		let manifest = serde_json::from_str(include_str!(
			"../../../examples/extensions/message-counter/manifest.json"
		))
		.unwrap();
		let installed = InstalledExtension {
			background_image: None,
			cover_image: None,
			local_theme: false,
			active_theme: false,
			manifest,
			theme: None,
			reviewed: false,
			sha256: "a".repeat(64),
			download_bytes: 1,
			error: None,
			preserve_deleted_messages: false,
			image_sharing: false,
			rich_presence: None,
			interface_tweaks: Vec::new(),
			interface_ui: None,
			start_screen: None,
		};
		let bridge = Bridge {
			scope: Some((
				state.generation,
				Some(state.user.as_ref().unwrap().id.0.to_string()),
			)),
			installed: vec![installed],
			..Default::default()
		};
		let event = MessageEvent {
			kind: extensions::MessageEventKind::Create,
			channel_id: state.selected.unwrap().0.to_string(),
			message_id: "2".into(),
			author_id: Some("3".into()),
			content: Some("Synthetic message".into()),
		};
		assert!(bridge.has_message_events(&state));
		(bridge, state, event)
	}

	/// Local previews are dismissible and cannot move to a different conversation.
	#[test]
	fn local_message_preview_stays_in_its_invocation_context() {
		let (_, mut state, _) = message_events_fixture();
		let context = ExtensionContext::capture(&state, false);
		let preview = |channel_id: String| extensions::LocalMessage {
			channel_id,
			content: "private preview".into(),
		};
		let timeline_len = state.timeline.len();
		apply_local_message_preview(&mut state, &context, preview(u64::MAX.to_string()));
		assert!(state.interactions.ephemeral.is_empty());
		apply_local_message_preview(&mut state, &context, preview(String::new()));
		let rows = &state.interactions.ephemeral;
		assert_eq!(rows.len(), 1);
		assert_eq!(rows[0].content, "private preview");
		assert_eq!(Some(rows[0].author.id), state.user.as_ref().map(|u| u.id));
		assert_eq!(state.timeline.len(), timeline_len);
		let id = rows[0].id;
		state.expire_interaction(Instant::now());
		assert_eq!(state.interactions.ephemeral[0].id, id);
		state.dismiss_ephemeral(id);
		state.selected = None;
		apply_local_message_preview(&mut state, &context, preview(String::new()));
		assert!(state.interactions.ephemeral.is_empty());
	}

	/// Accepted reactive output reaches the real command queue once, without a foreground click.
	#[test]
	fn reactive_notification_change_reaches_the_command_queue_once() {
		let (mut bridge, mut state, event) = message_events_fixture();
		bridge.installed[0]
			.manifest
			.capabilities
			.extend([Capability::ChannelControl, Capability::BackgroundEffects]);
		let mut messaging = ui::MessagingUi::default();
		bridge.entries(&mut messaging);
		let ctx = egui::Context::default();
		let id = bridge.installed[0].manifest.id.clone();
		let invocation = Invocation {
			action: "message-event".into(),
			message_event: Some(Box::new(event)),
			..Default::default()
		};
		let context = ExtensionContext::capture(&state, false);
		let mut output = extensions::Output {
			background_effects: vec![extensions::HostEffect::AppAction {
				action: extensions::AppAction::SetServerNotifications {
					guild_id: "10".into(),
					level: Some(1),
					muted: None,
					suppress_everyone: Some(true),
					suppress_roles: Some(true),
				},
			}],
			..Default::default()
		};
		bridge.apply_invoked(
			&ctx,
			&state,
			&mut messaging,
			&id,
			&mut output,
			(invocation, context, None),
		);
		let mut notification_commands = || {
			let mut count = 0;
			ctx.run_ui(egui::RawInput::default(), |ui| {
				count += messaging
					.show(ui, &mut state)
					.into_iter()
					.filter(|command| {
						matches!(
							command,
							client_core::Command::ServerAction {
								action: client_core::server_actions::Action::Notifications {
									guild: model::Id(10),
									..
								},
								..
							}
						)
					})
					.count();
			})
			.drop_without_applying_deltas();
			count
		};
		assert_eq!(notification_commands(), 1);
		assert_eq!(notification_commands(), 0);
	}

	#[test]
	fn shown_events_only_go_to_granted_providers_once_per_text() {
		let (mut bridge, state, mut event) = message_events_fixture();
		event.kind = extensions::MessageEventKind::Shown;
		bridge.message_event(&state, event.clone());
		assert!(bridge.message_events.is_empty());
		bridge.installed[0]
			.manifest
			.capabilities
			.push(Capability::MessageAlternatives);
		bridge.message_event(&state, event.clone());
		bridge.message_event(&state, event.clone());
		assert_eq!(bridge.message_events.len(), 1);
		event.content = Some("Edited synthetic message".into());
		bridge.message_event(&state, event.clone());
		assert_eq!(bridge.message_events.len(), 2);
		// Viewport events stop at half the queue, silently, so live changes still fit.
		for id in 10..10 + MAX_MESSAGE_EVENTS as u64 {
			event.message_id = id.to_string();
			bridge.message_event(&state, event.clone());
		}
		assert_eq!(bridge.message_events.len(), MAX_MESSAGE_EVENTS / 2);
		assert!(!bridge.message_events_dropped);
		event.kind = extensions::MessageEventKind::Create;
		bridge.message_event(&state, event);
		assert_eq!(bridge.message_events.len(), MAX_MESSAGE_EVENTS / 2 + 1);
		assert!(!bridge.message_events_dropped);
	}

	#[test]
	fn discarded_shown_events_can_be_delivered_after_access_recovers() {
		let (mut bridge, state, mut event) = message_events_fixture();
		bridge.installed[0]
			.manifest
			.capabilities
			.push(Capability::MessageAlternatives);
		event.kind = extensions::MessageEventKind::Shown;
		bridge.message_event(&state, event.clone());
		assert_eq!(bridge.message_events.len(), 1);
		bridge.access_changed(&mut ui::MessagingUi::default());
		assert!(bridge.message_events.is_empty());
		bridge.message_event(&state, event);
		assert_eq!(bridge.message_events.len(), 1);
	}

	#[test]
	fn refresh_allows_cancelled_shown_text_to_retry_but_keeps_delivered_text() {
		let (mut bridge, state, mut interrupted) = message_events_fixture();
		let plugin = &mut bridge.installed[0].manifest;
		plugin.capabilities.push(Capability::MessageAlternatives);
		let plugin_id = plugin.id.clone();
		bridge.host = Some(ExtensionHost::new(Default::default()));
		interrupted.kind = extensions::MessageEventKind::Shown;
		let delivered = MessageEvent {
			message_id: "4".into(),
			..interrupted.clone()
		};
		bridge.shown_seen.insert(
			plugin_id.clone(),
			BTreeMap::from([shown_signature(&delivered).unwrap()]),
		);
		bridge.pending.insert(
			1,
			Pending {
				catalog: false,
				theme_save: false,
				generation: state.generation,
				cleanup: false,
				reconcile: false,
				preview: None,
				tick: None,
				invocation: Some((
					plugin_id,
					Invocation {
						message_event: Some(Box::new(interrupted.clone())),
						..Default::default()
					},
					ExtensionContext::capture(&state, false),
				)),
			},
		);
		bridge.message_event(&state, interrupted.clone());
		assert!(bridge.message_events.is_empty());
		bridge.cancel_background_for_request(
			&ExtensionRequest::RefreshCatalog,
			&mut ui::MessagingUi::default(),
		);
		bridge.message_event(&state, delivered);
		assert!(bridge.message_events.is_empty());
		bridge.message_event(&state, interrupted.clone());
		assert!(matches!(
			&bridge.message_events.front().unwrap().event,
			ReactiveEvent::Message(event) if event == &interrupted
		));
	}

	/// Typing coalesces until the pause and changing drafts invalidates queued work.
	#[test]
	fn draft_status_debounces_and_drops_old_edits() {
		let (mut bridge, mut state, _) = message_events_fixture();
		let manifest = &mut bridge.installed[0].manifest;
		manifest.capabilities.extend([
			Capability::Composer,
			Capability::ComposerStatus,
			Capability::AppContext,
		]);
		manifest.actions.push(extensions::Action {
			id: "draft".into(),
			label: "Draft status".into(),
			surface: Surface::Draft,
			icon: None,
			placement: None,
			menu: None,
			toggle: false,
			icon_on: None,
			needs_draft: false,
		});
		let id = manifest.id.clone();
		let channel = state.selected.unwrap();
		assert!(state.can_send(channel));
		let ctx = egui::Context::default();
		let mut messaging = ui::MessagingUi::default();
		let now = Instant::now();
		bridge.queue_draft_status(&ctx, &state, &mut messaging, now);
		assert!(bridge.message_events.is_empty());
		state.drafts.insert(channel, "new draft".into());
		let changed = now + Duration::from_millis(100);
		bridge.queue_draft_status(&ctx, &state, &mut messaging, changed);
		bridge.queue_draft_status(&ctx, &state, &mut messaging, now + DRAFT_STATUS_DELAY);
		assert!(bridge.message_events.is_empty());
		bridge.queue_draft_status(&ctx, &state, &mut messaging, changed + DRAFT_STATUS_DELAY);
		assert_eq!(bridge.message_events.len(), 1);
		assert_eq!(
			bridge.message_events[0].context.draft.as_deref(),
			Some("new draft")
		);
		// Foreground work can clear the queued hook. An unchanged draft must still be retried.
		bridge.message_events.clear();
		bridge.queue_draft_status(&ctx, &state, &mut messaging, changed + DRAFT_STATUS_DELAY);
		assert_eq!(bridge.message_events.len(), 1);
		// An access change removes an app-using plugin's status, so it must be requested again.
		bridge.message_events.clear();
		bridge.draft_status_completed.insert(id);
		bridge.queue_draft_status(&ctx, &state, &mut messaging, changed + DRAFT_STATUS_DELAY);
		assert!(bridge.message_events.is_empty());
		bridge.access_changed(&mut messaging);
		bridge.queue_draft_status(&ctx, &state, &mut messaging, changed + DRAFT_STATUS_DELAY);
		assert_eq!(bridge.message_events.len(), 1);
		state.drafts.insert(channel, "newer draft".into());
		bridge.queue_draft_status(&ctx, &state, &mut messaging, changed + DRAFT_STATUS_DELAY);
		assert!(bridge.message_events.is_empty());
	}

	#[test]
	fn stale_draft_completion_does_not_consume_the_replacement_draft() {
		let (mut bridge, mut state, _) = message_events_fixture();
		let channel = state.selected.unwrap();
		state.drafts.insert(channel, "old draft".into());
		let old = ExtensionContext::capture(&state, true);
		state.drafts.insert(channel, "new draft".into());
		let new = ExtensionContext::capture(&state, true);
		let id = bridge.installed[0].manifest.id.clone();
		let ctx = egui::Context::default();
		let mut messaging = ui::MessagingUi::default();
		let input = || Invocation {
			hook: Some(extensions::Hook::Draft),
			..Default::default()
		};
		let mut stale = extensions::Output {
			composer_status: Some("stale".into()),
			..Default::default()
		};
		bridge.apply_invoked(
			&ctx,
			&state,
			&mut messaging,
			&id,
			&mut stale,
			(input(), old, None),
		);
		assert!(!bridge.draft_status_completed.contains(&id));
		assert_eq!(stale.composer_status.as_deref(), Some("stale"));
		let mut current = extensions::Output {
			composer_status: Some("current".into()),
			..Default::default()
		};
		bridge.apply_invoked(
			&ctx,
			&state,
			&mut messaging,
			&id,
			&mut current,
			(input(), new, None),
		);
		assert!(bridge.draft_status_completed.contains(&id));
		assert!(current.composer_status.is_none());
	}

	#[test]
	fn custom_presence_requires_capability_and_clears_with_disable_error_and_logout() {
		let (mut bridge, _, _) = message_events_fixture();
		bridge.installed[0].rich_presence = Some(Box::new(extensions::CustomRichPresence {
			application_id: "123".into(),
			name: "Synthetic".into(),
			..Default::default()
		}));
		assert!(bridge.rich_presence().is_none());
		bridge.installed[0]
			.manifest
			.capabilities
			.push(Capability::RichPresence);
		assert_eq!(bridge.rich_presence().unwrap().name, "Synthetic");
		let id = bridge.installed[0].manifest.id.clone();
		bridge.disabled.insert(id.clone());
		assert!(bridge.rich_presence().is_none());
		bridge.disabled.remove(&id);
		bridge.installed[0].error = Some("Failed".into());
		assert!(bridge.rich_presence().is_none());
		bridge.installed[0].error = None;
		let _ = bridge.logout(&egui::Context::default());
		assert!(bridge.rich_presence().is_none());
	}

	/// Checks that plugin tweaks need the capability and switch off when the plugin is
	/// disabled, fails or the account logs out.
	#[test]
	fn interface_tweaks_require_capability_and_clear_with_disable_error_and_logout() {
		use extensions::InterfaceTweak;
		let (mut bridge, _, _) = message_events_fixture();
		bridge.installed[0].interface_tweaks = vec![InterfaceTweak::ExpandedRoles];
		assert!(bridge.interface_tweaks().is_empty());
		bridge.installed[0]
			.manifest
			.capabilities
			.push(Capability::InterfaceTweaks);
		assert_eq!(
			bridge.interface_tweaks(),
			[InterfaceTweak::ExpandedRoles].into()
		);
		let id = bridge.installed[0].manifest.id.clone();
		bridge.disabled.insert(id.clone());
		assert!(bridge.interface_tweaks().is_empty());
		bridge.disabled.remove(&id);
		bridge.installed[0].error = Some("Failed".into());
		assert!(bridge.interface_tweaks().is_empty());
		bridge.installed[0].error = None;
		let _ = bridge.logout(&egui::Context::default());
		assert!(bridge.interface_tweaks().is_empty());
	}

	/// Checks that a plugin interface needs the capability, names its owning plugin, and
	/// clears when the plugin is disabled, fails or the account logs out.
	#[test]
	fn plugin_interface_requires_capability_and_clears_with_disable_error_and_logout() {
		let (mut bridge, _, _) = message_events_fixture();
		let tree = extensions::InterfaceUi {
			nodes: Vec::new(),
			window: Some(extensions::InterfaceWindow::Call),
			..Default::default()
		};
		bridge.installed[0].interface_ui = Some(tree.clone());
		assert!(bridge.plugin_interface().is_none());
		bridge.installed[0]
			.manifest
			.capabilities
			.push(Capability::InterfaceUi);
		let id = bridge.installed[0].manifest.id.clone();
		assert_eq!(
			bridge.plugin_interface(),
			Some(ui::PluginInterface {
				plugin: id.clone(),
				tree,
			})
		);
		bridge.disabled.insert(id.clone());
		assert!(bridge.plugin_interface().is_none());
		bridge.disabled.remove(&id);
		bridge.installed[0].error = Some("Failed".into());
		assert!(bridge.plugin_interface().is_none());
		bridge.installed[0].error = None;
		let _ = bridge.logout(&egui::Context::default());
		assert!(bridge.plugin_interface().is_none());
	}

	/// Checks the device start screen across a restart: an image screen reloads, it needs the
	/// capability, the lowest plugin id wins, a result without one keeps it, the owner's `null`
	/// hands it to the next plugin, and disabling the last owner removes the saved file.
	#[test]
	fn start_screen_persists_lowest_id_wins_and_clears_on_disable() {
		use crate::extension_start_screen::DeviceStartScreen;
		let (mut bridge, _, _) = message_events_fixture();
		let mut nonce = [0; 8];
		getrandom::fill(&mut nonce).unwrap();
		let root = std::env::temp_dir().join(format!(
			"serein-start-screen-test-{}",
			u64::from_le_bytes(nonce)
		));
		let ctx = egui::Context::default();
		let saved = || {
			DeviceStartScreen::load(&root, &ctx)
				.current()
				.and_then(|screen| screen.screen().title.clone())
		};
		let screen = |title: &str| {
			Some(Some(extensions::StartScreen {
				images: vec![extensions::StartImage {
					width: 2,
					height: 2,
					palette: vec!["#33aa55".into()],
					frames: vec!["bA==".into()],
					fps: 12,
					cell: 3,
				}],
				title: Some(title.into()),
				..Default::default()
			}))
		};
		let refresh = |bridge: &mut Bridge| {
			bridge.refresh_start_screen();
			bridge.start_screen.settle();
		};
		bridge.start_screen = DeviceStartScreen::load(&root, &ctx);
		bridge.start_screen_loaded = true;
		bridge.installed[0].start_screen = screen("Counter");
		refresh(&mut bridge);
		assert_eq!(saved(), None, "the capability is required");
		bridge.installed[0]
			.manifest
			.capabilities
			.push(Capability::StartScreen);
		let mut lower = bridge.installed[0].clone();
		lower.manifest.id = "aaa-loader".into();
		lower.start_screen = screen("Loader");
		bridge.installed.push(lower);
		refresh(&mut bridge);
		assert_eq!(saved().as_deref(), Some("Loader"), "lowest plugin id wins");
		bridge.installed[1].start_screen = None;
		refresh(&mut bridge);
		assert_eq!(saved().as_deref(), Some("Loader"), "omitted keeps it");
		bridge.installed[1].start_screen = Some(None);
		refresh(&mut bridge);
		assert_eq!(saved().as_deref(), Some("Counter"), "null hands it on");
		// A screen another account's plugin left behind: this account's candidate always
		// takes over, even with a higher plugin id.
		let foreign = screen("Foreign");
		bridge
			.start_screen
			.reconcile("foreign-account", [("aaa-foreign", &foreign)].into_iter());
		refresh(&mut bridge);
		assert_eq!(
			saved().as_deref(),
			Some("Counter"),
			"the current account wins"
		);
		bridge.disabled.insert("message-counter".into());
		refresh(&mut bridge);
		assert_eq!(saved(), None, "disabling the owner clears it");
		let _ = std::fs::remove_dir_all(&root);
	}

	/// Checks a granted interface plugin's host wiring without a shipped package: a manifest
	/// declaring the reserved `interface_click` action validates, a panel result combining an
	/// interface tree with dock and add-server and an effect parses and validates, the bridge
	/// publishes that tree for the plugin, and the follow-up app event carries the channel
	/// directory snapshot the tree is built from.
	#[test]
	fn granted_interface_plugin_result_publishes_its_tree() {
		let manifest = extensions::Manifest {
			api_version: extensions::API_VERSION,
			id: "interface-plugin".into(),
			name: "Interface plugin".into(),
			version: "1.0.0".into(),
			author: "Serein contributors".into(),
			license: "MIT".into(),
			source: "https://example.org/source".into(),
			kind: extensions::ExtensionKind::Plugin,
			capabilities: vec![
				Capability::InterfaceUi,
				Capability::AppEvents,
				Capability::ChannelDirectory,
				Capability::MessageSend,
			],
			actions: vec![
				extensions::Action {
					id: "activate".into(),
					label: "Activate".into(),
					surface: Surface::Activation,
					icon: None,
					placement: None,
					menu: None,
					toggle: false,
					icon_on: None,
					needs_draft: false,
				},
				extensions::Action {
					id: extensions::INTERFACE_CLICK_ACTION.into(),
					label: "Interface row".into(),
					surface: Surface::Panel,
					icon: None,
					placement: None,
					menu: None,
					toggle: false,
					icon_on: None,
					needs_draft: false,
				},
				extensions::Action {
					id: "app-event".into(),
					label: "Observe".into(),
					surface: Surface::AppEvent,
					icon: None,
					placement: None,
					menu: None,
					toggle: false,
					icon_on: None,
					needs_draft: false,
				},
			],
			network_hosts: Vec::new(),
		};
		manifest
			.validate()
			.expect("manifest with the reserved row action validates");
		let result: extensions::Output = serde_json::from_str(
			r#"{
				"interface_ui": {
					"nodes": [{"id": "channel:25", "icon": "speaker", "text": "Room 3,5"}],
					"dock": [{"id": "server:10", "label": "Voice club", "guild_id": "10", "selected": true}],
					"add_server": true
				},
				"effects": [{
					"type": "app_action",
					"action": {"type": "send_message", "channel_id": "20", "content": "Room open"}
				}]
			}"#,
		)
		.expect("combined interface and effects result parses");
		let click = Invocation {
			action: extensions::INTERFACE_CLICK_ACTION.into(),
			values: [("id".into(), "channel:25".into())].into(),
			..Default::default()
		};
		result
			.validate(&manifest, &click)
			.expect("combined result passes host validation");
		let tree = result.interface_ui.clone().expect("result restates a tree");
		assert_eq!(tree.dock.len(), 1);
		assert!(tree.add_server);
		let (mut bridge, _, _) = message_events_fixture();
		bridge.installed[0].manifest = manifest.clone();
		bridge.installed[0].interface_ui = Some(tree.clone());
		assert_eq!(
			bridge.plugin_interface().map(|shown| shown.tree),
			Some(tree)
		);
		// The follow-up app event carries the channel directory the tree is built from.
		// Directories are snapshotted only while connected, as in a live session.
		let mut state = test_support::voice_demo_state();
		state.gateway_connected = true;
		let messaging = ui::MessagingUi::default();
		let mut invocation = Invocation {
			action: "app-event".into(),
			app_event: Some(AppEventKind::Ready),
			..Default::default()
		};
		attach_app_data(
			&mut invocation,
			&state,
			&messaging,
			&manifest,
			bridge.installed[0].interface_ui.as_ref(),
		);
		let names: Vec<&str> = invocation
			.app
			.as_ref()
			.and_then(|app| app.channels.as_ref())
			.map(|directory| {
				directory
					.items
					.iter()
					.map(|channel| channel.name.as_str())
					.collect()
			})
			.unwrap_or_default();
		assert!(
			names.contains(&"Room 3,5"),
			"voice channels listed in the snapshot: {names:?}"
		);
	}

	/// Drives an interface plugin's invocation result through the host's `Event::Invoked`
	/// path rather than a hand-seeded entry: the result's tree replaces the published
	/// interface, its start screen persists to the device file with its owner, a later
	/// result without either restores the layout and clears the file, and a row click that
	/// only restates the interface still republishes its tree.
	#[test]
	fn invoked_interface_result_replaces_the_tree_and_persists_the_start_screen() {
		use crate::extension_start_screen::DeviceStartScreen;
		let manifest = extensions::Manifest {
			api_version: extensions::API_VERSION,
			id: "interface-plugin".into(),
			name: "Interface plugin".into(),
			version: "1.0.0".into(),
			author: "Serein contributors".into(),
			license: "MIT".into(),
			source: "https://example.org/source".into(),
			kind: extensions::ExtensionKind::Plugin,
			capabilities: vec![Capability::InterfaceUi, Capability::StartScreen],
			actions: vec![
				extensions::Action {
					id: "activate".into(),
					label: "Activate".into(),
					surface: Surface::Activation,
					icon: None,
					placement: None,
					menu: None,
					toggle: false,
					icon_on: None,
					needs_draft: false,
				},
				extensions::Action {
					id: extensions::INTERFACE_CLICK_ACTION.into(),
					label: "Interface row".into(),
					surface: Surface::Panel,
					icon: None,
					placement: None,
					menu: None,
					toggle: false,
					icon_on: None,
					needs_draft: false,
				},
			],
			network_hosts: Vec::new(),
		};
		manifest.validate().unwrap();
		let mut output: extensions::Output = serde_json::from_str(
			r##"{
				"interface_ui": {"nodes": [{"id": "channel:25", "icon": "speaker", "text": "Room 3,5"}]},
				"start_screen": {
					"images": [{"width": 2, "height": 2, "palette": ["#33aa55"], "frames": ["bA=="], "fps": 12, "cell": 3}],
					"title": "Driven"
				}
			}"##,
		)
		.unwrap();
		let invocation = Invocation {
			action: "activate".into(),
			..Default::default()
		};
		output.validate(&manifest, &invocation).unwrap();
		let (mut bridge, state, _) = message_events_fixture();
		bridge.installed[0].manifest = manifest.clone();
		let id = bridge.installed[0].manifest.id.clone();
		let mut nonce = [0; 8];
		getrandom::fill(&mut nonce).unwrap();
		let root = std::env::temp_dir().join(format!(
			"serein-invoked-start-screen-test-{}",
			u64::from_le_bytes(nonce)
		));
		let ctx = egui::Context::default();
		let saved = || {
			DeviceStartScreen::load(&root, &ctx)
				.current()
				.and_then(|screen| screen.screen().title.clone())
		};
		bridge.start_screen = DeviceStartScreen::load(&root, &ctx);
		bridge.start_screen_loaded = true;
		let mut messaging = ui::MessagingUi::default();
		bridge.apply_invoked(
			&ctx,
			&state,
			&mut messaging,
			&id,
			&mut output,
			(invocation, ExtensionContext::panel(&state), None),
		);
		bridge.start_screen.settle();
		let published = bridge
			.plugin_interface()
			.expect("the result's tree publishes");
		assert_eq!(published.plugin, id);
		assert_eq!(published.tree.nodes.len(), 1);
		assert_eq!(
			saved().as_deref(),
			Some("Driven"),
			"the start screen persists"
		);
		// A later result with neither field restores the normal layout and clears the file.
		let mut cleared: extensions::Output =
			serde_json::from_str(r#"{"start_screen": null}"#).unwrap();
		bridge.apply_invoked(
			&ctx,
			&state,
			&mut messaging,
			&id,
			&mut cleared,
			(
				Invocation {
					action: "activate".into(),
					..Default::default()
				},
				ExtensionContext::panel(&state),
				None,
			),
		);
		bridge.start_screen.settle();
		assert!(bridge.plugin_interface().is_none(), "no tree, no interface");
		assert_eq!(saved(), None, "null clears the device file");
		// A row click that only restates a tree leaves no result to review.
		let mut row: extensions::Output = serde_json::from_str(
			r#"{"interface_ui": {"nodes": [{"id": "channel:25", "text": "Room 3,5"}]}}"#,
		)
		.unwrap();
		let click = Invocation {
			action: extensions::INTERFACE_CLICK_ACTION.into(),
			..Default::default()
		};
		row.validate(&manifest, &click).unwrap();
		bridge.apply_invoked(
			&ctx,
			&state,
			&mut messaging,
			&id,
			&mut row,
			(click, ExtensionContext::panel(&state), None),
		);
		assert_eq!(
			bridge
				.plugin_interface()
				.map(|shown| shown.tree.nodes.len()),
			Some(1),
			"a silent row still restates the tree"
		);
		let _ = std::fs::remove_dir_all(&root);
	}

	#[test]
	fn extension_app_events_coalesce_and_share_message_queue_limits() {
		let (mut bridge, mut state, event) = message_events_fixture();
		let mut messaging = ui::MessagingUi::default();
		bridge.installed[0]
			.manifest
			.capabilities
			.push(Capability::AppEvents);
		bridge.installed[0]
			.manifest
			.actions
			.push(extensions::Action {
				id: "app-event".into(),
				label: "Observe".into(),
				surface: Surface::AppEvent,
				icon: None,
				placement: None,
				menu: None,
				toggle: false,
				icon_on: None,
				needs_draft: false,
			});
		bridge.app_events(&state, &messaging);
		assert_eq!(bridge.message_events.len(), 1);
		assert!(matches!(
			bridge.message_events[0].event,
			ReactiveEvent::App(AppEventKind::Ready)
		));
		bridge.app_events(&state, &messaging);
		assert_eq!(bridge.message_events.len(), 1);
		messaging.reading_preferences.zoom_percent = 110;
		bridge.app_events(&state, &messaging);
		assert_eq!(bridge.message_events.len(), 1);
		assert!(matches!(
			bridge.message_events[0].event,
			ReactiveEvent::App(AppEventKind::Settings)
		));
		bridge.access_changed(&mut messaging);
		state.gateway_connected = false;
		bridge.app_events(&state, &messaging);
		assert!(matches!(
			bridge.message_events[0].event,
			ReactiveEvent::App(AppEventKind::Connection)
		));
		state.gateway_connected = true;
		bridge.app_events(&state, &messaging);
		for _ in 0..MAX_MESSAGE_EVENTS {
			bridge.message_event(&state, event.clone());
		}
		assert_eq!(bridge.message_events.len(), MAX_MESSAGE_EVENTS);
		assert!(bridge.message_events_dropped);
		bridge
			.disabled
			.insert(bridge.installed[0].manifest.id.clone());
		bridge.app_events(&state, &messaging);
		assert!(bridge.app_key.is_none());
		bridge.access_changed(&mut messaging);
		assert!(bridge.message_events.is_empty());
	}

	#[test]
	fn data_events_are_opt_in_granted_and_coalesce_per_kind() {
		let (mut bridge, state, _) = message_events_fixture();
		let messaging = ui::MessagingUi::default();
		let manifest = &mut bridge.installed[0].manifest;
		manifest.capabilities.extend([
			Capability::AppEvents,
			Capability::Members,
			Capability::Presence,
		]);
		manifest.actions.push(extensions::Action {
			id: "data-event".into(),
			label: "Observe".into(),
			surface: Surface::AppEvent,
			icon: None,
			placement: None,
			menu: None,
			toggle: false,
			icon_on: None,
			needs_draft: false,
		});
		bridge.app_events(&state, &messaging);
		bridge.message_events.clear();
		let envelope = client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::Members(model::MemberList {
				guild: Some(model::Id(10)),
				channel: state.selected.unwrap(),
				request: state.member_request,
				slots: Vec::new(),
				start: 0,
				lazy: false,
				groups: Vec::new(),
				ranges: Vec::new(),
				total: 0,
				freshness: model::Freshness::Fresh,
			}),
		};
		let changes = crate::extension_data_events::Changes::capture(&state, &envelope);
		bridge.data_changed(changes);
		bridge.app_events(&state, &messaging);
		assert_eq!(bridge.message_events.len(), 1);
		assert!(matches!(
			bridge.message_events[0].event,
			ReactiveEvent::App(AppEventKind::Context)
		));
		bridge.message_events.clear();
		bridge.installed[0]
			.manifest
			.capabilities
			.push(Capability::DataEvents);
		for _ in 0..3 {
			bridge.data_changed(changes);
			bridge.app_events(&state, &messaging);
		}
		assert_eq!(bridge.message_events.len(), 2);
		assert!(matches!(
			bridge.message_events[0].event,
			ReactiveEvent::App(AppEventKind::Members)
		));
		assert!(matches!(
			bridge.message_events[1].event,
			ReactiveEvent::App(AppEventKind::Presence)
		));
		bridge.message_events.clear();
		bridge.installed[0]
			.manifest
			.capabilities
			.retain(|cap| *cap != Capability::Members);
		bridge.data_changed(changes);
		bridge.app_events(&state, &messaging);
		assert_eq!(bridge.message_events.len(), 1);
		assert!(matches!(
			bridge.message_events[0].event,
			ReactiveEvent::App(AppEventKind::Presence)
		));
	}

	#[test]
	fn selected_read_changes_are_observed_without_an_envelope() {
		let (mut bridge, mut state, _) = message_events_fixture();
		let messaging = ui::MessagingUi::default();
		let manifest = &mut bridge.installed[0].manifest;
		manifest.capabilities.extend([
			Capability::AppEvents,
			Capability::DataEvents,
			Capability::ReadState,
		]);
		manifest.actions.push(extensions::Action {
			id: "data-event".into(),
			label: "Observe".into(),
			surface: Surface::AppEvent,
			icon: None,
			placement: None,
			menu: None,
			toggle: false,
			icon_on: None,
			needs_draft: false,
		});
		let channel = state.selected.unwrap();
		state
			.apply_read_state(client_core::read_state::Event::Snapshot {
				entries: Some(vec![(channel, None, 3)]),
				version: None,
				partial: false,
			})
			.unwrap();
		bridge.app_events(&state, &messaging);
		bridge.message_events.clear();
		state
			.apply_read_state(client_core::read_state::Event::Ack {
				channel,
				message: Some(model::Id(99999)),
				manual: false,
				mention_count: Some(0),
				version: None,
			})
			.unwrap();
		bridge.app_events(&state, &messaging);
		assert_eq!(bridge.message_events.len(), 1);
		assert!(matches!(
			bridge.message_events[0].event,
			ReactiveEvent::App(AppEventKind::ReadState)
		));
		bridge.message_events.clear();
		bridge.app_events(&state, &messaging);
		assert!(bridge.message_events.is_empty());
	}

	#[test]
	fn message_event_queue_is_bounded_by_items_and_bytes() {
		let (mut bridge, state, mut event) = message_events_fixture();
		for _ in 0..MAX_MESSAGE_EVENTS + 1 {
			bridge.message_event(&state, event.clone());
		}
		assert_eq!(bridge.message_events.len(), MAX_MESSAGE_EVENTS);
		assert!(bridge.message_events_dropped);
		bridge.message_events.clear();
		bridge.message_events_dropped = false;
		event.content = Some("x".repeat(extensions::MAX_EVENT_CONTENT_BYTES));
		for _ in 0..4 {
			bridge.message_event(&state, event.clone());
		}
		assert_eq!(bridge.message_events.len(), 3);
		assert!(bridge.message_events_dropped);
		assert!(
			bridge
				.message_events
				.iter()
				.map(QueuedEvent::bytes)
				.sum::<usize>()
				<= MAX_MESSAGE_EVENT_BYTES
		);
		assert!(
			matches!(&bridge.message_events.front().unwrap().event, ReactiveEvent::Message(value) if *value == event)
		);
	}

	#[test]
	fn message_events_require_an_enabled_subscriber_in_the_current_scope() {
		for refusal in 0..7 {
			let (mut bridge, mut state, event) = message_events_fixture();
			match refusal {
				0 => bridge.installed.clear(),
				1 => bridge.installed[0].manifest.capabilities.clear(),
				2 => bridge.installed[0].manifest.actions.clear(),
				3 => bridge.installed[0].error = Some("Invalid package".into()),
				4 => {
					bridge.disabled.insert("message-counter".into());
				}
				5 => state.generation += 1,
				_ => bridge.scope.as_mut().unwrap().1 = Some("another-account".into()),
			}
			assert!(!bridge.has_message_events(&state));
			bridge.message_event(&state, event);
			assert!(bridge.message_events.is_empty());
		}
	}

	#[test]
	fn message_events_clear_when_conversation_session_or_access_changes() {
		for change in 0..4 {
			let (mut bridge, mut state, event) = message_events_fixture();
			bridge.message_event(&state, event);
			assert_eq!(bridge.message_events.len(), 1);
			match change {
				0 => state.selected = None,
				1 => state.generation += 1,
				2 => state.gateway_connected = false,
				_ => state.freshness = model::Freshness::Unavailable,
			}
			bridge.cancel_stale_message_events(&state);
			assert!(bridge.message_events.is_empty());
		}
		let (mut bridge, state, event) = message_events_fixture();
		bridge.message_event(&state, event);
		bridge.logout(&egui::Context::default()).unwrap();
		assert!(bridge.message_events.is_empty());
	}

	#[test]
	fn catalog_refresh_is_once_per_open_delayed_when_busy() {
		let mut bridge = Bridge::default();
		for page in [ExtensionKind::Theme, ExtensionKind::Plugin] {
			assert!(!bridge.refresh_catalog_on_open(Some(page), true));
			assert!(bridge.refresh_catalog_on_open(Some(page), false));
			assert!(!bridge.refresh_catalog_on_open(Some(page), false));
			assert!(!bridge.refresh_catalog_on_open(None, false));
			assert!(bridge.refresh_catalog_on_open(Some(page), false));
			assert!(!bridge.refresh_catalog_on_open(None, false));
		}
	}

	#[test]
	fn cancelled_import_cannot_replace_the_catalog_bytes_the_user_approved() {
		let package = extensions::parse_package(include_bytes!(
			"../../../extensions/themes/ocean.serein-extension"
		))
		.unwrap();
		let manifest = package.manifest;
		let id = manifest.id.clone();
		let imported = InstallSource::Local {
			path: PathBuf::from("original.serein-extension"),
			sha256: "a".repeat(64),
			manifest: manifest.clone(),
		};
		let catalog = CatalogEntry {
			description: String::new(),
			preview: None,
			manifest,
			sha256: "b".repeat(64),
			source_commit: "c".repeat(40),
			download_bytes: 100,
			release_url: "https://example.org/release.json".into(),
		};
		let starter = Starter {
			source: InstallSource::Bundled {
				bytes: b"synthetic",
				sha256: catalog.sha256.clone(),
				manifest: catalog.manifest.clone(),
			},
			theme: None,
			description: "Synthetic fixture",
			download_bytes: 100,
		};
		let mut bridge = Bridge {
			imported: Some(imported),
			starters: BTreeMap::from([(id.clone(), starter)]),
			catalog: BTreeMap::from([(id.clone(), catalog)]),
			..Default::default()
		};
		assert!(matches!(
			bridge.source_for(&id, &"b".repeat(64), true),
			Some(InstallSource::Bundled { .. })
		));
		bridge.starters.clear();
		assert!(matches!(
			bridge.source_for(&id, &"b".repeat(64), true),
			Some(InstallSource::Catalog(_))
		));
		assert!(matches!(
			bridge.source_for(&id, &"a".repeat(64), false),
			Some(InstallSource::Local { .. })
		));
		assert!(bridge.source_for(&id, &"a".repeat(64), true).is_none());
		assert!(bridge.source_for(&id, &"b".repeat(64), false).is_none());
		assert!(bridge.source_for(&id, &"d".repeat(64), true).is_none());
	}

	#[test]
	fn responses_to_deleted_chosen_messages_are_known_in_any_channel() {
		let mut bridge = Bridge::default();
		let mut messaging = ui::MessagingUi::default();
		let input = Invocation {
			selected_message_ref: Some(Box::new(extensions::SelectedMessageRef {
				channel_id: "7".into(),
				message_id: "9".into(),
				author_id: "1".into(),
				guild_id: None,
			})),
			..Default::default()
		};
		let others: Vec<_> = (100..2200).map(model::Id).collect();
		// No work runs on the message, so its deletion is only known while it is recent.
		bridge.messages_deleted(&mut messaging, model::Id(7), &[model::Id(9)]);
		assert!(bridge.chosen_message_deleted(&input));
		bridge.messages_deleted(&mut messaging, model::Id(7), &others);
		assert!(!bridge.chosen_message_deleted(&input));
		assert_eq!(bridge.recent_deletions.len(), MAX_RECENT_DELETIONS);
		// A run on it is pending: the deletion is kept, also past any number of others,
		// and a deletion in another channel with the same message ID does not count.
		let context = ExtensionContext::panel(&State::default());
		bridge.pending.insert(
			1,
			Pending {
				catalog: false,
				theme_save: false,
				generation: 0,
				cleanup: false,
				reconcile: false,
				preview: None,
				invocation: Some(("translate".into(), input.clone(), context)),
				tick: None,
			},
		);
		bridge.messages_deleted(&mut messaging, model::Id(8), &[model::Id(9)]);
		assert!(!bridge.chosen_message_deleted(&input));
		bridge.messages_deleted(&mut messaging, model::Id(7), &[model::Id(9)]);
		bridge.messages_deleted(&mut messaging, model::Id(7), &others);
		assert!(bridge.chosen_message_deleted(&input));
		assert_eq!(bridge.deleted_messages.len(), 1);
		// Its requests keep the record after the run itself finishes.
		bridge.pending.clear();
		bridge.watch_requests(&input, 2);
		bridge.request_reported(&input);
		assert!(bridge.fetch_refs.contains_key(&("7".into(), "9".into())));
		bridge.request_reported(&input);
		assert!(bridge.fetch_refs.is_empty());
		// Once nothing refers to it, the next deletion forgets it.
		bridge.messages_deleted(&mut messaging, model::Id(7), &[model::Id(10)]);
		assert!(!bridge.chosen_message_deleted(&input));
		// A click not yet handed to the plugin counts as work on its message.
		messaging
			.extensions
			.requests
			.push(ExtensionRequest::Invoke {
				id: "translate".into(),
				invocation: input.clone(),
				context: ExtensionContext::panel(&State::default()),
			});
		bridge.messages_deleted(&mut messaging, model::Id(7), &[model::Id(9)]);
		bridge.messages_deleted(&mut messaging, model::Id(7), &others);
		assert!(bridge.chosen_message_deleted(&input));
	}

	/// A chosen message deleted before the click, or while the requesting run still works, starts
	/// none of its requests, so its text is not sent and no response reruns the action on it.
	#[test]
	fn deletion_before_requests_start_keeps_them_from_starting() {
		for (before_click, open) in [(false, false), (true, false), (true, true)] {
			let (mut bridge, mut state, _) = message_events_fixture();
			let mut messaging = ui::MessagingUi::default();
			bridge.entries(&mut messaging);
			let ctx = egui::Context::default();
			let id = bridge.installed[0].manifest.id.clone();
			let invocation = Invocation {
				action: "translate".into(),
				selected_message_ref: Some(Box::new(extensions::SelectedMessageRef {
					channel_id: "7".into(),
					message_id: "9".into(),
					author_id: "1".into(),
					guild_id: None,
				})),
				..Default::default()
			};
			let context = ExtensionContext::capture(&state, false);
			assert!(context.is_current(&state));
			if !before_click {
				bridge.pending.insert(
					1,
					Pending {
						catalog: false,
						theme_save: false,
						generation: state.generation,
						cleanup: false,
						reconcile: false,
						preview: None,
						invocation: Some((id.clone(), invocation.clone(), context.clone())),
						tick: None,
					},
				);
			}
			// Search still lists the message after it went, in the open conversation or not.
			if open {
				state.timeline.delete(model::Id(9)).unwrap();
			} else {
				bridge.messages_deleted(&mut messaging, model::Id(7), &[model::Id(9)]);
			}
			bridge.pending.clear();
			let mut output = extensions::Output {
				panel: vec![extensions::Element::Heading {
					text: "Translating".into(),
				}],
				fetches: vec![extensions::FetchRequest {
					request_id: "r".into(),
					method: extensions::FetchMethod::Get,
					url: "https://example.org/".into(),
					headers: std::collections::BTreeMap::new(),
					body: None,
				}],
				local_message: Some(extensions::LocalMessage {
					channel_id: String::new(),
					content: "Translating: text".into(),
				}),
				..Default::default()
			};
			bridge.apply_invoked(
				&ctx,
				&state,
				&mut messaging,
				&id,
				&mut output,
				(invocation.clone(), context, None),
			);
			let run = RunKey::new(&invocation, None);
			assert!(!messaging.extensions.awaits_result(&id, &run));
			assert!(output.local_message.is_none());
			assert!(bridge.fetches.is_idle());
			assert!(bridge.fetch_refs.is_empty());
		}
	}

	/// A thread or channel change elsewhere cancels requests holding copied app data or a chosen
	/// message, and leaves one that only holds the user's draft alone.
	#[test]
	fn access_changes_cancel_only_requests_with_copied_data() {
		let draft = Invocation {
			action: "run".into(),
			composer: Some("draft".into()),
			..Default::default()
		};
		let app = Invocation {
			app: Some(Box::default()),
			..draft.clone()
		};
		let queries = Invocation {
			queries: Some(Box::default()),
			..draft.clone()
		};
		let message = Invocation {
			selected_message: Some("text".into()),
			..draft.clone()
		};
		for (invocation, kept) in [
			(draft, true),
			(app, false),
			(queries, false),
			(message, false),
		] {
			let (mut bridge, state, _) = message_events_fixture();
			let mut messaging = ui::MessagingUi::default();
			let id = bridge.installed[0].manifest.id.clone();
			let mut output = extensions::Output {
				fetches: vec![extensions::FetchRequest {
					request_id: "r".into(),
					method: extensions::FetchMethod::Get,
					url: "https://example.org/".into(),
					headers: std::collections::BTreeMap::new(),
					body: None,
				}],
				..Default::default()
			};
			bridge.apply_invoked(
				&egui::Context::default(),
				&state,
				&mut messaging,
				&id,
				&mut output,
				(invocation.clone(), ExtensionContext::panel(&state), None),
			);
			assert!(!bridge.fetches.is_idle());
			bridge.access_changed(&mut messaging);
			assert_eq!(bridge.fetches.next().is_some(), kept);
			// So does a click not yet handled, which could still send what it copied.
			let capabilities = &mut bridge.installed[0].manifest.capabilities;
			capabilities.clear();
			capabilities.push(Capability::Network);
			let click = ExtensionRequest::Invoke {
				id,
				invocation,
				context: ExtensionContext::panel(&state),
			};
			messaging.extensions.requests = vec![click];
			bridge.access_changed(&mut messaging);
			assert_eq!(!messaging.extensions.requests.is_empty(), kept);
		}
	}

	/// Running the same thing again keeps an earlier run that still works from sending requests or
	/// answering, and an answer whose chosen message went away while it was made is not shown.
	#[test]
	fn replaced_runs_and_answers_to_deleted_messages_are_discarded() {
		let (mut bridge, state, _) = message_events_fixture();
		let mut messaging = ui::MessagingUi::default();
		let input = |message: &str| Invocation {
			action: "translate".into(),
			selected_message_ref: Some(Box::new(extensions::SelectedMessageRef {
				channel_id: "7".into(),
				message_id: message.into(),
				author_id: "1".into(),
				guild_id: None,
			})),
			..Default::default()
		};
		for (token, message) in [(1, "9"), (2, "8"), (3, "9")] {
			bridge.pending.insert(
				token,
				Pending {
					catalog: false,
					theme_save: false,
					generation: state.generation,
					cleanup: false,
					reconcile: false,
					preview: None,
					invocation: Some((
						"words".into(),
						input(message),
						ExtensionContext::panel(&state),
					)),
					tick: None,
				},
			);
		}
		let run = RunKey::new(&input("9"), None);
		bridge.supersede(&mut messaging, "words", &run, 3);
		assert!(bridge.superseded.iter().eq([&1]));
		let mut discards = |bridge: &mut Bridge, input: &Invocation, fetching, superseded| {
			bridge.discards_finished(
				&state,
				&mut messaging,
				("words", input, None),
				fetching,
				superseded,
				false,
			)
		};
		let first = input("9");
		assert!(discards(&mut bridge, &first, true, true));
		assert!(!discards(&mut bridge, &first, true, false));
		// A replaced run without web requests still shows its result, as before.
		assert!(!discards(&mut bridge, &first, false, true));
		let answer = Invocation {
			fetch_result: Some(Box::new(extensions::FetchResult {
				request_id: "r".into(),
				status: Some(200),
				content_type: None,
				body: String::new(),
				error: None,
			})),
			..first
		};
		assert!(!discards(&mut bridge, &answer, false, false));
		// The deletion is noted by its own messaging state, as `discards` holds the other.
		let mut messaging = ui::MessagingUi::default();
		bridge.messages_deleted(&mut messaging, model::Id(7), &[model::Id(9)]);
		assert!(discards(&mut bridge, &answer, false, false));
	}

	/// A finished answer that waits for other windows to close goes when its chosen message is
	/// deleted or access to what it was made from changes; one made from the draft stays.
	#[test]
	fn waiting_answers_go_with_their_message_or_access() {
		let (mut bridge, state, _) = message_events_fixture();
		let mut messaging = ui::MessagingUi::default();
		let draft = Invocation {
			action: "translate".into(),
			..Default::default()
		};
		let chosen = Invocation {
			selected_message_ref: Some(Box::new(extensions::SelectedMessageRef {
				channel_id: "7".into(),
				message_id: "9".into(),
				author_id: "1".into(),
				guild_id: None,
			})),
			..draft.clone()
		};
		for deleted in [true, false] {
			for input in [&draft, &chosen] {
				messaging.extensions.present_response(
					"words".into(),
					input.clone(),
					ExtensionContext::panel(&state),
					extensions::Output::default(),
					None,
					&state,
				);
			}
			if deleted {
				bridge.messages_deleted(&mut messaging, model::Id(7), &[model::Id(9)]);
			} else {
				bridge.access_changed(&mut messaging);
			}
			let run = RunKey::new(&chosen, None);
			let left = messaging.extensions.drop_held(|_, _, _| true);
			assert_eq!(left.len(), 1);
			assert_ne!(left[0].1, run);
		}
	}

	/// Several lost answers of one run are reported once, whatever takes each of them: a deleted
	/// message, lost access or a response that no longer fits.
	#[test]
	fn a_run_reports_its_lost_answers_once() {
		let (mut bridge, state, _) = message_events_fixture();
		let ctx = egui::Context::default();
		let id = bridge.installed[0].manifest.id.clone();
		let context = ExtensionContext::panel(&state);
		let input = Invocation {
			action: "translate".into(),
			selected_message_ref: Some(Box::new(extensions::SelectedMessageRef {
				channel_id: "7".into(),
				message_id: "9".into(),
				author_id: "1".into(),
				guild_id: None,
			})),
			..Default::default()
		};
		let run = RunKey::new(&input, None);
		let request = |request_id: &str| extensions::FetchRequest {
			request_id: request_id.into(),
			method: extensions::FetchMethod::Get,
			url: "https://example.org/".into(),
			headers: std::collections::BTreeMap::new(),
			body: None,
		};
		for deleted_first in [false, true] {
			let mut messaging = ui::MessagingUi::default();
			bridge.entries(&mut messaging);
			let mut output = extensions::Output {
				fetches: vec![request("a"), request("b"), request("c")],
				..Default::default()
			};
			bridge.apply_invoked(
				&ctx,
				&state,
				&mut messaging,
				&id,
				&mut output,
				(input.clone(), context.clone(), None),
			);
			messaging.extensions.take_notices();
			// The first answer waits for a window while the others are still due.
			assert!(bridge.fetches.next().is_some());
			messaging.extensions.present_response(
				id.clone(),
				input.clone(),
				context.clone(),
				extensions::Output::default(),
				None,
				&state,
			);
			if deleted_first {
				bridge.messages_deleted(&mut messaging, model::Id(7), &[model::Id(9)]);
			} else {
				bridge.report_discarded(&mut messaging, &id, &input, None, false);
			}
			assert_eq!(messaging.extensions.take_notices().len(), 1);
			assert!(bridge.fetches.owes(&id, &run));
			bridge.access_changed(&mut messaging);
			assert!(!bridge.fetches.owes(&id, &run));
			assert!(messaging.extensions.take_notices().is_empty());
			// The same thing run again starts afresh.
			bridge.supersede(&mut messaging, &id, &run, 0);
			assert!(messaging.extensions.note_lost(&id, &run));
		}
	}

	/// A settings page run that finishes after the user opened another page sends nothing and
	/// leaves the page now loading alone.
	#[test]
	fn runs_for_a_left_settings_page_start_no_requests() {
		let (mut bridge, state, _) = message_events_fixture();
		let mut messaging = ui::MessagingUi::default();
		let ctx = egui::Context::default();
		let id = bridge.installed[0].manifest.id.clone();
		let page = {
			let action = &mut bridge.installed[0].manifest.actions[0];
			action.surface = extensions::Surface::Panel;
			action.id.clone()
		};
		bridge.entries(&mut messaging);
		messaging.extensions.open_settings(&ctx, &state, &id);
		let left = messaging.extensions.settings_load(&id);
		assert!(left.is_some());
		messaging.extensions.requests.clear();
		messaging.extensions.open_settings(&ctx, &state, &id);
		assert_ne!(messaging.extensions.settings_load(&id), left);
		let key = |load| {
			let input = Invocation {
				action: page.clone(),
				..Default::default()
			};
			RunKey::new(&input, load)
		};
		let current = left.map(|load| load + 1);
		let mut run = |from_settings: Option<u64>| {
			let waiting = extensions::Element::Heading {
				text: "Translating".into(),
			};
			let mut output = extensions::Output {
				panel: from_settings
					.is_none()
					.then_some(waiting)
					.into_iter()
					.collect(),
				fetches: vec![extensions::FetchRequest {
					request_id: "r".into(),
					method: extensions::FetchMethod::Get,
					url: "https://example.org/".into(),
					headers: std::collections::BTreeMap::new(),
					body: None,
				}],
				..Default::default()
			};
			let invocation = Invocation {
				action: page.clone(),
				..Default::default()
			};
			let started = RunKey::new(&invocation, from_settings);
			bridge.supersede(&mut messaging, &id, &started, 0);
			bridge.apply_invoked(
				&ctx,
				&state,
				&mut messaging,
				&id,
				&mut output,
				(invocation, ExtensionContext::panel(&state), from_settings),
			);
			(
				bridge.fetches.is_idle(),
				messaging.extensions.awaits_result(&id, &key(current)),
			)
		};
		assert_eq!(run(left), (true, true));
		// One started outside settings sends its requests, but its panel does not replace the page.
		assert_eq!(run(None), (false, true));
		// The current page's own run does start its requests.
		assert_eq!(run(current), (false, true));
		// Running the page's action again replaces the earlier run's requests.
		assert_eq!(run(current), (false, true));
		let answers = std::iter::from_fn(|| bridge.fetches.next());
		assert_eq!(answers.filter(|done| done.group.load == current).count(), 1);
		// Lost access cancels the page's next run with its app data; the page stops loading.
		let input = Invocation {
			action: page.clone(),
			app: Some(Box::default()),
			..Default::default()
		};
		bridge.pending.insert(
			1,
			Pending {
				catalog: false,
				theme_save: false,
				generation: state.generation,
				cleanup: false,
				reconcile: false,
				preview: None,
				invocation: Some((id.clone(), input, ExtensionContext::panel(&state))),
				tick: None,
			},
		);
		bridge.track_settings_job(1, current.unwrap());
		bridge.access_changed(&mut messaging);
		assert!(bridge.pending.is_empty());
		assert!(!messaging.extensions.awaits_result(&id, &key(current)));
	}
}
