use super::{Event, Menu, MenuState, Row, Text};
use ksni::{
	TrayMethods,
	menu::{CheckmarkItem, StandardItem},
};
use std::path::{Path, PathBuf};
use std::sync::{
	Arc,
	atomic::{AtomicU8, AtomicU64, Ordering},
};
use std::time::Duration;
use tokio::sync::{oneshot, watch};

/// How long a lost StatusNotifier host has to return, as when a panel restarts, before the
/// tray is reported unavailable. ksni registers the item again whenever a host returns.
pub const HOST_RETURN_GRACE: Duration = Duration::from_secs(5);

/// Registration has not finished.
const PENDING: u8 = 0;
/// A host shows the item.
const READY: u8 = 1;
/// Unavailable until this registration is replaced.
const UNAVAILABLE: u8 = 2;
/// The host has been gone past [`HOST_RETURN_GRACE`]. The item returns to ready with a host.
const WAITING_FOR_HOST: u8 = 3;

/// Mask of the availability state inside [`Events::availability`].
const STATE_MASK: u64 = u8::MAX as u64;

struct Events {
	bits: AtomicU8,
	/// The low byte is one of [`PENDING`], [`READY`], [`UNAVAILABLE`] or [`WAITING_FOR_HOST`].
	/// The upper bits are a generation bumped on every host loss and return, so a grace timer
	/// only fires for the loss that started it and the host has not come back since.
	availability: AtomicU64,
	wake: Box<dyn Fn() + Send + Sync>,
	restore: Box<dyn Fn() + Send + Sync>,
}

impl Events {
	fn availability(&self) -> u8 {
		self.availability.load(Ordering::Acquire) as u8
	}

	/// Bumps the generation without changing availability and returns the new generation.
	fn bump_generation(&self) -> u64 {
		let mut current = self.availability.load(Ordering::Acquire);
		loop {
			let next = ((current >> 8).wrapping_add(1) << 8) | (current & STATE_MASK);
			match self.availability.compare_exchange_weak(
				current,
				next,
				Ordering::AcqRel,
				Ordering::Acquire,
			) {
				Ok(_) => return next >> 8,
				Err(actual) => current = actual,
			}
		}
	}

	fn push(&self, event: Event) {
		if event == Event::Unavailable {
			let mut current = self.availability.load(Ordering::Acquire);
			loop {
				let next = (current & !STATE_MASK) | UNAVAILABLE as u64;
				match self.availability.compare_exchange_weak(
					current,
					next,
					Ordering::AcqRel,
					Ordering::Acquire,
				) {
					Ok(_) => break,
					Err(actual) => current = actual,
				}
			}
		}
		self.signal(event);
	}

	/// Delivers `event` without changing availability.
	fn signal(&self, event: Event) {
		// A hidden window may receive no frames, so the UI would never see this event.
		if event.restores() {
			(self.restore)();
		}
		if self.bits.fetch_or(event as u8, Ordering::Relaxed) & event as u8 == 0 {
			(self.wake)();
		}
	}
}

/// One cancellable registration on the application's runtime, never a UI-thread D-Bus call.
pub struct Tray {
	events: Arc<Events>,
	menu: watch::Sender<MenuState>,
	light_background: watch::Sender<bool>,
	_stop: oneshot::Sender<()>,
}

impl Tray {
	/// `restore` runs on the tray worker for events that need a visible window, before `wake`.
	pub fn new(
		wake: impl Fn() + Send + Sync + 'static,
		restore: impl Fn() + Send + Sync + 'static,
		initial_menu: &Menu<'_>,
		translate: impl Fn(Text<'_>) -> String,
	) -> Result<Self, &'static str> {
		let runtime = tokio::runtime::Handle::try_current()
			.map_err(|_| "The tray requires the application runtime.")?;
		let events = Arc::new(Events {
			bits: AtomicU8::new(0),
			availability: AtomicU64::new(PENDING as u64),
			wake: Box::new(wake),
			restore: Box::new(restore),
		});
		let (stop, mut stopped) = oneshot::channel();
		let (menu, mut menus) = watch::channel(MenuState::new(initial_menu, translate));
		let (light_background, mut light_backgrounds) = watch::channel(false);
		let worker_events = events.clone();
		runtime.spawn(async move {
			let Ok(icon) = image::load_from_memory_with_format(
				include_bytes!("../../../../assets/brand/serein-tray.png"),
				image::ImageFormat::Png,
			) else {
				worker_events.push(Event::Unavailable);
				return;
			};
			let icon = icon.into_rgba8();
			let (width, height) = (icon.width() as i32, icon.height() as i32);
			// Monochrome mark with no plate: keep only the shape and tint for the panel
			// color scheme; hosts that recolor symbolic icons use `icon_name` instead.
			let alpha: Vec<u8> = icon.pixels().map(|pixel| pixel[3]).collect();
			drop(icon);
			let light = *light_backgrounds.borrow_and_update();
			let pixels = super::tint_argb_pixmap(&alpha, light);
			// Flatpak exports `{FLATPAK_ID}-symbolic` into the host theme. A native
			// package exports `serein-symbolic`. Anything else leaves the name empty
			// so the host uses the pixmap: Quickshell prefers IconName and substitutes
			// an opaque missing icon when the name is absent, and Omarchy then masks
			// every `*-symbolic` icon into a solid square.
			let flatpak_id = std::env::var("FLATPAK_ID").ok();
			let flatpak_id = flatpak_id.as_deref().filter(|id| !id.is_empty());
			let native_installed = flatpak_id.is_none() && native_symbolic_icon_installed();
			let icon_name = symbolic_icon_name(flatpak_id, native_installed);
			let theme_path = icon_name
				.as_deref()
				.and_then(write_symbolic_icon)
				.unwrap_or_default();
			// GNOME AppIndicator does not refresh its overlay when NewOverlayIcon arrives.
			let attention_badge = std::env::var("XDG_CURRENT_DESKTOP")
				.as_deref()
				.is_ok_and(super::uses_attention_badge);
			let attention_icons = attention_badge.then(|| {
				let directory = tray_icon_directory(flatpak_id);
				[false, true].map(|light_background| {
					directory
						.as_deref()
						.and_then(|directory| write_attention_icon(directory, light_background))
						.unwrap_or_default()
				})
			});
			let item = Item {
				events: worker_events.clone(),
				runtime: tokio::runtime::Handle::current(),
				menu: menus.borrow_and_update().clone(),
				pixels,
				size: [width, height],
				icon_name: icon_name.unwrap_or_default(),
				theme_path,
				attention_icons,
				light_background: light,
			};
			let registration = item.disable_dbus_name(true).spawn();
			let result = tokio::select! {
				_ = &mut stopped => return,
				result = tokio::time::timeout(Duration::from_secs(3), registration) => result,
			};
			let Ok(Ok(handle)) = result else {
				worker_events.push(Event::Unavailable);
				return;
			};
			// ksni subscribes to watcher changes after registration. Recheck after
			// subscribing so a host lost during registration cannot leave a phantom tray.
			let host_present = tokio::select! {
				_ = &mut stopped => false,
				result = tokio::time::timeout(Duration::from_secs(3), async {
					let bus = zbus::Connection::session().await?;
					let dbus = zbus::fdo::DBusProxy::new(&bus).await?;
					dbus.name_has_owner("org.kde.StatusNotifierWatcher".try_into().unwrap()).await
				}) => matches!(result, Ok(Ok(true))),
			};
			if !host_present || handle.is_stopped() {
				worker_events.push(Event::Unavailable);
				let _ = tokio::time::timeout(Duration::from_secs(2), handle.shutdown()).await;
				return;
			}
			let mut current = worker_events.availability.load(Ordering::Acquire);
			loop {
				if current as u8 != PENDING {
					break;
				}
				let next = (current & !STATE_MASK) | READY as u64;
				if worker_events
					.availability
					.compare_exchange_weak(current, next, Ordering::AcqRel, Ordering::Acquire)
					.is_ok()
				{
					(worker_events.wake)();
					break;
				}
				current = worker_events.availability.load(Ordering::Acquire);
			}
			loop {
				tokio::select! {
					_ = &mut stopped => break,
					changed = menus.changed() => {
						if changed.is_err() {
							break;
						}
						let next = menus.borrow_and_update().clone();
						// A closed service keeps waiting for the stop above.
						let _ = handle.update(|item: &mut Item| item.menu = next).await;
					}
					changed = light_backgrounds.changed() => {
						if changed.is_err() {
							break;
						}
						let light = *light_backgrounds.borrow_and_update();
						let next = super::tint_argb_pixmap(&alpha, light);
						let _ = handle.update(|item: &mut Item| {
							item.pixels = next;
							item.light_background = light;
						}).await;
					}
				}
			}
			let _ = tokio::time::timeout(Duration::from_secs(2), handle.shutdown()).await;
		});
		Ok(Self {
			events,
			menu,
			light_background,
			_stop: stop,
		})
	}
	pub fn is_available(&self) -> bool {
		self.events.availability() == READY
	}

	/// Whether the host has been gone past [`HOST_RETURN_GRACE`].
	pub fn is_waiting_for_host(&self) -> bool {
		self.events.availability() == WAITING_FOR_HOST
	}

	/// Whether the tray is available, or becomes available again on its own when a host
	/// returns. The application should keep such a tray. Reads the state once, so a host
	/// leaving or returning meanwhile cannot make a recoverable tray look failed.
	pub fn is_recoverable(&self) -> bool {
		matches!(self.events.availability(), READY | WAITING_FOR_HOST)
	}

	pub fn set_voice_state(&self, _state: super::VoiceState) {}

	pub fn set_light_background(&self, light: bool) {
		self.light_background.send_if_modified(|shown| {
			let changed = *shown != light;
			if changed {
				*shown = light;
			}
			changed
		});
	}

	pub fn set_menu(&self, menu: &Menu<'_>, translate: impl Fn(Text<'_>) -> String) {
		self.menu.send_if_modified(|shown| {
			let changed = !shown.matches(menu);
			if changed {
				*shown = MenuState::new(menu, translate);
			}
			changed
		});
	}

	pub fn take_event(&self) -> Option<Event> {
		[
			Event::Quit,
			Event::Restart,
			Event::Minimize,
			Event::Unavailable,
			Event::Show,
			Event::ToggleMute,
			Event::ToggleDeafen,
			Event::Disconnect,
		]
		.into_iter()
		.find(|event| {
			self.events
				.bits
				.fetch_and(!(*event as u8), Ordering::Relaxed)
				& *event as u8
				!= 0
		})
	}
}

impl Drop for Tray {
	/// Cancels a pending host-loss grace timer, which would otherwise restore the window for
	/// a tray the application already dropped.
	fn drop(&mut self) {
		self.events.bump_generation();
	}
}

/// Symbolic icon name; GNOME's AppIndicator extension and Plasma recolor these to match the
/// panel, so the tray mark follows the shell's own foreground colour like a native icon.
const ICON_NAME: &str = "serein-symbolic";

/// Name advertised on the StatusNotifier item.
///
/// A Flatpak id is used only when it is a safe icon name. An invalid id does not fall
/// back to the native name: the sandbox does not install that icon on the host.
fn symbolic_icon_name(flatpak_id: Option<&str>, native_installed: bool) -> Option<String> {
	if let Some(id) = flatpak_id {
		return safe_icon_id(id).map(|id| format!("{id}-symbolic"));
	}
	native_installed.then(|| ICON_NAME.to_owned())
}

fn safe_icon_id(id: &str) -> Option<&str> {
	if id.is_empty() || id.len() > 120 || id.contains("..") {
		return None;
	}
	let mut bytes = id.bytes();
	let first = bytes.next()?;
	if !first.is_ascii_alphanumeric() {
		return None;
	}
	if bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-')) {
		Some(id)
	} else {
		None
	}
}

fn native_symbolic_icon_installed() -> bool {
	fn data_dirs() -> Vec<std::path::PathBuf> {
		let mut dirs = Vec::new();
		if let Some(path) = std::env::var_os("XDG_DATA_HOME")
			.map(std::path::PathBuf::from)
			.filter(|path| path.is_absolute())
		{
			dirs.push(path);
		} else if let Some(home) = std::env::var_os("HOME")
			.map(std::path::PathBuf::from)
			.filter(|path| path.is_absolute())
		{
			dirs.push(home.join(".local/share"));
		}
		// XDG treats an empty XDG_DATA_DIRS like an unset one.
		match std::env::var_os("XDG_DATA_DIRS").filter(|list| !list.is_empty()) {
			Some(list) => {
				dirs.extend(std::env::split_paths(&list).filter(|path| path.is_absolute()))
			}
			None => {
				dirs.push(std::path::PathBuf::from("/usr/local/share"));
				dirs.push(std::path::PathBuf::from("/usr/share"));
			}
		}
		dirs
	}

	data_dirs().into_iter().any(|dir| {
		let Ok(sizes) = std::fs::read_dir(dir.join("icons/hicolor")) else {
			return false;
		};
		sizes.take(64).flatten().any(|size| {
			let apps = size.path().join("apps");
			["svg", "png"]
				.into_iter()
				.any(|ext| apps.join(format!("{ICON_NAME}.{ext}")).is_file())
		})
	})
}

/// Write the mark as a symbolic SVG into a private runtime directory and return that
/// directory, to be advertised as the item's icon theme path.
fn write_symbolic_icon(icon_name: &str) -> Option<String> {
	let stem = icon_name.strip_suffix("-symbolic")?;
	safe_icon_id(stem)?;
	let directory = tray_icon_directory(None)?;
	let svg = recolorable_svg(include_str!("../../../../assets/brand/serein-mark.svg"));
	std::fs::write(directory.join(format!("{icon_name}.svg")), svg).ok()?;
	directory.to_str().map(str::to_owned)
}

fn write_attention_icon(directory: &Path, light_background: bool) -> Option<String> {
	let (name, fill) = if light_background {
		("serein-attention-dark.svg", "#202225")
	} else {
		("serein-attention-light.svg", "#fff")
	};
	let path = directory.join(name);
	// GNOME can leave raw pixmap content behind when switching back to a named icon.
	let svg = include_str!("../../../../assets/brand/serein-mark.svg")
		.replace("fill=\"#fff\"", &format!("fill=\"{fill}\""))
		.replace(
			"</svg>",
			"<circle cx=\"710\" cy=\"698\" r=\"109\" fill=\"#f23f43\"/>\n</svg>",
		);
	std::fs::write(&path, svg).ok()?;
	path.to_str().map(str::to_owned)
}

fn tray_icon_directory(flatpak_id: Option<&str>) -> Option<PathBuf> {
	use std::os::unix::fs::DirBuilderExt as _;
	let mut base = std::env::var_os("XDG_RUNTIME_DIR")
		.map(PathBuf::from)
		.filter(|path| path.is_absolute())?;
	// This is the runtime directory that the host and Flatpak can both read.
	if let Some(id) = flatpak_id {
		base.push("app");
		base.push(safe_icon_id(id)?);
	}
	let directory = base.join("serein-tray-icons");
	std::fs::DirBuilder::new()
		.recursive(true)
		.mode(0o700)
		.create(&directory)
		.ok()?;
	Some(directory)
}

/// GTK hosts recolor any `-symbolic` icon. Plasma only rewrites this stylesheet, and paints
/// the fill as authored otherwise, which left a dark mark on a dark panel. The grey is what
/// hosts that recolor nothing show.
fn recolorable_svg(mark: &str) -> String {
	mark.replace(
		"fill=\"#fff\"",
		"fill=\"currentColor\" class=\"ColorScheme-Text\"",
	)
	.replacen(
		"<path",
		"<style id=\"current-color-scheme\" type=\"text/css\">.ColorScheme-Text { color: #bebebe; }</style>\n<path",
		1,
	)
}

struct Item {
	events: Arc<Events>,
	runtime: tokio::runtime::Handle,
	menu: MenuState,
	pixels: Vec<u8>,
	size: [i32; 2],
	icon_name: String,
	theme_path: String,
	// GNOME's dark-panel and light-panel icon paths, empty if the host must use a pixmap.
	attention_icons: Option<[String; 2]>,
	light_background: bool,
}

fn draw_unread_dot(data: &mut [u8], width: i32, [center_x, center_y]: [i32; 2], radius: i32) {
	for y in center_y - radius..=center_y + radius {
		for x in center_x - radius..=center_x + radius {
			if (x - center_x).pow(2) + (y - center_y).pow(2) <= radius.pow(2) {
				let start = ((y * width + x) * 4) as usize;
				data[start..start + 4].copy_from_slice(&[255, 242, 63, 67]);
			}
		}
	}
}

impl ksni::Tray for Item {
	fn id(&self) -> String {
		"serein".into()
	}
	fn title(&self) -> String {
		"Serein".into()
	}
	fn icon_name(&self) -> String {
		self.icon_name.clone()
	}
	fn icon_theme_path(&self) -> String {
		self.theme_path.clone()
	}
	fn icon_pixmap(&self) -> Vec<ksni::Icon> {
		vec![ksni::Icon {
			width: self.size[0],
			height: self.size[1],
			data: self.pixels.clone(),
		}]
	}
	fn status(&self) -> ksni::Status {
		if self.attention_icons.is_some() && self.menu.pings > 0 {
			ksni::Status::NeedsAttention
		} else {
			ksni::Status::Active
		}
	}
	fn attention_icon_name(&self) -> String {
		self.attention_icons
			.as_ref()
			.map(|icons| icons[usize::from(self.light_background)].clone())
			.unwrap_or_default()
	}
	fn attention_icon_pixmap(&self) -> Vec<ksni::Icon> {
		if self.attention_icons.is_none() || self.menu.pings == 0 {
			return Vec::new();
		}
		let [width, height] = self.size;
		let radius = width.min(height) / 6;
		let mut data = self.pixels.clone();
		draw_unread_dot(
			&mut data,
			width,
			[width - radius - 2, height - radius - 2],
			radius,
		);
		vec![ksni::Icon {
			width,
			height,
			data,
		}]
	}
	fn overlay_icon_pixmap(&self) -> Vec<ksni::Icon> {
		if self.attention_icons.is_some() || self.menu.pings == 0 {
			return Vec::new();
		}
		// Let the host place the dot without replacing a themed or overridden icon.
		const SIZE: i32 = 16;
		let mut data = vec![0; (SIZE * SIZE * 4) as usize];
		draw_unread_dot(&mut data, SIZE, [SIZE / 2; 2], 6);
		vec![ksni::Icon {
			width: SIZE,
			height: SIZE,
			data,
		}]
	}
	fn activate(&mut self, _x: i32, _y: i32, _xdg_token: Option<String>) {
		self.events.push(Event::Show);
	}
	fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
		self.menu
			.rows()
			.into_iter()
			.map(|row| match row {
				Row::Separator => ksni::MenuItem::Separator,
				Row::Info(text) => StandardItem {
					// A lone underscore would otherwise mark an access key.
					label: text.replace('_', "__"),
					enabled: false,
					..Default::default()
				}
				.into(),
				Row::Action {
					label,
					event,
					checked: Some(checked),
					enabled,
				} => CheckmarkItem {
					label: label.replace('_', "__"),
					enabled,
					checked,
					activate: Box::new(move |item: &mut Self, _| item.events.push(event)),
					..Default::default()
				}
				.into(),
				Row::Action {
					label,
					event,
					checked: None,
					enabled,
				} => StandardItem {
					label: label.replace('_', "__"),
					enabled,
					activate: Box::new(move |item: &mut Self, _| item.events.push(event)),
					..Default::default()
				}
				.into(),
			})
			.collect()
	}
	/// Keeps the item registered with ksni while the host is gone. If no host returns within
	/// [`HOST_RETURN_GRACE`], the tray waits for one and reports itself unavailable. A host
	/// that refuses the item is not asked again, so the tray then stays unavailable.
	fn tray_unavailable(&self, reason: ksni::Error) -> bool {
		let lost = match reason {
			ksni::Error::NoWatcher | ksni::Error::NoHost => WAITING_FOR_HOST,
			_ => UNAVAILABLE,
		};
		let loss = self.events.bump_generation();
		let events = self.events.clone();
		self.runtime.spawn(async move {
			tokio::time::sleep(HOST_RETURN_GRACE).await;
			let generation = loss << 8;
			let expire = |state: u8| generation | state as u64;
			let transitioned = events
				.availability
				.compare_exchange(
					expire(READY),
					expire(lost),
					Ordering::AcqRel,
					Ordering::Acquire,
				)
				.is_ok()
				|| (lost == UNAVAILABLE
					&& events
						.availability
						.compare_exchange(
							expire(WAITING_FOR_HOST),
							expire(UNAVAILABLE),
							Ordering::AcqRel,
							Ordering::Acquire,
						)
						.is_ok());
			if !transitioned || events.availability.load(Ordering::Acquire) != expire(lost) {
				return;
			}
			events.signal(Event::Unavailable);
		});
		true
	}
	/// Makes a tray waiting for a host available again. ksni registers the item itself.
	fn tray_available(&self) {
		let mut current = self.events.availability.load(Ordering::Acquire);
		loop {
			let state = current as u8;
			let restored = state == WAITING_FOR_HOST;
			let next = (((current >> 8).wrapping_add(1)) << 8)
				| if restored { READY } else { state } as u64;
			match self.events.availability.compare_exchange_weak(
				current,
				next,
				Ordering::AcqRel,
				Ordering::Acquire,
			) {
				Ok(_) => {
					if restored {
						(self.events.wake)();
					}
					return;
				}
				Err(actual) => current = actual,
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::symbolic_icon_name;

	#[test]
	fn flatpak_id_selects_the_exported_symbolic_icon() {
		assert_eq!(
			symbolic_icon_name(Some("cz.viceverse.serein"), false).as_deref(),
			Some("cz.viceverse.serein-symbolic")
		);
		// An installed native icon must not replace a valid Flatpak id.
		assert_eq!(
			symbolic_icon_name(Some("cz.viceverse.serein"), true).as_deref(),
			Some("cz.viceverse.serein-symbolic")
		);
	}

	#[test]
	fn unsafe_flatpak_id_does_not_fall_back_to_the_native_name() {
		for id in [
			"",
			".hidden",
			"../outside",
			"a/b",
			"a..b",
			"-flag",
			"has space",
			"a\nb",
		] {
			assert_eq!(symbolic_icon_name(Some(id), true), None, "{id}");
		}
		let long = "a".repeat(121);
		assert_eq!(symbolic_icon_name(Some(&long), true), None);
	}

	#[test]
	fn unpackaged_run_uses_the_pixmap_unless_the_native_icon_is_installed() {
		assert_eq!(symbolic_icon_name(None, false), None);
		assert_eq!(
			symbolic_icon_name(None, true).as_deref(),
			Some("serein-symbolic")
		);
	}
}
