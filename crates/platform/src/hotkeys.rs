//! Native global voice bindings, using the desktop portal on Wayland.
mod poll;

use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::HotKey};
use model::{
	KeyChord, KeybindAction, Keybinds,
	keybinds::{is_mouse_button, is_side_modifier},
};
#[cfg(target_os = "linux")]
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{
	Arc, Mutex, Weak,
	atomic::{AtomicBool, Ordering},
};

const READY: &str = "Global voice keybinds are enabled.";
const DISABLED: &str = "Global keybinds are off. Shortcuts work while Serein is focused.";
const NO_GLOBAL: &str =
	"No voice keybinds are set to work globally. They work while Serein is focused.";
#[cfg(target_os = "linux")]
const WAYLAND_PENDING: &str = "Approve the global voice keybinds in your desktop's dialog.";
#[cfg(target_os = "linux")]
const WAYLAND_UNAVAILABLE: &str = "Global voice keybinds were denied or the desktop GlobalShortcuts portal is unavailable; they still work while Serein is focused.";
const UNAVAILABLE: &str =
	"Global voice keybinds are unavailable on this system; they work while Serein is focused.";
const INVALID: &str = "One or more voice bindings cannot be registered globally; they still work while Serein is focused.";
const MODIFIER_REQUIRED: &str = "Add Ctrl, Alt, Shift, or Command to use a voice binding globally; it still works while Serein is focused.";
#[cfg(target_os = "macos")]
const INPUT_MONITORING: &str = "Allow Serein in System Settings > Privacy & Security > Input Monitoring to use single-key voice bindings in other apps.";
const LEAVE_VOICE_BIT: u8 = 1 << 2;

static NATIVE_INPUTS: Mutex<Vec<Weak<NativeInput>>> = Mutex::new(Vec::new());

#[derive(Default)]
struct NativeState {
	/// Registered native hotkeys and the action each one triggers.
	registered: Vec<(u32, KeybindAction)>,
	/// Keys held for push actions or leave-voice edge tracking.
	held: Vec<(u32, KeybindAction)>,
	/// Pending toggle and leave-voice press edges.
	pending_actions: u8,
}

struct NativeInput {
	/// Set while a keybind is being recorded: press edges arriving now are discarded so they
	/// cannot execute after capture ends, while held keys are still tracked for release.
	capturing: Arc<AtomicBool>,
	state: Mutex<NativeState>,
	wake: Arc<dyn Fn() + Send + Sync>,
}

impl NativeInput {
	fn handle(&self, event: GlobalHotKeyEvent) {
		let action = self
			.state
			.lock()
			.expect("native hotkey state poisoned")
			.registered
			.iter()
			.find(|(id, _)| *id == event.id())
			.map(|(_, action)| *action);
		if let Some(action) = action {
			self.apply(event.id(), action, event.state() == HotKeyState::Pressed);
		}
	}

	/// Folds one press or release of key `id` and wakes the host.
	fn apply(&self, id: u32, action: KeybindAction, pressed: bool) {
		// A press that arrives while a chord is being recorded belongs to the recorder. The
		// key is still tracked as held so its release later cannot replay it, but it never
		// reaches the pending mask where a closed settings page could still execute it.
		let suppressed = pressed && self.capturing.load(Ordering::Acquire);
		let mut state = self.state.lock().expect("native hotkey state poisoned");
		let handled = match (action, pressed) {
			(KeybindAction::PushToTalk | KeybindAction::PushToMute, _) => {
				state.held.retain(|(held, _)| *held != id);
				if pressed {
					state.held.push((id, action));
				}
				true
			}
			(KeybindAction::ToggleMute, true) if !suppressed => {
				state.pending_actions ^= 1;
				true
			}
			(KeybindAction::ToggleDeafen, true) if !suppressed => {
				state.pending_actions ^= 2;
				true
			}
			(KeybindAction::LeaveVoice, pressed) => {
				let already_held = state.held.iter().any(|(held, _)| *held == id);
				if pressed {
					if already_held {
						false
					} else {
						state.held.push((id, action));
						if !suppressed {
							state.pending_actions |= LEAVE_VOICE_BIT;
						}
						true
					}
				} else {
					state.held.retain(|(held, _)| *held != id);
					false
				}
			}
			_ => false,
		};
		drop(state);
		if handled {
			(self.wake)();
		}
	}

	fn clear(&self) {
		*self.state.lock().expect("native hotkey state poisoned") = NativeState::default();
	}

	/// Releases keys at or above `first`, which a stopped source can no longer release.
	fn release_from(&self, first: u32) {
		self.state
			.lock()
			.expect("native hotkey state poisoned")
			.held
			.retain(|(id, _)| *id < first);
	}

	fn register(&self, id: u32, action: KeybindAction) {
		self.state
			.lock()
			.expect("native hotkey state poisoned")
			.registered
			.push((id, action));
	}

	fn take_pending(&self) -> u8 {
		std::mem::take(
			&mut self
				.state
				.lock()
				.expect("native hotkey state poisoned")
				.pending_actions,
		)
	}

	/// Whether any key currently held triggers `action`.
	fn push_down(&self, action: KeybindAction) -> bool {
		self.state
			.lock()
			.expect("native hotkey state poisoned")
			.held
			.iter()
			.any(|(_, held)| *held == action)
	}
}

fn dispatch_native_event(event: GlobalHotKeyEvent) {
	let inputs = NATIVE_INPUTS
		.lock()
		.expect("native hotkey targets poisoned")
		.iter()
		.filter_map(Weak::upgrade)
		.collect::<Vec<_>>();
	for input in inputs {
		input.handle(event);
	}
}

pub struct Hotkeys {
	manager: Option<GlobalHotKeyManager>,
	/// Registered native hotkeys and the chord/action each one owns.
	registered: Vec<(HotKey, KeybindAction, KeyChord)>,
	bindings: Option<Vec<(KeybindAction, KeyChord)>>,
	native: Arc<NativeInput>,
	status: &'static str,
	/// Plain keys and mouse buttons, watched without registering them.
	poller: Option<poll::Poller>,
	poll_flags: poll::Flags,
	/// Whether Input Monitoring allows the watched keyboard keys; `None` when none are watched.
	#[cfg(target_os = "macos")]
	listen_access: Option<bool>,
	#[cfg(target_os = "linux")]
	portal: Option<tokio::task::JoinHandle<()>>,
	#[cfg(target_os = "linux")]
	portal_pending: Arc<AtomicU8>,
	#[cfg(target_os = "linux")]
	portal_registered: Arc<AtomicU8>,
	/// Chords the Wayland portal actually bound, so focused input skips only those.
	#[cfg(target_os = "linux")]
	portal_chords: Arc<Mutex<Vec<(KeybindAction, KeyChord)>>>,
	/// Shortcut indices currently held down for push-to-talk and push-to-mute.
	#[cfg(target_os = "linux")]
	portal_ptt_held: Arc<std::sync::atomic::AtomicU64>,
	#[cfg(target_os = "linux")]
	portal_ptm_held: Arc<std::sync::atomic::AtomicU64>,
	#[cfg(target_os = "linux")]
	portal_status: Arc<AtomicU8>,
	#[cfg(target_os = "linux")]
	wake: Arc<dyn Fn() + Send + Sync>,
}

impl Hotkeys {
	pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
		let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
		let poll_flags = poll::Flags::default();
		let native = Arc::new(NativeInput {
			capturing: poll_flags.capturing.clone(),
			state: Mutex::new(NativeState::default()),
			wake: wake.clone(),
		});
		NATIVE_INPUTS
			.lock()
			.expect("native hotkey targets poisoned")
			.push(Arc::downgrade(&native));
		GlobalHotKeyEvent::set_event_handler(Some(dispatch_native_event));
		let manager = if cfg!(target_os = "linux") && std::env::var_os("WAYLAND_DISPLAY").is_some()
		{
			None
		} else {
			GlobalHotKeyManager::new().ok()
		};
		let status = if manager.is_some() {
			READY
		} else {
			UNAVAILABLE
		};
		Self {
			manager,
			registered: Vec::new(),
			bindings: None,
			native,
			status,
			poller: None,
			poll_flags,
			#[cfg(target_os = "macos")]
			listen_access: None,
			#[cfg(target_os = "linux")]
			portal: None,
			#[cfg(target_os = "linux")]
			portal_pending: Arc::new(AtomicU8::new(0)),
			#[cfg(target_os = "linux")]
			portal_registered: Arc::new(AtomicU8::new(0)),
			#[cfg(target_os = "linux")]
			portal_chords: Arc::new(Mutex::new(Vec::new())),
			#[cfg(target_os = "linux")]
			portal_ptt_held: Arc::new(std::sync::atomic::AtomicU64::new(0)),
			#[cfg(target_os = "linux")]
			portal_ptm_held: Arc::new(std::sync::atomic::AtomicU64::new(0)),
			#[cfg(target_os = "linux")]
			portal_status: Arc::new(AtomicU8::new(0)),
			#[cfg(target_os = "linux")]
			wake,
		}
	}

	/// Focus, text entry and call state for the key poller: keyboard keys stay with focused
	/// input while Serein is focused, a key typed into a text field never holds push-to-talk,
	/// and polling slows down outside a call. Capturing suppresses leave-voice edges and
	/// discards captured presses without restarting polling or changing global registrations.
	pub fn set_activity(&mut self, focused: bool, typing: bool, in_call: bool, capturing: bool) {
		self.poll_flags
			.focused
			.store(focused, std::sync::atomic::Ordering::Relaxed);
		self.poll_flags
			.typing
			.store(typing, std::sync::atomic::Ordering::Relaxed);
		let next_capturing = focused && capturing;
		self.poll_flags
			.capturing
			.store(next_capturing, std::sync::atomic::Ordering::Release);
		let capture_state = self
			.poll_flags
			.capture_state
			.load(std::sync::atomic::Ordering::Relaxed);
		if (capture_state & 1 != 0) != next_capturing {
			self.poll_flags
				.capture_state
				.fetch_add(1, std::sync::atomic::Ordering::Release);
		}
		let joined = !self
			.poll_flags
			.in_call
			.swap(in_call, std::sync::atomic::Ordering::Relaxed)
			&& in_call;
		#[cfg(target_os = "macos")]
		if joined && self.listen_access == Some(false) {
			self.listen_access = Some(poll::listen_access(true));
		}
		#[cfg(not(target_os = "macos"))]
		let _ = joined;
	}

	/// `push_to_talk` is the voice input mode; its key is only watched while it is on.
	pub fn sync(
		&mut self,
		keybinds: &Keybinds,
		push_to_talk: bool,
		_runtime: &tokio::runtime::Runtime,
	) {
		let next = keybinds.global_enabled.then(|| {
			KeybindAction::ALL
				.into_iter()
				.filter(|action| {
					action.is_global() && (push_to_talk || *action != KeybindAction::PushToTalk)
				})
				.flat_map(|action| {
					keybinds
						.global_chords(action)
						.cloned()
						.map(move |chord| (action, chord))
				})
				.collect::<Vec<_>>()
		});
		if self.bindings == next {
			return;
		}
		self.bindings = next.clone();
		self.unregister_all();

		#[cfg(target_os = "linux")]
		{
			if let Some(task) = self.portal.take() {
				task.abort();
			}
			// A cancelled portal task must not publish late input into the new configuration.
			self.portal_pending = Arc::new(AtomicU8::new(0));
			self.portal_registered = Arc::new(AtomicU8::new(0));
			self.portal_chords = Arc::new(Mutex::new(Vec::new()));
			self.portal_ptt_held = Arc::new(std::sync::atomic::AtomicU64::new(0));
			self.portal_ptm_held = Arc::new(std::sync::atomic::AtomicU64::new(0));
			self.portal_status = Arc::new(AtomicU8::new(1));
		}
		let Some(next) = next else {
			return;
		};

		// With nothing to register there is no portal session to open. The abort above already
		// ended any earlier one.
		#[cfg(target_os = "linux")]
		if !next.is_empty() && std::env::var_os("WAYLAND_DISPLAY").is_some() {
			let pending = self.portal_pending.clone();
			let registered = self.portal_registered.clone();
			let chords = self.portal_chords.clone();
			let ptt_held = self.portal_ptt_held.clone();
			let ptm_held = self.portal_ptm_held.clone();
			let status = self.portal_status.clone();
			let capturing = self.poll_flags.capturing.clone();
			let wake = self.wake.clone();
			self.portal = Some(_runtime.spawn(async move {
				let no_shortcuts = matches!(
					portal(
						next,
						pending,
						registered.clone(),
						chords.clone(),
						(ptt_held.clone(), ptm_held.clone()),
						status.clone(),
						capturing,
						wake.clone(),
					)
					.await,
					Ok(true)
				);
				registered.store(0, Ordering::Relaxed);
				chords.lock().expect("portal chords poisoned").clear();
				ptt_held.store(0, Ordering::Relaxed);
				ptm_held.store(0, Ordering::Relaxed);
				if !no_shortcuts {
					status.store(3, Ordering::Relaxed);
				}
				wake();
			}));
			return;
		}

		let mut failed = false;
		let mut modifier_required = false;
		let mut polled = Vec::new();
		for (action, chord) in &next {
			// An unassigned binding, such as the default push-to-mute row, is simply absent.
			if chord.key.is_empty() {
				continue;
			}
			if is_side_modifier(&chord.key) && !action.allows_side_modifier() {
				failed = true;
				continue;
			}
			if !chord.is_valid() {
				failed = true;
				continue;
			}
			let pollable = poll::supported(&chord.key);
			// Registering a plain key or button would take it from every other app, so those
			// are watched instead, like Discord does.
			if pollable && (chord.modifiers == 0 || is_mouse_button(&chord.key)) {
				polled.push((*action, chord.clone()));
				continue;
			}
			let Some(hotkey) = native_hotkey(chord) else {
				if pollable {
					polled.push((*action, chord.clone()));
				} else if chord.modifiers == 0 {
					modifier_required = true;
				} else {
					failed = true;
				}
				continue;
			};
			// Cmd/Ctrl variants can translate to the same native hotkey. A same-action alias
			// is redundant, while a collision with another action leaves that action's
			// chord focused-only and reports the configuration as invalid.
			if let Some((_, registered, _)) = self
				.registered
				.iter()
				.find(|(existing, ..)| existing == &hotkey)
			{
				failed |= *registered != *action;
				continue;
			}
			match self
				.manager
				.as_ref()
				.map(|manager| manager.register(hotkey))
			{
				Some(Ok(())) => {
					self.native.register(hotkey.id(), *action);
					self.registered.push((hotkey, *action, chord.clone()));
				}
				// Another app already owns this shortcut: watching it still works.
				_ if pollable => polled.push((*action, chord.clone())),
				_ => failed = true,
			}
		}
		self.status = if failed {
			INVALID
		} else if modifier_required {
			MODIFIER_REQUIRED
		} else {
			READY
		};
		#[cfg(target_os = "macos")]
		{
			self.listen_access = polled
				.iter()
				.any(|(_, chord)| !is_mouse_button(&chord.key))
				.then(|| {
					poll::listen_access(
						self.poll_flags
							.in_call
							.load(std::sync::atomic::Ordering::Relaxed),
					)
				});
		}
		// A registered chord can still end a polled hold of another action, so the poller
		// must see it.
		let shadows = self
			.registered
			.iter()
			.filter(|(_, action, chord)| {
				poll::supported(&chord.key)
					&& polled
						.iter()
						.any(|(other, polled)| other != action && polled.key == chord.key)
			})
			.map(|(_, action, chord)| (*action, chord.clone()))
			.collect();
		self.poller = poll::Poller::start(
			polled,
			shadows,
			self.native.clone(),
			self.poll_flags.clone(),
		);
	}

	fn unregister_all(&mut self) {
		// Stop the poller first so it cannot publish a stale press after the clear.
		drop(self.poller.take());
		self.native.clear();
		if let Some(manager) = &self.manager {
			for (hotkey, ..) in self.registered.drain(..) {
				let _ = manager.unregister(hotkey);
			}
		} else {
			self.registered.clear();
		}
	}

	/// Coalesced press edges for toggles (bits 0-1) and leave voice (bit 2).
	pub fn take_voice_press_pending(&mut self) -> u8 {
		let pending = self.native.take_pending();
		#[cfg(target_os = "linux")]
		return pending | self.portal_pending.swap(0, Ordering::Relaxed);
		#[cfg(not(target_os = "linux"))]
		pending
	}

	/// Whether this exact chord is owned by a native global registration.
	pub fn is_global(&self, action: KeybindAction, chord: &KeyChord) -> bool {
		if self
			.registered
			.iter()
			.any(|(_, registered, current)| *registered == action && current == chord)
		{
			return true;
		}
		if let Some(poller) = &self.poller
			&& poller.owns_focused(action, chord)
		{
			return true;
		}
		#[cfg(target_os = "linux")]
		return self
			.portal_chords
			.lock()
			.expect("portal chords poisoned")
			.iter()
			.any(|(registered, current)| *registered == action && current == chord);
		#[cfg(not(target_os = "linux"))]
		false
	}

	/// Bits for mute/deafen bindings currently owned by the native global registrar.
	pub fn global_toggle_mask(&self) -> u8 {
		let mut mask = self.registered.iter().fold(0, |mask, (_, action, _)| {
			mask | match action {
				KeybindAction::ToggleMute => 1,
				KeybindAction::ToggleDeafen => 2,
				_ => 0,
			}
		});
		if let Some(poller) = &self.poller {
			mask |= poller.toggle_mask();
		}
		#[cfg(target_os = "linux")]
		return mask | ((self.portal_registered.load(Ordering::Relaxed) >> 1) & 3);
		#[cfg(not(target_os = "linux"))]
		mask
	}

	pub fn push_to_talk_down(&self) -> bool {
		let native = self.native.push_down(KeybindAction::PushToTalk);
		#[cfg(target_os = "linux")]
		return native || self.portal_ptt_held.load(Ordering::Relaxed) != 0;
		#[cfg(not(target_os = "linux"))]
		native
	}

	pub fn push_to_mute_down(&self) -> bool {
		let native = self.native.push_down(KeybindAction::PushToMute);
		#[cfg(target_os = "linux")]
		return native || self.portal_ptm_held.load(Ordering::Relaxed) != 0;
		#[cfg(not(target_os = "linux"))]
		native
	}

	pub fn status(&self) -> &'static str {
		if let Some(status) = configured_status(self.bindings.as_deref()) {
			return status;
		}
		#[cfg(target_os = "linux")]
		if std::env::var_os("WAYLAND_DISPLAY").is_some() {
			return wayland_status(self.portal_status.load(Ordering::Relaxed));
		}
		#[cfg(target_os = "macos")]
		if self.listen_access == Some(false) {
			return INPUT_MONITORING;
		}
		self.status
	}
}

impl Drop for Hotkeys {
	fn drop(&mut self) {
		#[cfg(target_os = "linux")]
		if let Some(task) = self.portal.take() {
			task.abort();
		}
		self.unregister_all();
		let native = Arc::downgrade(&self.native);
		NATIVE_INPUTS
			.lock()
			.expect("native hotkey targets poisoned")
			.retain(|current| !current.ptr_eq(&native));
	}
}

/// The status to show for the chords chosen for global use, or `None` to use the platform status.
fn configured_status(bindings: Option<&[(KeybindAction, KeyChord)]>) -> Option<&'static str> {
	match bindings {
		None => Some(DISABLED),
		Some([]) => Some(NO_GLOBAL),
		Some(_) => None,
	}
}

/// The text for a portal status code. Only 3, or an unknown code, means the portal failed.
#[cfg(target_os = "linux")]
fn wayland_status(code: u8) -> &'static str {
	match code {
		1 => WAYLAND_PENDING,
		2 => READY,
		4 => MODIFIER_REQUIRED,
		5 => INVALID,
		_ => WAYLAND_UNAVAILABLE,
	}
}

#[cfg(target_os = "linux")]
async fn portal(
	bindings: Vec<(KeybindAction, KeyChord)>,
	pending: Arc<AtomicU8>,
	registered: Arc<AtomicU8>,
	chords: Arc<Mutex<Vec<(KeybindAction, KeyChord)>>>,
	(ptt_held, ptm_held): (
		Arc<std::sync::atomic::AtomicU64>,
		Arc<std::sync::atomic::AtomicU64>,
	),
	capturing: Arc<AtomicBool>,
	status: Arc<AtomicU8>,
	wake: Arc<dyn Fn() + Send + Sync>,
) -> Result<bool, ashpd::Error> {
	use ashpd::desktop::global_shortcuts::{GlobalShortcuts, NewShortcut};
	use futures_util::StreamExt;
	// One action can own several chords, so group chords that translate to the same trigger.
	// A same-action alias shares the bound shortcut; another action's collision stays focused.
	let mut triggers: Vec<(String, KeybindAction, Vec<KeyChord>)> = Vec::new();
	for (action, chord) in &bindings {
		if is_side_modifier(&chord.key) && !action.allows_side_modifier() {
			continue;
		}
		let Some(trigger) = portal_trigger(chord) else {
			continue;
		};
		match triggers
			.iter_mut()
			.find(|(existing, ..)| existing == &trigger)
		{
			Some((_, owner, group)) => {
				if *owner == *action {
					group.push(chord.clone());
				}
			}
			None => triggers.push((trigger, *action, vec![chord.clone()])),
		}
	}
	let mut ids = Vec::with_capacity(triggers.len());
	let mut shortcuts = Vec::with_capacity(triggers.len());
	for (index, (trigger, action, group_chords)) in triggers.iter().enumerate() {
		// Portals remember triggers by ID, so an ID must never move to another action when
		// bindings change. Only an action's own extra triggers are numbered.
		let earlier = triggers[..index]
			.iter()
			.filter(|(_, owner, _)| owner == action)
			.count();
		let id = match earlier {
			0 => portal_id(*action).to_owned(),
			n => format!("{}-{}", portal_id(*action), n + 1),
		};
		ids.push((id.clone(), *action, index as u32, group_chords.clone()));
		shortcuts.push(
			NewShortcut::new(id, portal_description(*action)).preferred_trigger(trigger.as_str()),
		);
	}
	let modifier_required = bindings.iter().any(|(action, chord)| {
		(!is_side_modifier(&chord.key) || action.allows_side_modifier())
			&& matches!(
				action,
				KeybindAction::ToggleMute | KeybindAction::ToggleDeafen | KeybindAction::LeaveVoice
			)
			&& chord.is_valid()
			&& chord.modifiers == 0
			&& !is_mouse_button(&chord.key)
			&& !is_standalone_global_key(&chord.key)
	});
	// The portal takes none of the bindings, such as the default push-to-talk V. That is not a
	// portal failure, so no session is opened and the status names the bindings instead.
	if shortcuts.is_empty() {
		status.store(if modifier_required { 4 } else { 5 }, Ordering::Relaxed);
		wake();
		return Ok(true);
	}
	let connection = ashpd::zbus::connection::Builder::session()?
		.max_queued(16)
		.build()
		.await?;
	// A host install has no portal app ID until this connection registers one; Flatpak skips
	// it. Portals without the Registry interface, or without an installed
	// cz.viceverse.serein.desktop entry, reject it, so the session request still proceeds.
	if let Ok(app_id) = "cz.viceverse.serein".parse() {
		match tokio::time::timeout(
			std::time::Duration::from_secs(5),
			ashpd::register_host_app_with_connection(connection.clone(), app_id),
		)
		.await
		{
			Ok(Ok(())) => {}
			Ok(Err(error)) => {
				eprintln!("Global shortcuts: portal app ID registration failed: {error}")
			}
			Err(_) => eprintln!("Global shortcuts: portal app ID registration timed out"),
		}
	}
	let proxy = GlobalShortcuts::with_connection(connection).await?;
	let session = proxy.create_session(Default::default()).await?;
	let mut activated = proxy.receive_activated().await?;
	let mut deactivated = proxy.receive_deactivated().await?;
	let mut closed = session.receive_closed().await?;
	let response = proxy
		.bind_shortcuts(&session, &shortcuts, None, Default::default())
		.await?
		.response()?;
	let mask = response.shortcuts().iter().fold(0, |mask, shortcut| {
		mask | ids
			.iter()
			.find(|(id, ..)| id.as_str() == shortcut.id())
			.map_or(0, |(_, action, ..)| match action {
				KeybindAction::PushToTalk => 1,
				KeybindAction::ToggleMute => 2,
				KeybindAction::ToggleDeafen => 4,
				KeybindAction::PushToMute => 8,
				KeybindAction::LeaveVoice => 16,
				_ => 0,
			})
	});
	registered.store(mask, Ordering::Relaxed);
	*chords.lock().expect("portal chords poisoned") = response
		.shortcuts()
		.iter()
		.filter_map(|shortcut| ids.iter().find(|(id, ..)| id.as_str() == shortcut.id()))
		.flat_map(|(_, action, _, group_chords)| {
			group_chords
				.iter()
				.map(move |chord| (*action, chord.clone()))
		})
		.collect();
	status.store(
		if modifier_required {
			4
		} else if mask == 0 {
			3
		} else {
			2
		},
		Ordering::Relaxed,
	);
	wake();
	loop {
		tokio::select! {
			_ = closed.next() => return Ok(false),
			event = activated.next() => {
				let Some(event) = event else { return Ok(false); };
				let Some((_, action, bit, _)) =
					ids.iter().find(|(id, ..)| event.shortcut_id() == id.as_str())
				else {
					continue;
				};
				// A press while a chord is recorded belongs to the recorder, but held state is
				// still tracked so its release cannot replay it after recording ends.
				let suppressed = capturing.load(Ordering::Acquire);
				match action {
					KeybindAction::PushToTalk => {
						ptt_held.fetch_or(1u64 << *bit, Ordering::Relaxed);
					}
					KeybindAction::PushToMute => {
						ptm_held.fetch_or(1u64 << *bit, Ordering::Relaxed);
					}
					KeybindAction::ToggleMute if !suppressed => {
						pending.fetch_xor(1, Ordering::Relaxed);
					}
					KeybindAction::ToggleDeafen if !suppressed => {
						pending.fetch_xor(2, Ordering::Relaxed);
					}
					KeybindAction::LeaveVoice if !suppressed => {
						pending.fetch_or(LEAVE_VOICE_BIT, Ordering::Relaxed);
					}
					_ => continue,
				}
				wake();
			}
			event = deactivated.next() => {
				let Some(event) = event else { return Ok(false); };
				let Some((_, action, bit, _)) =
					ids.iter().find(|(id, ..)| event.shortcut_id() == id.as_str())
				else {
					continue;
				};
				match action {
					KeybindAction::PushToTalk => {
						ptt_held.fetch_and(!(1u64 << *bit), Ordering::Relaxed);
					}
					KeybindAction::PushToMute => {
						ptm_held.fetch_and(!(1u64 << *bit), Ordering::Relaxed);
					}
					_ => continue,
				}
				wake();
			}
		}
	}
}

#[cfg(target_os = "linux")]
fn portal_id(action: KeybindAction) -> &'static str {
	match action {
		KeybindAction::PushToTalk => "push-to-talk",
		KeybindAction::PushToMute => "push-to-mute",
		KeybindAction::ToggleMute => "toggle-mute",
		KeybindAction::ToggleDeafen => "toggle-deafen",
		KeybindAction::LeaveVoice => "leave-voice",
		_ => "voice-shortcut",
	}
}

#[cfg(target_os = "linux")]
fn portal_description(action: KeybindAction) -> &'static str {
	match action {
		KeybindAction::PushToTalk => "Serein push to talk",
		KeybindAction::PushToMute => "Serein push to mute",
		KeybindAction::ToggleMute => "Toggle Serein microphone mute",
		KeybindAction::LeaveVoice => "Leave current Serein voice channel",
		KeybindAction::ToggleDeafen => "Toggle Serein deafen",
		_ => "Serein voice shortcut",
	}
}

#[cfg(target_os = "linux")]
fn portal_trigger(chord: &KeyChord) -> Option<String> {
	if !chord.is_valid() || (chord.modifiers == 0 && !is_standalone_global_key(&chord.key)) {
		return None;
	}
	let mut value = String::new();
	if chord.modifiers & (model::keybinds::PRIMARY | model::keybinds::CTRL) != 0 {
		value.push_str("CTRL+");
	}
	if chord.modifiers & model::keybinds::ALT != 0 {
		value.push_str("ALT+");
	}
	if chord.modifiers & model::keybinds::SHIFT != 0 {
		value.push_str("SHIFT+");
	}
	// The portal expects XKB keysyms, not global-hotkey's physical key codes.
	let key = match chord.key.as_str() {
		"ArrowDown" => "Down",
		"ArrowLeft" => "Left",
		"ArrowRight" => "Right",
		"ArrowUp" => "Up",
		"Backspace" => "BackSpace",
		"Enter" => "Return",
		"Space" => "space",
		"PageDown" => "Next",
		"PageUp" => "Prior",
		"Slash" => "slash",
		"Backtick" => "grave",
		"Minus" => "minus",
		"Equals" => "equal",
		"Comma" => "comma",
		"Period" => "period",
		"OpenBracket" => "bracketleft",
		"CloseBracket" => "bracketright",
		"OpenCurlyBracket" => "braceleft",
		"CloseCurlyBracket" => "braceright",
		"Backslash" | "IntlBackslash" => "backslash",
		"Semicolon" => "semicolon",
		"Colon" => "colon",
		"Quote" => "apostrophe",
		"Plus" => "plus",
		"Pipe" => "bar",
		"Questionmark" => "question",
		"Exclamationmark" => "exclam",
		name if name.len() == 1 && name.as_bytes()[0].is_ascii_uppercase() => {
			value.push(name.as_bytes()[0].to_ascii_lowercase() as char);
			return Some(value);
		}
		name if name.starts_with("Num") => name
			.strip_prefix("Num")
			.filter(|digit| digit.len() == 1 && digit.as_bytes()[0].is_ascii_digit())?,
		name => {
			code_name(name)?;
			name
		}
	};
	value.push_str(key);
	Some(value)
}

fn is_standalone_global_key(name: &str) -> bool {
	matches!(
		name,
		"PageDown"
			| "PageUp"
			| "Insert"
			| "F1"
			| "F2"
			| "F3"
			| "F4"
			| "F5"
			| "F6"
			| "F7"
			| "F8"
			| "F9"
			| "F10"
			| "F11"
			| "F12"
			| "F13"
			| "F14"
			| "F15"
			| "F16"
			| "F17"
			| "F18"
			| "F19"
			| "F20"
			| "F21"
			| "F22"
			| "F23"
			| "F24"
	)
}

fn native_hotkey(chord: &KeyChord) -> Option<HotKey> {
	if !chord.is_valid() || (chord.modifiers == 0 && !is_standalone_global_key(&chord.key)) {
		return None;
	}
	let mut value = String::new();
	if chord.modifiers & model::keybinds::PRIMARY != 0 {
		value.push_str(if cfg!(target_os = "macos") {
			"super+"
		} else {
			"control+"
		});
	}
	if chord.modifiers & model::keybinds::CTRL != 0 {
		value.push_str("control+");
	}
	if chord.modifiers & model::keybinds::ALT != 0 {
		value.push_str("alt+");
	}
	if chord.modifiers & model::keybinds::SHIFT != 0 {
		value.push_str("shift+");
	}
	value.push_str(code_name(&chord.key)?);
	value.parse().ok()
}

fn code_name(name: &str) -> Option<&'static str> {
	match name {
		"ArrowDown" => Some("ArrowDown"),
		"ArrowLeft" => Some("ArrowLeft"),
		"ArrowRight" => Some("ArrowRight"),
		"ArrowUp" => Some("ArrowUp"),
		"Escape" => Some("Escape"),
		"Tab" => Some("Tab"),
		"Backspace" => Some("Backspace"),
		"Enter" => Some("Enter"),
		"Space" => Some("Space"),
		"Delete" => Some("Delete"),
		"Home" => Some("Home"),
		"End" => Some("End"),
		"PageDown" => Some("PageDown"),
		"PageUp" => Some("PageUp"),
		"Insert" => Some("Insert"),
		"Slash" => Some("Slash"),
		"Backtick" => Some("Backquote"),
		"Minus" => Some("Minus"),
		"Equals" => Some("Equal"),
		"Comma" => Some("Comma"),
		"Period" => Some("Period"),
		"OpenBracket" | "OpenCurlyBracket" => Some("BracketLeft"),
		"CloseBracket" | "CloseCurlyBracket" => Some("BracketRight"),
		"Backslash" | "IntlBackslash" => Some("Backslash"),
		"Semicolon" | "Colon" => Some("Semicolon"),
		"Quote" => Some("Quote"),
		"Plus" => Some("Equal"),
		"Pipe" => Some("Backslash"),
		"Questionmark" => Some("Slash"),
		"Exclamationmark" => Some("Digit1"),
		"Num0" => Some("Digit0"),
		"Num1" => Some("Digit1"),
		"Num2" => Some("Digit2"),
		"Num3" => Some("Digit3"),
		"Num4" => Some("Digit4"),
		"Num5" => Some("Digit5"),
		"Num6" => Some("Digit6"),
		"Num7" => Some("Digit7"),
		"Num8" => Some("Digit8"),
		"Num9" => Some("Digit9"),
		"A" => Some("KeyA"),
		"B" => Some("KeyB"),
		"C" => Some("KeyC"),
		"D" => Some("KeyD"),
		"E" => Some("KeyE"),
		"F" => Some("KeyF"),
		"G" => Some("KeyG"),
		"H" => Some("KeyH"),
		"I" => Some("KeyI"),
		"J" => Some("KeyJ"),
		"K" => Some("KeyK"),
		"L" => Some("KeyL"),
		"M" => Some("KeyM"),
		"N" => Some("KeyN"),
		"O" => Some("KeyO"),
		"P" => Some("KeyP"),
		"Q" => Some("KeyQ"),
		"R" => Some("KeyR"),
		"S" => Some("KeyS"),
		"T" => Some("KeyT"),
		"U" => Some("KeyU"),
		"V" => Some("KeyV"),
		"W" => Some("KeyW"),
		"X" => Some("KeyX"),
		"Y" => Some("KeyY"),
		"Z" => Some("KeyZ"),
		"F1" => Some("F1"),
		"F2" => Some("F2"),
		"F3" => Some("F3"),
		"F4" => Some("F4"),
		"F5" => Some("F5"),
		"F6" => Some("F6"),
		"F7" => Some("F7"),
		"F8" => Some("F8"),
		"F9" => Some("F9"),
		"F10" => Some("F10"),
		"F11" => Some("F11"),
		"F12" => Some("F12"),
		"F13" => Some("F13"),
		"F14" => Some("F14"),
		"F15" => Some("F15"),
		"F16" => Some("F16"),
		"F17" => Some("F17"),
		"F18" => Some("F18"),
		"F19" => Some("F19"),
		"F20" => Some("F20"),
		"F21" => Some("F21"),
		"F22" => Some("F22"),
		"F23" => Some("F23"),
		"F24" => Some("F24"),
		_ => None,
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::sync::atomic::{AtomicBool, Ordering};

	/// The default push-to-talk V has no portal trigger, so nothing reaches the portal.
	#[cfg(target_os = "linux")]
	#[test]
	fn bindings_the_portal_cannot_take_are_not_reported_as_a_portal_failure() {
		let runtime = tokio::runtime::Builder::new_current_thread()
			.build()
			.expect("runtime");
		let status = Arc::new(AtomicU8::new(1));
		let result = runtime.block_on(portal(
			vec![(KeybindAction::PushToTalk, KeyChord::default())],
			Arc::new(AtomicU8::new(0)),
			Arc::new(AtomicU8::new(0)),
			Arc::new(Mutex::new(Vec::new())),
			(
				Arc::new(std::sync::atomic::AtomicU64::new(0)),
				Arc::new(std::sync::atomic::AtomicU64::new(0)),
			),
			status.clone(),
			Arc::new(|| {}),
		));
		assert!(matches!(result, Ok(true)));
		assert_eq!(wayland_status(status.load(Ordering::Relaxed)), INVALID);
	}

	#[cfg(target_os = "linux")]
	#[test]
	fn portal_triggers_use_xkb_keysyms() {
		use model::keybinds::{ALT, CTRL, PRIMARY, SHIFT};
		for (key, keysym) in [
			("M", "m"),
			("D", "d"),
			("Num1", "1"),
			("ArrowDown", "Down"),
			("Backspace", "BackSpace"),
			("Enter", "Return"),
			("Space", "space"),
			("PageDown", "Next"),
			("PageUp", "Prior"),
			("Slash", "slash"),
			("Backtick", "grave"),
			("Minus", "minus"),
			("Equals", "equal"),
			("Comma", "comma"),
			("Period", "period"),
			("OpenBracket", "bracketleft"),
			("CloseBracket", "bracketright"),
			("Backslash", "backslash"),
			("Semicolon", "semicolon"),
			("Quote", "apostrophe"),
			("F12", "F12"),
			("Tab", "Tab"),
		] {
			assert_eq!(
				portal_trigger(&KeyChord::new(key, PRIMARY | SHIFT)),
				Some(format!("CTRL+SHIFT+{keysym}"))
			);
		}
		assert_eq!(
			portal_trigger(&KeyChord::new("D", CTRL | ALT)),
			Some("CTRL+ALT+d".into())
		);
		assert_eq!(
			portal_trigger(&KeyChord::new("PageDown", 0)),
			Some("Next".into())
		);
		for chord in [
			KeyChord::default(),
			KeyChord::new("MouseExtra1", ALT),
			KeyChord::new("Num10", ALT),
			KeyChord::new("unknown", ALT),
		] {
			assert_eq!(portal_trigger(&chord), None);
		}
		assert_eq!(portal_id(KeybindAction::LeaveVoice), "leave-voice");
	}

	#[test]
	fn modifier_bindings_have_native_codes_and_plain_keys_stay_focused() {
		for key in [
			"OpenBracket",
			"CloseBracket",
			"OpenCurlyBracket",
			"CloseCurlyBracket",
			"Backslash",
			"IntlBackslash",
			"Semicolon",
			"Colon",
			"Quote",
			"Plus",
			"Pipe",
			"Questionmark",
			"Exclamationmark",
		] {
			assert!(
				native_hotkey(&KeyChord::new(key, model::keybinds::PRIMARY)).is_some(),
				"native hotkey mapping missing for {key}"
			);
		}
		assert!(
			native_hotkey(&KeyChord::new(
				"M",
				model::keybinds::PRIMARY | model::keybinds::SHIFT
			))
			.is_some()
		);
		assert!(native_hotkey(&KeyChord::default()).is_none());
		assert!(native_hotkey(&KeyChord::new("unknown", model::keybinds::PRIMARY)).is_none());
		// Plain letter key stays focused-only so typing is not swallowed
		assert!(native_hotkey(&KeyChord::new("M", 0)).is_none());
		// Standalone navigation and function keys can be registered globally
		assert!(native_hotkey(&KeyChord::new("PageDown", 0)).is_some());
		assert!(native_hotkey(&KeyChord::new("PageUp", 0)).is_some());
		assert!(native_hotkey(&KeyChord::new("Insert", 0)).is_some());
		assert!(native_hotkey(&KeyChord::new("F12", 0)).is_some());
		assert!(native_hotkey(&KeyChord::new("F13", 0)).is_some());
		assert!(native_hotkey(&KeyChord::new("F24", 0)).is_some());
		// Mouse buttons have no native hotkey code.
		assert!(native_hotkey(&KeyChord::new("MouseExtra1", 0)).is_none());
	}

	#[test]
	fn no_global_chords_is_reported_instead_of_the_platform_status() {
		assert_eq!(configured_status(Some(&[])), Some(NO_GLOBAL));
	}

	#[test]
	fn global_keybinds_off_is_reported_as_disabled() {
		assert_eq!(configured_status(None), Some(DISABLED));
	}

	/// Default binds keep mute and deafen in the app, so nothing is registered globally.
	#[cfg(windows)]
	#[test]
	fn default_binds_report_no_global_keybinds() {
		let runtime = tokio::runtime::Builder::new_current_thread()
			.build()
			.expect("runtime");
		let mut hotkeys = Hotkeys::new(|| {});
		hotkeys.sync(&Keybinds::default(), false, &runtime);
		assert_eq!(hotkeys.status(), NO_GLOBAL);
	}

	#[test]
	fn push_to_mute_follows_press_and_release() {
		let input = NativeInput {
			capturing: Arc::new(AtomicBool::new(false)),
			state: Mutex::new(NativeState::default()),
			wake: Arc::new(|| {}),
		};
		input.register(7, KeybindAction::PushToMute);
		input.handle(GlobalHotKeyEvent {
			id: 7,
			state: HotKeyState::Pressed,
		});
		assert!(input.push_down(KeybindAction::PushToMute));
		assert!(!input.push_down(KeybindAction::PushToTalk));
		input.handle(GlobalHotKeyEvent {
			id: 7,
			state: HotKeyState::Released,
		});
		assert!(!input.push_down(KeybindAction::PushToMute));
		assert_eq!(input.take_pending(), 0);
	}

	#[test]
	fn each_push_key_releases_without_clearing_the_other() {
		let input = NativeInput {
			capturing: Arc::new(AtomicBool::new(false)),
			state: Mutex::new(NativeState::default()),
			wake: Arc::new(|| {}),
		};
		input.register(3, KeybindAction::PushToTalk);
		input.register(5, KeybindAction::PushToTalk);
		for id in [3, 5] {
			input.handle(GlobalHotKeyEvent {
				id,
				state: HotKeyState::Pressed,
			});
		}
		assert!(input.push_down(KeybindAction::PushToTalk));
		input.handle(GlobalHotKeyEvent {
			id: 3,
			state: HotKeyState::Released,
		});
		assert!(input.push_down(KeybindAction::PushToTalk));
		input.handle(GlobalHotKeyEvent {
			id: 5,
			state: HotKeyState::Released,
		});
		assert!(!input.push_down(KeybindAction::PushToTalk));
	}

	#[test]
	fn native_events_wake_and_fold_without_a_queue() {
		let woke = Arc::new(AtomicBool::new(false));
		let wake_flag = woke.clone();
		let input = NativeInput {
			capturing: Arc::new(AtomicBool::new(false)),
			state: Mutex::new(NativeState::default()),
			wake: Arc::new(move || {
				wake_flag.store(true, Ordering::Relaxed);
			}),
		};
		input.register(42, KeybindAction::ToggleMute);
		input.handle(GlobalHotKeyEvent {
			id: 42,
			state: HotKeyState::Pressed,
		});
		assert_eq!(input.take_pending(), 1);
		assert!(woke.load(Ordering::Relaxed));
	}

	#[test]
	fn leave_voice_repeats_coalesce_and_rearm_on_release() {
		let input = NativeInput {
			capturing: Arc::new(AtomicBool::new(false)),
			state: Mutex::new(NativeState::default()),
			wake: Arc::new(|| {}),
		};
		input.apply(1, KeybindAction::ToggleMute, true);
		input.apply(2, KeybindAction::LeaveVoice, true);
		assert_eq!(input.take_pending(), 1 | LEAVE_VOICE_BIT);

		// A repeated native press while held is not a second leave request.
		input.apply(2, KeybindAction::LeaveVoice, true);
		assert_eq!(input.take_pending(), 0);

		input.apply(2, KeybindAction::LeaveVoice, false);
		input.apply(2, KeybindAction::LeaveVoice, true);
		assert_eq!(input.take_pending(), LEAVE_VOICE_BIT);
	}

	#[test]
	fn native_events_reach_each_live_matching_input() {
		let first = Arc::new(NativeInput {
			capturing: Arc::new(AtomicBool::new(false)),
			state: Mutex::new(NativeState::default()),
			wake: Arc::new(|| {}),
		});
		let second = Arc::new(NativeInput {
			capturing: Arc::new(AtomicBool::new(false)),
			state: Mutex::new(NativeState::default()),
			wake: Arc::new(|| {}),
		});
		first.register(42, KeybindAction::ToggleMute);
		second.register(84, KeybindAction::ToggleDeafen);
		{
			let mut inputs = NATIVE_INPUTS
				.lock()
				.expect("native hotkey targets poisoned");
			inputs.clear();
			inputs.extend([Arc::downgrade(&first), Arc::downgrade(&second)]);
		}

		dispatch_native_event(GlobalHotKeyEvent {
			id: 42,
			state: HotKeyState::Pressed,
		});
		dispatch_native_event(GlobalHotKeyEvent {
			id: 84,
			state: HotKeyState::Pressed,
		});

		assert_eq!(first.take_pending(), 1);
		assert_eq!(second.take_pending(), 2);
		NATIVE_INPUTS
			.lock()
			.expect("native hotkey targets poisoned")
			.clear();
	}

	#[test]
	fn presses_during_capture_are_discarded_but_holds_still_release() {
		let capturing = Arc::new(AtomicBool::new(false));
		let input = NativeInput {
			capturing: capturing.clone(),
			state: Mutex::new(NativeState::default()),
			wake: Arc::new(|| {}),
		};
		input.register(2, KeybindAction::LeaveVoice);
		input.register(3, KeybindAction::ToggleMute);
		capturing.store(true, Ordering::Release);
		input.handle(GlobalHotKeyEvent {
			id: 2,
			state: HotKeyState::Pressed,
		});
		input.handle(GlobalHotKeyEvent {
			id: 3,
			state: HotKeyState::Pressed,
		});
		// Recording ends before the keys are released: nothing captured may fire now.
		capturing.store(false, Ordering::Release);
		assert_eq!(input.take_pending(), 0);
		input.handle(GlobalHotKeyEvent {
			id: 2,
			state: HotKeyState::Released,
		});
		input.handle(GlobalHotKeyEvent {
			id: 2,
			state: HotKeyState::Pressed,
		});
		assert_eq!(input.take_pending(), LEAVE_VOICE_BIT);
	}
}
