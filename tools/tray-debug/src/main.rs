//! Offline Linux tray check. Run with `dbus-run-session -- cargo run --locked -p tray-debug`.
#[cfg(target_os = "linux")]
#[path = "../../../crates/platform/src/tray.rs"]
// The tool compiles the platform tray source directly and exercises only its D-Bus item, so
// the menu API it also contains is unused here.
#[allow(dead_code)]
mod tray;

pub use egui;
// `tray_window.rs` addresses the compositor helper through `platform::compositor`, so this
// tool depends on the real crate; it's already built for other workspace members.
use platform as _;
#[path = "../../../apps/desktop/src/tray_window.rs"]
mod tray_window;

#[cfg(not(target_os = "linux"))]
fn main() {
	check_window();
	println!("Linux D-Bus and compositor checks require Linux; not run on this host.");
}

#[cfg(target_os = "linux")]
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
	check_window();
	tokio::time::timeout(std::time::Duration::from_secs(30), linux::check()).await?
}

#[cfg(target_os = "linux")]
mod linux {
	use super::tray::{self, Event, Tray};
	use std::{
		future::poll_fn,
		pin::Pin,
		sync::{
			Arc,
			atomic::{AtomicBool, Ordering},
		},
		time::Duration,
	};
	use tokio::sync::{Notify, watch};
	use zbus::export::futures_core::Stream as _;

	/// Synthetic host: reports each registered item, drops its own name once when the first
	/// flag is set, and refuses items while the second is.
	struct Watcher(watch::Sender<String>, Arc<AtomicBool>, Arc<AtomicBool>);
	#[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
	impl Watcher {
		fn register_status_notifier_item(&self, service: String) -> zbus::fdo::Result<()> {
			if self.2.load(Ordering::Relaxed) {
				return Err(zbus::fdo::Error::Failed("synthetic refusal".into()));
			}

			self.0.send_replace(service);

			Ok(())
		}
		#[zbus(property)]
		async fn is_status_notifier_host_registered(
			&self,
			#[zbus(connection)] bus: &zbus::Connection,
		) -> bool {
			if self.1.swap(false, Ordering::Relaxed) {
				bus.release_name("org.kde.StatusNotifierWatcher")
					.await
					.unwrap();
			}
			true
		}
	}

	async fn event(tray: &Tray, wake: &Notify, expected: Event) {
		loop {
			if let Some(actual) = tray.take_event() {
				assert_eq!(actual, expected);
				return;
			}
			wake.notified().await;
		}
	}

	pub async fn check() -> Result<(), Box<dyn std::error::Error>> {
		assert!(tray::supported());
		let bus = zbus::Connection::session().await?;
		let dbus = zbus::fdo::DBusProxy::new(&bus).await?;
		assert!(
			!dbus
				.name_has_owner("org.kde.StatusNotifierWatcher".try_into()?)
				.await?,
			"Use dbus-run-session; never replace a real desktop watcher."
		);
		let wake = Arc::new(Notify::new());
		let translate = |text: tray::Text<'_>| format!("{text:?}");
		let start = |menu: &tray::Menu<'_>| {
			let wake = wake.clone();
			Tray::new(move || wake.notify_one(), || {}, menu, translate).unwrap()
		};
		let missing = start(&tray::Menu::default());
		event(&missing, &wake, Event::Unavailable).await;
		assert!(!missing.is_available());
		drop(missing);
		println!("PASS: absent host");

		let (registered, mut registration) = watch::channel(String::new());
		let lose_during_registration = Arc::new(AtomicBool::new(false));
		let refuse_items = Arc::new(AtomicBool::new(false));
		let host = zbus::connection::Builder::session()?
			.name("org.kde.StatusNotifierWatcher")?
			.serve_at(
				"/StatusNotifierWatcher",
				Watcher(
					registered,
					lose_during_registration.clone(),
					refuse_items.clone(),
				),
			)?
			.build()
			.await?;
		// A call row ahead of the actions enables Disconnect and shifts every menu id.
		let menu_state = tray::Menu {
			call: Some("Synthetic"),
			..Default::default()
		};
		let tray = start(&menu_state);
		for state in [
			tray::VoiceState::Unmuted,
			tray::VoiceState::Speaking,
			tray::VoiceState::Muted,
			tray::VoiceState::Deafened,
		] {
			tray.set_voice_state(state);
		}
		registration.changed().await?;
		while !tray.is_available() {
			wake.notified().await;
		}
		println!("PASS: registration");
		let service = registration.borrow_and_update().clone();
		let item: zbus::Proxy<'_> = zbus::proxy::Builder::new(&bus)
			.destination(service.as_str())?
			.path("/StatusNotifierItem")?
			.interface("org.kde.StatusNotifierItem")?
			.cache_properties(zbus::proxy::CacheProperties::No)
			.build()
			.await?;
		assert_eq!(item.get_property::<String>("Title").await?, "Serein");
		type Pixmaps = Vec<(i32, i32, Vec<u8>)>;
		let icon: Pixmaps = item.get_property("IconPixmap").await?;
		assert_eq!(icon.len(), 1);
		let (width, height, pixels) = &icon[0];
		assert_eq!(pixels.len(), (width * height * 4) as usize);
		for _ in 0..16 {
			item.call::<_, _, ()>("Activate", &(0i32, 0i32)).await?;
		}
		event(&tray, &wake, Event::Show).await;
		assert_eq!(tray.take_event(), None, "Show events must coalesce");
		println!("PASS: icon and coalesced activation");
		let menu_path: zbus::zvariant::OwnedObjectPath = item.get_property("Menu").await?;
		let menu =
			zbus::Proxy::new(&bus, service.clone(), menu_path, "com.canonical.dbusmenu").await?;
		// ksni numbers every row, separators included: call, separator, Show, Minimize,
		// separator, Mute, Deafen, Disconnect, separator, Restart, Quit.
		for (id, expected) in [
			(3i32, Event::Show),
			(4, Event::Minimize),
			(6, Event::ToggleMute),
			(7, Event::ToggleDeafen),
			(8, Event::Disconnect),
			(10, Event::Restart),
			(11, Event::Quit),
		] {
			menu.call::<_, _, ()>(
				"Event",
				&(id, "clicked", zbus::zvariant::Value::new(0i32), 0u32),
			)
			.await?;
			event(&tray, &wake, expected).await;
			println!("PASS: menu {expected:?}");
		}
		let normal_name: String = item.get_property("IconName").await?;
		let gnome = std::env::var("XDG_CURRENT_DESKTOP")
			.as_deref()
			.is_ok_and(tray::uses_attention_badge);
		let attention_name: String = item.get_property("AttentionIconName").await?;
		if gnome && let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") {
			let path = std::path::Path::new(&attention_name);
			assert!(path.is_file());
			if let Ok(flatpak_id) = std::env::var("FLATPAK_ID") {
				let shared = std::path::Path::new(&runtime).join("app").join(flatpak_id);
				assert!(
					path.starts_with(shared),
					"the Flatpak icon must be host-visible"
				);
			}
		}
		let (signal, badge_pixmap) = if gnome {
			("NewAttentionIcon", "AttentionIconPixmap")
		} else {
			("NewOverlayIcon", "OverlayIconPixmap")
		};
		let mut icon_updates = item.receive_signal(signal).await?;
		assert!(item.get_property::<Pixmaps>(badge_pixmap).await?.is_empty());
		for pings in [3, 0] {
			tray.set_menu(
				&tray::Menu {
					pings,
					..menu_state
				},
				translate,
			);
			assert!(
				poll_fn(|cx| Pin::new(&mut icon_updates).poll_next(cx))
					.await
					.is_some()
			);
			let badge: Pixmaps = item.get_property(badge_pixmap).await?;
			assert_eq!(badge.is_empty(), pings == 0);
			let expected_status = if gnome && pings > 0 {
				"NeedsAttention"
			} else {
				"Active"
			};
			assert_eq!(
				item.get_property::<String>("Status").await?,
				expected_status
			);
			assert_eq!(item.get_property::<String>("IconName").await?, normal_name);
			assert_eq!(item.get_property::<Pixmaps>("IconPixmap").await?, icon);
		}
		println!("PASS: unread dot appears and clears without replacing the base icon");
		if !attention_name.is_empty() {
			tray.set_light_background(true);
			assert!(
				poll_fn(|cx| Pin::new(&mut icon_updates).poll_next(cx))
					.await
					.is_some()
			);
			let light_mode_name: String = item.get_property("AttentionIconName").await?;
			assert_ne!(light_mode_name, attention_name);
			assert!(std::path::Path::new(&light_mode_name).is_file());
			println!("PASS: GNOME attention icon follows the desktop color scheme");
		}
		// A panel restart: the host leaves and returns within the grace period.
		host.release_name("org.kde.StatusNotifierWatcher").await?;
		host.request_name("org.kde.StatusNotifierWatcher").await?;
		registration.changed().await?;
		tokio::time::sleep(tray::HOST_RETURN_GRACE + Duration::from_secs(1)).await;
		assert_eq!(
			tray.take_event(),
			None,
			"a returning host must keep the tray"
		);
		assert!(tray.is_available());
		println!("PASS: host restart");
		host.release_name("org.kde.StatusNotifierWatcher").await?;
		event(&tray, &wake, Event::Unavailable).await;
		assert!(!tray.is_available());
		assert!(tray.is_waiting_for_host());
		println!("PASS: host loss");
		host.request_name("org.kde.StatusNotifierWatcher").await?;
		registration.changed().await?;
		while !tray.is_available() {
			wake.notified().await;
		}
		assert!(!tray.is_waiting_for_host());
		println!("PASS: host return after loss");
		refuse_items.store(true, Ordering::Relaxed);
		host.release_name("org.kde.StatusNotifierWatcher").await?;
		host.request_name("org.kde.StatusNotifierWatcher").await?;
		event(&tray, &wake, Event::Unavailable).await;
		assert!(!tray.is_waiting_for_host());
		assert!(!tray.is_recoverable());
		refuse_items.store(false, Ordering::Relaxed);
		drop(tray);
		println!("PASS: returning host refuses the item");
		while dbus.name_has_owner(service.as_str().try_into()?).await? {
			tokio::time::sleep(Duration::from_millis(10)).await;
		}
		let tray = start(&tray::Menu::default());
		registration.changed().await?;
		let service = registration.borrow_and_update().clone();
		let item = zbus::Proxy::new(
			&bus,
			service.as_str(),
			"/StatusNotifierItem",
			"org.kde.StatusNotifierItem",
		)
		.await?;
		item.call::<_, _, ()>("Activate", &(0i32, 0i32)).await?;
		event(&tray, &wake, Event::Show).await;
		drop(tray);
		while dbus.name_has_owner(service.as_str().try_into()?).await? {
			tokio::time::sleep(Duration::from_millis(10)).await;
		}
		lose_during_registration.store(true, Ordering::Relaxed);
		let tray = start(&tray::Menu::default());
		event(&tray, &wake, Event::Unavailable).await;
		assert!(!tray.is_available());
		assert!(!tray.is_waiting_for_host());
		drop(tray);
		println!("PASS: host lost during registration");
		println!(
			"PASS: absent host, registration, icon, coalesced Show, menu actions, unregister, host restart, host loss, host return and refusal (synthetic private D-Bus; no desktop rendering)."
		);
		Ok(())
	}
}

/// Exercise the desktop's actual close policy without creating a window or account.
fn check_window() {
	use egui::{ViewportCommand as Cmd, ViewportId};
	let ctx = egui::Context::default();
	let mut state = tray_window::State::default();
	let _restore = state.restorer();
	let mut close = egui::RawInput::default();
	close
		.viewports
		.get_mut(&ViewportId::ROOT)
		.unwrap()
		.events
		.push(egui::ViewportEvent::Close);
	for available in [false, true] {
		let _ = ctx.run_logic(&close, |ctx| {
			state.logic(ctx, available, true, Some(true), Some(false));
			assert!(ctx.input(|i| i.viewport().close_requested()));
		});
	}
	state.cancel_quit();
	for can_hide in [true, false] {
		// Each case starts from a mapped window.
		state.show(&ctx);
		let output = ctx.run_logic(&close, |ctx| {
			state.logic(ctx, true, can_hide, Some(true), Some(false));
			assert!(!ctx.input(|i| i.viewport().close_requested()));
			assert!(
				!state.hidden,
				"the hide stays pending until it is confirmed"
			);
		});
		let cmds = &output.viewport_commands[&ViewportId::ROOT];
		assert!(cmds.contains(&Cmd::CancelClose));
		assert!(cmds.contains(&if can_hide {
			Cmd::Visible(false)
		} else {
			Cmd::Minimized(true)
		}));
		// The compositor applies the request: unmapped for a winit hide, minimized otherwise.
		let mut confirmed = egui::RawInput::default();
		if !can_hide {
			confirmed
				.viewports
				.get_mut(&ViewportId::ROOT)
				.unwrap()
				.minimized = Some(true);
		}
		let output = ctx.run_logic(&confirmed, |ctx| {
			state.logic(ctx, true, can_hide, can_hide.then_some(false), Some(false));
		});
		assert!(
			state.hidden,
			"a confirmed hide parks the window in the tray"
		);
		assert!(
			output
				.viewport_commands
				.get(&ViewportId::ROOT)
				.is_none_or(|cmds| !cmds.contains(&Cmd::Close)),
			"a confirmed hide must not also close"
		);
	}
	// Nobody can close the hidden window, so this close is the session ending: exit, unconfirmed,
	// within the logic pass, since a hidden window gets no ui pass to send a later close.
	let output = ctx.run_logic(&close, |ctx| {
		state.logic(ctx, true, true, Some(false), Some(false));
		assert!(ctx.input(|i| i.viewport().close_requested()));
	});
	assert!(
		output
			.viewport_commands
			.get(&ViewportId::ROOT)
			.is_none_or(|cmds| !cmds.contains(&Cmd::CancelClose)),
		"the session close must not wait for the window to be shown"
	);
	assert!(state.system_close());
	state.show(&ctx);
	state.cancel_quit();
	assert!(!state.system_close());
	let _ = ctx.run_logic(&close, |ctx| {
		state.logic(ctx, true, true, Some(true), Some(false));
	});
	let _ = ctx.run_logic(&egui::RawInput::default(), |ctx| {
		state.logic(ctx, true, true, Some(false), Some(false));
	});
	assert!(state.hidden);
	let output = ctx.run_logic(&egui::RawInput::default(), |ctx| {
		state.logic(ctx, false, true, Some(true), Some(false));
	});
	assert!(!state.hidden);
	assert!(output.viewport_commands[&ViewportId::ROOT].contains(&Cmd::Visible(true)));
	let output = ctx.run_logic(&close, |ctx| {
		state.quit(ctx);
		state.logic(ctx, true, true, Some(true), Some(false));
	});
	assert!(!output.viewport_commands[&ViewportId::ROOT].contains(&Cmd::Close));
	let mut output = ctx.run_ui(egui::RawInput::default(), |ui| state.ui(ui.ctx()));
	output.textures_delta.clear();
	assert!(
		output.viewport_output[&ViewportId::ROOT]
			.commands
			.contains(&Cmd::Close)
	);
	let _ = ctx.run_logic(&close, |ctx| {
		state.logic(ctx, true, true, Some(true), Some(false));
		assert!(ctx.input(|i| i.viewport().close_requested()));
	});
	state.cancel_quit();
	let _ = ctx.run_logic(&close, |ctx| {
		state.logic(ctx, true, true, Some(true), Some(false));
	});
	let _ = ctx.run_logic(&egui::RawInput::default(), |ctx| {
		state.logic(ctx, true, true, Some(false), Some(false));
	});
	assert!(state.hidden);

	// A compositor that ignores the hide must not strand an unclosable window: once the
	// confirmation budget runs out the app closes, through a close request the desktop's
	// own exit checks still see and can cancel.
	state.show(&ctx);
	let _ = ctx.run_logic(&close, |ctx| {
		state.logic(ctx, true, true, Some(true), Some(false));
	});
	let mut closed = false;
	for _ in 0..10 {
		let output = ctx.run_logic(&egui::RawInput::default(), |ctx| {
			state.logic(ctx, true, true, Some(true), Some(false));
		});
		if output
			.viewport_commands
			.get(&ViewportId::ROOT)
			.is_some_and(|cmds| cmds.contains(&Cmd::Close))
		{
			closed = true;
			break;
		}
	}
	assert!(
		closed,
		"an ignored hide closes instead of stranding the window"
	);
	assert!(
		!state.hidden,
		"a failed hide never claims the window is hidden"
	);

	// Wayland reports neither visibility nor minimization, so an unconfirmable hide keeps
	// the previous tray behavior and never closes the app.
	state.cancel_quit();
	state.show(&ctx);
	let _ = ctx.run_logic(&close, |ctx| {
		state.logic(ctx, true, false, None, None);
	});
	let mut wayland_closed = false;
	for _ in 0..10 {
		let output = ctx.run_logic(&egui::RawInput::default(), |ctx| {
			state.logic(ctx, true, false, None, None);
		});
		wayland_closed |= output
			.viewport_commands
			.get(&ViewportId::ROOT)
			.is_some_and(|cmds| cmds.contains(&Cmd::Close));
	}
	assert!(
		!wayland_closed,
		"an unobservable Wayland hide never closes the app"
	);
	assert!(
		!state.hidden,
		"an unobservable hide is not claimed as hidden"
	);
	println!(
		"PASS: close/hide, hide confirmation, ignored-hide fallback, unobservable Wayland hide, hidden-window session close, host loss, deferred Quit and cancelled Quit."
	);
}
