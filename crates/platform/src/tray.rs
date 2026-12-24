//! Opt-out native tray icon. Minimizing keeps its normal window behavior; the application
//! decides what closing does: hide when supported, otherwise ask the compositor to minimize.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Event {
	Show = 1,
	Unavailable = 2,
	Quit = 4,
	#[cfg(target_os = "linux")]
	Minimize = 8,
	ToggleMute = 16,
	ToggleDeafen = 32,
	/// Leave the call this device is in.
	Disconnect = 64,
	Restart = 128,
}

impl Event {
	/// Whether the window comes forward for this event; voice actions work from the tray alone.
	#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
	fn restores(self) -> bool {
		matches!(
			self,
			Self::Show | Self::Quit | Self::Restart | Self::Unavailable
		)
	}
}

/// Localizable menu text, resolved on the application thread before native publication.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Text<'a> {
	Show,
	#[cfg(target_os = "linux")]
	Minimize,
	Mute,
	Deafen,
	Disconnect,
	Restart,
	Quit,
	Unread(u32),
	InVoice(&'a str),
}

/// What the tray menu shows beyond its fixed actions. A tray redraws only when this changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Menu<'a> {
	/// Application language preference; changing it invalidates the native menu.
	pub language: Option<&'static str>,
	/// Signed-in account name.
	pub account: Option<&'a str>,
	/// Voice channel or call this device is in.
	pub call: Option<&'a str>,
	/// Unread mentions and direct messages, as counted for the app badge.
	pub pings: u32,
	pub muted: bool,
	pub deafened: bool,
}

/// The last [`Menu`] a tray was given, owned, so an unchanged frame costs one comparison.
#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux", test))]
#[derive(Clone, Debug, PartialEq, Eq)]
struct MenuState {
	language: Option<&'static str>,
	account: Option<String>,
	call: Option<String>,
	pings: u32,
	muted: bool,
	deafened: bool,
	rows: Vec<Row>,
}

#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux", test))]
#[derive(Clone, Debug, PartialEq, Eq)]
enum Row {
	/// A line of text that cannot be chosen.
	Info(String),
	Separator,
	Action {
		label: String,
		event: Event,
		/// `Some` draws a check mark slot.
		checked: Option<bool>,
		enabled: bool,
	},
}

#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux", test))]
impl MenuState {
	/// A service name as one bounded line of menu text.
	fn line(text: &str) -> impl Iterator<Item = char> + '_ {
		text.chars().filter(|c| !c.is_control()).take(64)
	}
	fn matches(&self, menu: &Menu<'_>) -> bool {
		// Compare what is shown: a name that was shortened still equals its own source.
		let same = |shown: &Option<String>, source: Option<&str>| match (shown, source) {
			(Some(shown), Some(source)) => shown.chars().eq(Self::line(source)),
			(None, None) => true,
			_ => false,
		};
		self.language == menu.language
			&& same(&self.account, menu.account)
			&& same(&self.call, menu.call)
			&& (self.pings, self.muted, self.deafened) == (menu.pings, menu.muted, menu.deafened)
	}
	fn new(menu: &Menu<'_>, translate: impl Fn(Text<'_>) -> String) -> Self {
		let line = |text: &str| -> String { Self::line(text).collect() };
		let mut state = Self {
			language: menu.language,
			account: menu.account.map(line),
			call: menu.call.map(line),
			pings: menu.pings,
			muted: menu.muted,
			deafened: menu.deafened,
			rows: Vec::new(),
		};
		state.rows = state.build_rows(translate);
		state
	}

	fn rows(&self) -> Vec<Row> {
		self.rows.clone()
	}

	/// The menu top to bottom, the same on every platform.
	fn build_rows(&self, translate: impl Fn(Text<'_>) -> String) -> Vec<Row> {
		let action = |text, event| Row::Action {
			label: translate(text),
			event,
			checked: None,
			enabled: true,
		};
		let mut rows = Vec::with_capacity(12);
		rows.extend(self.account.clone().map(Row::Info));
		if self.pings > 0 {
			rows.push(Row::Info(translate(Text::Unread(self.pings))));
		}
		if let Some(call) = &self.call {
			rows.push(Row::Info(translate(Text::InVoice(call))));
		}
		if !rows.is_empty() {
			rows.push(Row::Separator);
		}
		rows.push(action(Text::Show, Event::Show));
		#[cfg(target_os = "linux")]
		rows.push(action(Text::Minimize, Event::Minimize));
		rows.push(Row::Separator);
		rows.push(Row::Action {
			label: translate(Text::Mute),
			event: Event::ToggleMute,
			// Deafening mutes too, as in the app.
			checked: Some(self.muted || self.deafened),
			enabled: true,
		});
		rows.push(Row::Action {
			label: translate(Text::Deafen),
			event: Event::ToggleDeafen,
			checked: Some(self.deafened),
			enabled: true,
		});
		rows.push(Row::Action {
			label: translate(Text::Disconnect),
			event: Event::Disconnect,
			checked: None,
			enabled: self.call.is_some(),
		});
		rows.push(Row::Separator);
		rows.push(action(Text::Restart, Event::Restart));
		rows.push(action(Text::Quit, Event::Quit));
		rows
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum VoiceState {
	#[default]
	Unmuted = 0,
	Speaking = 1,
	Muted = 2,
	Deafened = 3,
}

#[cfg(any(target_os = "windows", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Presentation {
	voice: VoiceState,
	light_taskbar: bool,
}

#[cfg(any(target_os = "windows", test))]
impl Presentation {
	fn effective(voice: VoiceState, light_taskbar: bool) -> Self {
		Self {
			voice,
			// Only the unmuted mark flips between dark and light taskbars.
			light_taskbar: voice == VoiceState::Unmuted && light_taskbar,
		}
	}
}

// Keep the desired state for Explorer recovery, and only remember a successful
// presentation. A rejected native update is retried on the next background tick.
#[cfg(any(target_os = "windows", test))]
fn update_presentation(
	desired: &std::cell::Cell<VoiceState>,
	applied: &std::cell::Cell<Option<Presentation>>,
	state: VoiceState,
	light_taskbar: bool,
	apply: impl FnOnce(Presentation) -> bool,
) {
	desired.set(state);
	let target = Presentation::effective(state, light_taskbar);
	if applied.get() != Some(target) && apply(target) {
		applied.set(Some(target));
	}
}

#[cfg(any(target_os = "windows", test))]
fn light_taskbar_from_registry_value(value: Option<u32>) -> bool {
	value.is_some_and(|dword| dword != 0)
}

#[cfg(any(target_os = "windows", test))]
fn matches_immersive_color_set(units: &[u16]) -> bool {
	const TARGET: &[u8] = b"ImmersiveColorSet";
	units.len() == TARGET.len()
		&& units.iter().zip(TARGET).all(|(&unit, &expected)| {
			u8::try_from(unit).is_ok_and(|byte| byte.eq_ignore_ascii_case(&expected))
		})
}

#[cfg(any(target_os = "windows", target_os = "linux", test))]
const DARK_MARK_RGB: [u8; 3] = [32, 34, 37];

/// Builds a StatusNotifier ARGB pixmap from per-pixel alpha, tinting the monochrome mark
/// dark on light panels and white on dark or unknown panels.
#[cfg(any(target_os = "linux", test))]
fn tint_argb_pixmap(alpha: &[u8], light_background: bool) -> Vec<u8> {
	let [r, g, b] = if light_background {
		DARK_MARK_RGB
	} else {
		[255, 255, 255]
	};
	let mut pixels = Vec::with_capacity(alpha.len() * 4);
	for &a in alpha {
		// StatusNotifier pixmaps use ARGB, not RGBA.
		pixels.extend_from_slice(&[a, r, g, b]);
	}
	pixels
}

pub const fn supported() -> bool {
	cfg!(any(
		target_os = "windows",
		target_os = "macos",
		target_os = "linux"
	))
}

#[cfg(any(target_os = "windows", target_os = "macos", test))]
#[derive(Default)]
struct Events(std::cell::Cell<u8>);

#[cfg(any(target_os = "windows", target_os = "macos", test))]
impl Events {
	fn push(&self, event: Event) {
		self.0.set(self.0.get() | event as u8);
	}
	fn take(&self) -> Option<Event> {
		let event = [
			Event::Quit,
			Event::Restart,
			Event::Unavailable,
			Event::Show,
			Event::ToggleMute,
			Event::ToggleDeafen,
			Event::Disconnect,
		]
		.into_iter()
		.find(|event| self.0.get() & *event as u8 != 0)?;
		self.0.set(self.0.get() & !(event as u8));
		Some(event)
	}
}

#[cfg(target_os = "linux")]
#[path = "tray/linux.rs"]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::{HOST_RETURN_GRACE, Tray};

#[cfg(target_os = "linux")]
pub(crate) fn uses_attention_badge(desktop: &str) -> bool {
	desktop
		.split(':')
		.any(|name| name.eq_ignore_ascii_case("GNOME"))
}

#[cfg(target_os = "windows")]
pub use native::Tray;

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
#[path = "tray/macos.rs"]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::Tray;

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
pub struct Tray;

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
impl Tray {
	pub fn new(
		_window: std::sync::Arc<winit::window::Window>,
		_wake: impl Fn() + 'static,
		_menu: &Menu<'_>,
		_translate: impl Fn(Text<'_>) -> String,
	) -> Result<Self, &'static str> {
		Err("The tray icon is unavailable on this platform.")
	}
	pub fn take_event(&self) -> Option<Event> {
		None
	}
	pub fn set_voice_state(&self, _state: VoiceState) {}
	pub fn set_light_background(&self, _light: bool) {}
	pub fn set_menu(&self, _menu: &Menu<'_>, _translate: impl Fn(Text<'_>) -> String) {}
}

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
mod native {
	use super::{DARK_MARK_RGB, Event, Events, Menu, MenuState, Presentation, Row, Text};
	use std::{
		cell::{Cell, RefCell},
		rc::Rc,
		sync::Arc,
	};
	use windows::{
		Win32::{
			Foundation::{ERROR_SUCCESS, HANDLE, HWND, LPARAM, LRESULT, POINT, WPARAM},
			System::{
				Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW},
				Threading::GetCurrentThreadId,
			},
			UI::{Shell::*, WindowsAndMessaging::*},
		},
		core::{PCWSTR, w},
	};
	use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

	const ID: usize = 0x5352;
	const SHOW: usize = 1;
	const QUIT: usize = 2;
	const MUTE: usize = 3;
	const DEAFEN: usize = 4;
	const DISCONNECT: usize = 5;
	const RESTART: usize = 6;
	const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;
	const UNAVAILABLE: &str = "The Windows tray is unavailable. The window will remain accessible.";
	const ATLAS: &[u8] = include_bytes!("../../../assets/icons/atlas.png");
	const ICON_SIZE: usize = 32;
	const PERSONALIZE: PCWSTR =
		w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
	const SYSTEM_USES_LIGHT_THEME: PCWSTR = w!("SystemUsesLightTheme");
	const UNMUTED_DARK_TASKBAR: [u8; 3] = [215, 218, 224];

	struct Icons {
		unmuted_dark_taskbar: Option<HICON>,
		unmuted_light_taskbar: Option<HICON>,
		speaking: Option<HICON>,
		muted: Option<HICON>,
		deafened: Option<HICON>,
	}

	impl Icons {
		fn get(&self, presentation: Presentation) -> Option<HICON> {
			match presentation.voice {
				super::VoiceState::Unmuted if presentation.light_taskbar => {
					self.unmuted_light_taskbar
				}
				super::VoiceState::Unmuted => self.unmuted_dark_taskbar,
				super::VoiceState::Speaking => self.speaking,
				super::VoiceState::Muted => self.muted,
				super::VoiceState::Deafened => self.deafened,
			}
		}
		fn iter(&self) -> impl Iterator<Item = HICON> {
			[
				self.unmuted_dark_taskbar,
				self.unmuted_light_taskbar,
				self.speaking,
				self.muted,
				self.deafened,
			]
			.into_iter()
			.flatten()
		}
	}

	/// UI-thread-owned registration: no worker, timer or allocating event queue.
	/// The retained window and Rc prevent cross-thread drop or a dangling subclass callback.
	pub struct Tray {
		state: Rc<State>,
		_window: Arc<winit::window::Window>,
	}

	struct State {
		icon: NOTIFYICONDATAW,
		menu: HMENU,
		previous: WNDPROC,
		restart: u32,
		hooked: Cell<bool>,
		enabled: Cell<bool>,
		present: Cell<bool>,
		events: Events,
		wake: Box<dyn Fn()>,
		icons: Icons,
		light_taskbar: Cell<bool>,
		current_voice_state: Cell<super::VoiceState>,
		applied_presentation: Cell<Option<Presentation>>,
		menu_state: RefCell<MenuState>,
		/// The native menu no longer matches `menu_state`; it is rebuilt before it next opens,
		/// never while it is showing.
		menu_stale: Cell<bool>,
	}

	impl Tray {
		pub fn new(
			window: Arc<winit::window::Window>,
			wake: impl Fn() + 'static,
			initial_menu: &Menu<'_>,
			translate: impl Fn(Text<'_>) -> String,
		) -> Result<Self, &'static str> {
			let RawWindowHandle::Win32(handle) =
				window.window_handle().map_err(|_| UNAVAILABLE)?.as_raw()
			else {
				return Err(UNAVAILABLE);
			};
			let hwnd = HWND(handle.hwnd.get() as *mut _);
			// SAFETY: the retained winit window owns hwnd. Hooks must run on its UI thread.
			let previous = unsafe {
				if GetWindowThreadProcessId(hwnd, None) != GetCurrentThreadId()
					|| !GetPropW(hwnd, w!("Serein.TrayState")).is_invalid()
				{
					return Err(UNAVAILABLE);
				}
				let previous = GetWindowLongPtrW(hwnd, GWLP_WNDPROC);
				if previous == 0 {
					return Err(UNAVAILABLE);
				}
				std::mem::transmute::<isize, WNDPROC>(previous)
			};
			// SAFETY: these fixed names register messages, without taking ownership of pointers.
			let (notification, restart) = unsafe {
				(
					RegisterWindowMessageW(w!("Serein.TrayCallback")),
					RegisterWindowMessageW(w!("TaskbarCreated")),
				)
			};
			if notification == 0 || restart == 0 {
				return Err(UNAVAILABLE);
			}
			// SAFETY: request a borrowed window icon; the fallback is a shared system icon.
			let fallback_icon = unsafe {
				let handle = HICON(
					SendMessageW(hwnd, WM_GETICON, Some(WPARAM(ICON_SMALL2 as usize)), None).0
						as *mut _,
				);
				if handle.is_invalid() {
					LoadIconW(None, IDI_APPLICATION).map_err(|_| UNAVAILABLE)?
				} else {
					handle
				}
			};
			// SAFETY: creates a menu owned by State, released on every success/error path.
			let menu = unsafe { CreatePopupMenu() }.map_err(|_| UNAVAILABLE)?;
			// Create owned icons only after fallible borrowed-icon/menu initialization.
			let light_taskbar = system_uses_light_theme();
			let icons = create_voice_icons();
			let initial = Presentation::effective(super::VoiceState::Unmuted, light_taskbar);
			let icon = icons.get(initial).unwrap_or(fallback_icon);
			let mut data = NOTIFYICONDATAW {
				cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
				hWnd: hwnd,
				uID: ID as u32,
				uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP,
				uCallbackMessage: notification,
				hIcon: icon,
				Anonymous: NOTIFYICONDATAW_0 {
					uVersion: NOTIFYICON_VERSION_4,
				},
				..Default::default()
			};
			for (slot, unit) in data.szTip.iter_mut().zip("Serein".encode_utf16()) {
				*slot = unit;
			}
			let tray = Self {
				state: Rc::new(State {
					icon: data,
					menu,
					previous,
					restart,
					hooked: Cell::new(false),
					enabled: Cell::new(true),
					present: Cell::new(false),
					events: Events::default(),
					wake: Box::new(wake),
					icons,
					light_taskbar: Cell::new(light_taskbar),
					current_voice_state: Cell::new(super::VoiceState::Unmuted),
					applied_presentation: Cell::new(None),
					menu_state: RefCell::new(MenuState::new(initial_menu, translate)),
					menu_stale: Cell::new(true),
				}),
				_window: window,
			};
			if !tray.state.rebuild_menu() {
				return Err(UNAVAILABLE);
			}
			// SAFETY: menu and hwnd are live UI-thread handles; Rc keeps callback state stable.
			unsafe {
				let reference = Rc::into_raw(tray.state.clone());
				if SetPropW(
					hwnd,
					w!("Serein.TrayState"),
					Some(HANDLE(reference.cast_mut().cast())),
				)
				.is_err()
				{
					drop(Rc::from_raw(reference));
					return Err(UNAVAILABLE);
				}
				if SetWindowLongPtrW(hwnd, GWLP_WNDPROC, callback as *const () as isize) == 0 {
					let _ = RemovePropW(hwnd, w!("Serein.TrayState"));
					drop(Rc::from_raw(reference));
					return Err(UNAVAILABLE);
				}
			}
			tray.state.hooked.set(true);
			if !tray.state.add_icon() {
				return Err(UNAVAILABLE);
			}
			Ok(tray)
		}

		pub fn take_event(&self) -> Option<Event> {
			self.state.events.take()
		}

		pub fn set_voice_state(&self, state: super::VoiceState) {
			super::update_presentation(
				&self.state.current_voice_state,
				&self.state.applied_presentation,
				state,
				self.state.light_taskbar.get(),
				|presentation| self.state.apply_presentation(presentation),
			);
		}

		/// Windows reads `SystemUsesLightTheme` directly and updates on `WM_SETTINGCHANGE`.
		pub fn set_light_background(&self, _light: bool) {}

		pub fn set_menu(&self, menu: &Menu<'_>, translate: impl Fn(Text<'_>) -> String) {
			if !self.state.menu_state.borrow().matches(menu) {
				*self.state.menu_state.borrow_mut() = MenuState::new(menu, translate);
				self.state.menu_stale.set(true);
			}
		}
	}

	fn voice_state_tip(state: super::VoiceState) -> &'static str {
		match state {
			super::VoiceState::Unmuted => "Serein",
			super::VoiceState::Speaking => "Serein (Speaking)",
			super::VoiceState::Muted => "Serein (Muted)",
			super::VoiceState::Deafened => "Serein (Deafened)",
		}
	}

	impl State {
		fn apply_presentation(&self, presentation: Presentation) -> bool {
			let hicon = self.icons.get(presentation).unwrap_or(self.icon.hIcon);
			let mut data = NOTIFYICONDATAW {
				cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
				hWnd: self.icon.hWnd,
				uID: self.icon.uID,
				uFlags: NIF_ICON | NIF_TIP | NIF_SHOWTIP,
				hIcon: hicon,
				Anonymous: NOTIFYICONDATAW_0 {
					uVersion: NOTIFYICON_VERSION_4,
				},
				..Default::default()
			};
			let tip = voice_state_tip(presentation.voice);
			for (slot, unit) in data.szTip.iter_mut().zip(tip.encode_utf16()) {
				*slot = unit;
			}
			// SAFETY: the descriptor uses retained UI-thread handles and fixed tooltip text.
			unsafe { Shell_NotifyIconW(NIM_MODIFY, &data).as_bool() }
		}
		fn refresh_taskbar_theme(&self) {
			let light_taskbar = system_uses_light_theme();
			self.light_taskbar.set(light_taskbar);
			if !self.present.get() {
				return;
			}
			let state = self.current_voice_state.get();
			super::update_presentation(
				&self.current_voice_state,
				&self.applied_presentation,
				state,
				light_taskbar,
				|presentation| self.apply_presentation(presentation),
			);
			if self.applied_presentation.get()
				!= Some(Presentation::effective(state, light_taskbar))
			{
				(self.wake)();
			}
		}
		fn add_icon(&self) -> bool {
			let mut icon_data = self.icon;
			let state = self.current_voice_state.get();
			let light_taskbar = system_uses_light_theme();
			self.light_taskbar.set(light_taskbar);
			let presentation = Presentation::effective(state, light_taskbar);
			if let Some(hicon) = self.icons.get(presentation) {
				icon_data.hIcon = hicon;
			}
			icon_data.szTip = [0; 128];
			for (slot, unit) in icon_data
				.szTip
				.iter_mut()
				.zip(voice_state_tip(state).encode_utf16())
			{
				*slot = unit;
			}
			// SAFETY: this initialized descriptor contains only live borrowed handles and fixed text.
			unsafe {
				if !Shell_NotifyIconW(NIM_ADD, &icon_data).as_bool() {
					return false;
				}
				if !Shell_NotifyIconW(NIM_SETVERSION, &icon_data).as_bool() {
					let _ = Shell_NotifyIconW(NIM_DELETE, &icon_data);
					return false;
				}
			}
			self.present.set(true);
			self.applied_presentation.set(Some(presentation));
			true
		}
		fn remove_icon(&self) {
			self.applied_presentation.set(None);
			if self.present.replace(false) {
				// SAFETY: hwnd/uID identify only this application's owned notification icon.
				let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &self.icon) };
			}
		}
		fn restore(&self) {
			// SAFETY: called while the retained window/subclass is live on its owning thread.
			unsafe {
				// Close-to-tray hides without minimizing. SW_RESTORE would unmaximize
				// that window; only an actually minimized window needs restoration.
				let command = if IsIconic(self.icon.hWnd).as_bool() {
					SW_RESTORE
				} else {
					SW_SHOW
				};
				let _ = ShowWindow(self.icon.hWnd, command);
				let _ = SetForegroundWindow(self.icon.hWnd);
			}
		}
		fn emit(&self, event: Event) {
			self.events.push(event);
			(self.wake)();
		}
		/// Replaces the native menu's items with the current rows.
		fn rebuild_menu(&self) -> bool {
			let rows = self.menu_state.borrow().rows();
			// SAFETY: this state owns the menu, and it is not showing: only `menu` opens it, and
			// that rebuilds before tracking starts.
			unsafe {
				while GetMenuItemCount(Some(self.menu)) > 0 {
					if DeleteMenu(self.menu, 0, MF_BYPOSITION).is_err() {
						return false;
					}
				}
				for row in rows {
					let (flags, id, text) = match row {
						Row::Separator => (MF_SEPARATOR, 0, String::new()),
						Row::Info(text) => (MF_STRING | MF_GRAYED, 0, text),
						Row::Action {
							label,
							event,
							checked,
							enabled,
						} => {
							let mut flags = MF_STRING;
							if checked == Some(true) {
								flags |= MF_CHECKED;
							}
							if !enabled {
								flags |= MF_GRAYED;
							}
							let id = match event {
								Event::Show => SHOW,
								Event::Quit => QUIT,
								Event::Restart => RESTART,
								Event::ToggleMute => MUTE,
								Event::ToggleDeafen => DEAFEN,
								Event::Disconnect => DISCONNECT,
								Event::Unavailable => continue,
							};
							(flags, id, label)
						}
					};
					// An ampersand would otherwise mark a mnemonic. The menu copies the text.
					let text: Vec<u16> = text
						.replace('&', "&&")
						.encode_utf16()
						.chain(std::iter::once(0))
						.collect();
					if AppendMenuW(self.menu, flags, id, windows::core::PCWSTR(text.as_ptr()))
						.is_err()
					{
						return false;
					}
				}
				if SetMenuDefaultItem(self.menu, SHOW as u32, 0).is_err() {
					return false;
				}
			}
			self.menu_stale.set(false);
			true
		}
		fn menu(&self) {
			if self.menu_stale.get() {
				// A failed rebuild keeps the stale flag; the next opening tries again.
				let _ = self.rebuild_menu();
			}
			let mut cursor = POINT::default();
			// SAFETY: live owned menu/window and stack cursor; TrackPopupMenu runs a nested UI loop.
			let command = unsafe {
				if GetCursorPos(&mut cursor).is_err() {
					return;
				}
				let _ = SetForegroundWindow(self.icon.hWnd);
				let command = TrackPopupMenu(
					self.menu,
					TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
					cursor.x,
					cursor.y,
					None,
					self.icon.hWnd,
					None,
				)
				.0 as usize;
				let _ = PostMessageW(Some(self.icon.hWnd), WM_NULL, WPARAM(0), LPARAM(0));
				command
			};
			self.activate(command);
		}
		fn activate(&self, command: usize) {
			if let Some(event) = match command {
				SHOW => Some(Event::Show),
				QUIT => Some(Event::Quit),
				RESTART => Some(Event::Restart),
				MUTE => Some(Event::ToggleMute),
				DEAFEN => Some(Event::ToggleDeafen),
				DISCONNECT => Some(Event::Disconnect),
				_ => None,
			} {
				if event.restores() {
					self.restore();
				}
				self.emit(event);
			}
		}
	}

	impl Drop for Tray {
		fn drop(&mut self) {
			self.state.enabled.set(false);
			if self.state.hooked.get() {
				// SAFETY: Rc makes Tray !Send; only restore our hook if it is still atop the chain.
				unsafe {
					let hwnd = self.state.icon.hWnd;
					if GetWindowLongPtrW(hwnd, GWLP_WNDPROC) == callback as *const () as isize
						&& SetWindowLongPtrW(
							hwnd,
							GWLP_WNDPROC,
							self.state.previous.unwrap() as *const () as isize,
						) != 0
					{
						self.state.hooked.set(false);
						let _ = RemovePropW(hwnd, w!("Serein.TrayState"));
						drop(Rc::from_raw(Rc::as_ptr(&self.state)));
					}
				}
				// A newer hook may still call ours: retain disabled state until WM_NCDESTROY.
			}
			self.state.remove_icon();
		}
	}
	impl Drop for State {
		fn drop(&mut self) {
			// SAFETY: this state owns the menu; callback Rc copies keep it alive during nested menus.
			let _ = unsafe { DestroyMenu(self.menu) };
			for hicon in self.icons.iter() {
				let _ = unsafe { DestroyIcon(hicon) };
			}
		}
	}

	fn system_uses_light_theme() -> bool {
		let mut value: u32 = 0;
		let mut bytes = std::mem::size_of::<u32>() as u32;
		// SAFETY: static NUL-terminated wide key/value names and a 4-byte stack buffer matching `bytes`.
		let status = unsafe {
			RegGetValueW(
				HKEY_CURRENT_USER,
				PERSONALIZE,
				SYSTEM_USES_LIGHT_THEME,
				RRF_RT_REG_DWORD,
				None,
				Some((&mut value as *mut u32).cast()),
				Some(&mut bytes),
			)
		};
		let dword = (status == ERROR_SUCCESS && bytes == std::mem::size_of::<u32>() as u32)
			.then_some(value);
		super::light_taskbar_from_registry_value(dword)
	}

	/// Inspects `WM_SETTINGCHANGE`'s `lparam` up to the length of `"ImmersiveColorSet"` + 1
	/// without reading past a NUL terminator or allocating.
	unsafe fn is_immersive_color_change(lparam: LPARAM) -> bool {
		if lparam.0 == 0 {
			return false;
		}
		let ptr = lparam.0 as *const u16;
		let mut units = [0u16; 18];
		let mut len = 0;
		while len < units.len() {
			// SAFETY: `WM_SETTINGCHANGE` delivers a NUL-terminated UTF-16 string in `lparam`;
			// reading stops at the first NUL or after 18 units (longer than the target).
			let unit = unsafe { ptr.add(len).read_unaligned() };
			if unit == 0 {
				break;
			}
			units[len] = unit;
			len += 1;
		}
		super::matches_immersive_color_set(&units[..len])
	}

	fn create_voice_icons() -> Icons {
		let Ok(atlas_image) = image::load_from_memory_with_format(ATLAS, image::ImageFormat::Png)
		else {
			return Icons {
				unmuted_dark_taskbar: None,
				unmuted_light_taskbar: None,
				speaking: None,
				muted: None,
				deafened: None,
			};
		};
		let atlas = atlas_image.into_rgba8();

		let extract = |cell: usize, rgb: [u8; 3]| -> Option<HICON> {
			let col = cell % 8;
			let row = cell / 8;
			let base_x = (col * 64) as u32;
			let base_y = (row * 64) as u32;
			let mut bgra = [0u8; ICON_SIZE * ICON_SIZE * 4];
			let [cr, cg, cb] = rgb;

			for dy in 0..ICON_SIZE {
				for dx in 0..ICON_SIZE {
					let sx = base_x + (dx as u32) * 2;
					let sy = base_y + (dy as u32) * 2;
					let a00 = atlas.get_pixel(sx, sy)[3] as u32;
					let a01 = atlas.get_pixel(sx + 1, sy)[3] as u32;
					let a10 = atlas.get_pixel(sx, sy + 1)[3] as u32;
					let a11 = atlas.get_pixel(sx + 1, sy + 1)[3] as u32;
					let alpha = ((a00 + a01 + a10 + a11 + 2) / 4) as u8;

					let idx = (dy * ICON_SIZE + dx) * 4;
					let a = alpha as u16;
					bgra[idx] = ((cb as u16 * a) / 255) as u8;
					bgra[idx + 1] = ((cg as u16 * a) / 255) as u8;
					bgra[idx + 2] = ((cr as u16 * a) / 255) as u8;
					bgra[idx + 3] = alpha;
				}
			}
			unsafe { create_hicon_from_bgra(ICON_SIZE as u32, ICON_SIZE as u32, &bgra) }
		};

		let extract_gradient =
			|cell: usize, top_left: [u8; 3], bottom_right: [u8; 3]| -> Option<HICON> {
				let col = cell % 8;
				let row = cell / 8;
				let base_x = (col * 64) as u32;
				let base_y = (row * 64) as u32;
				let mut bgra = [0u8; ICON_SIZE * ICON_SIZE * 4];

				for dy in 0..ICON_SIZE {
					for dx in 0..ICON_SIZE {
						let sx = base_x + (dx as u32) * 2;
						let sy = base_y + (dy as u32) * 2;
						let a00 = atlas.get_pixel(sx, sy)[3] as u32;
						let a01 = atlas.get_pixel(sx + 1, sy)[3] as u32;
						let a10 = atlas.get_pixel(sx, sy + 1)[3] as u32;
						let a11 = atlas.get_pixel(sx + 1, sy + 1)[3] as u32;
						let alpha = ((a00 + a01 + a10 + a11 + 2) / 4) as u8;

						// Diagonal interpolation factor across 32x32: dx + dy in 0..=62
						let t = (dx + dy) as u32;
						let cr = ((top_left[0] as u32 * (62 - t) + bottom_right[0] as u32 * t) / 62)
							as u16;
						let cg = ((top_left[1] as u32 * (62 - t) + bottom_right[1] as u32 * t) / 62)
							as u16;
						let cb = ((top_left[2] as u32 * (62 - t) + bottom_right[2] as u32 * t) / 62)
							as u16;

						let idx = (dy * ICON_SIZE + dx) * 4;
						let a = alpha as u16;
						bgra[idx] = ((cb * a) / 255) as u8;
						bgra[idx + 1] = ((cg * a) / 255) as u8;
						bgra[idx + 2] = ((cr * a) / 255) as u8;
						bgra[idx + 3] = alpha;
					}
				}
				unsafe { create_hicon_from_bgra(ICON_SIZE as u32, ICON_SIZE as u32, &bgra) }
			};

		Icons {
			unmuted_dark_taskbar: extract(58, UNMUTED_DARK_TASKBAR),
			unmuted_light_taskbar: extract(58, DARK_MARK_RGB),
			speaking: extract_gradient(58, [100, 165, 255], [120, 50, 230]),
			muted: extract(4, [242, 63, 67]),
			deafened: extract(6, [242, 63, 67]),
		}
	}

	unsafe fn create_hicon_from_bgra(width: u32, height: u32, bgra: &[u8]) -> Option<HICON> {
		use windows::Win32::Graphics::Gdi::{
			BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
			DeleteObject,
		};
		use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, ICONINFO};

		let mask_stride = width.div_ceil(32) * 4;
		let mask_bytes = vec![0u8; (mask_stride * height) as usize];
		// SAFETY: mask_bytes has valid stride and length for width * height monochrome bitmap.
		let mask = unsafe {
			CreateBitmap(
				width as i32,
				height as i32,
				1,
				1,
				Some(mask_bytes.as_ptr().cast()),
			)
		};
		if mask.is_invalid() {
			return None;
		}

		let bi = BITMAPINFOHEADER {
			biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
			biWidth: width as i32,
			biHeight: -(height as i32),
			biPlanes: 1,
			biBitCount: 32,
			biCompression: BI_RGB.0,
			..Default::default()
		};
		let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
		let info = BITMAPINFO {
			bmiHeader: bi,
			bmiColors: [Default::default()],
		};
		// SAFETY: creates a 32-bit top-down DIB section for icon color data.
		let color =
			match unsafe { CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0) } {
				Ok(c) => c,
				Err(_) => {
					let _ = unsafe { DeleteObject(mask.into()) };
					return None;
				}
			};

		if !bits.is_null() {
			// SAFETY: bits points to a valid DIB buffer of width * height * 4 bytes.
			unsafe {
				std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits.cast(), bgra.len());
			}
		}

		let icon_info = ICONINFO {
			fIcon: true.into(),
			xHotspot: 0,
			yHotspot: 0,
			hbmMask: mask,
			hbmColor: color,
		};
		// SAFETY: mask and color are valid owned HBITMAPs; icon is created and bitmap handles are released.
		let hicon = unsafe { CreateIconIndirect(&icon_info).ok() };
		let _ = unsafe { DeleteObject(mask.into()) };
		let _ = unsafe { DeleteObject(color.into()) };
		hicon
	}

	unsafe extern "system" fn callback(
		hwnd: HWND,
		message: u32,
		wparam: WPARAM,
		lparam: LPARAM,
	) -> LRESULT {
		// SAFETY: the UI-thread registration installed this property before replacing WNDPROC.
		let pointer = unsafe { GetPropW(hwnd, w!("Serein.TrayState")).0.cast::<State>() };
		if pointer.is_null() {
			// SAFETY: no owned state is accessible; use the OS default rather than a stale pointer.
			return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
		}
		// SAFETY: Tray retains this Rc until the subclass is removed. Retain a temporary Rc so
		// nested menu dispatch may disable/drop Tray without invalidating the current callback.
		let state = unsafe {
			Rc::increment_strong_count(pointer);
			Rc::from_raw(pointer)
		};
		if state.enabled.get() && message == state.icon.uCallbackMessage {
			match lparam.0 as u32 & 0xffff {
				NIN_SELECT | NIN_KEYSELECT => {
					state.restore();
					state.emit(Event::Show);
				}
				WM_CONTEXTMENU => state.menu(),
				_ => {}
			}
			return LRESULT(0);
		}
		if state.enabled.get() && message == state.restart {
			state.present.set(false);
			if !state.add_icon() {
				state.restore();
				state.emit(Event::Unavailable);
			}
		}
		if state.enabled.get()
			&& (message == WM_THEMECHANGED
				// SAFETY: `WM_SETTINGCHANGE` delivers either null or a NUL-terminated UTF-16 string.
				|| (message == WM_SETTINGCHANGE && unsafe { is_immersive_color_change(lparam) }))
		{
			state.refresh_taskbar_theme();
		}
		if message == WM_NCDESTROY {
			let hooked = state.hooked.replace(false);
			state.remove_icon();
			// SAFETY: remove only our property as the window is destroyed.
			let _ = unsafe { RemovePropW(hwnd, w!("Serein.TrayState")) };
			if hooked {
				// SAFETY: the destroyed window cannot dispatch again; release its registration Rc.
				unsafe {
					drop(Rc::from_raw(pointer));
				}
			}
		}
		// SAFETY: every unhandled message follows the original winit subclass chain.
		unsafe { CallWindowProcW(state.previous, hwnd, message, wparam, lparam) }
	}

	#[cfg(test)]
	mod tests {
		use super::*;
		use winit::{event_loop::EventLoop, platform::windows::EventLoopBuilderExtWindows};

		#[test]
		#[ignore = "Requires an interactive Windows shell; creates only a synthetic test window/icon"]
		#[allow(deprecated)]
		fn native_minimize_restore_restart_quit_and_cleanup() {
			let mut builder = EventLoop::builder();
			builder.with_any_thread(true);
			let event_loop = builder.build().unwrap();
			let window = Arc::new(
				event_loop
					.create_window(
						winit::window::Window::default_attributes()
							.with_title("Serein synthetic tray test")
							.with_inner_size(winit::dpi::LogicalSize::new(320., 200.))
							.with_visible(false),
					)
					.unwrap(),
			);
			let wakes = Rc::new(Cell::new(0));
			let wake = wakes.clone();
			let menu = Menu::default();
			let translate = |text: Text<'_>| format!("{text:?}");
			let tray = Tray::new(
				window.clone(),
				move || wake.set(wake.get() + 1),
				&menu,
				translate,
			)
			.unwrap();
			let hwnd = tray.state.icon.hWnd;
			let icon = tray.state.icon;
			assert!(Tray::new(window.clone(), || {}, &menu, translate).is_err());
			assert!(tray.state.icons.unmuted_dark_taskbar.is_some());
			assert!(tray.state.icons.unmuted_light_taskbar.is_some());
			assert_ne!(
				tray.state.icons.unmuted_dark_taskbar,
				tray.state.icons.unmuted_light_taskbar
			);
			// SAFETY: every API here targets only this test-owned synthetic window/menu/icon.
			unsafe {
				let actual_light = system_uses_light_theme();
				let stale =
					Presentation::effective(super::super::VoiceState::Unmuted, !actual_light);
				let env: Vec<u16> = "Environment\0".encode_utf16().collect();
				let color_set: Vec<u16> = "ImmersiveColorSet\0".encode_utf16().collect();
				assert!(!is_immersive_color_change(LPARAM(0)));
				assert!(!is_immersive_color_change(LPARAM(env.as_ptr() as isize)));
				assert!(is_immersive_color_change(LPARAM(
					color_set.as_ptr() as isize
				)));
				tray.state.applied_presentation.set(Some(stale));
				let _ = SendMessageW(
					hwnd,
					WM_SETTINGCHANGE,
					None,
					Some(LPARAM(color_set.as_ptr() as isize)),
				);
				assert_eq!(
					tray.state.applied_presentation.get(),
					Some(Presentation::effective(
						super::super::VoiceState::Unmuted,
						actual_light,
					))
				);
				tray.state.applied_presentation.set(Some(stale));
				let _ = SendMessageW(hwnd, WM_THEMECHANGED, None, None);
				assert_eq!(
					tray.state.applied_presentation.get(),
					Some(Presentation::effective(
						super::super::VoiceState::Unmuted,
						actual_light,
					))
				);
				let _ = ShowWindow(hwnd, SW_MINIMIZE);
				assert!(IsWindowVisible(hwnd).as_bool());
				assert!(IsIconic(hwnd).as_bool());
				let _ = SendMessageW(
					hwnd,
					icon.uCallbackMessage,
					None,
					Some(LPARAM(((ID as u32) << 16 | NIN_KEYSELECT) as isize)),
				);
				assert!(IsWindowVisible(hwnd).as_bool());
				assert!(!IsIconic(hwnd).as_bool());
				assert_eq!(tray.take_event(), Some(Event::Show));
				let normal_position = window.outer_position().unwrap();
				let normal_size = window.inner_size();
				// Closing a maximized window hides it without minimizing. Tray activation
				// must show it in that state rather than restoring its normal geometry.
				let _ = ShowWindow(hwnd, SW_MAXIMIZE);
				assert!(IsZoomed(hwnd).as_bool());
				let _ = ShowWindow(hwnd, SW_HIDE);
				assert!(!IsWindowVisible(hwnd).as_bool());
				let _ = SendMessageW(
					hwnd,
					icon.uCallbackMessage,
					None,
					Some(LPARAM(((ID as u32) << 16 | NIN_SELECT) as isize)),
				);
				assert!(IsWindowVisible(hwnd).as_bool());
				assert!(!IsIconic(hwnd).as_bool());
				assert!(
					IsZoomed(hwnd).as_bool(),
					"tray click preserves maximization"
				);
				assert_eq!(tray.take_event(), Some(Event::Show));
				// Follow the desktop's Visible/Minimized/Focus viewport commands too.
				window.set_visible(true);
				window.set_minimized(false);
				window.focus_window();
				assert!(IsZoomed(hwnd).as_bool());
				tray.state.activate(SHOW);
				assert!(
					IsZoomed(hwnd).as_bool(),
					"Show is idempotent while maximized"
				);
				assert_eq!(tray.take_event(), Some(Event::Show));
				// A taskbar-minimized maximized window still needs SW_RESTORE.
				let _ = ShowWindow(hwnd, SW_MINIMIZE);
				assert!(IsIconic(hwnd).as_bool());
				tray.state.activate(SHOW);
				assert!(!IsIconic(hwnd).as_bool());
				assert!(IsZoomed(hwnd).as_bool());
				assert_eq!(tray.take_event(), Some(Event::Show));
				let _ = ShowWindow(hwnd, SW_RESTORE);
				let _ = ShowWindow(hwnd, SW_HIDE);
				tray.state.activate(SHOW);
				assert!(IsWindowVisible(hwnd).as_bool());
				assert!(!IsIconic(hwnd).as_bool());
				assert!(!IsZoomed(hwnd).as_bool());
				assert_eq!(window.outer_position().unwrap(), normal_position);
				assert_eq!(window.inner_size(), normal_size);
				assert_eq!(tray.take_event(), Some(Event::Show));
				tray.state.remove_icon();
				let _ = SendMessageW(hwnd, tray.state.restart, None, None);
				assert!(tray.state.present.get());
				assert_eq!(
					GetMenuItemID(tray.state.menu, GetMenuItemCount(Some(tray.state.menu)) - 1),
					QUIT as u32
				);
				tray.state.activate(QUIT);
				assert_eq!(tray.take_event(), Some(Event::Quit));
				assert!(IsWindow(Some(hwnd)).as_bool()); // Quit is an app event, never forced destruction.
				let _ = ShowWindow(hwnd, SW_MINIMIZE);
				assert!(IsWindowVisible(hwnd).as_bool());
				drop(tray);
				assert!(IsWindowVisible(hwnd).as_bool());
				assert!(GetPropW(hwnd, w!("Serein.TrayState")).is_invalid());
				assert_ne!(
					GetWindowLongPtrW(hwnd, GWLP_WNDPROC),
					callback as *const () as isize
				);
				assert!(!Shell_NotifyIconW(NIM_MODIFY, &icon).as_bool());
				// Startup can minimize before the asynchronous preference enables the tray.
				let _ = ShowWindow(hwnd, SW_MINIMIZE);
				let late_tray = Tray::new(window.clone(), || {}, &menu, translate).unwrap();
				assert!(IsIconic(hwnd).as_bool());
				assert!(IsWindowVisible(hwnd).as_bool());
				drop(late_tray);
				assert!(IsWindowVisible(hwnd).as_bool());
				assert!(IsIconic(hwnd).as_bool());
			}
			assert_eq!(wakes.get(), 6);
			window.set_visible(false);
		}
	}
}

#[cfg(test)]
mod tests {
	#[test]
	fn failed_voice_icon_updates_retry_without_losing_the_desired_state() {
		use super::{Presentation, VoiceState, update_presentation};
		use std::cell::Cell;
		let desired = Cell::new(VoiceState::Unmuted);
		let applied = Cell::new(Some(Presentation::effective(VoiceState::Unmuted, false)));
		let attempts = Cell::new(0);
		let update = |success| {
			update_presentation(&desired, &applied, VoiceState::Muted, false, |_| {
				attempts.set(attempts.get() + 1);
				success
			});
		};
		update(false);
		assert_eq!(desired.get(), VoiceState::Muted);
		assert_eq!(
			applied.get(),
			Some(Presentation::effective(VoiceState::Unmuted, false))
		);
		update(true);
		update(true);
		assert_eq!(attempts.get(), 2);
		assert_eq!(
			applied.get(),
			Some(Presentation::effective(VoiceState::Muted, false))
		);
		applied.set(None); // Explorer lost the registration.
		update(true);
		assert_eq!(attempts.get(), 3);
		for state in [VoiceState::Speaking, VoiceState::Deafened] {
			update_presentation(&desired, &applied, state, false, |_| true);
			assert_eq!(applied.get(), Some(Presentation::effective(state, false)));
		}
	}

	use super::*;

	#[cfg(target_os = "linux")]
	#[test]
	fn gnome_badge_matches_a_desktop_name_in_a_combined_session() {
		assert!(uses_attention_badge("ubuntu:GNOME"));
		assert!(!uses_attention_badge("KDE"));
	}

	#[test]
	fn localized_tray_menu_preserves_events_and_state() {
		let menu = Menu {
			language: Some("pl"),
			account: Some("User\nName"),
			call: Some("Channel\tName"),
			pings: 22,
			muted: false,
			deafened: true,
		};
		let state = MenuState::new(&menu, |text| match text {
			Text::Show => "Pokaż Serein".into(),
			Text::Unread(count) => format!("Pings: {count}"),
			Text::InVoice(channel) => format!("Voice: {channel}"),
			other => format!("{other:?}"),
		});
		assert_eq!(state.rows[0], Row::Info("UserName".into()));
		assert_eq!(state.rows[1], Row::Info("Pings: 22".into()));
		assert_eq!(state.rows[2], Row::Info("Voice: ChannelName".into()));
		let action = |event| {
			state.rows.iter().find_map(|row| match row {
				Row::Action {
					label,
					event: actual,
					checked,
					enabled,
				} if *actual == event => Some((label.as_str(), *checked, *enabled)),
				_ => None,
			})
		};
		assert_eq!(action(Event::Show), Some(("Pokaż Serein", None, true)));
		assert_eq!(action(Event::ToggleMute), Some(("Mute", Some(true), true)));
		assert_eq!(
			action(Event::ToggleDeafen),
			Some(("Deafen", Some(true), true)),
		);
		assert_eq!(action(Event::Disconnect), Some(("Disconnect", None, true)));
		assert_eq!(action(Event::Restart), Some(("Restart", None, true)));
		assert_eq!(action(Event::Quit), Some(("Quit", None, true)));
		#[cfg(target_os = "linux")]
		assert_eq!(action(Event::Minimize), Some(("Minimize", None, true)));
	}

	#[test]
	fn localized_tray_menu_cache_tracks_language_and_bounded_names() {
		let long = "ą".repeat(80);
		let menu = Menu {
			language: Some("pl"),
			account: Some(&long),
			..Default::default()
		};
		let state = MenuState::new(&menu, |text| format!("{text:?}"));
		assert_eq!(state.account.as_deref(), Some("ą".repeat(64).as_str()));
		assert!(state.matches(&menu));
		assert!(!state.matches(&Menu {
			language: Some("en-US"),
			..menu
		}));
		assert!(!state.matches(&Menu { pings: 1, ..menu }));
		assert!(state.rows.iter().any(|row| matches!(
			row,
			Row::Action {
				event: Event::Disconnect,
				enabled: false,
				..
			}
		)));
		assert!(!state.rows.iter().any(|row| matches!(
			row,
			Row::Info(text) if text == "Unread(0)"
		)));
	}

	#[test]
	fn clicks_coalesce_without_losing_quit_or_failure() {
		let events = Events::default();
		events.push(Event::Quit);
		for _ in 0..1000 {
			events.push(Event::Show);
		}
		events.push(Event::Unavailable);
		assert_eq!(events.take(), Some(Event::Quit));
		assert_eq!(events.take(), Some(Event::Unavailable));
		assert_eq!(events.take(), Some(Event::Show));
		assert_eq!(events.take(), None);
	}

	#[test]
	fn taskbar_theme_change_updates_only_unmuted_and_retries_on_failure() {
		use std::cell::Cell;
		let desired = Cell::new(VoiceState::Unmuted);
		let applied = Cell::new(Some(Presentation::effective(VoiceState::Unmuted, false)));
		let attempts = Cell::new(0);
		let last = Cell::new(None);
		let apply = |state, light_taskbar, success| {
			update_presentation(&desired, &applied, state, light_taskbar, |target| {
				attempts.set(attempts.get() + 1);
				last.set(Some(target));
				success
			});
		};

		// Rejected update on light taskbar must retry on the next tick.
		apply(VoiceState::Unmuted, true, false);
		assert_eq!(attempts.get(), 1);
		assert_eq!(
			applied.get(),
			Some(Presentation {
				voice: VoiceState::Unmuted,
				light_taskbar: false,
			})
		);
		apply(VoiceState::Unmuted, true, true);
		apply(VoiceState::Unmuted, true, true);
		assert_eq!(attempts.get(), 2);
		let unmuted_light = Presentation {
			voice: VoiceState::Unmuted,
			light_taskbar: true,
		};
		assert_eq!(last.get(), Some(unmuted_light));
		assert_eq!(applied.get(), Some(unmuted_light));

		// Colored voice-state icons stay identical across taskbar theme flips.
		for state in [
			VoiceState::Speaking,
			VoiceState::Muted,
			VoiceState::Deafened,
		] {
			apply(state, false, true);
			let before = attempts.get();
			apply(state, true, true);
			assert_eq!(
				attempts.get(),
				before,
				"{state:?} must not redraw on taskbar flip"
			);
		}

		// Leaving a voice override while on a light taskbar selects the dark mark.
		apply(VoiceState::Unmuted, true, true);
		assert_eq!(last.get(), Some(unmuted_light));
		assert_eq!(applied.get(), Some(unmuted_light));
	}

	#[test]
	fn windows_registry_dword_maps_to_light_taskbar() {
		assert!(light_taskbar_from_registry_value(Some(1)));
		assert!(light_taskbar_from_registry_value(Some(2)));
		assert!(!light_taskbar_from_registry_value(Some(0)));
		assert!(!light_taskbar_from_registry_value(None));
	}

	#[test]
	fn immersive_color_set_matches_case_insensitively_only_exact_name() {
		let utf16 = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
		assert!(matches_immersive_color_set(&utf16("ImmersiveColorSet")));
		assert!(matches_immersive_color_set(&utf16("immersivecolorset")));
		assert!(!matches_immersive_color_set(&[]));
		assert!(!matches_immersive_color_set(&utf16("Environment")));
		assert!(!matches_immersive_color_set(&utf16(
			"ImmersiveColorSetExtra"
		)));
		assert!(!matches_immersive_color_set(&utf16(
			"ImmersiveColorSe\u{0174}"
		)));
	}

	#[test]
	fn linux_pixmap_switches_between_white_and_dark_preserving_alpha() {
		let alpha = [0, 128, 255];
		assert_eq!(
			tint_argb_pixmap(&alpha, false),
			[0, 255, 255, 255, 128, 255, 255, 255, 255, 255, 255, 255]
		);
		let [r, g, b] = DARK_MARK_RGB;
		assert_eq!(
			tint_argb_pixmap(&alpha, true),
			[0, r, g, b, 128, r, g, b, 255, r, g, b]
		);
	}
}
