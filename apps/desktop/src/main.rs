#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
#[cfg(feature = "demo")]
mod access_marks_demo;
#[cfg(target_os = "windows")]
mod alt_codes;
mod app_settings;
mod audio;
mod avatars;
mod cache;
#[cfg(all(debug_assertions, feature = "demo"))]
mod camera_gateway_demo;
mod captcha;
#[cfg(feature = "demo")]
mod channel_demo;
mod clipboard;
#[cfg(feature = "demo")]
mod components_demo;
mod connection;
mod credentials;
#[cfg(feature = "demo")]
mod dm_demo;
mod downloads;
mod emoji_upload;
mod extension_app;
mod extension_bridge;
mod extension_data_events;
mod extension_events;
mod extension_forum_data;
mod extension_member_details;
mod extension_message_content;
mod extension_start_screen;
mod extensions;
mod font_import;
mod game_activity;
mod game_mentions;
mod gpu;
mod gpu_video;
mod group_icon;
mod interaction_uploads;
mod native_login;
mod network;
mod notification_runtime;
mod notification_sounds;
#[cfg(feature = "demo")]
mod onboarding_demo;
mod pointer;
#[cfg(feature = "demo")]
mod polls_demo;
#[cfg(feature = "demo")]
mod post_menu_demo;
mod proxy_auth;
mod reading_settings;
mod registered_games;
#[cfg(feature = "demo")]
mod rendering_demo;
#[cfg(target_os = "linux")]
mod round_corners;
mod screen;
#[cfg(feature = "demo")]
mod server_settings_demo;
mod server_upload;
mod sign_in;
#[cfg(feature = "demo")]
mod slash_demo;
mod spelling;
mod spotify;
mod startup;
mod sticker_upload;
mod toggle_setting;
mod translation;
mod tray_window;
mod updater;
mod uploads;
mod video;
mod voice;
mod watch;
use client_core::{
	Command, Envelope, Event, State,
	auth::{AuthState, Failure, SessionSecret},
};
use eframe::egui;
use model::Delivery;
use std::{sync::Arc, time::Duration};
use zeroize::Zeroizing;

/// Run explicit offline checks before native startup, or launch the configured desktop client.
fn main() -> eframe::Result {
	let camera_gateway_check = std::env::args().any(|arg| arg == "--demo-check-camera-gateway");
	let camera_gateway_capture = std::env::args().any(|arg| {
		arg == "--demo-camera-gateway-evidence"
			|| arg.starts_with("--demo-camera-gateway-evidence=")
	});
	if camera_gateway_check || camera_gateway_capture {
		let args: Vec<String> = std::env::args().collect();
		if !args.iter().any(|arg| arg == "--demo") {
			eprintln!(
				"Camera Gateway evidence requires --demo; no application startup was attempted."
			);
			std::process::exit(2);
		}
		#[cfg(all(debug_assertions, feature = "demo"))]
		{
			if camera_gateway_check && camera_gateway_capture {
				eprintln!("Choose either the offline check or native evidence capture.");
				std::process::exit(2);
			}
			if camera_gateway_check {
				camera_gateway_demo::check();
				return Ok(());
			}
			let output = args
				.iter()
				.find_map(|arg| arg.strip_prefix("--demo-camera-gateway-evidence="))
				.filter(|path| !path.is_empty())
				.map(std::path::PathBuf::from)
				.unwrap_or_else(|| {
					eprintln!("Evidence output path must not be empty.");
					std::process::exit(2);
				});
			return camera_gateway_demo::capture(output);
		}
		#[cfg(not(all(debug_assertions, feature = "demo")))]
		{
			eprintln!("Camera Gateway evidence requires a debug build with --features demo.");
			std::process::exit(2);
		}
	}
	platform::vulkan_drivers::skip_absent_hardware();
	platform::memory::tune_allocator();
	#[cfg(all(debug_assertions, feature = "demo"))]
	if std::env::args().any(|arg| arg == "--demo")
		&& std::env::args().any(|arg| arg == "--demo-check-pr565")
	{
		ui::debug_pr565(
			test_support::demo_state(),
			test_support::message(1, model::Id(20)).author,
		);
		avatars::debug_profile_resolution_check();
		ui::MessagingUi::debug_call_membership_check(test_support::call_demo_state());
		let runtime = tokio::runtime::Builder::new_current_thread()
			.enable_all()
			.build()
			.unwrap();
		uploads::debug_reservation_check(runtime.handle());
		discord_gateway::debug_voice_state_retry_check();
		ui::MessagingUi::debug_double_click_reaction_check(
			test_support::demo_state(),
			test_support::message(60_000 << 22, model::Id(20)),
		);
		local_store::LocalStore::debug_double_click_reaction_check();
		return Ok(());
	}
	#[cfg(all(debug_assertions, feature = "demo"))]
	if std::env::args().any(|arg| arg == "--demo")
		&& std::env::args().any(|arg| arg == "--demo-check-window-geometry")
	{
		app_settings::debug_window_geometry_check();
		return Ok(());
	}
	#[cfg(all(debug_assertions, feature = "demo"))]
	if std::env::args().any(|arg| arg == "--demo")
		&& std::env::args().any(|arg| arg == "--demo-check-voice-preferences")
	{
		cache::debug_voice_preferences_check();
		return Ok(());
	}
	#[cfg(all(debug_assertions, feature = "demo"))]
	if std::env::args().any(|arg| arg == "--demo")
		&& std::env::args().any(|arg| arg == "--demo-check-heic")
	{
		avatars::debug_heic_check();
		uploads::debug_heic_check();
		println!(
			"Offline HEIC check passed: brand recognition, malformed rejection, upload preview admission, decoded aspect ratio and 4096px original viewer routing. Valid synthetic 6000x4000 HEIC decoding and scaling checked on Windows; owner photos unverified."
		);
		return Ok(());
	}
	#[cfg(all(debug_assertions, feature = "demo"))]
	if std::env::args().any(|arg| arg == "--demo")
		&& std::env::args().any(|arg| arg == "--demo-check-resume-send")
	{
		discord_gateway::debug_recovery_check();
		ui::debug_resume_send_check(test_support::demo_state());
		return Ok(());
	}
	#[cfg(all(debug_assertions, feature = "demo"))]
	if std::env::args().any(|arg| arg == "--demo")
		&& std::env::args().any(|arg| arg == "--demo-check-audio")
	{
		audio::debug_voice_message_check();
		println!(
			"Offline audio check passed: 24 MiB admission and complete range decoding, bounded buffering."
		);
		return Ok(());
	}
	#[cfg(all(debug_assertions, feature = "demo"))]
	if std::env::args().any(|arg| arg == "--demo")
		&& std::env::args().any(|arg| arg == "--demo-check-call-cues")
	{
		voice::debug_call_cues_check();
		return Ok(());
	}
	#[cfg(all(debug_assertions, feature = "demo"))]
	if std::env::args().any(|arg| arg == "--demo")
		&& std::env::args().any(|arg| arg == "--demo-check-fonts")
	{
		font_import::debug_check();
		return Ok(());
	}
	#[cfg(all(debug_assertions, feature = "demo"))]
	if std::env::args().any(|arg| arg == "--demo")
		&& std::env::args().any(|arg| arg == "--demo-check-customization")
	{
		font_import::debug_check();
		let mut state = test_support::chat_demo_state();
		let mut permissions = test_support::permission_snapshot(&state);
		for guild in &mut permissions.guilds {
			guild.owner = state.user.as_ref().map(|user| user.id);
		}
		state.permissions.replace(permissions).unwrap();
		ui::debug_channel_creation(state);
		return Ok(());
	}
	#[cfg(all(debug_assertions, feature = "demo"))]
	if std::env::args().any(|arg| arg == "--demo")
		&& std::env::args().any(|arg| arg == "--demo-check-spotify")
	{
		spotify::debug_check();
		discord_api::spotify::debug_check();
		discord_gateway::debug_spotify_check();
		return Ok(());
	}
	#[cfg(all(debug_assertions, feature = "demo"))]
	if std::env::args().any(|arg| arg == "--demo")
		&& std::env::args().any(|arg| arg == "--demo-check-forward")
	{
		let mut state = test_support::demo_state();
		ui::debug_forward_check(&mut state);
		println!(
			"Forward debug check passed: picker, bounded destinations, optional note, draft preservation and queue rejection."
		);
		return Ok(());
	}
	#[cfg(all(debug_assertions, feature = "demo"))]
	if std::env::args().any(|arg| arg == "--demo")
		&& std::env::args().any(|arg| arg == "--demo-check-notification-badge")
	{
		notification_runtime::debug_badge_check();
		return Ok(());
	}
	#[cfg(all(debug_assertions, feature = "demo"))]
	if std::env::args().any(|arg| arg == "--demo")
		&& std::env::args().any(|arg| arg == "--demo-check-notification-click")
	{
		let mut state = test_support::demo_state();
		for channel in [model::Id(22), model::Id(20)] {
			let target = platform::notifications::debug_activation_check(channel);
			state.select(target);
			assert_eq!(state.selected, Some(channel));
		}
		println!(
			"Notification click debug check passed: DM/guild navigation and stale click rejection."
		);
		return Ok(());
	}
	#[cfg(all(debug_assertions, feature = "demo"))]
	if std::env::args().any(|arg| arg == "--demo")
		&& std::env::args().any(|arg| arg == "--demo-check-settings-sliders")
	{
		ui::design::debug_slider_check();
		return Ok(());
	}

	#[cfg(all(debug_assertions, feature = "demo"))]
	if std::env::args().any(|arg| arg == "--demo")
		&& std::env::args().any(|arg| arg == "--demo-check-mic-preview")
	{
		voice::debug_mic_preview_check();
		return Ok(());
	}

	#[cfg(all(debug_assertions, feature = "demo"))]
	if std::env::args().any(|arg| arg == "--demo")
		&& std::env::args().any(|arg| arg == "--demo-check-components")
	{
		components_demo::check();
		return Ok(());
	}
	#[cfg(all(debug_assertions, feature = "demo"))]
	if std::env::args().any(|arg| arg == "--demo")
		&& std::env::args().any(|arg| arg == "--demo-check-suggestion-clicks")
	{
		let mut state = test_support::demo_state();
		let channel = state
			.channels
			.iter()
			.find(|c| c.guild.is_some() && c.kind == 0)
			.unwrap()
			.id;
		state.select(channel);
		state.gateway_connected = true;
		ui::debug_suggestion_pointer_check(&mut state, channel);
		println!(
			"Suggestion pointer debug check passed: members, emoji and channels insert on click without sending."
		);
		return Ok(());
	}

	#[cfg(all(debug_assertions, feature = "demo"))]
	if std::env::args().any(|arg| arg == "--demo")
		&& std::env::args().any(|arg| arg == "--demo-check-member-search")
	{
		let mut state = test_support::demo_state();
		let channel = state
			.channels
			.iter()
			.find(|c| c.guild.is_some() && c.kind == 0)
			.unwrap()
			.id;
		state.select(channel);
		state.gateway_connected = true;
		let Some(Command::MemberSearch(request)) = state.search_members(channel, "Outside", 0)
		else {
			panic!("search should be permitted");
		};
		let event = discord_gateway::debug_member_search_check(request.clone());
		state.apply(Envelope {
			generation: state.generation,
			event,
		});
		ui::debug_member_search_check(&state, channel);
		let Some(Command::MemberSearch(_)) = state.search_members(channel, "Replacement", 0) else {
			panic!("replacement search");
		};
		state.apply(Envelope {
			generation: state.generation,
			event: Event::MemberSearch {
				request,
				result: Ok(vec![]),
			},
		});
		assert!(
			!state.member_search[0].finished,
			"stale result must be ignored"
		);
		state.demo = false;
		let user = model::Id(987654321);
		let Some(Command::MemberSearch(author_request)) = state.request_author_members(&[user])
		else {
			panic!("visible author lookup should be permitted");
		};
		assert!(state.request_author_members(&[user]).is_none());
		let guild = author_request.guild;
		let mut event = discord_gateway::debug_member_search_check(author_request);
		let role = model::Id(987654322);
		state.apply(Envelope {
			generation: state.generation,
			event: Event::Permissions(client_core::permissions::Event::Role {
				guild,
				role: model::permissions::Role {
					id: role,
					name: "Verified".into(),
					color: 0x00ff00,
					secondary_color: None,
					tertiary_color: None,
					position: 1,
					hoist: false,
					managed: false,
					bits: 0,
				},
			}),
		});
		if let Event::MemberSearch {
			result: Ok(rows), ..
		} = &mut event
		{
			rows[0].roles = vec![role];
		}
		let mut message = test_support::message(987654323, channel);
		message.author.id = user;
		message.author_roles.clear();
		state.members = None;
		assert_eq!(state.message_author_color(&message), None);
		state.apply(Envelope {
			generation: state.generation,
			event,
		});
		assert_eq!(state.message_author_color(&message), Some(0x00ff00));
		assert!(state.request_author_members(&[user]).is_none());
		assert_eq!(
			state.member_search[0].request.as_ref().unwrap().query,
			"Replacement"
		);

		println!(
			"Member search debug check passed: remote mentions and visible-author role colors use bounded, independent Gateway lookups."
		);
		return Ok(());
	}

	let demo = std::env::args().any(|arg| arg == "--demo");
	let start_minimized = startup::minimized_launch(demo, std::env::args());
	if !cfg!(feature = "demo")
		&& std::env::args().any(|arg| arg == "--demo" || arg.starts_with("--demo-"))
	{
		eprintln!("Demo support is not included; rebuild with --features demo and run with --demo");
		std::process::exit(2);
	}
	// Fixture runs may overlap; real launches show the running client instead of duplicating it.
	// A URL on the command line is forwarded to the running instance or queued for this one.
	// On macOS the open-URL handler registers now, before any window exists, so a URL
	// that launches the app while quit is queued rather than dispatched to nobody.
	#[cfg(target_os = "macos")]
	let (early_handler, early_slot) = platform::single_instance::install_early();
	let deep_link = platform::deep_link::command_line_url();
	let mut instance = if demo {
		platform::single_instance::Instance::default()
	} else {
		match platform::single_instance::claim(deep_link) {
			platform::single_instance::Launch::Primary(instance) => instance,
			platform::single_instance::Launch::Forwarded => return Ok(()),
		}
	};
	#[cfg(target_os = "macos")]
	{
		instance.adopt_early(early_handler);
		instance.adopt_early_slot(early_slot);
	}
	let frame_sample = std::env::args()
		.find_map(|arg| arg.strip_prefix("--demo-frame-sample").map(str::to_owned))
		.map(|value| {
			parse_frame_sample(
				demo && std::env::args().any(|arg| arg == "--demo-friends"),
				&value,
			)
			.unwrap_or_else(|reason| {
				eprintln!("{reason}");
				std::process::exit(2);
			})
		});
	#[cfg(feature = "demo")]
	if demo && std::env::args().any(|arg| arg == "--demo-check-polls") {
		polls_demo::check();
		return Ok(());
	}
	#[cfg(feature = "demo")]
	if demo && std::env::args().any(|arg| arg == "--demo-check-access-marks") {
		access_marks_demo::check();
		return Ok(());
	}
	#[cfg(feature = "demo")]
	if demo && std::env::args().any(|arg| arg == "--demo-check-switcher") {
		dm_demo::check();
		return Ok(());
	}
	#[cfg(feature = "demo")]
	if demo && std::env::args().any(|arg| arg == "--demo-check-slash-commands") {
		slash_demo::check();
		return Ok(());
	}
	#[cfg(feature = "demo")]
	if demo && std::env::args().any(|arg| arg == "--demo-check-forum-sidebar") {
		post_menu_demo::check_sidebar();
		return Ok(());
	}
	#[cfg(feature = "demo")]
	if demo && std::env::args().any(|arg| arg == "--demo-check-post-menu") {
		post_menu_demo::check();
		return Ok(());
	}
	#[cfg(all(debug_assertions, feature = "demo"))]
	if demo && std::env::args().any(|arg| arg == "--demo-check-image-sharing") {
		let mut state = test_support::demo_state();
		let selection = ui::debug_image_sharing(&mut state);
		let channel = state.selected.unwrap();
		let ctx = egui::Context::default();
		let runtime = tokio::runtime::Runtime::new().expect("offline artwork runtime");
		let mut uploads = uploads::Uploads::default();
		for newer_draft in [None, Some("Next message")] {
			state.drafts.insert(channel, selection.1.clone());
			uploads
				.start_image_share(
					state.generation,
					channel,
					selection.clone(),
					runtime.handle(),
					&ctx,
					true,
				)
				.unwrap();
			assert!(uploads.image_send(&mut state, true).is_none());
			if let Some(text) = newer_draft {
				state.drafts.insert(channel, text.into());
			}
			runtime.block_on(async {
				tokio::time::timeout(std::time::Duration::from_secs(5), async {
					while uploads.busy() {
						uploads.poll(state.generation, Some(channel), true, &ctx);
						tokio::task::yield_now().await;
					}
				})
				.await
				.unwrap();
			});
			assert!(uploads.take_notice().is_none());
			assert!(
				matches!(uploads.image_send(&mut state, true), Some(Command::Send { content, .. }) if content.is_empty())
			);
			assert_eq!(state.drafts.get(&channel).map(String::as_str), newer_draft);
			assert_eq!(
				uploads
					.take_source(state.generation, channel)
					.unwrap()
					.len(),
				2
			);
			assert!(uploads.image_send(&mut state, true).is_none());
		}
		println!(
			"Offline artwork composition passed: explicit Send, inline previews, Markdown with text, attachment batches, newer drafts and no restore button while sending."
		);
		return Ok(());
	}
	#[cfg(feature = "demo")]
	if demo && std::env::args().any(|arg| arg == "--demo-check-extensions") {
		demo_check_extensions();
		return Ok(());
	}
	#[cfg(feature = "demo")]
	if demo && std::env::args().any(|arg| arg == "--demo-check-updates") {
		demo_check_updates();
		return Ok(());
	}
	// Native GPU/window capabilities are selected before the first window exists.
	// The storage worker takes over this connection, so a launch opens the store only once.
	let store = (!demo).then(local_store::LocalStore::open_default);
	let preferences = match &store {
		Some(Ok(store)) => store.app_preferences(),
		Some(Err(error)) => Err(*error),
		None => Ok(local_store::AppPreferences::default()),
	};
	let store = store.and_then(Result::ok);
	// The owner's saved log level takes effect before the window, so an early defect leaves a
	// trace instead of a description that has to be reconstructed afterwards.
	let log_directory = local_store::data_dir().ok().map(|root| root.join("logs"));
	// Discord's cookies and installation ID make each launch the same device to the service.
	if !demo && let Ok(root) = local_store::data_dir() {
		discord_api::device::keep_in(root.join("discord-device.json"));
	}
	if !demo && let (Some(directory), Ok(saved)) = (&log_directory, &preferences) {
		diagnostics::install(saved.diagnostics_log, directory.clone());
	}
	diagnostics::record_fields(
		diagnostics::Category::App,
		diagnostics::Level::Info,
		"started",
		&[
			("version", env!("CARGO_PKG_VERSION").into()),
			("os", std::env::consts::OS.into()),
			("arch", std::env::consts::ARCH.into()),
		],
	);
	let (
		gpu_preference,
		graphics_api,
		transparency_available,
		hide_title_bar,
		hide_window_decorations,
		window_geometry,
		custom_title_bar,
	) = {
		// First launch has no saved preferences; use their defaults (custom title bar on).
		let defaults = local_store::AppPreferences::default();
		let value = preferences.as_ref().unwrap_or(&defaults);
		(
			value.gpu_preference,
			value.graphics_api,
			value.transparency_blur,
			value.hide_title_bar,
			value.hide_window_decorations || value.custom_title_bar,
			value.window_geometry,
			cfg!(target_os = "linux") && value.custom_title_bar,
		)
	};
	#[cfg(feature = "demo")]
	let transparency_available =
		transparency_available || demo && std::env::args().any(|arg| arg == "--demo-transparency");
	#[cfg(target_os = "windows")]
	let icon = include_bytes!("../../../packaging/windows/serein.png").as_slice();
	#[cfg(target_os = "linux")]
	let icon =
		include_bytes!("../../../packaging/linux/hicolor/256x256/apps/serein.png").as_slice();
	#[cfg(target_os = "windows")]
	let alt_codes = platform::alt_codes::AltCodes::default();
	#[cfg(target_os = "windows")]
	let alt_codes_hook = alt_codes.clone();
	let options = eframe::NativeOptions {
		#[cfg(target_os = "windows")]
		event_loop_builder: Some(Box::new(move |builder| alt_codes_hook.install(builder))),
		viewport: {
			let builder = egui::ViewportBuilder::default()
				// The custom Linux title bar needs alpha for its rounded corners.
				.with_transparent(transparency_available || custom_title_bar)
				.with_inner_size(
					window_geometry
						.map_or(app_settings::DEFAULT_WINDOW_SIZE, |geometry| geometry.size)
						.map(|value| value as f32),
				)
				// Maximize before the first configure so the first frame is not painted small.
				.with_maximized(
					cfg!(target_os = "linux")
						&& window_geometry.is_some_and(|geometry| geometry.maximized),
				)
				.with_min_inner_size(app_settings::MIN_WINDOW_SIZE.map(|size| size as f32))
				.with_active(!start_minimized)
				.with_app_id("cz.viceverse.serein");
			#[cfg(any(target_os = "windows", target_os = "linux"))]
			let builder = builder
				.with_icon(eframe::icon_data::from_png_bytes(icon).expect("bundled app icon"));
			if cfg!(target_os = "macos") {
				// Discord-style inline title bar: traffic lights sit over the app's own strip.
				// eframe swaps in the egui logo when no icon is set; an empty icon keeps the
				// bundle's Serein.icns in the Dock and app switcher.
				builder
					.with_icon(egui::IconData::default())
					.with_title_shown(false)
					.with_titlebar_shown(false)
					.with_fullsize_content_view(true)
			} else if cfg!(target_os = "windows") {
				// The app paints its own caption strip and buttons unless the native title bar
				// is enabled; see `ui::design::window_controls`.
				builder.with_decorations(hide_title_bar)
			} else if cfg!(target_os = "linux") {
				builder.with_decorations(!hide_window_decorations)
			} else {
				builder
			}
		},
		renderer: eframe::Renderer::Wgpu,
		wgpu_options: eframe::egui_wgpu::WgpuConfiguration {
			wgpu_setup: eframe::egui_wgpu::WgpuSetup::CreateNew(gpu::setup(
				gpu_preference,
				graphics_api,
				transparency_available,
			)),
			// Keep cursor-driven redraws synchronized even where AutoVsync selects FifoRelaxed.
			surface: eframe::egui_wgpu::SurfaceConfig {
				present_mode: eframe::wgpu::PresentMode::Fifo,
				..eframe::egui_wgpu::SurfaceConfig::LOW_LATENCY
			},
			..Default::default()
		},
		persist_window: false,
		persistence_path: None,
		..Default::default()
	};
	let result = eframe::run_native(
		"Serein",
		options,
		Box::new(move |cc| {
			#[cfg_attr(not(feature = "demo"), allow(unused_mut))]
			let mut desktop = Desktop::new(
				cc,
				demo,
				frame_sample,
				transparency_available,
				preferences,
				store,
			)?;
			#[cfg(feature = "demo")]
			{
				desktop.demo_translation_evidence = if demo {
					translation::EvidenceCapture::from_args()
				} else {
					None
				};
			}
			let wake = cc.egui_ctx.clone();
			instance.listen(
				desktop.window.clone(),
				desktop.tray_window.restorer(),
				move || wake.request_repaint(),
			);
			desktop.instance = instance;
			#[cfg(target_os = "windows")]
			{
				let wake = cc.egui_ctx.clone();
				alt_codes.attach(&desktop.window, move || wake.request_repaint());
				desktop.alt_codes = alt_codes;
			}
			if let Some(geometry) = window_geometry {
				app_settings::restore_window_geometry(&desktop.window, geometry);
				desktop.maximize_after_show =
					geometry.maximized && app_settings::maximize_after_show(&desktop.window);
			}
			if start_minimized {
				cc.egui_ctx
					.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
			}
			Ok(Box::new(desktop))
		}),
	);
	// Quitting mid-share drops media workers that are still closing their encoders, and
	// NVIDIA's exit handlers crash or deadlock if the process exits during that teardown.
	if !discord_voice::wait_for_media_threads(std::time::Duration::from_secs(5)) {
		eprintln!("Screen or camera capture was still closing when Serein exited.");
	}
	result
}
/// `--demo-accent=rrggbb` under `--demo`; `None` ignores the flag outside the fixture.
#[cfg(feature = "demo")]
fn demo_accent() -> Option<[u8; 3]> {
	if !std::env::args().any(|arg| arg == "--demo") {
		return None;
	}
	let hex =
		std::env::args().find_map(|arg| arg.strip_prefix("--demo-accent=").map(str::to_owned))?;
	(hex.len() == 6 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
		.then(|| u32::from_str_radix(&hex, 16).ok())
		.flatten()
		.map(|value| [(value >> 16) as u8, (value >> 8) as u8, value as u8])
}
/// `--demo-plugin-interface`: a synthetic layout a granted `interface_ui` plugin could return
/// over the fixture, a server tree beside its chat window above the native control row. No
/// plugin runs; the rows are inert.
#[cfg(feature = "demo")]
fn demo_plugin_interface() -> ui::PluginInterface {
	use ::extensions::{
		InterfaceControl, InterfaceIcon, InterfaceNode, InterfaceUi, InterfaceWindow,
	};
	let row = |id: &str, indent, icon, text: &str| InterfaceNode {
		id: id.into(),
		indent,
		icon: Some(icon),
		text: text.into(),
		badge: None,
		emphasis: indent == 0,
		selected: id == "channel:20",
		tint: None,
		native: None,
	};
	ui::PluginInterface {
		plugin: "demo-interface".into(),
		tree: InterfaceUi {
			nodes: vec![
				row("server:10", 0, InterfaceIcon::Server, "Synthetic workspace"),
				row("channel:20", 1, InterfaceIcon::Hash, "getting-started"),
				row("channel:21", 1, InterfaceIcon::Hash, "long-form"),
				row("channel:26", 1, InterfaceIcon::Hash, "ideas"),
				row("channel:25", 1, InterfaceIcon::Speaker, "hangout"),
			],
			window: Some(InterfaceWindow::Chat {
				channel_id: "20".into(),
			}),
			controls: vec![
				InterfaceControl::Mute,
				InterfaceControl::Deafen,
				InterfaceControl::Friends,
				InterfaceControl::Messages,
				InterfaceControl::Settings,
			],
			..Default::default()
		},
	}
}
/// Offline updater flow and settings rendering; never opens an account or installs a package.
#[cfg(feature = "demo")]
fn demo_check_updates() {
	updater::debug_check().expect("offline updater validation");
	let ctx = egui::Context::default();
	ui::fonts::install(&ctx);
	ui::design::apply(&ctx);
	let runtime = tokio::runtime::Builder::new_current_thread()
		.enable_all()
		.build()
		.unwrap();
	let mut updater = updater::Updater::new(true, None);
	let mut messaging = ui::MessagingUi::default();
	messaging.build.version = env!("CARGO_PKG_VERSION");
	messaging.updates.auto_update = false;
	messaging.updates.check_requested = true;
	assert!(!updater.sync(&ctx, &runtime, &mut messaging.updates, false));
	assert!(messaging.updates.available && !messaging.updates.ready);
	assert!(!messaging.updates.log.is_empty());
	messaging.updates.download_requested = true;
	assert!(!updater.sync(&ctx, &runtime, &mut messaging.updates, false));
	assert!(messaging.updates.ready);
	messaging.updates.restart_requested = true;
	assert!(!updater.sync(&ctx, &runtime, &mut messaging.updates, false));
	let restored: local_store::AppPreferences = serde_json::from_str("{}").unwrap();
	assert!(!restored.auto_update && restored.update_nightly);
	let mut settings = app_settings::Settings::default();
	messaging.updates.nightly = true;
	settings.observe(&messaging);
	let encoded = serde_json::to_string(&settings.current).unwrap();
	settings.current = serde_json::from_str(&encoded).unwrap();
	settings.apply(&mut messaging);
	assert!(!messaging.updates.auto_update && messaging.updates.nightly);
	messaging.open_update_settings();
	let mut state = test_support::demo_state();
	for size in [
		[1120.0, 760.0],
		app_settings::MIN_WINDOW_SIZE.map(|size| size as f32),
	] {
		for theme in [egui::ThemePreference::Dark, egui::ThemePreference::Light] {
			ctx.set_theme(theme);
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(size[0], size[1]),
					)),
					..Default::default()
				},
				|ui| {
					let _ = messaging.show(ui, &mut state);
				},
			);
			assert!(!output.shapes.is_empty());
			output.drop_without_applying_deltas();
		}
	}
	println!("Offline update flow, preference compatibility, and settings rendering passed.");
}
/// One offline debug path through the shipped Wasm, reducer, and egui rows.
#[cfg(feature = "demo")]
fn demo_check_extensions() {
	let _ = extensions::demo_check_examples().expect("starter packages activate with consent");
	let mut state = test_support::demo_state();
	state.set_preserve_deleted_messages(true);
	let channel = state.selected.expect("demo conversation");
	state.timeline.clear();
	let mut message = test_support::message(600, channel);
	message.content = "A useful message stays readable".into();
	message.attachments.clear();
	message.embeds.clear();
	state.timeline.insert(message.clone(), true, false).unwrap();
	state.apply(Envelope {
		generation: state.generation,
		event: Event::Delete {
			channel,
			id: message.id,
		},
	});
	assert!(state.timeline.is_deleted(message.id));
	assert!(
		state.timeline.get(message.id).is_none(),
		"deleted messages cannot receive service actions"
	);
	assert_eq!(
		state.timeline.get_display(message.id).unwrap().content,
		message.content
	);
	state
		.timeline
		.insert(message.clone(), false, false)
		.unwrap();
	assert!(
		state.timeline.get(message.id).is_none(),
		"stale history cannot resurrect a deletion"
	);
	let ctx = egui::Context::default();
	ui::fonts::install(&ctx);
	ui::design::apply(&ctx);
	let mut messaging = ui::MessagingUi::default();
	let mut saw_deleted = false;
	let mut saw_author = false;
	let mut saw_avatar = false;
	for _ in 0..3 {
		let mut deleted_color = egui::Color32::TRANSPARENT;
		let frame = ctx.run_ui(
			egui::RawInput {
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(1120.0, 760.0),
				)),
				..Default::default()
			},
			|ui| {
				deleted_color = ui::design::palette(ui).danger;
				let _ = messaging.show(ui, &mut state);
			},
		);
		let body_left = frame.shapes.iter().find_map(|shape| match &shape.shape {
			egui::Shape::Text(text) if text.galley.text() == message.content => Some(text.pos.x),
			_ => None,
		});
		for shape in &frame.shapes {
			if let egui::Shape::Text(text) = &shape.shape {
				assert!(
					!text
						.galley
						.text()
						.contains("Deleted - kept by Message delete protector")
				);
				if text.galley.text() == message.content {
					assert!(
						text.galley
							.job
							.sections
							.iter()
							.all(|section| section.format.color == deleted_color)
					);
					saw_deleted = true;
				}
				saw_author |= text.galley.text() == message.author.name
					&& body_left.is_some_and(|left| (text.pos.x - left).abs() < 0.1);
			}
			if let egui::Shape::Rect(image) = &shape.shape
				&& image.brush.is_some()
			{
				let rect = image.rect;
				saw_avatar |= (rect.width() - 40.0).abs() < 0.1
					&& (rect.height() - 40.0).abs() < 0.1
					&& body_left.is_some_and(|left| (rect.right() + 16.0 - left).abs() < 0.1);
			}
		}
		frame.drop_without_applying_deltas();
	}
	assert!(
		saw_deleted && saw_author && saw_avatar,
		"retained row renders red text ({saw_deleted}), author ({saw_author}), and a normal 40-pixel avatar ({saw_avatar})"
	);
	state.discard_preserved_deleted(message.id);
	assert!(
		state.timeline.get_display(message.id).is_none(),
		"local remove drops the retained payload"
	);
	state.set_preserve_deleted_messages(false);
	let next = test_support::message(601, channel);
	state.timeline.insert(next.clone(), true, false).unwrap();
	state.apply(Envelope {
		generation: state.generation,
		event: Event::Delete {
			channel,
			id: next.id,
		},
	});
	assert!(
		state.timeline.get_display(next.id).is_none(),
		"loaded deletes disappear with the extension disabled"
	);
	assert!(state.timeline.get(next.id).is_none());
	println!(
		"Extension debug check passed: starter packages, consent, retained deleted row, stale-history rejection and local remove."
	);
}

fn parse_frame_sample(demo: bool, value: &str) -> Result<(Duration, Duration), &'static str> {
	let invalid = "Use --demo --demo-friends --demo-frame-sample=WARMUP,SAMPLE (whole seconds, warmup 1..600, sample 1..600)";
	let (warmup, sample) = value
		.strip_prefix('=')
		.and_then(|value| value.split_once(','))
		.ok_or(invalid)?;
	let warmup = warmup.parse::<u64>().map_err(|_| invalid)?;
	let sample = sample.parse::<u64>().map_err(|_| invalid)?;
	if !demo || !(1..=600).contains(&warmup) || !(1..=600).contains(&sample) {
		return Err(invalid);
	}
	Ok((Duration::from_secs(warmup), Duration::from_secs(sample)))
}

struct FrameSample {
	ready: std::time::Instant,
	duration: Duration,
	started: Option<std::time::Instant>,
	complete: bool,
}

/// Opt-in aggregate callback wall time; excludes tessellation/presentation, not a CPU timer.
/// Sample mode emits two bounded records and never schedules repaints.
struct FrameMetrics {
	enabled: bool,
	started: Option<std::time::Instant>,
	sample: Option<FrameSample>,
	frames: u64,
	inputless: u64,
	viewport_focused: u64,
	search_focused: u64,
	viewport_size: Option<[f32; 2]>,
	pixels_per_point: f32,
	max_micros: u64,
	buckets: [u64; 8],
	reflows: (u64, u64),
}
/// `SEREIN_MEMORY_DIAGNOSTICS=1`: the memory report on stderr every 30 s for a day. A writer
/// thread does the writing, so a slow reader drops reports instead of delaying frames.
struct MemoryDiagnostics {
	next: std::time::Instant,
	reports: std::sync::mpsc::SyncSender<String>,
	remaining: u32,
}
impl MemoryDiagnostics {
	const INTERVAL: Duration = Duration::from_secs(30);
	/// About 1 KiB each, so a redirected run writes at most a few MiB.
	const REPORTS: u32 = 2880;
	fn from_env() -> Option<Self> {
		if std::env::var_os("SEREIN_MEMORY_DIAGNOSTICS").is_none_or(|value| value != "1") {
			return None;
		}
		let (reports, receive) = std::sync::mpsc::sync_channel::<String>(1);
		std::thread::Builder::new()
			.name("serein-memory-report".into())
			.spawn(move || {
				use std::io::Write;
				for report in receive {
					let _ = writeln!(std::io::stderr(), "{report}");
				}
			})
			.ok()?;
		Some(Self {
			next: std::time::Instant::now(),
			reports,
			remaining: Self::REPORTS,
		})
	}
	/// Runs from `logic`, so a minimized window keeps reporting.
	fn sample(&mut self, ctx: &egui::Context, messaging: &ui::MessagingUi) {
		// Fonts exist only once a first pass has run.
		if self.remaining == 0 || ctx.cumulative_pass_nr() == 0 {
			return;
		}
		let now = std::time::Instant::now();
		if self.next <= now {
			let _ = self.reports.try_send(messaging.memory_report(ctx));
			self.remaining -= 1;
			self.next = now + Self::INTERVAL;
		}
		ctx.request_repaint_after(self.next.saturating_duration_since(now));
	}
}
impl Default for FrameMetrics {
	fn default() -> Self {
		Self::new(None)
	}
}
impl FrameMetrics {
	fn new(sample: Option<(Duration, Duration)>) -> Self {
		Self {
			enabled: sample.is_some()
				|| std::env::var_os("SEREIN_FRAME_DIAGNOSTICS").is_some_and(|v| v == "1"),
			started: None,
			sample: sample.map(|(warmup, duration)| FrameSample {
				ready: std::time::Instant::now() + warmup,
				duration,
				started: None,
				complete: false,
			}),
			frames: 0,
			inputless: 0,
			viewport_focused: 0,
			search_focused: 0,
			viewport_size: None,
			pixels_per_point: 0.0,
			max_micros: 0,
			buckets: [0; 8],
			reflows: (0, 0),
		}
	}
	fn sample_active_at(&mut self, now: std::time::Instant) -> bool {
		let viewport_size = self.viewport_size;
		let pixels_per_point = self.pixels_per_point;
		let Some(sample) = &mut self.sample else {
			return true;
		};
		if sample.complete || now < sample.ready {
			return false;
		}
		let started = *sample.started.get_or_insert_with(|| {
			Self::sample_record(serde_json::json!({
				"serein_frame_sample": "start",
				"viewport_size": viewport_size,
				"pixels_per_point": pixels_per_point,
			}));
			now
		});
		let elapsed = now.duration_since(started);
		if elapsed < sample.duration {
			return true;
		}
		sample.complete = true;
		Self::sample_record(serde_json::json!({
			"serein_frame_sample": "complete",
			"elapsed_ms": elapsed.as_millis(),
			"callbacks": self.frames,
			"without_input": self.inputless,
			"viewport_focused": self.viewport_focused,
			"search_focused": self.search_focused,
			"viewport_size": viewport_size,
			"pixels_per_point": pixels_per_point,
			"callback_wall_us_limits": [1000, 2000, 4000, 8000, 16000, 32000, 64000],
			"callback_wall_us_buckets": self.buckets,
			"max_callback_wall_us": self.max_micros,
		}));
		false
	}
	fn sample_record(record: serde_json::Value) {
		use std::io::Write;
		let mut output = std::io::stdout().lock();
		let _ = writeln!(output, "{record}");
		let _ = output.flush();
	}
	fn begin(&mut self, ctx: &egui::Context, search_focused: bool) {
		self.started = None;
		if !self.enabled {
			return;
		}
		if self.sample.is_some() {
			self.viewport_size = ctx.input(|i| {
				i.viewport()
					.inner_rect
					.map(|rect| [rect.width(), rect.height()])
			});
			self.pixels_per_point = ctx.pixels_per_point();
		}
		let now = std::time::Instant::now();
		if self.sample_active_at(now) {
			self.started = Some(now);
			self.inputless += u64::from(ctx.input(|i| i.events.is_empty()));
			self.viewport_focused += u64::from(ctx.input(|i| i.focused));
			self.search_focused += u64::from(search_focused);
		}
	}
	fn finish(&mut self) {
		if let Some(started) = self.started.take() {
			let micros = started.elapsed().as_micros();
			let bucket = [1000, 2000, 4000, 8000, 16000, 32000, 64000]
				.partition_point(|limit| *limit < micros);
			self.buckets[bucket] += 1;
			self.max_micros = self
				.max_micros
				.max(u64::try_from(micros).unwrap_or(u64::MAX));
			self.frames += 1;
		}
	}
}
impl Drop for FrameMetrics {
	fn drop(&mut self) {
		if self.enabled && self.sample.is_none() {
			use std::io::Write;
			let _ = writeln!(
				std::io::stderr(),
				// Preserve the legacy diagnostic label; elapsed callback time is wall time.
				"[Serein frames] callbacks={} without_input={} cpu_us_buckets(1000,2000,4000,8000,16000,32000,64000,above)={:?} reflows(total,consecutive)={:?}",
				self.frames,
				self.inputless,
				self.buckets,
				self.reflows
			);
		}
	}
}
/// Every session teardown ends the same way; only saved data and what follows differ.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum SessionEnd {
	#[default]
	Logout,
	Switch(model::Id),
	Add,
}
impl SessionEnd {
	/// Switching and adding keep this account's cached data and saved login.
	fn forgets(self) -> bool {
		self == Self::Logout
	}
}
/// Window placement, scale, monitor size and focus; any change re-reads the monitor's refresh rate.
type MonitorKey = (Option<egui::Rect>, Option<f32>, Option<egui::Vec2>, bool);
struct Desktop {
	proxy_auth: proxy_auth::Authentication,
	network: network::Network,
	/// The removed API Proxy plugin's route was migrated; its folder goes once that is saved.
	legacy_proxy_pending: bool,
	extensions: extension_bridge::Bridge,
	/// Plugin start-screen playback; its textures exist only while that screen shows.
	start_screen: ui::StartScreenView,
	extension_close_pending: bool,
	login: Option<platform::LoginView>,
	native: native_login::NativeLogin,
	captcha: captcha::Captcha,
	connection: Option<connection::Connection>,
	state: State,
	messaging: ui::MessagingUi,
	/// Last invite counter a local Rich Presence client published, so it opens exactly once.
	rpc_invite_seen: u64,
	pointer: pointer::Pointer,
	downloads: downloads::Downloads,
	audio: audio::Audio,
	/// Whether the last ui pass found the playing audio's card in the timeline. Only
	/// that audio is revalidated against the timeline; search and pin cards play
	/// messages the timeline never loaded.
	audio_in_timeline: bool,
	video: video::Video,
	/// Synthetic stream/camera textures the demo view borrows by id.
	_demo_textures: Vec<egui::TextureHandle>,
	/// Offline fixture flags start (and optionally pause) the demo attachment without input.
	demo_video_autoplay: Option<bool>,
	notifications: platform::notifications::Notifications,
	notification_runtime: notification_runtime::Runtime,
	uploads: uploads::Uploads,
	interaction_files: interaction_uploads::Files,
	group_icon: group_icon::GroupIcon,
	create_server_icon: group_icon::GroupIcon,
	profile_avatar: group_icon::GroupIcon<ui::image_crop::CropSource>,
	profile_crop: group_icon::GroupIcon,
	server_icon: group_icon::GroupIcon,
	role_icon: group_icon::GroupIcon,
	role_icon_scope: Option<(u64, model::Id, model::Id, u64)>,
	emoji_upload: emoji_upload::EmojiUpload,
	sticker_upload: sticker_upload::StickerUpload,
	server_upload: server_upload::ServerUpload,
	clipboard: Option<clipboard::Paste>,
	download_close_pending: bool,
	window: Arc<winit::window::Window>,
	/// The recent-page request whose cached window was already asked for.
	cached_history_request: Option<(model::Id, u64)>,
	/// The saved maximized state still has to be re-applied once the window is shown.
	maximize_after_show: bool,
	monitor_geometry: Option<MonitorKey>,
	monitor_period: Option<Duration>,
	frame_metrics: FrameMetrics,
	memory_diagnostics: Option<MemoryDiagnostics>,
	/// The minimum last handed to winit; applying an unchanged one forces a frame on Windows.
	window_minimum: Option<winit::dpi::PhysicalSize<u32>>,
	/// A sampled placement waiting to remain unchanged for the rest interval.
	geometry_rest: app_settings::GeometryRest,
	/// The user's own placement while a plugin start screen or interface layout sizes the window.
	plugin_size: app_settings::PluginWindowSize,
	#[cfg(feature = "demo")]
	rendering_demo: Option<rendering_demo::RenderingDemo>,
	#[cfg(feature = "demo")]
	demo_translation_evidence: Option<translation::EvidenceCapture>,
	avatars: Option<avatars::AvatarWorker>,
	avatar_start_failed: bool,
	avatar_clear_account: Option<model::Id>,
	avatar_cleanup: Option<std::sync::mpsc::Receiver<Result<(), &'static str>>>,
	voice: voice::Voice,
	runtime: tokio::runtime::Runtime,
	store: Option<credentials::Store>,
	cache: Option<cache::Cache>,
	cache_pending: usize,
	/// Next save of the startup snapshot, set by READY and repeated while connected.
	startup_save_due: Option<std::time::Instant>,
	cache_clears: cache::HistoryClears,
	cache_error: bool,
	cache_status: &'static str,
	appearance: egui::ThemePreference,
	appearance_changed: bool,
	transparency_available: bool,
	window_blur: Option<platform::window_effects::Blur>,
	window_transparent: bool,
	reading: reading_settings::ReadingSettings,
	app_settings: app_settings::Settings,
	font_picker: Option<std::sync::mpsc::Receiver<font_import::Selected>>,
	/// Whether the applied custom font's light face was requested, and its pending load.
	font_light: bool,
	font_light_load: Option<std::sync::mpsc::Receiver<font_import::Selected>>,
	font_families: Option<std::sync::mpsc::Receiver<Vec<String>>>,
	updater: updater::Updater,
	game_activity: toggle_setting::Settings,
	game_mentions: game_mentions::Loader,
	registered_games: registered_games::Registered,
	spelling: spelling::Spelling,
	translation: translation::Translation,
	tray_setting: toggle_setting::Settings,
	startup: startup::Startup,
	/// Set by the startup G-SYNC check; taken once to offer the steady refresh rate.
	gsync: std::sync::Arc<std::sync::atomic::AtomicBool>,
	tray: Option<platform::tray::Tray>,
	speech: platform::speech::Speech,
	hotkeys: platform::hotkeys::Hotkeys,
	/// When a released push-to-talk key stops transmitting, after the release delay.
	ptt_release: Option<std::time::Instant>,
	/// Push-to-talk chords last frame, so rebinding ends the key hold instead of lingering.
	ptt_chords: (bool, Vec<model::KeyChord>),
	/// Linux desktop light/dark preference; winit reports it everywhere else.
	system_theme: platform::system_theme::SystemTheme,
	reduced_motion: platform::reduced_motion::ReducedMotion,
	tray_error: Option<&'static str>,
	tray_window: tray_window::State,
	restart_on_exit: bool,
	/// Native menu bar, retitled whenever the interface language changes.
	#[cfg(target_os = "macos")]
	app_menu: Option<(platform::app_menu::AppMenu, ui::i18n::Language)>,
	/// Show requests from later launches and macOS Dock reopens.
	instance: platform::single_instance::Instance,
	#[cfg(target_os = "windows")]
	alt_codes: platform::alt_codes::AltCodes,
	/// `--demo-reply`: keeps two synthetic typists active on the selected fixture channel.
	#[cfg(feature = "demo")]
	demo_typing: bool,
	/// `--demo-voice-ptt`: holds push-to-talk in the voice fixture so the local speaking
	/// ring renders offline; no real key, transport or audio device.
	#[cfg(feature = "demo")]
	demo_ptt_held: bool,
	/// `--demo-loading`: fetches stay unanswered; see `demo_fetch` and `hold_demo_loading`.
	#[cfg(feature = "demo")]
	demo_loading: bool,
	/// `--demo-loading=partial`: loaded content, profiles and artwork are kept.
	#[cfg(feature = "demo")]
	demo_loading_partial: bool,
	/// Per-guild edited server profiles kept in memory during an offline `--demo` session.
	#[cfg(feature = "demo")]
	demo_server_profiles: std::collections::BTreeMap<model::Id, model::UserProfile>,
	variant_changed: bool,
	pending_save: Option<Arc<SessionSecret>>,
	/// Written under the account's own entry on every READY, including a launch restore, so
	/// the switcher can always get back to an account it lists.
	pending_account_save: Option<Arc<SessionSecret>>,
	/// Whether this launch already restarted a session with a token Discord issued in READY.
	/// Once is enough: a service that kept replacing tokens must not loop the login.
	token_refreshed: bool,
	/// Where the opt-in diagnostic log belongs, resolved once so a Settings change needs no lookup.
	log_directory: Option<std::path::PathBuf>,
	/// Whether the first frame has reported the start-up install's result to the settings page.
	log_verified: bool,
	/// Whether the system refused this process the shell, so the folder button copies instead.
	log_open_refused: bool,
	/// A diagnostics file being written after the owner picked a destination.
	diagnostics_save: Option<std::sync::mpsc::Receiver<Option<Result<std::path::PathBuf, ()>>>>,
	account_presences: std::collections::BTreeMap<model::Id, model::OwnPresence>,
	presence_load_pending: bool,
	deferred_connect: Option<(SessionSecret, bool)>,
	presence_authoritative: bool,
	presence_saved: Option<(model::Id, model::OwnPresence)>,
	/// Saved account awaiting the owner's confirmation before it is forgotten.
	confirming_forget: Option<model::Id>,
	credential_status: &'static str,
	/// Why the last connection ended, kept for the diagnostics report after it is dropped.
	last_stop: Option<SessionStop>,
	/// Until when the sign-in failure copy button reads "Copied".
	sign_in_copied: Option<f64>,
	/// The credential message the sign-in screen is showing and when it appeared, so a one-off
	/// notice fades instead of staying until the next attempt.
	sign_in_notice: Option<(&'static str, f64)>,
	forgetting: bool,
	/// Quitting waits, without asking, for saved-login removal and history cleanup to finish.
	close_after_cleanup: bool,
	confirming_logout: bool,
	/// What the pending session teardown is for: logging out, switching or adding an account.
	end_intent: SessionEnd,
	/// Saved account whose token is being read for a switch.
	switching: Option<model::Id>,
	/// A switcher-roster write is in flight; failures stop retrying for this session.
	roster_pending: bool,
	roster_failed: bool,
	/// Session generation whose account was last recorded in the switcher roster.
	roster_generation: Option<u64>,
	close_approved: bool,
	fixture_only: bool,
	/// Sign-in screen disclosures, folded away until the owner opens them.
	about_open: bool,
	token_open: bool,
	/// Height the sign-in card took last frame, so a tall card stays fully reachable.
	sign_in_height: f32,
	#[cfg(feature = "demo")]
	synthetic_id: u64,
	token_input: Zeroizing<String>,
}
/// Why a connection ended. Fixed labels, flags and redacted details only, so the diagnostics
/// report can show it whether or not logging was on.
struct SessionStop {
	reason: &'static str,
	detail: Option<Box<str>>,
	/// Whether the connection had reached READY.
	ready: bool,
	gateway: Option<(discord_gateway::Report, std::time::Instant)>,
	at: std::time::Instant,
}
/// One Gateway report as a diagnostics line: its own constants and numbers.
fn describe_gateway_report(
	(report, at): &(discord_gateway::Report, std::time::Instant),
	now: std::time::Instant,
) -> String {
	use discord_gateway::Action;
	use std::fmt::Write;
	let mut line = match report.action {
		Action::Reconnecting => "closed, reconnecting".to_owned(),
		Action::Recovering { wait_secs } => {
			format!("fresh session {} after {wait_secs} s", report.recoveries)
		}
		Action::BudgetSpent => "fresh-session budget spent".to_owned(),
		Action::Stopped => "stopped".to_owned(),
	};
	let _ = write!(line, " · {}", report.cause);
	if let Some(code) = report.code {
		let _ = write!(line, " {code}");
	}
	if !report.dispatch.is_empty() {
		let _ = write!(line, " {}", report.dispatch);
	}
	let _ = write!(
		line,
		" · ready={} · {} s ago",
		report.ready,
		now.duration_since(*at).as_secs()
	);
	line
}
/// Records the few session and gateway milestones that explain a reconnect. Payloads, identifiers
/// and credentials never reach the log: only fixed labels and the event's own kind.
fn log_session_event(event: &Event) {
	use diagnostics::{Category, Level};
	let (category, level, label) = match event {
		Event::Startup(_) => (Category::Session, Level::Info, "session started"),
		Event::Ready { .. } => (Category::Session, Level::Info, "session ready"),
		Event::Disconnected => (Category::Gateway, Level::Warn, "gateway disconnected"),
		Event::Resync => (Category::Gateway, Level::Warn, "gateway resync"),
		_ => return,
	};
	diagnostics::record(category, level, label);
}
/// Check only navigation whose effective access can change with this event.
fn access_candidates(state: &State, event: &Event) -> Vec<model::Id> {
	use client_core::permissions::Event as Permission;
	let (guilds, channel): (Option<Vec<model::Id>>, Option<model::Id>) = match event {
		Event::Startup(_) | Event::Ready { .. } | Event::Permissions(Permission::Snapshot(_)) => {
			(None, None)
		}
		Event::Permissions(permission) => match permission {
			Permission::Guild(guild) => (Some(vec![guild.id]), None),
			Permission::Role { guild, .. }
			| Permission::RoleRemoved { guild, .. }
			| Permission::Member { guild, .. }
			| Permission::Owner { guild, .. }
			| Permission::UnavailableGuild(guild)
			| Permission::TemporarilyUnavailableGuild(guild) => (Some(vec![*guild]), None),
			Permission::Members(members) => (Some(members.iter().map(|m| m.0).collect()), None),
			Permission::Channel { channel, .. } => (None, Some(*channel)),
			Permission::Snapshot(_) => unreachable!(),
		},
		Event::ChannelCreated(channel) | Event::ChannelRestored(channel) => {
			// A new channel cannot revoke existing access. Duplicate IDs can replace metadata.
			if state.channel(channel.id).is_none() {
				return Vec::new();
			}
			(None, Some(channel.id))
		}
		Event::ChannelChanged(patch) | Event::ThreadChanged { patch, .. } => (None, Some(patch.id)),
		Event::ThreadRemoved { id, .. } => (None, Some(*id)),
		Event::ChannelAction(client_core::channel_actions::Event::Finished {
			channel,
			result:
				Ok(
					client_core::channel_actions::Outcome::Deleted
					| client_core::channel_actions::Outcome::Channel { .. },
				),
			..
		}) => (None, Some(*channel)),
		Event::UserAction(client_core::user_actions::Event::Written {
			action: client_core::user_actions::Action::CloseDm(channel),
			result: Ok(()),
			..
		}) => (None, Some(*channel)),
		Event::GroupAction(client_core::group_actions::Event::Written {
			channel,
			result: Ok(None),
			..
		}) => (None, Some(*channel)),
		Event::ServerAction(client_core::server_actions::Event::Written {
			action: client_core::server_actions::Action::Leave(guild),
			result: Ok(None),
			..
		}) => (Some(vec![*guild]), None),
		Event::ThreadsSync { guild, .. } => (Some(vec![*guild]), None),
		_ => return Vec::new(),
	};
	state
		.channels
		.iter()
		.filter(|c| {
			c.supports_text()
				&& channel.is_none_or(|id| c.id == id || c.parent_id == Some(id))
				&& guilds
					.as_ref()
					.is_none_or(|ids| c.guild.is_some_and(|id| ids.contains(&id)))
		})
		.map(|c| c.id)
		.collect()
}
/// Events that permanently revoke access to cached history, so the account-wide clear that
/// follows is justified. A gateway resync revokes nothing: a reconnect READY replaces navigation
/// and permissions, and real removals still reach the clear through `access_candidates`.
/// Treating a routine reconnect as invalidation wiped the whole local cache on every sleep/wake
/// or network blip (issue #1165).
fn wipes_history(state: &State, event: &Event) -> bool {
	let obfuscated = match event {
		Event::ChannelChanged(patch) => {
			matches!(patch.obfuscated, model::Patch::Value(true))
				&& state.channel(patch.id).is_some()
		}
		Event::ChannelCreated(channel) => {
			channel.obfuscated && channel.guild.is_some() && state.channel(channel.id).is_some()
		}
		Event::ThreadChanged { patch, .. } => {
			matches!(patch.obfuscated, model::Patch::Value(true))
				&& state.channel(patch.id).is_some()
		}
		_ => false,
	};
	obfuscated
		|| matches!(event, Event::PermissionsChanged | Event::Unavailable(_))
		|| matches!(event, Event::RecipientRemoved { user, .. } if state.user.as_ref().is_some_and(|owner| owner.id == *user))
		|| matches!(event, Event::Reactions(client_core::reactions::Event::Read {channel,result:Err(Failure::Forbidden),..}) if state.selected==Some(*channel))
		|| matches!(event, Event::HistoryFailed { channel, request, failure: Failure::Forbidden }
			if state.selected == Some(*channel) && state.request == state.history_request(*request) && state.history_pending)
}
fn user_action_notice(event: &Event) -> Option<(ui::design::Level, &'static str)> {
	let Event::UserAction(client_core::user_actions::Event::Written { action, result, .. }) = event
	else {
		return None;
	};
	Some(match result {
		Ok(()) if matches!(action, client_core::user_actions::Action::OpenDm(_)) => {
			(ui::design::Level::Error, action.completion_label())
		}
		Ok(()) => (ui::design::Level::Success, action.completion_label()),
		Err(failure) => (ui::design::Level::Error, failure.label()),
	})
}
fn queue_channel_preferences(
	cache: Option<&cache::Cache>,
	messaging: &mut ui::MessagingUi,
	generation: u64,
	account: model::Id,
) -> bool {
	if !messaging.channel_preferences_reload || messaging.channel_preferences_load_pending {
		return false;
	}
	let Some(cache) = cache else {
		messaging.channel_preferences_reload = false;
		messaging.channel_preferences_status =
			"Local storage is unavailable; channel preferences could not be restored.";
		return false;
	};
	let accepted = cache.queue(
		generation,
		account,
		cache::Operation::LoadChannelPreferences,
	);
	// Keep one request until the bounded worker has room. Its completions wake the UI;
	// queue pressure is not a failed read and needs neither a timer nor another click.
	messaging.channel_preferences_reload = !accepted;
	messaging.channel_preferences_load_pending = accepted;
	if accepted {
		messaging.channel_preferences_status = "";
	}
	accepted
}

fn wants_cached_history(state: &State, channel: model::Id, request: u64) -> bool {
	state.selected == Some(channel)
		&& state.request == request
		&& state.history_pending
		&& state.freshness == model::Freshness::Loading
		&& state.timeline.row_count() == 0
		&& state.can_read_history(channel)
		&& state
			.channels
			.iter()
			.any(|c| c.id == channel && c.supports_text())
}
impl Desktop {
	/// Shows the selected conversation's cached window while its recent page loads.
	fn load_cached_history(&mut self) {
		let (state, request) = (&self.state, self.state.request);
		if let Some(channel) = state.selected
			&& self.cached_history_request != Some((channel, request))
			&& state.history_before.is_none()
			&& state.history_after.is_none()
			&& !state.history_targeted
			&& wants_cached_history(state, channel, request)
		{
			self.cached_history_request = Some((channel, request));
			self.queue_cache(cache::Operation::LoadChannel { channel, request });
		}
	}
}
fn hydrate_cached_history(
	state: &mut State,
	channel: model::Id,
	request: u64,
	messages: Vec<model::Message>,
	start: bool,
) {
	if wants_cached_history(state, channel, request)
		&& messages.iter().all(|message| message.channel == channel)
		&& state.timeline.seed_cache(messages).is_ok()
	{
		// The channel's introduction can lead the cached window right away; the network page
		// replaces this once it arrives.
		state.older_exhausted = start;
		state.revision += 1;
	}
	state.enforce_resident_budget();
}
fn hydrate_cache_result(state: &mut State, safety: &cache::HistorySafety, outcome: cache::Outcome) {
	if let cache::Outcome::Channel {
		channel,
		request,
		messages,
		start,
		epoch,
	} = outcome
		&& safety.allows(epoch)
	{
		hydrate_cached_history(state, channel, request, messages, start);
	}
}

fn recovery_draft(state: &State, channel: model::Id) -> String {
	state
		.drafts
		.get(&channel)
		.filter(|text| !text.is_empty())
		.cloned()
		.or_else(|| {
			state
				.pending
				.iter()
				.rev()
				.find(|pending| {
					pending.channel == channel && pending.delivery != Delivery::Confirmed
				})
				.map(|pending| {
					pending
						.draft_content
						.as_ref()
						.unwrap_or(&pending.content)
						.clone()
				})
		})
		.unwrap_or_default()
}
/// Staged files may upload whenever the channel accepts attachments. The history
/// window's freshness is not a channel state: Send from older history jumps to the
/// latest page, so that window is reloading while the upload is dispatched.
fn attachment_send_allowed(state: &State, channel: model::Id) -> bool {
	!state.demo
		&& state.can_attach(channel)
		&& state.auth == AuthState::Authenticated
		&& state.gateway_connected
		&& state.selected == Some(channel)
}
fn confirmed_recovery_channel(state: &State, event: &Event) -> Option<model::Id> {
	let (message, nonce) = match event {
		Event::SendResult {
			result: Ok(message),
			nonce,
		} => (message, nonce.as_str()),
		Event::Message(message) => (message, message.nonce.as_deref()?),
		_ => return None,
	};
	if state.user.as_ref().map(|user| user.id) != Some(message.author.id) {
		return None;
	}
	state
		.pending
		.iter()
		.any(|pending| pending.channel == message.channel && pending.nonce == nonce)
		.then_some(message.channel)
}
fn changes_active_history(state: &State, event: &Event) -> bool {
	let channel = match event {
		Event::History {
			channel, request, ..
		} if state.history_request(*request) == state.request && state.history_pending => channel,
		Event::Message(message)
		| Event::SendResult {
			result: Ok(message),
			..
		} => &message.channel,
		Event::ServerAction(client_core::server_actions::Event::InviteSent {
			result: Ok(sent),
			..
		}) => &sent.1.channel,
		Event::Patch(patch) => &patch.channel,
		Event::Edited { channel, .. }
		| Event::Delete { channel, .. }
		| Event::DeleteBulk { channel, .. } => channel,
		_ => return false,
	};
	state.selected == Some(*channel)
}
/// Complete the offline group selection's history request before typing is observed.
#[cfg(feature = "demo")]
fn select_demo_group(state: &mut State) {
	if let Some(Command::History { before, after, .. }) = state.select(model::Id(29)) {
		test_support::load_page_with_cursors(state, before, after);
	}
}

/// `--demo-loading`: fetched data stays pending forever, so loading states can be captured.
/// Synthetic artwork (avatars, icons, badges, covers, banners) is withheld and open profile cards
/// keep loading too. `--demo-loading=partial` keeps the first history page and People rows, with
/// their artwork, so only older history and further rows stay pending.
#[cfg(feature = "demo")]
fn demo_loading() -> bool {
	std::env::args().any(|arg| arg == "--demo-loading" || arg == "--demo-loading=partial")
}
/// `--demo-loading=partial`; see [`demo_loading`].
#[cfg(feature = "demo")]
fn demo_loading_partial() -> bool {
	std::env::args().any(|arg| arg == "--demo-loading=partial")
}

/// Reads the offline fixture would answer; `--demo-loading` leaves them unanswered.
#[cfg(feature = "demo")]
fn demo_fetch(command: &Command) -> bool {
	use client_core::{channel_actions, polls, reactions, user_actions};
	match command {
		Command::ChannelAction { action, .. } => matches!(
			action,
			channel_actions::Action::Reference
				| channel_actions::Action::Load
				| channel_actions::Action::PostLoad
		),
		Command::ServerAdmin { action, .. } => !action.write(),
		Command::ServerSettings { edit, .. } => edit.is_none(),
		Command::Onboarding { action, .. } => !action.write(),
		Command::GuildFolders(change) => change.is_none(),
		Command::MessagingPermissions { change, .. } => change.is_none(),
		Command::EditProfile { changes, .. } => changes.is_none(),
		Command::EditServerProfile { changes, .. } => changes.is_none(),
		Command::GifFavorites { change, .. } => change.is_none(),
		Command::UserAction { action, .. } => matches!(action, user_actions::Action::LoadNote(_)),
		Command::Polls(request) => matches!(request.action, polls::Action::Read),
		Command::Reactions(command) => matches!(
			command,
			reactions::Command::Read { .. } | reactions::Command::Users { .. }
		),
		Command::StickerPacks
		| Command::Sticker(_)
		| Command::PollVoters(_)
		| Command::ApplicationCommands { .. }
		| Command::MemberSearch(_)
		| Command::Invite { .. }
		| Command::ForumSummaries { .. }
		| Command::ForumPosts { .. }
		| Command::Archives { .. }
		| Command::Pins { .. }
		| Command::Search { .. }
		| Command::ThreadStarter { .. }
		| Command::ThreadPreview { .. }
		| Command::MessageRequestPreviews { .. }
		| Command::Gifs { .. }
		| Command::Profile { .. }
		| Command::GuildTagProfile { .. }
		| Command::StreamPreview { .. }
		| Command::Members { .. }
		| Command::History { .. } => true,
		_ => false,
	}
}

/// Synthetic People rows with presence; never a Discord member directory.
#[cfg(feature = "demo")]
fn demo_members(
	state: &State,
	guild: Option<model::Id>,
	channel: model::Id,
	request: u64,
) -> model::MemberList {
	let mut members = vec![
		model::Member {
			user: test_support::message(2, channel).author,
			nick: None,
			roles: if guild.is_some() {
				vec![model::Id(9001)]
			} else {
				vec![]
			},
			status: Some("idle".into()),
			custom_status: None,
			clients: model::ClientPlatforms::default(),
			activities: vec![],
		},
		model::Member {
			user: test_support::message(1, channel).author,
			nick: None,
			roles: if guild.is_some() {
				vec![model::Id(9002)]
			} else {
				vec![]
			},
			status: Some("online".into()),
			custom_status: Some("🌙 semifluent in synthetic data".into()),
			clients: model::ClientPlatforms::default(),
			activities: vec![model::RichActivity {
				kind: 0,
				name: "Stardew Valley".into(),
				details: Some("Tending the synthetic farm".into()),
				state: Some("Spring - Day 12".into()),
				large_text: None,
				image: Some(model::ActivityImage::Asset {
					application: model::Id(9001),
					asset: model::Id(9002),
				}),
				small_image: None,
				ends_at: None,
				started_at: None,
			}],
		},
	];
	if guild.is_none() {
		let mut users = state
			.channel(channel)
			.map(|channel| channel.recipients.clone())
			.unwrap_or_default();
		if let Some(user) = &state.user
			&& !users.iter().any(|recipient| recipient.id == user.id)
		{
			users.push(user.clone());
		}
		members = users
			.into_iter()
			.map(|user| {
				let mut member = members
					.iter()
					.find(|member| member.user.id == user.id)
					.cloned()
					.unwrap_or(model::Member {
						user: user.clone(),
						nick: None,
						roles: vec![],
						status: None,
						custom_status: None,
						clients: model::ClientPlatforms::default(),
						activities: vec![],
					});
				member.user = user;
				member
			})
			.collect();
	} else {
		for (id, name, status) in [
			(9003, "Alex (synthetic)", "online"),
			(9004, "Sam (synthetic)", "offline"),
		] {
			let mut member = members[0].clone();
			member.user.id = model::Id(id);
			member.user.name = name.into();
			member.user.username = Some(format!("demo_{id}").into());
			member.user.kind = if id == 9003 {
				model::AccountKind::VerifiedBot
			} else {
				model::AccountKind::Bot
			};
			member.roles.clear();
			member.status = Some(status.into());
			members.push(member);
		}
	}
	model::MemberList {
		guild,
		channel,
		request,
		total: members.len() as u64,
		start: 0,
		slots: members
			.into_iter()
			.map(|m| Some(model::MemberSlot::Person(m)))
			.collect(),
		lazy: false,
		groups: vec![],
		ranges: vec![],
		freshness: model::Freshness::Fresh,
	}
}

#[cfg(target_os = "windows")]
fn align_undecorated_surface(window: &winit::window::Window) {
	use winit::platform::windows::WindowExtWindows as _;
	// egui-winit turns on winit's 1px restored-client shift for custom chrome.
	// Maximized skips the shift.
	window.set_undecorated_shadow(false);
}

impl Desktop {
	/// Installs fonts, emoji, icons, and the design theme, then starts the runtime and background stores.
	/// In demo mode it loads fixture state instead; fails if emoji assets or the runtime cannot load.
	fn new(
		cc: &eframe::CreationContext<'_>,
		demo: bool,
		frame_sample: Option<(Duration, Duration)>,
		transparency_available: bool,
		preferences: Result<local_store::AppPreferences, local_store::StoreError>,
		local_store: Option<local_store::LocalStore>,
	) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
		#[cfg(target_os = "linux")]
		ui::fonts::store_inflated_with(platform::mapped_file::store);
		ui::fonts::install(&cc.egui_ctx);
		ui::emoji::install(&cc.egui_ctx);
		ui::icons::install(&cc.egui_ctx);
		#[cfg(feature = "demo")]
		if demo {
			// Fixture-only preset preview, e.g. `--demo --demo-theme=onyx --demo-light`.
			if let Some(variant) = std::env::args()
				.find_map(|arg| arg.strip_prefix("--demo-theme=").map(str::to_owned))
				.and_then(|key| ui::design::Variant::from_key(&key))
			{
				ui::design::set_variant(variant);
			}
			// Fixture-only accent preview, e.g. `--demo --demo-accent=c084fc`.
			if let Some(color) = demo_accent() {
				ui::design::set_primary_color(Some(color));
			}
		}
		ui::design::apply(&cc.egui_ctx);
		cc.egui_ctx.set_theme(
			if demo && std::env::args().any(|arg| arg == "--demo-light") {
				egui::ThemePreference::Light
			} else {
				egui::ThemePreference::System
			},
		);
		let runtime = tokio::runtime::Builder::new_multi_thread()
			.worker_threads(2)
			.enable_all()
			.build()?;
		// Configured before the worker's first read, so a plaintext login restores on launch.
		if !demo {
			platform::plaintext_login::configure(plaintext_login_dir());
		}
		let mut store = (!demo).then(|| credentials::Store::start(cc.egui_ctx.clone()));
		let cache = (!demo).then(|| cache::Cache::start(cc.egui_ctx.clone(), local_store));
		#[cfg(all(debug_assertions, feature = "demo"))]
		if demo && std::env::args().any(|arg| arg == "--demo-voice-messages") {
			audio::debug_voice_message_check();
		}
		let mut state = State::default();
		#[cfg(feature = "demo")]
		let demo_voice_ptt = std::env::args().any(|arg| arg == "--demo-voice-ptt");
		#[cfg(feature = "demo")]
		if demo {
			state = {
				if std::env::args().any(|arg| arg == "--demo-slash-commands") {
					slash_demo::preview()
				} else if std::env::args().any(|arg| arg == "--demo-polls") {
					polls_demo::preview()
				} else if std::env::args().any(|arg| arg == "--demo-components") {
					components_demo::preview()
				} else if std::env::args().any(|arg| arg == "--demo-forwarded") {
					test_support::forwarded_demo_state()
				} else if std::env::args()
					.any(|arg| arg == "--demo-audio" || arg == "--demo-voice-messages")
				{
					test_support::audio_demo_state()
				} else if std::env::args().any(|arg| {
					matches!(
						arg.as_str(),
						"--demo-video" | "--demo-video-playing" | "--demo-video-paused"
					)
				}) {
					test_support::video_demo_state()
				} else if std::env::args().any(|arg| arg == "--demo-soundcloud") {
					test_support::soundcloud_demo_state()
				} else if std::env::args().any(|arg| arg == "--demo-friends") {
					test_support::friends_demo_state()
				} else if std::env::args().any(|arg| arg == "--demo-message-requests") {
					test_support::message_requests_demo_state()
				} else if std::env::args().any(|arg| arg == "--demo-system-messages") {
					test_support::system_demo_state()
				} else if std::env::args().any(|arg| arg == "--demo-code") {
					test_support::code_demo_state()
				} else if std::env::args().any(|arg| arg == "--demo-message-links") {
					test_support::message_links_demo_state()
				} else if std::env::args().any(|arg| arg == "--demo-notifications") {
					test_support::notification_demo_state()
				} else if demo_voice_ptt
					|| std::env::args().any(|arg| {
						matches!(
							arg.as_str(),
							"--demo-voice" | "--demo-voice-failed" | "--demo-voice-video"
						)
					}) {
					test_support::voice_demo_state()
				} else if std::env::args().any(|arg| arg.starts_with("--demo-stage")) {
					test_support::stage_demo_state(
						std::env::args().any(|arg| arg == "--demo-stage-speaker"),
					)
				} else if std::env::args().any(|arg| arg == "--demo-existing-call") {
					test_support::existing_call_demo_state()
				} else if std::env::args()
					.any(|arg| matches!(arg.as_str(), "--demo-call" | "--demo-call-stream"))
				{
					test_support::call_demo_state()
				} else if std::env::args().any(|arg| {
					matches!(
						arg.as_str(),
						"--demo-empty-channel" | "--demo-empty-channel-long"
					)
				}) {
					test_support::empty_channel_demo_state(
						std::env::args().any(|arg| arg == "--demo-empty-channel-long"),
					)
				} else if std::env::args().any(|arg| arg == "--demo-message-markdown") {
					test_support::message_markdown_demo_state()
				} else if std::env::args().any(|arg| arg == "--demo-embed-spacing") {
					test_support::embed_spacing_demo_state()
				} else if std::env::args().any(|arg| arg == "--demo-forum-overview") {
					test_support::forum_overview_demo_state()
				} else if std::env::args().any(|arg| arg == "--demo-edited-messages") {
					test_support::edited_messages_demo_state()
				} else if std::env::args().any(|arg| arg == "--demo-thread-card") {
					test_support::thread_card_demo_state()
				} else if std::env::args().any(|arg| {
					arg == "--demo-chat"
						|| arg == "--demo-translation"
						|| arg == "--demo-translation-missing"
						|| arg == "--demo-translation-downloading"
				}) {
					test_support::chat_demo_state()
				} else {
					let mut state = test_support::demo_state();
					test_support::seed_demo_folder_mosaic(&mut state);
					test_support::seed_access_marks(&mut state);
					if std::env::args().any(|arg| arg == "--demo-access-editor") {
						// Same staff-notes fixture, with a manager and a direct member grant.
						use model::permissions as p;
						let guild = state.permissions.guilds.get_mut(&model::Id(10)).unwrap();
						let roles = guild.roles.as_mut().unwrap();
						roles
							.iter_mut()
							.find(|r| r.id == model::Id(11))
							.unwrap()
							.bits |= p::MANAGE_ROLES | p::MANAGE_GUILD | p::MANAGE_WEBHOOKS;
						let channel = state.permissions.channels.get_mut(&model::Id(61)).unwrap();
						channel.overwrites.as_mut().unwrap().push(p::Overwrite {
							id: model::Id(9003),
							kind: 1,
							allow: p::VIEW_CHANNEL,
							deny: 0,
						});
						state.permissions.clear_cache();
					}
					state
				}
			};
		}
		#[cfg(feature = "demo")]
		let demo_loading = demo && demo_loading();
		#[cfg(feature = "demo")]
		let demo_loading_partial = demo_loading && demo_loading_partial();
		#[cfg(feature = "demo")]
		if demo && std::env::args().any(|arg| arg == "--demo-group-dm") {
			// Existing synthetic group conversation; no account or call is opened.
			select_demo_group(&mut state);
		}
		#[cfg(feature = "demo")]
		if demo && std::env::args().any(|arg| arg == "--demo-voice-failed") {
			let call = state
				.voice
				.active
				.as_ref()
				.expect("voice fixture has a call");
			let (channel, request) = (call.channel, call.request);
			let reason = "Audio device stopped or disconnected; choose a device and call again";
			state.apply_voice(client_core::voice::Event::Failed {
				channel,
				request,
				message: reason,
			});
			// Synthetic recovery events must not erase the reason before it can be copied.
			state.disconnect_voice("Later gateway disconnect");
			state.apply_voice(client_core::voice::Event::Deleted { channel });
			state.apply_voice(client_core::voice::Event::Progress {
				channel,
				request,
				phase: client_core::voice::Phase::Connected,
			});
			let call = state
				.voice
				.active
				.as_ref()
				.expect("failure survives departure");
			assert_eq!(call.error, Some(reason));
			assert_eq!(call.phase, client_core::voice::Phase::Failed);
		}
		#[cfg(feature = "demo")]
		if demo {
			if !std::env::args().any(|arg| arg == "--demo-friends") {
				let fixture = demo_members(&state, None, model::Id(22), 0);
				state.direct_presences = fixture
					.slots
					.into_iter()
					.flatten()
					.filter_map(|slot| match slot {
						model::MemberSlot::Person(member) => Some(member),
						_ => None,
					})
					.filter(|member| member.user.id != model::Id(1))
					.map(|member| model::MemberPresence {
						user: member.user.id,
						status: member.status,
						custom_status: member.custom_status,
						clients: member.clients,
						activities: member.activities,
					})
					.collect();
			}
			// Synthetic role metadata exercises the same bounded permission mirror as live events.
			let gradient_roles = std::env::args().any(|arg| arg == "--demo-role-gradients");
			for guild in state.permissions.guilds.values_mut() {
				// A visible synthetic member owns the fixture server so the crown is exercised.
				guild.owner = Some(model::Id(2));
				if let Some(roles) = &mut guild.roles {
					if gradient_roles {
						for role in roles.iter_mut().filter(|role| role.id == model::Id(101)) {
							role.secondary_color = Some(0x89b4fa);
						}
					}
					roles.extend([
						model::permissions::Role {
							id: model::Id(9001),
							bits: 0,
							name: "Founders".into(),
							color: 0xe78284,
							secondary_color: gradient_roles.then_some(0x89b4fa),
							tertiary_color: None,
							position: 2,
							hoist: true,
							managed: false,
						},
						model::permissions::Role {
							id: model::Id(9002),
							bits: 0,
							name: "Community".into(),
							color: if gradient_roles { 11127295 } else { 0xe5c769 },
							secondary_color: gradient_roles.then_some(16759788),
							tertiary_color: gradient_roles.then_some(16761760),
							position: 1,
							hoist: true,
							managed: false,
						},
					]);
				}
			}
		}
		#[cfg(feature = "demo")]
		if demo && std::env::args().any(|arg| arg == "--demo-own-server") {
			// The own user runs the fixture servers, so every moderator control shows.
			for guild in state.permissions.guilds.values_mut() {
				guild.owner = Some(model::Id(1));
			}
			state.permissions.clear_cache();
		}
		let loading_saved = store
			.as_mut()
			.is_some_and(|store| store.load(state.generation, std::time::Instant::now()));
		let mut cache_pending = usize::from(cache.as_ref().is_some_and(|cache| {
			// Appearance has its own singleton table; this account ID is unused.
			cache.queue(
				state.generation,
				model::Id(0),
				cache::Operation::LoadAppearance,
			)
		}));
		if let Some(cache) = &cache
			&& cache.queue(
				state.generation,
				model::Id(0),
				cache::Operation::LoadAccounts,
			) {
			cache_pending += 1;
		}
		let presence_load_pending = cache.as_ref().is_some_and(|cache| {
			cache.queue(
				state.generation,
				model::Id(0),
				cache::Operation::LoadAccountPresences,
			)
		});
		cache_pending += usize::from(presence_load_pending);
		let mut app_settings = app_settings::Settings::from_preferences(preferences);
		let mut reading = reading_settings::ReadingSettings::default();
		let mut game_activity = toggle_setting::Settings::default();
		let mut tray_setting = toggle_setting::Settings::with_default(true);
		if cache.as_ref().is_some_and(|cache| {
			cache.queue(
				state.generation,
				model::Id(0),
				cache::Operation::LoadMinimizeToTray,
			)
		}) {
			cache_pending += 1;
		} else if !demo {
			tray_setting.failed = true;
		}
		if cache.as_ref().is_some_and(|cache| {
			cache.queue(
				state.generation,
				model::Id(0),
				cache::Operation::LoadGameActivity,
			)
		}) {
			cache_pending += 1;
		} else if !demo {
			game_activity.failed = true;
		}
		if let Some(cache) = &cache {
			if cache.queue(
				state.generation,
				model::Id(0),
				cache::Operation::LoadReadingPreferences,
			) {
				cache_pending += 1;
			} else {
				reading.restore(Err(local_store::StoreError::Unavailable));
			}
		}
		#[cfg(feature = "demo")]
		let synthetic_id = state
			.timeline
			.iter()
			.last()
			.map_or(10_000, |m| m.id.0.max(10_000));
		let mut messaging = ui::MessagingUi::default();
		#[cfg(feature = "demo")]
		if demo && std::env::args().any(|arg| arg == "--demo-voice") {
			for millis in [28, 31, 27, 104, 46, 33, 25, 29, 30, 28, 26, 29] {
				messaging.voice_latency.push(Duration::from_millis(millis));
			}
		}
		// Fixture video textures the view borrows by id; the desktop keeps them alive.
		#[cfg_attr(not(feature = "demo"), allow(unused_mut))]
		let mut demo_textures: Vec<egui::TextureHandle> = Vec::new();
		if !demo {
			messaging.custom_font.busy = cache.as_ref().is_some_and(|cache| {
				cache.queue(
					state.generation,
					model::Id(0),
					cache::Operation::LoadCustomFont,
				)
			});
			cache_pending += usize::from(messaging.custom_font.busy);
			messaging.custom_font.status = if messaging.custom_font.busy {
				"Loading saved font…"
			} else {
				"Could not load the saved font."
			};
		}
		messaging.minimize_to_tray = tray_setting.enabled;
		app_settings.apply(&mut messaging);
		let mut legacy_proxy_pending = false;
		if !demo {
			// The removed API Proxy plugin's saved route becomes the native setting once. Only
			// with readable preferences: otherwise the saver refuses to write it back.
			// The plugin's folder stays until the native save is acknowledged.
			if app_settings.loaded {
				match network::legacy_plugin_route() {
					Ok(Some(migrated))
						if messaging.network_bypass == model::NetworkBypass::default() =>
					{
						messaging.network_bypass = migrated.clone();
						messaging.network_draft = migrated;
						legacy_proxy_pending = true;
					}
					// An unreadable route is kept for a later start rather than lost.
					Err(()) => {}
					Ok(_) => network::remove_legacy_plugin(),
				}
			}
			// Until the first frame publishes the configured route, Discord REST waits and
			// other connections fail rather than going direct.
			if messaging.network_bypass.mode != model::NetworkBypassMode::Direct {
				client_core::network_bypass::publish(
					client_core::network_bypass::Route::Unavailable,
					false,
				);
			}
		}
		#[cfg(feature = "demo")]
		if demo {
			// Fixtures never show first-run setup unless a capture asks for it.
			messaging.setup_pending = false;
			// After app_settings.apply, which restores the saved push-to-talk preference:
			// the voice-ptt fixture holds push-to-talk so the local ring renders offline.
			if demo_voice_ptt {
				messaging.voice_push_to_talk = true;
			}
			messaging.reading_preferences.compact_messages =
				std::env::args().any(|arg| arg == "--demo-compact");
			if let Some(step) = std::env::args().find_map(|arg| {
				arg.strip_prefix("--demo-setup")
					.map(|rest| rest.trim_start_matches('=').parse().unwrap_or(0))
			}) {
				messaging.preview_setup(step);
			}
			messaging.transparency_blur = transparency_available;
			// Robin stays pinned on home. #getting-started is the guild Favorites row.
			let _ = messaging
				.channel_preferences
				.set(model::Shortcut::Pinned, model::Id(22), true);
			let _ =
				messaging
					.channel_preferences
					.set(model::Shortcut::Favorite, model::Id(20), true);
			messaging.show_hidden_channels = true;
		}
		#[cfg(feature = "demo")]
		if frame_sample.is_some() {
			messaging.prepare_friends_sample();
		}
		messaging.tray_available = platform::tray::supported();
		messaging.speech_available = platform::speech::available();
		messaging.startup_graphics_api = messaging.graphics_api;
		messaging.available_graphics_apis = gpu::available_apis();
		messaging.graphics_api_env_override = eframe::wgpu::Backends::from_env().is_some();
		// Name the adapter actually in use; a mismatch with the preference is the useful
		// detail in a graphics bug report.
		if let Some(render_state) = cc.wgpu_render_state.as_ref() {
			let info = render_state.adapter.get_info();
			messaging.gpu_adapter = gpu::describe(&info);
			if gpu::requires_native_title_bar(&info) {
				messaging.native_title_bar_required = true;
				eprintln!(
					"[Serein] Using native Windows title bar for {} to avoid OpenGL window offset",
					messaging.gpu_adapter
				);
			}
			gpu_video::install(render_state);
		}
		let startup = startup::Startup::new(&cc.egui_ctx, &runtime, &mut messaging, demo);
		// A G-SYNC display follows this window's uneven presents and can flicker (#889), so the
		// interface offers the steady refresh rate once. An answered offer never loads the driver
		// library again, and fixtures ask only with `--demo-gsync-prompt`.
		let gsync = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
		if !demo && !messaging.steady_refresh_rate && !messaging.steady_refresh_prompted {
			let (found, wake) = (gsync.clone(), cc.egui_ctx.clone());
			platform::gsync::detect(move |enabled| {
				if enabled {
					eprintln!("[Serein] G-SYNC display detected");
					found.store(true, std::sync::atomic::Ordering::Relaxed);
					wake.request_repaint();
				}
			});
		}
		// `--demo-update`: a pending release without any network check. The system title bar
		// comes with it, since that is when the sidebar prompt stands in for the title strip.
		#[cfg(feature = "demo")]
		if demo && std::env::args().any(|arg| arg == "--demo-update") {
			messaging.hide_title_bar = true;
			// The demo updater owns the flags, so ask it for its synthetic release.
			messaging.updates.check_requested = true;
		}
		// `--demo-tweaks`: the composer/display tweaks switched on with sample rules,
		// for before/after captures of Settings > Chat. Synthetic only, like the rest
		// of `--demo`; the saved preference file is untouched in demo runs.
		#[cfg(feature = "demo")]
		if demo && std::env::args().any(|arg| arg == "--demo-tweaks") {
			messaging.send_time_timestamps = true;
			messaging.unindent_code_blocks = true;
			messaging.text_replace_on_edits = true;
			messaging.text_replace_rules = vec![
				model::TextReplaceRule::new("btw".into(), "by the way".into()),
				model::TextReplaceRule {
					whole_word: true,
					..model::TextReplaceRule::new("lol".into(), "laughing".into())
				},
			];
			messaging.username_display = model::UsernameDisplay::Beside;
			messaging.show_device_indicator = true;
		}
		// `--demo-toast`: representative semantic colors, so the transient notice layer
		// can be captured without provoking a real failure.
		#[cfg(feature = "demo")]
		if demo && std::env::args().any(|arg| arg == "--demo-toast") {
			messaging.toasts.push(
				ui::design::Level::Error,
				"Attach up to 10 files per message",
			);
			messaging.toasts.push(
				ui::design::Level::Warning,
				"Attachments must total at most 1 GB; account limits may be lower",
			);
			messaging
				.toasts
				.push(ui::design::Level::Success, "Friend request sent");
		}
		#[cfg(feature = "demo")]
		if demo && std::env::args().any(|arg| arg == "--demo-game-activity") {
			messaging.share_game_activity = true;
			messaging.own_game = Some("Playing osu!".into());
		}
		// `--demo-steady-refresh`: the steady refresh setting starts on, for frame-cadence samples.
		#[cfg(feature = "demo")]
		if demo && std::env::args().any(|arg| arg == "--demo-steady-refresh") {
			messaging.steady_refresh_rate = true;
		}
		// `--demo-gsync-prompt`: the one-time steady refresh offer, without asking any driver.
		#[cfg(feature = "demo")]
		if demo && std::env::args().any(|arg| arg == "--demo-gsync-prompt") {
			messaging.gsync_detected = true;
			// Saved or unreadable preferences may already count as an answer.
			messaging.steady_refresh_rate = false;
			messaging.steady_refresh_prompted = false;
		}
		// `--demo-native-title-bar`: previews the driver-required native title bar state offline.
		#[cfg(feature = "demo")]
		if demo && std::env::args().any(|arg| arg == "--demo-native-title-bar") {
			messaging.native_title_bar_required = true;
		}
		// `--demo-hide-server-list`: starts with the server rail hidden, as the setting or the
		// Toggle Server List shortcut would leave it.
		#[cfg(feature = "demo")]
		if demo && std::env::args().any(|arg| arg == "--demo-hide-server-list") {
			messaging.hide_server_list = true;
		}
		// `--demo-call-stream`: the direct-message peer shares a synthetic screen this device is
		// watching, so the stream stage renders offline without any capture or network.
		// `--demo-stage-stream`: the same share from a speaker of the Stage fixture.
		#[cfg(feature = "demo")]
		if demo
			&& std::env::args()
				.any(|arg| matches!(arg.as_str(), "--demo-call-stream" | "--demo-stage-stream"))
		{
			let peer = model::Id(2);
			for entry in &mut state.voice.roster {
				if entry.participant.user == peer {
					entry.participant.streaming = true;
				}
			}
			if let Some(call) = &mut state.voice.active {
				for participant in &mut call.participants {
					if participant.user == peer {
						participant.streaming = true;
					}
				}
			}
			// Watching enlarges the share, as a click on Watch Stream does.
			if state.watch_stream(peer).is_some() {
				messaging.voice_focus = Some(ui::StageFocus::Stream(peer));
			}
			let (width, height) = (640usize, 360usize);
			let pixels = (0..width * height)
				.map(|i| {
					let (x, y) = (i % width, i / width);
					let grid = usize::from(x % 80 < 2 || y % 80 < 2) as u8;
					egui::Color32::from_rgb(
						24 + grid * 40 + (x * 90 / width) as u8,
						28 + grid * 40 + (y * 70 / height) as u8,
						48 + grid * 50,
					)
				})
				.collect();
			let image = egui::ColorImage::new([width, height], pixels);
			let texture =
				cc.egui_ctx
					.load_texture("synthetic-stream", image, egui::TextureOptions::LINEAR);
			messaging.voice_streams[0] = ui::WatchedStream {
				streamer: Some(peer),
				texture: Some(egui::load::SizedTexture::from_handle(&texture)),
				status: "Watching the stream",
			};
			demo_textures.push(texture);
			// Additional generated sources use the same scheduling and GPU path.
			if std::env::args().any(|arg| arg == "--demo-call-stream-live")
				&& let Some(count) = std::env::args()
					.find_map(|arg| arg.strip_prefix("--demo-streams=")?.parse::<usize>().ok())
				&& let Some(call) = &mut state.voice.active
				&& let Some(peer) = call.participants.iter().find(|p| p.user == peer).copied()
			{
				for slot in 1..count.min(client_core::voice::MAX_WATCHED_STREAMS) {
					let mut participant = peer;
					participant.user = model::Id(2 + slot as u64);
					call.watching[slot] = Some(participant.user);
					call.participants.push(participant);
					messaging.voice_focus = None;
				}
			}
			// `--demo-focus` additionally opens the enlarged stage layout.
			if std::env::args().any(|arg| arg == "--demo-focus") {
				messaging.voice_focus = Some(ui::StageFocus::Stream(peer));
			}
		}
		// `--demo-voice-video`: Robin's camera is a synthetic gradient and starts enlarged, so the
		// focused stage layout renders offline without any capture or network.
		#[cfg(feature = "demo")]
		if demo && std::env::args().any(|arg| arg == "--demo-voice-video") {
			let robin = model::Id(2);
			for entry in &mut state.voice.roster {
				if entry.participant.user == robin {
					entry.participant.video = true;
				}
			}
			if let Some(call) = &mut state.voice.active {
				for participant in &mut call.participants {
					if participant.user == robin {
						participant.video = true;
					}
				}
			}
			let (width, height) = (320usize, 240usize);
			let pixels = (0..width * height)
				.map(|i| {
					let (x, y) = (
						(i % width) as f32 / width as f32,
						(i / width) as f32 / height as f32,
					);
					egui::Color32::from_rgb((90.0 + 120.0 * x) as u8, (60.0 + 90.0 * y) as u8, 140)
				})
				.collect();
			let image = egui::ColorImage::new([width, height], pixels);
			let texture = cc.egui_ctx.load_texture(
				"synthetic-remote-camera",
				image,
				egui::TextureOptions::LINEAR,
			);
			messaging
				.voice_remote_video
				.push((robin, egui::load::SizedTexture::from_handle(&texture)));
			demo_textures.push(texture);
			messaging.voice_focus = Some(ui::StageFocus::Participant(robin));
		}
		messaging.build = ui::design::Build {
			channel: if cfg!(debug_assertions) {
				ui::design::Channel::Dev
			} else if option_env!("SEREIN_CHANNEL") == Some("nightly") {
				ui::design::Channel::Nightly
			} else {
				ui::design::Channel::Stable
			},
			version: env!("CARGO_PKG_VERSION"),
		};
		messaging.notification_test_available =
			demo && std::env::args().any(|arg| arg == "--demo-system-notifications");
		if messaging.notification_test_available {
			state.status = "Offline fixture · explicit system notification test";
		}
		#[cfg(feature = "demo")]
		if demo
			&& let Some(page) = std::env::args().find_map(|arg| {
				arg.strip_prefix("--demo-settings")
					.map(|rest| rest.trim_start_matches('=').to_lowercase())
			}) {
			// `--demo-settings` or `--demo-settings=account` etc.
			messaging.preview_settings(&page);
		}
		#[cfg(feature = "demo")]
		if demo && std::env::args().any(|arg| arg == "--demo-translation") {
			// The fixture must show the selected conversation's messages.
			state.selected = Some(model::Id(20));
			let message = state
				.timeline
				.display_iter()
				.rev()
				.find(|message| {
					message.system_message().is_none()
						&& !message.content.trim().is_empty()
						&& message.attachments.is_empty()
						&& message.embeds.is_empty()
				})
				.cloned();
			if let Some(message) = message {
				messaging.preview_translation(
					&message,
					"Español",
					"English",
					"This is an offline demo translation. The original message stays on this device.",
				);
			}
		}
		#[cfg(feature = "demo")]
		if demo
			&& (std::env::args().any(|arg| arg == "--demo-translation-missing")
				|| std::env::args().any(|arg| arg == "--demo-translation-downloading"))
		{
			state.selected = Some(model::Id(20));
			let message = state
				.timeline
				.display_iter()
				.rev()
				.find(|message| {
					message.system_message().is_none()
						&& !message.content.trim().is_empty()
						&& message.attachments.is_empty()
						&& message.embeds.is_empty()
				})
				.cloned();
			if let Some(message) = message {
				// Wide anchor under the message row; the popover aligns BOTTOM_END to it.
				let anchor =
					egui::Rect::from_min_size(egui::pos2(560.0, 250.0), egui::vec2(420.0, 60.0));
				messaging.preview_missing_translation(&message, anchor);
			}
		}
		#[cfg(feature = "demo")]
		if demo && std::env::args().any(|arg| arg == "--demo-plugin-interface") {
			messaging.set_plugin_interface(Some(demo_plugin_interface()));
		}
		#[cfg(feature = "demo")]
		if let Some(color) = demo_accent() {
			messaging.primary_color = Some(color);
		}
		#[cfg(feature = "demo")]
		if demo && std::env::args().any(|arg| arg == "--demo-deepfilternet") {
			// Preview voice controls are read-only, so show this Custom suppressor preselected.
			messaging.voice_processing.edit().suppression =
				model::voice_settings::NoiseSuppression::DeepFilterNet;
		}
		#[cfg(feature = "demo")]
		if demo
			&& let Some(tab) = std::env::args().find_map(|arg| {
				arg.strip_prefix("--demo-theme-maker")
					.map(|rest| rest.trim_start_matches('=').to_owned())
			}) {
			// `--demo-theme-maker` or `--demo-theme-maker=advanced`.
			messaging.preview_theme_maker(&tab);
		}
		#[cfg(feature = "demo")]
		if demo
			&& std::env::args().any(|arg| arg == "--demo-threads")
			&& let Some(selected) = state.selected
		{
			// Threads dialog for the fixture channel, for screenshots.
			messaging.preview_threads(selected);
		}
		#[cfg(feature = "demo")]
		if demo
			&& std::env::args().any(|arg| arg == "--demo-thread-view")
			&& let Some(thread) = state
				.channels
				.iter()
				.find(|c| {
					c.guild.is_some()
						&& matches!(c.kind, 10..=12)
						&& c.parent_id
							.and_then(|id| state.channels.iter().find(|p| p.id == id))
							.is_some_and(|p| matches!(p.kind, 0 | 5))
				})
				.map(|c| c.id)
		{
			// Open the fixture thread itself, so its starter message renders for screenshots.
			let _ = state.select(thread);
			// A short synthetic thread: its whole history fits, so the starter sits at the top.
			for id in [thread.0 + 10, thread.0 + 20, thread.0 + 30] {
				let _ = state
					.timeline
					.insert(test_support::message(id, thread), false, false);
			}
			state.history_pending = false;
			state.freshness = model::Freshness::Fresh;
			state.older_exhausted = true;
		}
		#[cfg(feature = "demo")]
		if demo && std::env::args().any(|arg| arg == "--demo-forum-post") {
			// With `--demo-forum-overview`: open the first post beside the list.
			let post = model::Id(27);
			let _ = state.select(post);
			for id in [post.0, 1_000_000 + 40, 1_000_000 + 41, 1_000_000 + 60] {
				let _ = state
					.timeline
					.insert(test_support::message(id, post), false, false);
			}
			state.history_pending = false;
			state.freshness = model::Freshness::Fresh;
			state.older_exhausted = true;
		}
		#[cfg(feature = "demo")]
		if demo && std::env::args().any(|arg| arg == "--demo-profile") {
			// Presence for the fixture card comes from the same synthetic People rows.
			let _ = state.request_members();
			if let Some(list) = &state.members {
				state.members = Some(demo_members(&state, list.guild, list.channel, list.request));
			}
			let user = if messaging.share_game_activity {
				state.user.clone().expect("demo has a current user")
			} else {
				test_support::message(1, model::Id(20)).author
			};
			messaging.preview_profile(user);
			state.status = "Offline fixture · synthetic profile card opened at startup";
		}
		#[cfg(feature = "demo")]
		let demo_typing = demo && std::env::args().any(|arg| arg == "--demo-reply");
		#[cfg(feature = "demo")]
		let demo_ptt_held = demo && demo_voice_ptt;
		#[cfg(feature = "demo")]
		if demo_typing {
			// Reply bar plus an active typing row on the fixture conversation, for screenshots.
			state.reply = state
				.timeline
				.iter()
				.last()
				.map(|message| client_core::Reply::to(message.id));
			state.status = "Offline fixture · reply bar and typing row shown at startup";
		}
		#[cfg(feature = "demo")]
		if demo && std::env::args().any(|arg| arg == "--demo-pins") {
			messaging.preview_pins();
			state.status = "Offline fixture · pinned messages popout opened at startup";
		}
		#[cfg(feature = "demo")]
		if demo
			&& let Some(rest) = std::env::args().find_map(|arg| {
				arg.strip_prefix("--demo-account")
					.map(|rest| rest.trim_start_matches('=').to_owned())
			}) {
			// `--demo-account` or `--demo-account=status` for the written-status variant.
			if let Some(Command::EditProfile { user, request, .. }) = state.load_own_profile()
				&& !demo_loading
			{
				let profile = ui::synthetic_own_profile(state.user.as_ref().expect("demo user"));
				state.apply(client_core::Envelope {
					generation: state.generation,
					event: Event::ProfileEdited {
						user,
						request,
						result: Ok(Box::new(profile)),
					},
				});
			}
			if rest == "status" {
				messaging.own_presence.custom_status = "Shipping a nicer popout".into();
			}
			if let Some(user) = state.user.as_ref() {
				messaging.accounts = test_support::demo_accounts(user);
			}
			if rest == "status-editor" {
				messaging.own_presence.custom_status = "Shipping a nicer popout".into();
				messaging.preview_custom_status(state.generation);
			} else {
				messaging.preview_account_menu(state.generation);
			}
			state.status = "Offline fixture · account popout opened at startup";
		}
		#[cfg(feature = "demo")]
		if demo && std::env::args().any(|arg| arg == "--demo-stickers") {
			test_support::seed_stickers(&mut state);
			messaging.preview_sticker_picker();
			state.status = "Offline fixture: sticker picker";
		}
		#[cfg(feature = "demo")]
		if demo && std::env::args().any(|arg| arg == "--demo-emoji") {
			messaging.preview_emoji_picker();
			state.status = "Offline fixture · emoji popout opened at startup";
		}
		#[cfg(feature = "demo")]
		if demo && std::env::args().any(|arg| arg == "--demo-viewer") {
			// Opens the full-window media viewer on the fixture gallery message.
			messaging.preview_image_viewer(model::Id(500), model::Id(700));
			state.status = "Offline fixture · media viewer opened at startup";
		}
		#[cfg(feature = "demo")]
		if demo && std::env::args().any(|arg| arg == "--demo-captcha") {
			messaging.preview_verification(&mut state);
		}
		#[cfg(feature = "demo")]
		if demo && std::env::args().any(|arg| arg == "--demo-attachment=file") {
			// Non-image variant: exercises the file-kind glyph and extension badge.
			messaging.preview_attachment("quarterly-report.pdf", 1_482_311, None);
			state.status = "Offline fixture · synthetic file attachment staged in the composer";
			if std::env::args().any(|arg| arg == "--demo-external-upload")
				&& let Some(channel) = state.selected
			{
				messaging.external_upload.open(
					state.generation,
					channel,
					0,
					None,
					"quarterly-report.pdf".into(),
					1_482_311,
				);
			}
		} else if demo
			&& std::env::args()
				.any(|arg| arg == "--demo-attachment" || arg == "--demo-attachment=multi")
		{
			// Synthetic gradients stand in for decoded photos; no file is read or uploaded.
			let gradient = |width: usize, height: usize, hue: f32| {
				let pixels = (0..width * height)
					.map(|index| {
						let (x, y) = (
							(index % width) as f32 / width as f32,
							(index / width) as f32 / height as f32,
						);
						let ring = ((x - 0.65).powi(2) + (y - 0.4).powi(2)).sqrt();
						if ring < 0.12 {
							egui::Color32::from_rgb(255, 214, 102)
						} else {
							egui::Color32::from_rgb(
								(40.0 + 120.0 * y * hue) as u8,
								(110.0 + 90.0 * x) as u8,
								(190.0 - 60.0 * y / hue) as u8,
							)
						}
					})
					.collect();
				egui::ColorImage::new([width, height], pixels)
			};
			messaging.preview_attachment(
				"synthetic-holiday.png",
				2_437_120,
				Some(gradient(320, 200, 1.0)),
			);
			if std::env::args().any(|arg| arg == "--demo-attachment=multi") {
				// Batch variant: a portrait photo plus a document, like dropping three files.
				messaging.preview_attachment(
					"synthetic-portrait.png",
					1_106_944,
					Some(gradient(180, 320, 1.6)),
				);
				messaging.preview_attachment("synthetic-agenda.pdf", 482_311, None);
				state.status =
					"Offline fixture · three synthetic attachments staged in the composer";
			} else {
				state.status = "Offline fixture · synthetic attachment staged in the composer";
			}
		}
		#[cfg(feature = "demo")]
		if demo && std::env::args().any(|arg| arg == "--demo-sending") {
			messaging.preview_sending(&cc.egui_ctx, &mut state);
			state.status = "Offline fixture · synthetic pending message; no upload or send";
		}
		#[cfg(feature = "demo")]
		if demo
			&& std::env::args().any(|arg| arg == "--demo-blocked")
			&& let Some(channel) = state.selected
		{
			state.pending.push(client_core::Pending {
				sticker: None,
				channel,
				content: "Synthetic message the server filter refused".into(),
				draft_content: None,
				attachments: Vec::new(),
				nonce: "demo-blocked".into(),
				delivery: Delivery::Rejected,
				confirmed: None,
				reply: None,
				reason: Some(client_core::AUTOMOD_BLOCKED),
			});
			state.status = "Offline fixture · synthetic message blocked by AutoMod; nothing sent";
		}
		// `--demo-gifs`, `--demo-gifs=favorites`, `--demo-gifs=favorites:<query>`,
		// `--demo-gifs=trending` or `--demo-gifs=<query>`.
		#[cfg(feature = "demo")]
		if demo
			&& let Some(section) = std::env::args().find_map(|arg| {
				arg.strip_prefix("--demo-gifs")
					.map(|rest| rest.strip_prefix('=').unwrap_or("").to_owned())
			}) {
			let favorites: Vec<_> = test_support::gif_page(None)
				.gifs
				.into_iter()
				.skip(2)
				.take(5)
				.collect();
			state.restore_gif_favorites(favorites);
			messaging.preview_gif_picker(&section);
			state.status = "Offline fixture · GIF popout opened at startup";
		}
		#[cfg(feature = "demo")]
		if demo
			&& let Some(query) = std::env::args()
				.find_map(|arg| arg.strip_prefix("--demo-search=").map(str::to_owned))
		{
			messaging.preview_search(&query);
			state.status = "Offline fixture · synthetic search opened at startup";
		}
		#[cfg(feature = "demo")]
		if demo
			&& std::env::args().any(|arg| arg == "--demo-browsing")
			&& let Some(channel) = state.selected
		{
			// Fixture-only: an unread marker on the oldest loaded message plus a targeted history
			// page, so both timeline overlays render without pointer input.
			let oldest = state.timeline.iter().next().map(|message| message.id);
			let _ = state.apply_read_state(client_core::read_state::Event::Snapshot {
				entries: Some(vec![(channel, oldest, 0)]),
				version: Some(1),
				partial: false,
			});
			state.history_targeted = true;
			state.status = "Offline fixture · unread strip and older-messages bar shown";
		}
		#[cfg_attr(not(feature = "demo"), allow(unused_mut))]
		let mut sign_in_panels = false;
		#[cfg_attr(not(feature = "demo"), allow(unused_mut))]
		let mut sign_in_forget = None;
		#[cfg_attr(not(feature = "demo"), allow(unused_mut))]
		let mut native = native_login::NativeLogin::default();
		#[cfg(feature = "demo")]
		if demo && std::env::args().any(|arg| arg == "--demo-join-server") {
			if demo_loading {
				// Offline lookups never start, so this one is pending from the outset.
				state
					.invites
					.insert("serein".into(), (std::time::Instant::now(), None));
				messaging.open_rpc_invite(state.generation, "serein".into());
			} else {
				messaging.preview_join_server(state.generation);
			}
			state.status = "Offline fixture · join-server dialog opened at startup";
		}
		#[cfg(feature = "demo")]
		if demo && std::env::args().any(|arg| arg == "--demo-screen-share") {
			// Pairs with `--demo-call`: synthetic sources, never a real capture.
			messaging.preview_screen_share(&state);
			state.status = "Offline fixture · screen-share picker opened at startup";
		}
		#[cfg(feature = "demo")]
		if demo
			&& let Some(rest) = std::env::args().find_map(|arg| {
				arg.strip_prefix("--demo-login")
					.map(|rest| rest.trim_start_matches('=').to_owned())
			}) {
			// Fixture-only: render the sign-in screen without a session. `--demo-login` shows the
			// returning-owner layout with a synthetic roster (the actions stay inert); `=new`
			// shows the first-run layout, `=panels` the opened disclosures and `=failed` the
			// attention banner. `=mfa`, `=scanned`, `=expired` and `=error` show the native
			// form in those states.
			let form = matches!(rest.as_str(), "mfa" | "scanned" | "expired" | "error")
				|| rest.starts_with("settings");
			if form {
				native.preview(&rest);
			}
			// `=settings` opens the sign-in settings; `=settings-updates` on its updates page.
			match rest.as_str() {
				"settings" => messaging.open_sign_in_settings(),
				"settings-updates" => messaging.open_update_settings(),
				_ => {}
			}
			if !form && !matches!(rest.as_str(), "new" | "panels") {
				messaging.accounts = state
					.user
					.as_ref()
					.map(test_support::demo_accounts)
					.unwrap_or_default();
			}
			state.user = None;
			state.status = "Disconnected";
			sign_in_panels = rest == "panels";
			if rest == "forget" {
				sign_in_forget = messaging.accounts.get(1).map(|account| account.id);
			}
			if rest == "failed" {
				state.auth = AuthState::Failed;
				state.status = "Synthetic fixture failure · Discord was not contacted";
				state.failure_detail =
					Some("guilds[3].channels[12].permission_overwrites[0].allow: invalid type: null, expected a string".into());
			}
		}
		#[cfg(feature = "demo")]
		if demo
			&& std::env::args().any(|arg| {
				arg.starts_with("--demo-onboarding")
					|| [
						"--demo-server-guide",
						"--demo-channels-roles",
						"--demo-browse-channels",
					]
					.contains(&arg.as_str())
			}) {
			onboarding_demo::open(&mut state, &mut messaging);
		}
		#[cfg(feature = "demo")]
		if demo
			&& std::env::args().any(|arg| arg == "--demo-server-invite")
			&& let Some(guild) = state
				.selected
				.and_then(|id| state.channels.iter().find(|c| c.id == id))
				.and_then(|c| c.guild)
		{
			messaging.preview_server_invite(&mut state, guild);
		}
		#[cfg(feature = "demo")]
		if demo && std::env::args().any(|arg| arg == "--demo-server-settings") {
			server_settings_demo::open(&mut state, &mut messaging);
		}
		#[cfg(feature = "demo")]
		if demo
			&& std::env::args().any(|arg| arg == "--demo-server-notifications")
			&& let Some(guild) = state.guilds.first().map(|g| g.id)
		{
			// The new editor fixture includes a known server default: mentions only.
			state.guilds[0].default_message_notifications = Some(1);
			messaging.preview_server_notifications(&mut state, guild);
		}
		#[cfg(feature = "demo")]
		if demo
			&& std::env::args().any(|arg| arg == "--demo-server-privacy")
			&& let Some(guild) = state.guilds.first().map(|g| g.id)
		{
			// DMs off shows the dependent message request switch dimmed.
			state.request_messaging_permissions();
			state.update_messaging_permissions(
				model::messaging_permissions::Change::AllowGuildDms(guild, false),
			);
			messaging.preview_server_privacy(&mut state, guild);
		}
		#[cfg(feature = "demo")]
		if demo_loading {
			// Withhold artwork before the first frame paints it; the per-frame hold keeps it so.
			if !demo_loading_partial {
				messaging.hold_demo_images();
			}
			// Data the fixture pre-seeds is requested again instead; `demo_fetch` never answers.
			if demo_loading_partial {
				// The latest page and the first People rows stay; scrolling asks for more.
				if let Some(Command::Members {
					guild: guild @ Some(_),
					channel: Some(channel),
					request,
					..
				}) = state.request_members()
				{
					let mut list = demo_members(&state, guild, channel, request);
					list.lazy = true;
					list.total = 60;
					state.members = Some(list);
				}
			} else if state.selected.is_some() {
				state.timeline.clear();
				let _ = state.history(None);
				state.members = None;
			}
			if let Some(channel) = state.selected {
				let _ = state.request_application_commands(channel, true);
			}
			state.stickers.packs.clear();
			state.stickers.loaded = false;
			state.stickers.loading = true;
			// Offline messaging permissions settle in client-core without a command.
			state.messaging_permissions.pending = true;
		}
		let mut hotkeys = platform::hotkeys::Hotkeys::new({
			let ctx = cc.egui_ctx.clone();
			move || ctx.request_repaint()
		});
		if !demo {
			hotkeys.sync(&messaging.keybinds, messaging.voice_push_to_talk, &runtime);
		}
		let system_theme = platform::system_theme::SystemTheme::watch(&runtime, {
			let ctx = cc.egui_ctx.clone();
			move || ctx.request_repaint()
		});
		let reduced_motion = platform::reduced_motion::ReducedMotion::watch(&runtime, {
			let ctx = cc.egui_ctx.clone();
			move || ctx.request_repaint()
		});
		let window = cc
			.winit_window()
			.ok_or("Native window unavailable")?
			.clone();
		// The window starts undecorated for either "hide decorations" or the custom title bar;
		// the saved preferences, not the live window, say which of the two it was.
		// The custom bar wins if a hand-edited file enables both.
		let undecorated = cfg!(target_os = "linux") && !window.is_decorated();
		messaging.custom_title_bar = undecorated && app_settings.current.custom_title_bar;
		messaging.hide_window_decorations = undecorated
			&& app_settings.current.hide_window_decorations
			&& !messaging.custom_title_bar;
		let custom_title_bar = messaging.custom_title_bar;
		ui::design::set_minimize_available(!platform::compositor::ignores_minimize());
		app_settings.current.hide_window_decorations = messaging.hide_window_decorations;
		app_settings.current.custom_title_bar = messaging.custom_title_bar;
		#[cfg(target_os = "windows")]
		{
			use winit::platform::windows::{CornerPreference, WindowExtWindows as _};
			window.set_corner_preference(if platform::window_effects::visual_styles() {
				CornerPreference::Round
			} else {
				CornerPreference::DoNotRound
			});
			let native_title_bar = messaging.uses_native_title_bar();
			if window.is_decorated() != native_title_bar {
				window.set_decorations(native_title_bar);
			}
			align_undecorated_surface(&window);
		}
		// The GPU surface and X11 visual are selected at startup. Opaque launches
		// keep the same native/compositor path as builds without window effects.
		// KWin hiding and the session monitor run their D-Bus workers on the application runtime.
		let tray_window = {
			let _runtime = runtime.enter();
			let mut tray_window = tray_window::State::default();
			tray_window.watch_session(&cc.egui_ctx);
			tray_window
		};
		#[cfg(target_os = "macos")]
		let app_menu = {
			let wake = cc.egui_ctx.clone();
			platform::app_menu::AppMenu::new(
				window.clone(),
				move || wake.request_repaint(),
				ui::i18n::translate,
			)
			.ok()
			.map(|menu| (menu, ui::i18n::Language::System))
		};
		Ok(Self {
			proxy_auth: proxy_auth::Authentication::default(),
			network: network::Network::default(),
			legacy_proxy_pending,
			extensions: extension_bridge::Bridge::default(),
			start_screen: ui::StartScreenView::default(),
			extension_close_pending: false,
			login: None,
			native,
			captcha: captcha::Captcha::default(),
			connection: None,
			state,
			messaging,
			rpc_invite_seen: 0,
			pointer: pointer::Pointer::default(),
			downloads: downloads::Downloads::default(),
			audio: audio::Audio::default(),
			audio_in_timeline: false,
			video: video::Video::default(),
			_demo_textures: demo_textures,
			demo_video_autoplay: if std::env::args().any(|arg| arg == "--demo-video-paused") {
				Some(true)
			} else if std::env::args().any(|arg| arg == "--demo-video-playing") {
				Some(false)
			} else {
				None
			},
			notification_runtime: Default::default(),
			notifications: {
				let wake = cc.egui_ctx.clone();
				platform::notifications::Notifications::new(
					move || wake.request_repaint(),
					tray_window.restorer(),
				)
			},
			uploads: uploads::Uploads::default(),
			interaction_files: Default::default(),
			group_icon: group_icon::GroupIcon::default(),
			create_server_icon: group_icon::GroupIcon::default(),
			profile_avatar: group_icon::GroupIcon::default(),
			profile_crop: group_icon::GroupIcon::default(),
			server_icon: group_icon::GroupIcon::default(),
			role_icon: group_icon::GroupIcon::default(),
			role_icon_scope: None,
			emoji_upload: emoji_upload::EmojiUpload::default(),
			sticker_upload: sticker_upload::StickerUpload::default(),
			server_upload: server_upload::ServerUpload::default(),
			clipboard: None,
			download_close_pending: false,
			window_blur: transparency_available
				.then(|| platform::window_effects::Blur::new(window.clone())),
			window,
			cached_history_request: None,
			maximize_after_show: false,
			monitor_geometry: None,
			monitor_period: None,
			frame_metrics: FrameMetrics::new(frame_sample),
			memory_diagnostics: MemoryDiagnostics::from_env(),
			window_minimum: None,
			geometry_rest: app_settings::GeometryRest::default(),
			plugin_size: app_settings::PluginWindowSize::default(),
			#[cfg(feature = "demo")]
			rendering_demo: (demo && std::env::args().any(|arg| arg == "--demo-rendering"))
				.then(rendering_demo::RenderingDemo::default),
			avatars: None,
			avatar_cleanup: None,
			avatar_start_failed: false,
			avatar_clear_account: None,
			voice: voice::Voice::default(),
			runtime,
			store,
			cache,
			cache_pending,
			cache_clears: Default::default(),
			startup_save_due: None,
			cache_error: false,
			cache_status: "settings-storage-status-loading-appearance",
			appearance: egui::ThemePreference::System,
			appearance_changed: false,
			transparency_available,
			window_transparent: transparency_available || custom_title_bar,
			reading,
			app_settings,
			font_picker: None,
			font_light: false,
			font_light_load: None,
			font_families: None,
			updater: updater::Updater::new(
				demo,
				if demo {
					None
				} else {
					local_store::data_dir()
						.ok()
						.map(|root| root.join("update-cache.json"))
				},
			),
			game_activity,
			game_mentions: Default::default(),
			registered_games: if demo {
				registered_games::Registered::default()
			} else {
				registered_games::Registered::load()
			},
			spelling: if demo {
				spelling::Spelling::default()
			} else {
				spelling::Spelling::start(&cc.egui_ctx)
			},
			translation: if demo {
				translation::Translation::demo()
			} else {
				translation::Translation::start(&cc.egui_ctx)
			},
			#[cfg(feature = "demo")]
			demo_translation_evidence: None,
			tray_setting,
			startup,
			gsync,
			tray: None,
			speech: Default::default(),
			tray_window,
			restart_on_exit: false,
			#[cfg(target_os = "macos")]
			app_menu,
			instance: Default::default(),
			#[cfg(target_os = "windows")]
			alt_codes: Default::default(),
			hotkeys,
			ptt_release: None,
			ptt_chords: (true, Vec::new()),
			system_theme,
			reduced_motion,
			tray_error: None,
			#[cfg(feature = "demo")]
			demo_typing,
			#[cfg(feature = "demo")]
			demo_ptt_held,
			#[cfg(feature = "demo")]
			demo_loading,
			#[cfg(feature = "demo")]
			demo_loading_partial,
			#[cfg(feature = "demo")]
			demo_server_profiles: std::collections::BTreeMap::new(),
			variant_changed: false,
			pending_save: None,
			pending_account_save: None,
			token_refreshed: false,
			log_directory: local_store::data_dir().ok().map(|root| root.join("logs")),
			log_verified: false,
			log_open_refused: false,
			diagnostics_save: None,
			account_presences: std::collections::BTreeMap::new(),
			presence_load_pending,
			deferred_connect: None,
			presence_authoritative: false,
			presence_saved: None,
			confirming_forget: sign_in_forget,
			sign_in_copied: None,
			sign_in_notice: None,
			last_stop: None,
			credential_status: if demo {
				""
			} else if loading_saved {
				"Checking saved login…"
			} else {
				"Could not read the saved login. Sign in again."
			},
			forgetting: false,
			close_after_cleanup: false,
			confirming_logout: false,
			end_intent: SessionEnd::Logout,
			switching: None,
			roster_pending: false,
			roster_failed: false,
			roster_generation: None,
			close_approved: false,
			fixture_only: demo,
			about_open: sign_in_panels,
			token_open: sign_in_panels,
			sign_in_height: 0.0,
			#[cfg(feature = "demo")]
			synthetic_id,
			token_input: Zeroizing::new(String::new()),
		})
	}
}

impl Desktop {
	fn queue_cache(&mut self, operation: cache::Operation) -> bool {
		if let Some(user) = &self.state.user {
			if matches!(operation, cache::Operation::ClearHistory) {
				self.request_history_clear(user.id);
				return true;
			}
			self.queue_cache_for(user.id, operation)
		} else {
			false
		}
	}
	fn queue_cache_for(&mut self, account: model::Id, operation: cache::Operation) -> bool {
		if self.state.demo || self.fixture_only {
			return false;
		}
		if let Some(cache) = &self.cache {
			if matches!(
				operation,
				cache::Operation::LoadChannel { .. }
					| cache::Operation::SaveChannel { .. }
					| cache::Operation::SaveChanges { .. }
			) && !cache.history.allows(cache.history.epoch())
			{
				return false;
			}
			if cache.queue(self.state.generation, account, operation) {
				self.cache_pending += 1;
				if !self.cache_error {
					self.cache_status = "settings-storage-status-saving";
				}
				return true;
			} else {
				self.cache_error = true;
				self.cache_status = "Local storage queue full; some changes are not saved";
			}
		}
		false
	}
	/// Applies the owner's diagnostic log choice and opens the log folder when the page asks for
	/// it. The first frame also reports a start-up install that could not write, so the page
	/// explains instead of promising a file. Nothing here touches an account or a service.
	fn sync_diagnostics_log(&mut self, ctx: &egui::Context) {
		if self.fixture_only || self.state.demo {
			self.messaging.open_log_folder_requested = false;
			return;
		}
		let level = self.messaging.diagnostics_log;
		if diagnostics::level() != level || !self.log_verified {
			self.log_verified = true;
			self.apply_diagnostics_log(level);
		}
		if diagnostics::install_status() == diagnostics::InstallStatus::Pending {
			ctx.request_repaint_after(Duration::from_millis(50));
			return;
		}
		self.messaging.diagnostics_log_failed =
			diagnostics::install_status() == diagnostics::InstallStatus::Failed;
		self.messaging.diagnostics_log_path =
			diagnostics::path().map(|path| path.display().to_string());
		if self.messaging.open_log_folder_requested {
			self.messaging.open_log_folder_requested = false;
			self.messaging.diagnostics_log_open_failed = false;
			// A folder repaired outside the app starts working here instead of after a restart.
			if self.messaging.diagnostics_log_failed {
				self.apply_diagnostics_log(self.messaging.diagnostics_log);
				ctx.request_repaint_after(Duration::from_millis(50));
				return;
			}
			let folder = diagnostics::path()
				.and_then(|path| path.parent().map(std::path::Path::to_path_buf))
				.or_else(|| self.log_directory.clone());
			if let Some(folder) = folder {
				// A button that appears to do nothing is worse than a logged reason. Once the
				// system has refused the shell for this process, asking again only repeats the
				// refusal, so the path goes to the clipboard instead.
				if self.log_open_refused {
					ctx.copy_text(folder.display().to_string());
					self.messaging.diagnostics_log_open_failed = true;
				} else if let Err(code) = platform::open_folder(&folder) {
					self.log_open_refused = true;
					self.messaging.diagnostics_log_open_failed = true;
					// The system refused the shell; the path still has to reach the owner.
					ctx.copy_text(folder.display().to_string());
					diagnostics::record_fields(
						diagnostics::Category::App,
						diagnostics::Level::Warn,
						"log folder not opened",
						&[("code", code.into())],
					);
					// Whether process creation works at all separates a shell policy from a
					// security product that blocks this binary from starting anything.
					match platform::spawn_probe() {
						Ok(()) => diagnostics::record(
							diagnostics::Category::App,
							diagnostics::Level::Warn,
							"process creation works",
						),
						Err(probe) => diagnostics::record_fields(
							diagnostics::Category::App,
							diagnostics::Level::Warn,
							"process creation refused",
							&[("code", probe.into())],
						),
					}
				}
			}
		}
	}
	/// Applies a log level, names the file in the page and reports a folder that cannot be written
	/// instead of promising one. A machine with no resolvable data folder still gets a log: the
	/// crate falls back to its own folder in the temporary directory and the page names it.
	fn apply_diagnostics_log(&mut self, level: diagnostics::Level) {
		let directory = self
			.log_directory
			.clone()
			.unwrap_or_else(diagnostics::fallback_directory);
		diagnostics::install(level, directory);
		self.messaging.diagnostics_log_failed = false;
		self.messaging.diagnostics_log_path =
			diagnostics::path().map(|path| path.display().to_string());
	}
	/// One text file for a bug report: environment, subsystem statuses and the recent log. Every
	/// value is a flag, a number, or a status string the interface already shows; account, channel,
	/// message, path and credential values stay out of it.
	fn diagnostics_report(&self, ctx: &egui::Context) -> String {
		use std::fmt::Write;
		let mut report = String::with_capacity(24 * 1024);
		report.push_str("# Serein diagnostics\n\n");
		report.push_str(&self.messaging.diagnostic_info(ctx));
		report.push('\n');
		let log_file = diagnostics::path()
			.map(|path| path.display().to_string())
			.unwrap_or_else(|| "none".into());
		let _ = writeln!(report, "\n- **Log level:** {:?}", diagnostics::level());
		let _ = writeln!(report, "- **Log file:** {log_file}");
		let cache_status = if self.cache_status.starts_with("settings-storage-status-") {
			ui::i18n::Language::English.text(self.cache_status)
		} else {
			self.cache_status.to_owned()
		};
		let _ = writeln!(report, "- **Local cache:** {cache_status}");
		let _ = writeln!(report, "- **Saved login:** {}", self.credential_status);
		let _ = writeln!(
			report,
			"- **Session:** authenticated={} gateway={} connection={}",
			self.state.auth == AuthState::Authenticated,
			self.state.gateway_connected,
			self.connection.is_some()
		);
		let now = std::time::Instant::now();
		let or_none = |text: &str| if text.is_empty() { "none" } else { text }.to_owned();
		let _ = writeln!(report, "- **Status:** {}", or_none(self.state.status));
		let _ = writeln!(
			report,
			"- **Failure detail:** {}",
			or_none(self.state.failure_detail.as_deref().unwrap_or_default())
		);
		let stop = self.last_stop.as_ref();
		let _ = writeln!(
			report,
			"- **Last stop:** {}",
			stop.map_or_else(
				|| "none".to_owned(),
				|stop| format!(
					"{} · {} · ready={} · {} s ago",
					stop.reason,
					or_none(stop.detail.as_deref().unwrap_or_default()),
					stop.ready,
					now.duration_since(stop.at).as_secs()
				)
			)
		);
		// A live connection's latest Gateway report, else the one its stop kept.
		let gateway = self
			.connection
			.as_ref()
			.and_then(|connection| *connection.gateway_report.lock().ok()?)
			.or_else(|| stop?.gateway);
		let _ = writeln!(
			report,
			"- **Gateway:** {}",
			gateway.map_or_else(
				|| "no close, recovery or stop recorded".to_owned(),
				|gateway| describe_gateway_report(&gateway, now)
			)
		);
		let call = match self.state.voice.active.as_ref() {
			Some(call) if call.phase == client_core::voice::Phase::Failed => "failed",
			Some(_) => "active",
			None => "none",
		};
		let _ = writeln!(report, "- **Call:** {call}");
		let _ = writeln!(
			report,
			"- **Voice devices:** {}",
			self.messaging.voice_device_status
		);
		let _ = writeln!(
			report,
			"- **Notifications:** {}",
			self.messaging.notification_status
		);
		report.push('\n');
		report.push_str(&self.messaging.memory_report(ctx));
		report.push_str("\n## Recent log\n\n```\n");
		report.push_str(&diagnostics::recent(400));
		report.push_str("\n```\n");
		report
	}
	/// Writes that report after the owner picks a destination, and names the file in the page.
	fn sync_diagnostics_save(&mut self, ctx: &egui::Context) {
		if std::mem::take(&mut self.messaging.diagnostics_save_requested)
			&& self.diagnostics_save.is_none()
		{
			let report = self.diagnostics_report(ctx);
			let (send, receive) = std::sync::mpsc::sync_channel(1);
			let parent = self.window.clone();
			let wake = ctx.clone();
			self.runtime.spawn(async move {
				let destination =
					platform::save::text_destination(parent, "serein-diagnostics.txt").await;
				let outcome = match destination {
					Some(path) => {
						let written = path.clone();
						match tokio::task::spawn_blocking(move || std::fs::write(&written, report))
							.await
						{
							Ok(Ok(())) => Some(Ok(path)),
							_ => Some(Err(())),
						}
					}
					// The owner closed the dialog: nothing to report and nothing to hide.
					None => None,
				};
				let _ = send.send(outcome);
				wake.request_repaint();
			});
			self.diagnostics_save = Some(receive);
		}
		if let Some(receiver) = &self.diagnostics_save
			&& let Ok(outcome) = receiver.try_recv()
		{
			match outcome {
				Some(Ok(path)) => {
					self.messaging.diagnostics_saved_path = Some(path.display().to_string());
					diagnostics::record(
						diagnostics::Category::App,
						diagnostics::Level::Info,
						"diagnostics saved",
					);
				}
				Some(Err(())) => diagnostics::record(
					diagnostics::Category::App,
					diagnostics::Level::Warn,
					"diagnostics not saved",
				),
				None => {}
			}
			self.diagnostics_save = None;
		}
	}
	fn save_app_preferences(&mut self) {
		if self.fixture_only || self.state.demo {
			return;
		}
		self.app_settings.observe(&self.messaging);
		self.cache_pending += usize::from(
			self.app_settings
				.save(self.cache.as_ref(), self.state.generation),
		);
		let saved = &self.app_settings.state;
		if self.legacy_proxy_pending
			&& !saved.dirty
			&& !saved.saving
			&& !saved.failed
			&& self.app_settings.current.network_bypass == self.messaging.network_bypass
		{
			self.legacy_proxy_pending = false;
			network::remove_legacy_plugin();
		}
	}
	fn accept_font(&mut self, ctx: &egui::Context, result: &font_import::Selected) {
		self.messaging.custom_font.busy = false;
		match result {
			Ok(font) => {
				ui::fonts::apply_custom(ctx, font.as_ref());
				self.font_light = false;
				self.messaging.custom_font.name = font.as_ref().map(|font| font.name.clone());
				self.messaging.custom_font.status = "";
			}
			Err(error) => self.messaging.custom_font.status = error,
		}
	}
	fn save_font(&mut self, ctx: &egui::Context, font: Option<ui::fonts::CustomFont>) {
		if self.fixture_only || self.state.demo {
			self.accept_font(ctx, &Ok(font));
			self.messaging.custom_font.status = "Preview only; this font is not saved.";
		} else {
			self.messaging.custom_font.busy =
				self.queue_cache_for(model::Id(0), cache::Operation::SaveCustomFont(font));
			self.messaging.custom_font.status = if self.messaging.custom_font.busy {
				"Saving font…"
			} else {
				"Could not save the font. Try again."
			};
		}
	}
	/// Loads the custom font's light face once each time the `light_text` tweak turns on. The saved
	/// font stays the regular face, and a family that cannot be loaded keeps the face it shows.
	fn sync_light_font(&mut self, ctx: &egui::Context) {
		if !self
			.messaging
			.interface_tweak_on(::extensions::InterfaceTweak::LightText)
		{
			self.font_light = false;
			self.font_light_load = None;
			return;
		}
		if let Some(load) = &self.font_light_load {
			match load.try_recv() {
				Ok(result) => {
					self.font_light_load = None;
					if let Ok(Some(font)) = result
						&& self.messaging.custom_font.name.as_ref() == Some(&font.name)
					{
						ui::fonts::apply_light_face(ctx, &font);
					}
				}
				Err(std::sync::mpsc::TryRecvError::Empty) => return,
				Err(std::sync::mpsc::TryRecvError::Disconnected) => self.font_light_load = None,
			}
		}
		if !self.font_light
			&& let Some(name) = self.messaging.custom_font.name.clone()
		{
			self.font_light = true;
			self.font_light_load = Some(font_import::load(&self.runtime, ctx, name, true));
		}
	}
	fn sync_fonts(&mut self, ctx: &egui::Context) {
		self.sync_light_font(ctx);
		if let Some(picker) = &self.font_picker {
			let result = match picker.try_recv() {
				Ok(result) => Some(result),
				Err(std::sync::mpsc::TryRecvError::Empty) => None,
				Err(std::sync::mpsc::TryRecvError::Disconnected) => {
					Some(Err("Font import interrupted. Try again."))
				}
			};
			if let Some(result) = result {
				self.font_picker = None;
				self.messaging.custom_font.busy = false;
				self.messaging.custom_font.status = "";
				match result {
					Ok(Some(font)) => self.save_font(ctx, Some(font)),
					Ok(None) => {}
					Err(error) => self.messaging.custom_font.status = error,
				}
			}
		}
		if let Some(families) = &self.font_families
			&& let Ok(families) = families.try_recv()
		{
			self.font_families = None;
			self.messaging.custom_font.families = Some(families);
		}
		// Listing is independent of a pending save, so it is never dropped while busy.
		if matches!(
			self.messaging.custom_font.request,
			Some(ui::fonts::Action::List)
		) {
			self.messaging.custom_font.request = None;
			if self.font_families.is_none() && self.messaging.custom_font.families.is_none() {
				self.font_families = Some(font_import::installed(&self.runtime, ctx));
			}
		}
		if let Some(action) = self.messaging.custom_font.request.take()
			&& !self.messaging.custom_font.busy
		{
			match action {
				ui::fonts::Action::List => {}
				ui::fonts::Action::Select(family) => {
					self.font_picker = Some(font_import::load(&self.runtime, ctx, family, false));
					self.messaging.custom_font.busy = true;
					self.messaging.custom_font.status = "Loading font…";
				}
				ui::fonts::Action::Reset => self.save_font(ctx, None),
			}
		}
	}
	fn save_reading_preferences(&mut self, ctx: &egui::Context) {
		if self.fixture_only {
			return;
		}
		let now = std::time::Instant::now();
		// Finish changes made before entering preview; never persist preview controls.
		if !self.state.demo {
			self.reading
				.observe(self.messaging.reading_preferences, now);
			if std::mem::take(&mut self.messaging.reading_save_requested) {
				self.reading.request_save(now);
			}
		}
		if self.reading.ready(now) {
			let accepted = self.cache.as_ref().is_some_and(|cache| {
				cache.queue(
					self.state.generation,
					model::Id(0),
					cache::Operation::SaveReadingPreferences(self.reading.current),
				)
			});
			self.reading.queued(accepted);
			self.cache_pending += usize::from(accepted);
		}
		if let Some(delay) = self.reading.remaining(now) {
			ctx.request_repaint_after(delay);
		}
		self.messaging.reading_status = self.reading.status();
	}
	fn request_app_restart(&mut self, ctx: &egui::Context) {
		if !self.fixture_only && !self.state.demo {
			self.restart_on_exit = true;
			self.tray_window.quit(ctx);
		}
	}
	/// Applies mute (bit 1) and deafen (bit 2) toggles from a hotkey or the tray.
	fn toggle_voice(&mut self, toggles: u8) {
		if toggles == 0 || self.fixture_only {
			return;
		}
		// Toggle from the newest choice; a mute and deafen in one frame apply in order.
		let mut latest = None;
		if toggles & 1 != 0 {
			latest = Some(self.messaging.toggle_voice(false));
		}
		if toggles & 2 != 0 {
			latest = Some(self.messaging.toggle_voice(true));
		}
		let (muted, deafened) =
			latest.unwrap_or((self.messaging.voice_muted, self.messaging.voice_deafened));
		if self.state.auth == AuthState::Authenticated
			&& let Some(command) = self.state.set_call_mute(muted, deafened)
			&& !self.state.demo
		{
			self.command(command);
		}
	}
	fn sync_tray(&mut self, ctx: &egui::Context) {
		use platform::tray::Text;
		let language = self.messaging.language;
		let translate = |text: Text<'_>| {
			language.text(match text {
				Text::Show => "tray-show",
				#[cfg(target_os = "linux")]
				Text::Minimize => "tray-minimize",
				Text::Mute => "tray-mute",
				Text::Deafen => "tray-deafen",
				Text::Disconnect => "voice-call-controls-disconnect",
				Text::Restart => "tray-restart",
				Text::Quit => "app-menu-quit",
				Text::Unread(count) => {
					return language.text_with_count("tray-unread", Some(count as usize), &[]);
				}
				Text::InVoice(channel) => {
					return language.text_with_args("tray-in-voice", &[("channel", channel)]);
				}
			})
		};
		let previous_status = self.messaging.tray_status;
		self.tray_setting.observe(self.messaging.minimize_to_tray);
		if self.tray_setting.dirty && !self.tray_setting.saving {
			self.tray_error = None;
			let accepted = !self.fixture_only
				&& !self.state.demo
				&& self.cache.as_ref().is_some_and(|cache| {
					cache.queue(
						self.state.generation,
						model::Id(0),
						cache::Operation::SaveMinimizeToTray(self.tray_setting.enabled),
					)
				});
			self.tray_setting.dirty = false;
			self.tray_setting.saving = accepted;
			self.tray_setting.failed = !accepted && !self.fixture_only && !self.state.demo;
			self.cache_pending += usize::from(accepted);
		}
		// The Dock can reopen a closed window even without a menu bar item.
		let hide_menu_bar_item = cfg!(target_os = "macos") && !self.tray_setting.enabled;
		if hide_menu_bar_item || self.tray_error.is_some() {
			self.tray = None;
		} else if self.tray.is_none() {
			let wake = ctx.clone();
			let initial_menu = platform::tray::Menu {
				language: language.preference(),
				..Default::default()
			};
			#[cfg(target_os = "linux")]
			let tray = {
				let _runtime = self.runtime.enter();
				platform::tray::Tray::new(
					move || wake.request_repaint(),
					self.tray_window.restorer(),
					&initial_menu,
					translate,
				)
			};
			#[cfg(not(target_os = "linux"))]
			let tray = platform::tray::Tray::new(
				self.window.clone(),
				move || wake.request_repaint(),
				&initial_menu,
				translate,
			);
			match tray {
				Ok(tray) => self.tray = Some(tray),
				Err(error) => self.tray_error = Some(error),
			}
		}
		if let Some(tray) = &self.tray {
			let deafened = self.messaging.voice_deafened
				|| self
					.state
					.voice
					.active
					.as_ref()
					.is_some_and(|c| c.deafened || c.server_deafened);
			let muted = self.messaging.voice_muted
				|| self
					.state
					.voice
					.active
					.as_ref()
					.is_some_and(|c| c.muted || c.server_muted || c.stage_listen_only());
			let speaking = self
				.state
				.user
				.as_ref()
				.is_some_and(|own| self.messaging.voice_speaking.contains(&own.id));
			let voice_state = if deafened {
				platform::tray::VoiceState::Deafened
			} else if muted {
				platform::tray::VoiceState::Muted
			} else if speaking {
				platform::tray::VoiceState::Speaking
			} else {
				platform::tray::VoiceState::Unmuted
			};
			tray.set_voice_state(voice_state);
			tray.set_light_background(self.system_theme.dark() == Some(false));
			let menu = platform::tray::Menu {
				language: language.preference(),
				account: self
					.state
					.user
					.as_ref()
					.filter(|_| self.state.demo || self.state.auth == AuthState::Authenticated)
					.map(|user| user.name.as_str()),
				call: self
					.state
					.voice
					.active
					.as_ref()
					.filter(|call| call.phase != client_core::voice::Phase::Failed)
					.and_then(|call| self.state.channel(call.channel))
					.map(|channel| channel.name.as_str()),
				pings: self.notification_runtime.pings(),
				muted,
				deafened,
			};
			tray.set_menu(&menu, translate);
		}
		if self.tray_window.hidden && !self.background_available() {
			self.tray_window.restore(ctx);
		}
		#[cfg(target_os = "linux")]
		let waiting_for_host = self
			.tray
			.as_ref()
			.is_some_and(platform::tray::Tray::is_waiting_for_host);
		#[cfg(not(target_os = "linux"))]
		let waiting_for_host = false;
		self.messaging.tray_status = self
			.tray_error
			.or(waiting_for_host.then_some("general-tray-host-lost"))
			.unwrap_or_else(|| self.tray_setting.status());
		if previous_status != self.messaging.tray_status {
			ctx.request_repaint();
		}
	}
	/// Native menu bar commands. Editing commands arrive as the events their shortcuts send.
	#[cfg(target_os = "macos")]
	fn app_menu(&mut self, ctx: &egui::Context) {
		use platform::app_menu::Command;
		let Some((menu, language)) = &mut self.app_menu else {
			return;
		};
		if *language != self.messaging.language {
			*language = self.messaging.language;
			let language = *language;
			menu.translate(|key| language.text(key));
		}
		let key = |key, modifiers, pressed| egui::Event::Key {
			key,
			physical_key: Some(key),
			pressed,
			repeat: false,
			modifiers: egui::Modifiers::MAC_CMD | egui::Modifiers::COMMAND | modifiers,
		};
		while let Some(command) = menu.take_command() {
			let event = match command {
				Command::Settings | Command::Updates => {
					self.tray_window.show(ctx);
					if self.state.user.is_some() {
						if command == Command::Settings {
							self.messaging.open_settings();
						} else {
							self.messaging.open_update_settings();
						}
					}
					None
				}
				Command::Quit => {
					self.tray_window.quit(ctx);
					None
				}
				// Never quits, tray or not; that is Quit's job.
				Command::CloseWindow => {
					self.tray_window.hide(ctx);
					None
				}
				Command::Undo => Some(key(egui::Key::Z, egui::Modifiers::NONE, true)),
				Command::Redo => Some(key(egui::Key::Z, egui::Modifiers::SHIFT, true)),
				Command::SelectAll => Some(key(egui::Key::A, egui::Modifiers::NONE, true)),
				Command::Cut => Some(egui::Event::Cut),
				Command::Copy => Some(egui::Event::Copy),
				Command::Paste => {
					// The same path as Ctrl+V: egui-winit reads the clipboard when it
					// serves the request and delivers `Event::Paste`/`PasteImage` to the
					// next frame. Reading arboard here, like earlier versions, could use
					// a stale XWayland-bridge view of the selection, and a synthetic key
					// release would race that delivered event by one frame.
					ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
					None
				}
				Command::ZoomIn => {
					egui::gui_zoom::zoom_in(ctx);
					None
				}
				Command::ZoomOut => {
					egui::gui_zoom::zoom_out(ctx);
					None
				}
				Command::ActualSize => {
					ctx.set_zoom_factor(1.0);
					None
				}
				Command::Website => {
					ctx.open_url(egui::OpenUrl::new_tab(
						"https://github.com/ViceVerse-cz/Serein",
					));
					None
				}
				Command::ReportIssue => {
					ctx.open_url(egui::OpenUrl::new_tab(
						"https://github.com/ViceVerse-cz/Serein/issues/new/choose",
					));
					None
				}
			};
			if let Some(event) = event {
				ctx.input_mut(|input| input.events.push(event));
			}
		}
	}
	/// Whether closing may keep Serein running without a window. macOS apps stay in the Dock
	/// until quit, and the Dock icon reopens the window.
	fn background_available(&self) -> bool {
		cfg!(target_os = "macos") || self.tray_available()
	}
	fn tray_available(&self) -> bool {
		if !self.tray_setting.enabled || self.tray_error.is_some() {
			return false;
		}
		#[cfg(target_os = "linux")]
		{
			self.tray
				.as_ref()
				.is_some_and(platform::tray::Tray::is_available)
		}
		#[cfg(not(target_os = "linux"))]
		{
			self.tray.is_some()
		}
	}
	fn presence_snapshot(&self) -> model::OwnPresence {
		model::OwnPresence {
			expires_at_ms: self.messaging.own_presence_expires,
			..self.messaging.own_presence.clone()
		}
	}
	/// The status another device set since the last call, if any. Taking it marks it seen.
	fn take_remote_presence(&mut self) -> Option<model::OwnPresence> {
		let connection = self.connection.as_mut()?;
		if !connection.account_presence.has_changed().unwrap_or(false) {
			return None;
		}
		connection.account_presence.borrow_and_update().clone()
	}
	/// egui resolves System through `fallback_theme` when winit reports no system theme, as on
	/// Wayland and X11. A reported system theme still takes precedence on Windows and macOS.
	fn sync_system_theme(&self, ctx: &egui::Context) {
		let Some(dark) = self.system_theme.dark() else {
			return;
		};
		let theme = if dark {
			egui::Theme::Dark
		} else {
			egui::Theme::Light
		};
		if ctx.options(|options| options.fallback_theme) != theme {
			ctx.options_mut(|options| options.fallback_theme = theme);
		}
	}
	/// Applies the saved motion choice, or the system's while the choice is to follow it.
	fn sync_reduced_motion(&self, ctx: &egui::Context) {
		let reduced = match self.messaging.reduce_motion {
			model::ReduceMotion::System => self.reduced_motion.on(),
			model::ReduceMotion::On => true,
			model::ReduceMotion::Off => false,
		};
		ui::design::set_reduced_motion(ctx, reduced);
	}
	fn persist_account_presence(&mut self) {
		if !self.presence_authoritative || self.state.demo || self.fixture_only {
			return;
		}
		let Some(account) = self.state.user.as_ref().map(|user| user.id) else {
			return;
		};
		let snapshot = self.presence_snapshot();
		if !snapshot.valid() || self.presence_saved.as_ref() == Some(&(account, snapshot.clone())) {
			return;
		}
		if self.queue_cache(cache::Operation::SaveAccountPresence(snapshot.clone())) {
			self.account_presences.insert(account, snapshot.clone());
			self.presence_saved = Some((account, snapshot));
		}
	}
	fn flush_deferred_connect(&mut self, ctx: &egui::Context) {
		if self.presence_load_pending {
			return;
		}
		if let Some((secret, save)) = self.deferred_connect.take() {
			self.connect(secret, save, ctx);
		}
	}
	fn sync_own_presence(&mut self, ctx: &egui::Context) {
		let now = std::time::SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)
			.unwrap_or_default()
			.as_millis()
			.min(u128::from(u64::MAX)) as u64;
		let remote = self.take_remote_presence();
		let (changed, adopted) = reconcile_own_presence(ctx, &mut self.messaging, remote, now);
		if changed || adopted {
			self.presence_authoritative = true;
		}
		let published = self.presence_snapshot();
		let previous_status = self.messaging.own_presence_status;
		self.messaging.own_presence_status = if !published.valid() {
			"Status must be at most 128 characters without line breaks or surrounding spaces."
		} else if self.state.demo || self.fixture_only {
			"Offline preview: not shared or saved."
		} else if let Some(connection) = &self.connection {
			let save_error = *connection.presence_error.borrow();
			let rejected = connection.own_presence.is_closed()
				|| (changed && connection.own_presence.send(published.clone()).is_err());
			if changed && !rejected {
				connection.presence_edits.send_replace(Some(published));
			}
			if rejected {
				"Could not update status: connection unavailable."
			} else if !self.state.gateway_connected {
				"Waiting for connection."
			} else {
				save_error.unwrap_or("")
			}
		} else {
			"Not connected; status is not shared."
		};
		self.persist_account_presence();
		if changed || previous_status != self.messaging.own_presence_status {
			ctx.request_repaint();
		}
	}
	/// Refreshes the local game activity and sharing state, queuing a cache save when the preference
	/// changes. Demo mode substitutes a fixed preview activity; repaints only when visible state changes.
	fn sync_game_activity(&mut self, ctx: &egui::Context) {
		let previous_sharing = (
			self.messaging.discord_activity_sharing,
			self.messaging.discord_activity_sharing_busy,
			self.messaging.discord_activity_sharing_retry,
		);
		let previous = (
			self.messaging.own_game.clone(),
			self.messaging.game_activity_status,
		);
		#[cfg(feature = "demo")]
		if self.state.demo {
			let activity = self
				.messaging
				.share_game_activity
				.then(game_activity::demo_activity);
			self.messaging.own_game = activity.as_ref().map(model::RichActivity::summary);
			self.messaging.running_game = self
				.messaging
				.share_game_activity
				.then(|| {
					let renamed = self
						.messaging
						.registered_games
						.iter()
						.find(|game| game.executable == "osu!.exe");
					model::registered_games::RunningGame {
						executable: "osu!.exe".into(),
						name: renamed.map_or_else(|| "osu!".into(), |game| game.name.clone()),
						application: Some(model::Id(367_827_983_903_490_050)),
						renamed: renamed.is_some(),
					}
				})
				.filter(|_| {
					!self
						.messaging
						.registered_games
						.iter()
						.any(|game| game.executable == "osu!.exe" && game.hidden)
				});
			let changed = self.state.set_local_game_activity(activity);
			self.messaging.game_activity_status = "settings-activity-status-offline-preview";
			if changed
				|| previous
					!= (
						self.messaging.own_game.clone(),
						self.messaging.game_activity_status,
					) {
				ctx.request_repaint();
			}
			return;
		}
		if self.fixture_only {
			return;
		}
		self.registered_games.sync(&mut self.messaging, ctx);
		self.messaging.running_game = None;
		self.game_activity
			.observe(self.messaging.share_game_activity);
		if self.game_activity.dirty && !self.game_activity.saving {
			let accepted = self.cache.as_ref().is_some_and(|cache| {
				cache.queue(
					self.state.generation,
					model::Id(0),
					cache::Operation::SaveGameActivity(self.game_activity.enabled),
				)
			});
			self.game_activity.dirty = false;
			self.game_activity.saving = accepted;
			self.game_activity.failed = !accepted;
			self.cache_pending += usize::from(accepted);
		}
		self.messaging.own_game = None;
		self.messaging.discord_activity_sharing = None;
		self.messaging.discord_activity_sharing_busy = false;
		self.messaging.discord_activity_sharing_retry = false;
		let sharing_request = self.messaging.discord_activity_sharing_request.take();
		let mut own_activities = Vec::new();
		self.messaging.game_activity_status = self.game_activity.status();
		if let Some(connection) = &self.connection {
			let custom_changed = self.extensions.take_rich_presence_change();
			let custom = self.extensions.rich_presence();
			connection.custom_rich_presence.send_if_modified(|current| {
				if !custom_changed && current.as_ref() == custom {
					return false;
				}
				*current = custom.cloned();
				true
			});
			let registered = self.registered_games.games();
			connection.registered_games.send_if_modified(|current| {
				if current.as_slice() == registered {
					return false;
				}
				*current = registered.to_vec();
				true
			});
			if self.game_activity.enabled && self.state.gateway_connected {
				self.messaging.running_game = connection.running_game.borrow().clone();
			}
			connection.share_activity.send_if_modified(|enabled| {
				if *enabled == self.game_activity.enabled {
					return false;
				}
				*enabled = self.game_activity.enabled;
				true
			});
			// A local client may ask for an invite once; the dialog then waits for the user.
			if let Some((count, code)) = connection.rpc_invite.borrow().clone()
				&& self.rpc_invite_seen < count
			{
				self.rpc_invite_seen = count;
				self.messaging
					.open_rpc_invite(self.state.generation, code.clone());
			}
			if self.game_activity.enabled && self.state.gateway_connected {
				match &*connection.game_activity.borrow() {
					Ok(game) => {
						self.messaging.own_game = game.first().map(model::RichActivity::summary);
						own_activities.clone_from(game);
						if !game.is_empty() && !self.game_activity.needs_attention() {
							use discord_gateway::ActivityObservation as Observation;
							self.messaging.game_activity_status = match *connection
								.activity_observation
								.borrow()
							{
								Observation::Unconfirmed => "settings-activity-status-unconfirmed",
								Observation::ServerReceived => "settings-activity-status-received",
								Observation::ServerListed => "settings-activity-status-listed",
								Observation::ServerHidden => {
									self.messaging.discord_activity_sharing_retry = true;
									"settings-activity-status-hidden"
								}
								Observation::ServerMissing => "settings-activity-status-missing",
							};
						}
					}
					Err(error) => self.messaging.game_activity_status = error,
				}
			}
			if self.game_activity.enabled && self.state.gateway_connected {
				match *connection.activity_sharing.borrow() {
					Ok(value) => {
						self.messaging.discord_activity_sharing = value;
						self.messaging.discord_activity_sharing_busy = value.is_none();
						if !self.game_activity.needs_attention() {
							match value {
								Some(false) => {
									self.messaging.game_activity_status =
										"settings-activity-status-sharing-off"
								}
								None => {
									self.messaging.game_activity_status =
										"settings-activity-status-checking"
								}
								Some(true) => {}
							}
						}
					}
					Err(_) => {
						self.messaging.discord_activity_sharing_retry = true;
						if !self.game_activity.needs_attention() {
							self.messaging.game_activity_status =
								"settings-activity-status-check-failed";
						}
					}
				}
				if let Some(enable) = sharing_request {
					if connection.activity_sharing_request.try_send(enable).is_ok() {
						self.messaging.discord_activity_sharing_busy = true;
						self.messaging.game_activity_status = "settings-activity-status-updating";
					} else {
						self.messaging.discord_activity_sharing_retry = true;
						self.messaging.game_activity_status =
							"settings-activity-status-request-failed";
					}
				}
			}
		}
		// Detected games join Added Games so a wrong detection can be hidden later.
		let now_ms = std::time::SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)
			.unwrap_or_default()
			.as_millis()
			.min(u128::from(u64::MAX)) as u64;
		self.registered_games.record(&mut self.messaging, now_ms);
		// Match the gateway: a local listening source takes priority over linked playback.
		if self.state.gateway_connected
			&& !own_activities.iter().any(|row| row.kind == 2)
			&& let Some(connection) = &self.connection
			&& let Some(track) = connection.spotify_activity.borrow().as_ref()
		{
			own_activities.push(track.display());
		}
		let changed = self.state.set_local_activities(own_activities);
		if changed
			|| previous_sharing
				!= (
					self.messaging.discord_activity_sharing,
					self.messaging.discord_activity_sharing_busy,
					self.messaging.discord_activity_sharing_retry,
				)
			|| previous
				!= (
					self.messaging.own_game.clone(),
					self.messaging.game_activity_status,
				) {
			ctx.request_repaint();
		}
	}
	fn request_history_clear(&mut self, account: model::Id) {
		if self.state.demo || self.fixture_only {
			return;
		}
		let Some(cache) = &self.cache else {
			return;
		};
		cache.history.invalidate();
		cache.history.block();
		if !self.cache_clears.request(account) {
			cache.history.fail();
			self.cache_error = true;
			self.cache_status = "Cache cleanup backlog exceeded; history cache disabled until restart; deleted messages may remain on disk";
			return;
		}
		if !self.cache_error {
			self.cache_status = "settings-storage-status-waiting-clear";
		}
		self.retry_history_clears();
	}
	fn retry_history_clears(&mut self) {
		let Some(cache) = &self.cache else {
			return;
		};
		for _ in 0..16 {
			let Some(account) = self.cache_clears.next() else {
				break;
			};
			if !cache.queue(
				self.state.generation,
				account,
				cache::Operation::ClearHistory,
			) {
				break;
			}
			self.cache_clears.queued(account);
			self.cache_pending += 1;
		}
	}
	fn delete_cached_messages(&mut self, event: &Event) {
		if self.state.demo || self.fixture_only {
			return;
		}
		let Some(account) = self.state.user.as_ref().map(|user| user.id) else {
			return;
		};
		let (channel, ids) = match event {
			Event::Delete { channel, id } => (*channel, vec![*id]),
			Event::DeleteBulk { channel, ids } if !ids.is_empty() && ids.len() <= 100 => {
				(*channel, ids.clone())
			}
			Event::DeleteBulk { ids, .. } if ids.len() > 100 => {
				self.request_history_clear(account);
				return;
			}
			_ => return,
		};
		self.delete_cached_ids(channel, ids);
	}
	fn delete_cached_ids(&mut self, channel: model::Id, ids: Vec<model::Id>) {
		if self.state.demo || self.fixture_only || ids.is_empty() {
			return;
		}
		let Some(account) = self.state.user.as_ref().map(|user| user.id) else {
			return;
		};
		let Some(cache) = &self.cache else {
			return;
		};
		if cache.delete_messages(self.state.generation, account, channel, ids) {
			self.cache_pending += 1;
		} else {
			self.request_history_clear(account);
		}
	}
	/// Dispatches one queued command to the demo or live transport.
	fn command(&mut self, command: Command) {
		// The offline preview has no one to tell.
		if matches!(command, Command::Typing { .. }) && (self.state.demo || self.fixture_only) {
			return;
		}
		if !self.state.gateway_connected
			&& self.state.auth == AuthState::Authenticated
			&& matches!(command, Command::Send { .. })
			&& let Some(connection) = &self.connection
		{
			connection.recover_send();
		}
		if matches!(&command, Command::Interaction(client_core::interactions::Request {data:client_core::interactions::Data::Modal{components,..},..}) if interaction_uploads::has_files(components))
		{
			self.interaction_upload(command);
			return;
		}
		if matches!(&command, Command::Interaction(client_core::interactions::Request {data:client_core::interactions::Data::ApplicationCommand{invocation},..}) if invocation.attachment_count().is_some_and(|count| count > 0))
		{
			self.slash_upload(command);
			return;
		}
		if let Command::ServerAdmin {
			guild,
			request,
			action,
		} = &command
			&& !self
				.state
				.server_admin_command_allowed(*guild, *request, action)
		{
			self.state.command_rejected(command);
			return;
		}
		if let Command::Onboarding {
			guild,
			request,
			action,
		} = &command
			&& !(match action {
				client_core::onboarding::Action::Guide(_) => {
					self.state.guide_command_allowed(*guild, *request)
				}
				_ => self.state.onboarding_command_allowed(*guild, *request),
			}) {
			self.state.command_rejected(command);
			return;
		}
		if let Command::ServerSettings {
			guild,
			request,
			edit,
		} = &command
			&& !self
				.state
				.server_settings_command_allowed(*guild, *request, edit)
		{
			self.state.command_rejected(command);
			return;
		}
		if let Command::Send { channel, nonce, .. } = &command
			&& self
				.state
				.pending
				.iter()
				.any(|p| p.nonce == *nonce && !p.attachments.is_empty())
		{
			let (channel, nonce) = (*channel, nonce.clone());
			let available = attachment_send_allowed(&self.state, channel)
				&& !self.fixture_only
				&& self.connection.is_some();
			if available
				&& let Some(source) = self.uploads.take_source(self.state.generation, channel)
			{
				let (progress, receive) =
					tokio::sync::watch::channel(discord_api::upload::Status::Preparing);
				let (cancel, _) = tokio::sync::watch::channel(false);
				if self.uploads.begin_upload(receive, cancel.clone()).is_ok() {
					self.uploads.sends(&nonce);
					let request = uploads::UploadRequest {
						command,
						source,
						progress,
						cancel,
					};
					self.messaging.attachment = None;
					if let Err(error) = self.connection.as_ref().unwrap().uploads.try_send(request)
					{
						let request = error.into_inner();
						request
							.progress
							.send_replace(discord_api::upload::Status::Failed(
								"Upload queue full; reselect the file",
							));
						self.state.command_rejected(request.command);
					}
					return;
				}
			}
			// Nothing left the client: keep the caption, reply and staged files for a retry.
			let failure = "File not sent; check the connection and attachment, then send again";
			if self.state.return_unsent(command, failure) {
				self.messaging.draft_changes.push(channel);
			}
			self.messaging
				.toasts
				.push(ui::design::Level::Error, failure);
			return;
		}
		// A forum post with files takes the same staged-upload path as a message.
		if let Command::CreatePost {
			parent,
			attachments,
			request,
			..
		} = &command
			&& !attachments.is_empty()
		{
			let (parent, request) = (*parent, *request);
			let available = !self.state.demo
				&& self.state.can_attach_post(parent)
				&& !self.fixture_only
				&& self.state.auth == AuthState::Authenticated
				&& self.state.gateway_connected
				&& self.state.selected == Some(parent)
				&& self.connection.is_some();
			if available
				&& let Some(source) = self.uploads.take_source(self.state.generation, parent)
			{
				let (progress, receive) =
					tokio::sync::watch::channel(discord_api::upload::Status::Preparing);
				let (cancel, _) = tokio::sync::watch::channel(false);
				if self.uploads.begin_upload(receive, cancel.clone()).is_ok() {
					let request = uploads::UploadRequest {
						command,
						source,
						progress,
						cancel,
					};
					self.messaging.attachment = None;
					if let Err(error) = self.connection.as_ref().unwrap().uploads.try_send(request)
					{
						let request = error.into_inner();
						request
							.progress
							.send_replace(discord_api::upload::Status::Failed(
								"Upload queue full; reselect the file",
							));
						self.state.command_rejected(request.command);
					}
					return;
				}
			}
			self.state.apply_post(
				parent,
				request,
				Err(Failure::ProtocolAt(
					"Post not created; reconnect and reselect the attachment",
				)),
			);
			return;
		}
		if let Command::History {
			channel,
			before: None,
			after: None,
			..
		} = &command
			&& !self.fixture_only
			&& self.state.selected == Some(*channel)
			&& self.state.can_call(*channel)
			&& self
				.state
				.channels
				.iter()
				.any(|c| c.id == *channel && c.guild.is_none())
		{
			self.command(Command::Voice(client_core::voice::Command::Sync {
				channel: *channel,
			}));
		}
		if let Command::Voice(control) = &command {
			if self.state.demo || self.fixture_only {
				self.state.status = "Voice calls are unavailable in the offline preview";
				return;
			}
			if let client_core::voice::Command::Join {
				channel,
				request,
				ring,
				..
			} = control
			{
				let result = self.voice.begin(&self.state, *ring);
				if let Err(message) = result {
					self.state.apply_voice(client_core::voice::Event::Failed {
						channel: *channel,
						request: *request,
						message,
					});
					return;
				}
			}
			if matches!(
				control,
				client_core::voice::Command::SetCamera { enabled: false, .. }
			) {
				self.voice.stop_camera();
				self.messaging.voice_camera_preview = None;
			}
			if matches!(control, client_core::voice::Command::Leave { .. }) {
				self.voice.hang_up(&self.state);
				self.messaging.camera_test_requested = false;
				self.messaging.camera_test_texture = None;
			}
		}
		if matches!(
			command,
			Command::History {
				before: None,
				after: None,
				..
			}
		) {
			self.load_cached_history();
		}
		#[cfg(feature = "demo")]
		if self.state.demo {
			if self.demo_loading && demo_fetch(&command) {
				return;
			}
			let event = match command {
				// Offline typing has no transport or synthetic state change.
				Command::Typing { .. } => return,
				// Offline previews confirm locally; nothing reaches the service.
				Command::BadgeSettings { request, settings } => Event::BadgeSettings {
					request,
					result: Ok(settings),
				},
				Command::ApplicationCommands {
					channel,
					guild,
					request,
					..
				} => Event::ApplicationCommands {
					channel,
					request,
					result: Ok((slash_demo::catalog(guild), None)),
				},
				Command::Interaction(request) => {
					if matches!(
						&request.data,
						client_core::interactions::Data::ApplicationCommand { .. }
					) {
						slash_demo::respond(&mut self.state, request);
						return;
					}
					if std::env::args().any(|arg| arg == "--demo-components") {
						self.state.apply(Envelope {
							generation: self.state.generation,
							event: components_demo::respond(request),
						});
						return;
					}
					Event::Interaction(client_core::interactions::Event::Submitted {
						nonce: request.nonce,
						result: Err(Failure::ProtocolAt(
							"Offline preview does not contact applications",
						)),
					})
				}
				Command::MemberSearch(request) => {
					let query = request.query.to_lowercase();
					let rows = demo_members(
						&self.state,
						Some(request.guild),
						request.channel,
						request.nonce,
					)
					.slots
					.into_iter()
					.flatten()
					.filter_map(|slot| match slot {
						model::MemberSlot::Person(member) => Some(member),
						_ => None,
					})
					.filter(|member| {
						member.user.name.to_lowercase().contains(&query)
							|| member
								.nick
								.as_ref()
								.is_some_and(|name| name.to_lowercase().contains(&query))
							|| member.user.id.to_string() == query
					})
					.collect();
					Event::MemberSearch {
						request,
						result: Ok(rows),
					}
				}

				// Demo preference changes are applied synchronously by client-core.
				Command::MessagingPermissions { .. } => return,
				Command::ChannelAction {
					guild,
					channel,
					request,
					action,
				} => channel_demo::execute(
					&self.state,
					guild,
					channel,
					request,
					action,
					&mut self.synthetic_id,
				),
				Command::ServerAdmin {
					guild,
					request,
					action,
				} => server_settings_demo::execute_admin(&self.state, guild, request, *action),
				Command::ServerSettings {
					guild,
					request,
					edit,
				} => server_settings_demo::execute(&self.state, guild, request, edit),
				Command::Onboarding {
					guild,
					request,
					action,
				} => onboarding_demo::execute(&self.state, guild, request, action),
				Command::GuildFolders(settings) => Event::GuildFolders(Ok(settings
					.map(|(_, settings)| settings)
					.unwrap_or_default())),
				Command::SendServerInvite {
					guild,
					user,
					code,
					nonce,
					request,
				} => {
					let channel = dm_demo::channel(&self.state, user).unwrap();
					self.synthetic_id += 1;
					let mut message = test_support::message(self.synthetic_id, channel.id);
					message.author = self.state.user.clone().unwrap();
					message.content = format!("https://discord.gg/{code}");
					message.nonce = Some(nonce);
					Event::ServerAction(client_core::server_actions::Event::InviteSent {
						guild,
						user,
						request,
						result: Ok(Box::new((channel, message))),
					})
				}
				Command::ServerAction { action, request } => {
					server_settings_demo::execute_action(&mut self.state, action, request)
				}
				// Synthetic settings writes are confirmed as sent.
				Command::ChannelList { request, write, .. } => {
					Event::ChannelList(client_core::channel_list::Event::Written {
						guild: write.guild,
						request,
						result: Ok(write),
					})
				}
				Command::UserAction {
					action: client_core::user_actions::Action::OpenDm(user),
					request,
					..
				} => Event::UserAction(client_core::user_actions::Event::DmOpened {
					user,
					request,
					result: dm_demo::channel(&self.state, user).map(Box::new),
				}),
				Command::UserAction {
					action: client_core::user_actions::Action::CreateGroup { recipients },
					request,
					..
				} => Event::UserAction(client_core::user_actions::Event::GroupCreated {
					result: dm_demo::group(&self.state, &recipients, request).map(Box::new),
					recipients,
					request,
				}),
				Command::UserAction {
					action: client_core::user_actions::Action::LoadNote(user),
					request,
					..
				} => Event::UserAction(client_core::user_actions::Event::NoteLoaded {
					user,
					request,
					result: Ok(self.state.user_note(user).unwrap_or("").to_owned()),
				}),
				Command::UserAction {
					action, request, ..
				} => Event::UserAction(client_core::user_actions::Event::Written {
					action,
					request,
					result: Ok(()),
				}),
				Command::GroupAction { action, request } => {
					use client_core::group_actions::{Action, Event as GroupEvent};
					use model::Patch;
					let channel = action.channel();
					let patch = match action {
						Action::Leave(_)
						| Action::AddRecipient { .. }
						| Action::RemoveRecipient { .. } => None,
						Action::Edit { name, icon, .. } => Some(model::ChannelPatch {
							user_limit: Patch::Absent,
							bitrate: Patch::Absent,
							topic: Patch::Absent,
							obfuscated: Patch::Absent,
							slowmode: Patch::Absent,
							id: channel,
							name: name.map_or(Patch::Absent, Patch::Value),
							icon: match icon {
								Patch::Absent => self
									.state
									.channel(channel)
									.and_then(|c| c.icon.clone())
									.map_or(Patch::Null, Patch::Value),
								Patch::Null => Patch::Null,
								Patch::Value(_) => {
									Patch::Value("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into())
								}
							},
							last_message: Patch::Absent,
							parent_id: Patch::Absent,
							position: Patch::Absent,
							kind: Patch::Absent,
							message_count: Patch::Absent,
							tags: Patch::Absent,
							owner: Patch::Absent,
						}),
					};
					Event::GroupAction(GroupEvent::Written {
						channel,
						request,
						result: Ok(patch),
					})
				}
				Command::MarkRead {
					channel,
					message,
					request,
					..
				} => Event::ReadState(client_core::read_state::Event::Result {
					channel,
					message,
					request,
					result: Ok(()),
				}),
				Command::MarkGuildRead { guild, request } => {
					Event::ReadState(client_core::read_state::Event::GuildAck {
						guild,
						request,
						result: Ok(()),
					})
				}
				Command::MarkAllRead { request, channels } => {
					Event::ReadState(client_core::read_state::Event::AllAck {
						request,
						acked: channels.len(),
						result: Ok(()),
					})
				}
				Command::Polls(request) => {
					polls_demo::respond(&self.state, request, &mut self.synthetic_id)
				}
				Command::PollVoters(request) => polls_demo::voters(&self.state, request),
				Command::Reactions(command) => {
					use client_core::reactions::{Command as R, Event as E};
					Event::Reactions(match command {
						R::Read {
							channel,
							message,
							request,
						} => E::Read {
							channel,
							message,
							request,
							result: Ok(vec![]),
						},
						R::Set {
							channel,
							message,
							emoji,
							add,
							request,
						} => {
							let mut reactions = self
								.state
								.timeline
								.get(message)
								.and_then(|m| m.reactions.clone())
								.unwrap_or_default();
							if let Some(r) = reactions.iter_mut().find(|r| r.emoji.same(&emoji)) {
								if r.me != add {
									r.count = if add {
										r.count + 1
									} else {
										r.count.saturating_sub(1)
									};
									r.me = add;
								}
							} else if add {
								reactions.push(model::Reaction {
									emoji,
									count: 1,
									me: true,
									me_burst: false,
								});
							}
							reactions.retain(|r| r.count > 0);
							self.state.reactions.reset();
							let _ = self.state.timeline.set_reactions(message, Some(reactions));
							// The fixture has no service readback; it updates synthetic RAM only.
							E::Written {
								channel,
								message,
								request,
								result: Ok(()),
							}
						}
						R::Users {
							channel,
							message,
							emoji,
							request,
							..
						} => {
							let users = self
								.state
								.timeline
								.get(message)
								.map(|message| vec![message.author.clone()])
								.unwrap_or_default();
							E::Users {
								channel,
								message,
								emoji,
								request,
								result: Ok(users),
							}
						}
					})
				}
				// The offline fixture has nothing to preload.
				Command::Voice(_)
				| Command::CancelProfile
				| Command::CancelSearch
				| Command::Prefetch(_) => return,
				Command::Stage(cmd) => {
					use client_core::voice::{Event as VoiceEvent, StageCommand};
					let request = cmd.request();
					match cmd {
						StageCommand::SelfVoiceState {
							guild,
							channel,
							suppress,
							request_to_speak,
							..
						} => {
							let Some(user) = self.state.user.as_ref().map(|u| u.id) else {
								return;
							};
							let call = self.state.voice.active.as_ref();
							let existing = self
								.state
								.voice
								.roster
								.iter()
								.find(|e| {
									e.guild == guild
										&& e.channel == channel
										&& e.participant.user == user
								})
								.map(|e| e.participant);
							let cur_suppressed = suppress.unwrap_or_else(|| {
								call.map_or(existing.is_none_or(|p| p.suppressed), |c| c.suppressed)
							});
							let cur_rts = request_to_speak.unwrap_or_else(|| {
								call.map_or(existing.is_some_and(|p| p.request_to_speak), |c| {
									c.request_to_speak
								})
							});
							let p = existing.unwrap_or(client_core::voice::Participant {
								user,
								muted: false,
								deafened: false,
								server_muted: false,
								server_deafened: false,
								video: false,
								streaming: false,
								suppressed: cur_suppressed,
								request_to_speak: cur_rts,
							});
							let rts = if suppress.is_some() { false } else { cur_rts };
							self.state.apply_voice(VoiceEvent::State {
								guild: Some(guild),
								member: None,
								server_muted: p.server_muted,
								server_deafened: p.server_deafened,
								request: call.map(|c| c.request),
								channel: Some(channel),
								user,
								session: None,
								negotiation_revision: None,
								muted: p.muted,
								deafened: p.deafened,
								video: p.video && !cur_suppressed && !rts,
								streaming: p.streaming && !cur_suppressed && !rts,
								suppressed: cur_suppressed,
								request_to_speak: rts,
							});
							Event::Voice(VoiceEvent::StageActionResult {
								request,
								result: Ok(None),
							})
						}
						StageCommand::ModerateSpeaker {
							guild,
							channel,
							user,
							suppress,
							..
						} => {
							if let Some(entry) = self
								.state
								.voice
								.roster
								.iter()
								.find(|e| {
									e.guild == guild
										&& e.channel == channel
										&& e.participant.user == user
								})
								.cloned()
							{
								let p = entry.participant;
								// Inviting a human listener (`suppress = false`) produces a
								// pending invitation (`request_to_speak = true`) until accepted;
								// bots become speakers immediately with no request timestamp.
								let is_human = entry
									.member
									.as_ref()
									.map(|member| member.user.kind)
									.or_else(|| {
										self.state
											.members
											.as_ref()
											.filter(|list| list.guild == Some(guild))
											.and_then(|list| {
												list.slots
													.iter()
													.flatten()
													.filter_map(|slot| match slot {
														model::MemberSlot::Person(member) => {
															Some(member)
														}
														_ => None,
													})
													.find(|member| member.user.id == user)
													.map(|member| member.user.kind)
											})
									})
									.is_none_or(|kind| kind == model::AccountKind::Human);
								let request_to_speak = !suppress && is_human;
								self.state.apply_voice(VoiceEvent::State {
									guild: Some(guild),
									member: entry.member.map(Box::new),
									server_muted: p.server_muted,
									server_deafened: p.server_deafened,
									request: None,
									channel: Some(channel),
									user,
									session: None,
									negotiation_revision: None,
									muted: p.muted,
									deafened: p.deafened,
									video: p.video && !suppress && !request_to_speak,
									streaming: p.streaming && !suppress && !request_to_speak,
									suppressed: suppress,
									request_to_speak,
								});
							}
							Event::Voice(VoiceEvent::StageActionResult {
								request,
								result: Ok(None),
							})
						}
						StageCommand::Start {
							guild,
							channel,
							topic,
							..
						} => {
							self.synthetic_id += 1;
							Event::Voice(VoiceEvent::StageActionResult {
								request,
								result: Ok(Some(model::StageInstance {
									id: model::Id(self.synthetic_id),
									guild_id: guild,
									channel_id: channel,
									topic,
									privacy_level: model::STAGE_PRIVACY_GUILD_ONLY,
								})),
							})
						}
						StageCommand::UpdateTopic {
							guild,
							channel,
							topic,
							..
						} => {
							let id = self.state.voice.stage_instance(channel).map_or_else(
								|| {
									self.synthetic_id += 1;
									model::Id(self.synthetic_id)
								},
								|inst| inst.id,
							);
							Event::Voice(VoiceEvent::StageActionResult {
								request,
								result: Ok(Some(model::StageInstance {
									id,
									guild_id: guild,
									channel_id: channel,
									topic,
									privacy_level: model::STAGE_PRIVACY_GUILD_ONLY,
								})),
							})
						}
						StageCommand::End { .. } => Event::Voice(VoiceEvent::StageActionResult {
							request,
							result: Ok(None),
						}),
					}
				}
				Command::ThreadStarter {
					thread,
					parent,
					request,
				} => {
					// The fixture thread hangs off a synthetic parent message with its own id.
					let mut message = test_support::message(thread.0, parent);
					message.content =
						"This synthetic message started the thread; replies continue below.".into();
					Event::ThreadStarter {
						thread,
						request,
						result: Ok(message),
					}
				}
				// Demo states carry their previews; the client never asks for them offline.
				Command::MessageRequestPreviews { .. } => return,
				Command::ThreadPreview {
					thread, request, ..
				} => {
					// The fixture card shows one synthetic latest reply; its channel is the
					// state's when the demo loaded the thread.
					let channel = self.state.channel(thread).cloned();
					let mut message = test_support::message(thread.0 + 3, thread);
					message.content = "The latest synthetic reply in this thread.".into();
					Event::ThreadPreview {
						thread,
						request,
						result: Ok(client_core::thread_previews::Loaded {
							channel: channel.map(Box::new),
							last: Some(message),
						}),
					}
				}
				Command::CreatePost {
					parent,
					guild,
					title,
					tags,
					request,
					..
				} => {
					self.synthetic_id += 1;
					Event::PostCreated {
						parent,
						request,
						result: Ok(model::Channel {
							user_limit: None,
							bitrate: None,
							topic: None,
							slowmode: 0,
							id: model::Id(self.synthetic_id),
							guild: Some(guild),
							parent_id: Some(parent),
							position: 0,
							name: title,
							icon: None,
							kind: 11,
							recipients: vec![],
							last_message: None,
							obfuscated: false,
							member_list_id: None,
							tags: (!tags.is_empty()).then(|| {
								Box::new(model::forum::Tags {
									applied: tags,
									..Default::default()
								})
							}),
							message_count: Some(0),
							owner: None,
						}),
					}
				}
				Command::Archives {
					parent,
					guild,
					kind,
					before,
					request,
				} => {
					use model::archives::{Cursor, Kind, Page};
					let offset = parent.0.saturating_mul(10_000).saturating_add(match kind {
						Kind::Public => 0,
						Kind::Private => 1_000,
						Kind::JoinedPrivate => 2_000,
					});
					let ids = (if before.is_none() {
						[900, 850, 800]
					} else {
						[700, 650, 600]
					})
					.map(|id| offset.saturating_add(id));
					let public_kind = if self
						.state
						.channels
						.iter()
						.any(|c| c.id == parent && c.kind == 5)
					{
						10
					} else {
						11
					};
					let threads = ids
						.into_iter()
						.map(|id| model::Channel {
							user_limit: None,
							bitrate: None,
							topic: None,
							slowmode: 0,
							id: model::Id(id),
							guild: Some(guild),
							parent_id: Some(parent),
							position: 0,
							name: format!("Synthetic archived thread {id}"),
							icon: None,
							kind: if kind == Kind::Public {
								public_kind
							} else {
								12
							},
							recipients: vec![],
							last_message: None,
							obfuscated: false,
							member_list_id: None,
							tags: None,
							message_count: None,
							owner: None,
						})
						.collect();
					Event::Archives {
						parent,
						request,
						result: Ok(Page {
							threads,
							next: before.is_none().then_some(if kind == Kind::JoinedPrivate {
								Cursor::Id(model::Id(ids[2]))
							} else {
								Cursor::Time(1_788_998_400_000_000_000)
							}),
						}),
					}
				}
				Command::Pins {
					channel,
					before,
					request,
				} => {
					// Explicit synthetic pins, independent of message creation order.
					let hits = if before.is_none() {
						[480, 499, 470]
					} else {
						[420, 455, 430]
					}
					.into_iter()
					.map(|id| {
						let message = test_support::message(id, channel);
						model::SearchHit {
							id: message.id,
							channel,
							excerpt: format!(
								"Synthetic pinned message: {}",
								message.content.chars().take(200).collect::<String>()
							),
							author: message.author,
							mentions: message.mentions,
							attachments: message.attachments,
							embeds: message.embeds,
							forwarded: message.forwarded,
							forward_origin: message.forward_origin,
						}
					})
					.collect();
					Event::Search {
						channel,
						request,
						result: Ok(client_core::search::Outcome::Pins(model::SearchPage {
							hits,
							total: 0,
							partial: before.is_none(),
							pin_cursor: before.is_none().then_some(1_788_998_400_000_000_000),
						})),
					}
				}
				Command::Search {
					channel,
					query,
					before,
					offset,
					oldest,
					request,
					..
				} => {
					let mut hits = Vec::new();
					let mut total = 0;
					let (content, filters) = match model::search_terms(&query) {
						Ok(terms) => terms,
						Err(_) => return,
					};
					// Fixture IDs repeat per channel, so an offline search reads one channel.
					let source = filters
						.iter()
						.find_map(|(key, value)| (*key == "channel_id").then(|| value.parse().ok()))
						.flatten()
						.map_or(channel, model::Id);
					for id in (1..=500)
						.rev()
						// The cursor continues older newest first, newer oldest first.
						.filter(|id| {
							before.is_none_or(|b| if oldest { *id > b.0 } else { *id < b.0 })
						}) {
						let message = test_support::message(id, source);
						if message
							.content
							.to_lowercase()
							.contains(&content.to_lowercase())
							&& filters.iter().all(|(group, _)| {
								filters.iter().filter(|(key, _)| key == group).any(
									|(key, value)| match *key {
										"author_id" => message.author.id.to_string() == *value,
										"channel_id" => source.to_string() == *value,
										"mentions" => message
											.mentions
											.iter()
											.any(|user| user.id.to_string() == *value),
										"min_id" => {
											value.parse::<u64>().is_ok_and(|min| message.id.0 > min)
										}
										"max_id" => {
											value.parse::<u64>().is_ok_and(|max| message.id.0 < max)
										}
										"pinned" => {
											self.state.is_pinned(source, message.id)
												== (value == "true")
										}
										"author_type" => match value.as_str() {
											"webhook" => message.author.webhook,
											"user" => !message.author.webhook,
											_ => false, // The offline fixture contains no bot authors.
										},
										"has" => match value.as_str() {
											"link" => {
												message.content.contains("https://")
													|| message.content.contains("http://")
											}
											"embed" => !message.embeds.is_empty(),
											"file" => !message.attachments.is_empty(),
											"image" => message.attachments.iter().any(|a| {
												a.content_type
													.as_deref()
													.is_some_and(|mime| mime.starts_with("image/"))
											}),
											"video" => {
												message.attachments.iter().any(|a| a.is_video())
											}
											"sound" => {
												message.attachments.iter().any(|a| a.is_audio())
											}
											_ => false,
										},
										_ => false,
									},
								)
							}) {
							total += 1;
							// The fixture is small: keep every match, then page in the chosen order.
							{
								hits.push(model::SearchHit {
									id: message.id,
									channel: source,
									author: message.author,
									mentions: message.mentions,
									excerpt: message.content.clone(),
									attachments: message.attachments,
									embeds: message.embeds,
									forwarded: message.forwarded,
									forward_origin: message.forward_origin,
								});
							}
						}
					}
					hits.sort_unstable_by_key(|hit| std::cmp::Reverse(hit.id));
					if oldest {
						hits.reverse();
					}
					let hits = hits
						.into_iter()
						.skip(offset as usize)
						.take(model::SEARCH_PAGE_SIZE)
						.collect();
					Event::Search {
						channel,
						request,
						result: Ok(client_core::search::Outcome::Page(model::SearchPage {
							hits,
							total,
							partial: false,
							pin_cursor: None,
						})),
					}
				}
				Command::Gifs { query, request } => Event::Gifs {
					request,
					result: Ok(test_support::gif_page(query.as_deref())),
				},
				Command::CancelGifs => return,
				Command::GifFavorites { request, .. } => Event::GifFavorites {
					request,
					result: Ok(self.state.gifs.favorites.clone()),
					frequent_emoji: self.state.emoji_frecency.ranking.clone(),
				},
				Command::EmojiFrecency { request, .. } => Event::EmojiFrecency {
					request,
					result: Ok(self.state.emoji_frecency.ranking.clone()),
				},
				Command::CreateGuild { sequence, .. } => Event::GuildCreated {
					sequence,
					result: Err(Failure::ProtocolAt("Server creation unavailable offline")),
				},
				Command::JoinInvite { request, .. } => Event::JoinInvite {
					request,
					result: Err(Failure::ProtocolAt("Server joining unavailable offline")),
				},
				Command::Invite { code } => Event::Invite {
					code,
					result: Err(Failure::Protocol),
				},
				Command::Profile {
					user,
					guild,
					request,
					..
				} => Event::Profile {
					user,
					guild,
					request,
					result: Err(Failure::Protocol),
				},
				Command::GuildTagProfile { guild, request } => Event::GuildTagProfile {
					guild,
					request,
					result: Ok(Box::new(test_support::guild_tag_profile(
						guild,
						self.state.guild(guild),
					))),
				},
				Command::StreamPreview {
					guild,
					channel,
					user,
					request,
				} => Event::StreamPreview {
					guild,
					channel,
					user,
					request,
					result: Ok(format!(
						"https://cdn.discordapp.com/streams/guild:{guild}:{channel}:{user}/0123456789abcdef.png"
					)),
				},
				Command::EditProfile {
					user,
					request,
					changes,
				} => {
					let result = self
						.state
						.user
						.as_ref()
						.filter(|own| own.id == user)
						.map(|own| {
							let mut profile = self
								.state
								.own_profile
								.data
								.clone()
								.unwrap_or_else(|| ui::synthetic_own_profile(own));
							if let Some(changes) = changes {
								if !changes.valid() {
									return Err(Failure::Capacity);
								}
								if let Some(name) = changes.global_name {
									profile.user.name =
										name.clone().unwrap_or_else(|| profile.username.clone());
									profile.global_name = name;
								}
								if let Some(bio) = changes.bio {
									profile.bio = bio;
								}
								if let Some(pronouns) = changes.pronouns {
									profile.pronouns = pronouns;
								}
								if let Some(color) = changes.accent_color {
									profile.accent_color = color;
								}
								if let Some(avatar) = changes.avatar {
									// Synthetic hash: the fixture never uploads or fetches images.
									profile.user.avatar = avatar
										.map(|_| "0123456789abcdef0123456789abcdef".to_owned());
								}
							}
							Ok(Box::new(profile))
						})
						.unwrap_or(Err(Failure::Protocol));
					Event::ProfileEdited {
						user,
						request,
						result,
					}
				}
				Command::EditServerProfile {
					user,
					guild,
					request,
					changes,
				} => {
					let result = self
						.state
						.user
						.as_ref()
						.filter(|own| own.id == user && self.state.guild(guild).is_some())
						.map(|own| {
							ui::edit_synthetic_server_profile(
								&mut self.demo_server_profiles,
								own,
								guild,
								changes,
							)
						})
						.unwrap_or(Err(Failure::Protocol));
					Event::ServerProfileEdited {
						user,
						guild,
						request,
						result,
					}
				}
				Command::Members {
					guild,
					channel,
					request,
					..
				} => {
					let Some(channel) = channel else {
						return;
					};
					Event::Members(demo_members(&self.state, guild, channel, request))
				}
				Command::ForumPosts { .. } | Command::ForumSummaries { .. } => return,
				Command::History {
					channel,
					request,
					before,
					after,
				} => {
					if std::env::args().any(|arg| arg == "--demo-message-links") {
						test_support::load_message_link_page(
							&mut self.state,
							channel,
							request,
							before,
							after,
						);
					} else {
						test_support::load_page_with_cursors(&mut self.state, before, after);
					}
					return;
				}
				Command::StickerPacks => Event::StickerPacks(Ok(self.state.stickers.packs.clone())),
				Command::Sticker(id) => Event::Sticker {
					id,
					result: self
						.state
						.guilds
						.iter()
						.filter_map(|g| g.stickers.as_ref())
						.flatten()
						.chain(
							self.state
								.stickers
								.packs
								.iter()
								.flat_map(|p| p.stickers.iter()),
						)
						.find(|s| s.id == id)
						.cloned()
						.ok_or(Failure::Protocol),
				},
				// The offline fixture never issues challenges, so it never resumes one.
				Command::VerifiedSend { nonce, .. } | Command::VerifiedUpload { nonce, .. } => {
					Event::SendResult {
						nonce,
						result: Err(Failure::Protocol),
					}
				}
				Command::Forward {
					message,
					channel,
					nonce,
					..
				} => {
					self.synthetic_id += 1;
					let result = self
						.state
						.timeline
						.get(message)
						.cloned()
						.ok_or(Failure::Protocol)
						.map(|mut m| {
							m.id = model::Id(self.synthetic_id);
							m.channel = channel;
							m.author = self.state.user.clone().unwrap();
							m.author_nick = None;
							m.author_roles.clear();
							m.nonce = Some(nonce.clone());
							m.reply_to = None;
							m.reply_deleted = false;
							m.kind = 0;
							m.forwarded = true;
							m.reactions = None;
							m
						});
					Event::SendResult { nonce, result }
				}
				Command::Send {
					sticker,
					channel,
					content,
					nonce,
					reply,
				} => {
					self.synthetic_id += 1;
					let mut message = test_support::message(self.synthetic_id, channel);
					message.author = self.state.user.clone().unwrap();
					message.content = content;
					message.sticker_items = sticker
						.and_then(|id| {
							self.state
								.pending
								.iter()
								.find_map(|p| p.sticker.as_ref().filter(|s| s.id == id).cloned())
						})
						.into_iter()
						.collect();
					message.nonce = Some(nonce.clone());
					message.reply_to = reply.map(client_core::Reply::target);
					Event::SendResult {
						nonce,
						result: Ok(message),
					}
				}
				Command::Edit {
					request,
					channel,
					message,
					content,
					allow_empty: _,
				} => {
					let result = self
						.state
						.timeline
						.get(message)
						.cloned()
						.ok_or(Failure::Protocol)
						.map(|mut updated| {
							updated.content = content;
							updated.edited = true;
							updated.edited_at =
								Some(updated.edited_at.unwrap_or(0).saturating_add(1));
							updated
						});
					Event::Edited {
						request,
						channel,
						message,
						result,
					}
				}
				Command::ClearEmbeds {
					request,
					channel,
					message,
					..
				} => {
					let result = self
						.state
						.timeline
						.get(message)
						.cloned()
						.ok_or(Failure::Protocol)
						.map(|mut updated| {
							updated.embeds.clear();
							updated.embeds_suppressed = true;
							updated.edited = true;
							updated.edited_at =
								Some(updated.edited_at.unwrap_or(0).saturating_add(1));
							updated
						});
					Event::Edited {
						request,
						channel,
						message,
						result,
					}
				}
				Command::Delete { channel, message } => Event::Delete {
					channel,
					id: message,
				},
				Command::Pin {
					request,
					channel,
					message,
					pinned,
				} => Event::Pinned {
					request,
					channel,
					message,
					pinned,
					result: Ok(()),
				},
			};
			self.state.apply(Envelope {
				generation: self.state.generation,
				event,
			});
			self.state.status = "Offline fixture · action affected synthetic RAM only";
			return;
		}
		if let Some(connection) = &self.connection {
			if let Err(error) = connection.commands.try_send(command) {
				self.state.command_rejected(error.into_inner());
			}
		} else {
			self.state.command_rejected(command);
		}
	}
}

impl Desktop {
	/// `--demo-loading`: client-core settles these offline without sending a command, so they
	/// are held open each frame like the fetches `demo_fetch` leaves unanswered.
	#[cfg(feature = "demo")]
	fn hold_demo_loading(&mut self) {
		let state = &mut self.state;
		// Full mode: the fixture seeds some profiles (your own, `--demo-profile`), yet every open
		// card waits, the docked DM card included. Partial keeps the seeded ones.
		let full = !self.demo_loading_partial;
		if let Some(view) = state
			.profile
			.as_mut()
			.filter(|view| full || view.data.is_none())
		{
			if full {
				view.data = None;
			}
			view.loading = true;
			view.error = None;
		}
		if let Some(forum) = state.selected.filter(|id| state.is_forum(*id)) {
			state.posts.parent = Some(forum);
			state.posts.loading = true;
		}
		// The installed-font scan is local, but its list shows the same loading state.
		if matches!(
			self.messaging.custom_font.request,
			Some(ui::fonts::Action::List)
		) {
			self.messaging.custom_font.request = None;
		}
		// Full mode withholds synthetic artwork: images stay on their loading placeholder too.
		if full {
			self.messaging.hold_demo_images();
		}
	}
	fn clear_avatars(&mut self, ctx: &egui::Context) {
		self.avatar_start_failed = false;
		if self.avatar_cleanup.is_some() && !self.fixture_only && !self.state.demo {
			self.avatar_clear_account = self.state.user.as_ref().map(|user| user.id);
		}
		// Logout may follow expiry, when the downloading worker was already stopped.
		if self.avatars.is_none()
			&& self.avatar_cleanup.is_none()
			&& !self.fixture_only
			&& !self.state.demo
			&& let Some(user) = &self.state.user
		{
			match avatars::AvatarWorker::start(
				&self.runtime,
				user.id,
				ctx.clone(),
				self.messaging.image_cache,
			) {
				Ok(worker) => self.avatars = Some(worker),
				Err(error) => {
					self.cache_error = true;
					self.cache_status = error;
				}
			}
		}
		if let Some(worker) = self.avatars.take() {
			self.avatar_cleanup = Some(worker.shutdown_and_clear());
		}
		self.messaging.clear_avatars();
	}
	fn reclaim_artwork_memory(&mut self) {
		// Return freed heap pages promptly after large idle artwork or animation evictions.
		if self.messaging.take_freed_memory_bytes() >= 4 * 1024 * 1024 {
			platform::memory::release_freed_memory();
		}
	}
	fn poll_avatars(&mut self, ctx: &egui::Context) {
		if let Some(cleanup) = &self.avatar_cleanup {
			match cleanup.try_recv() {
				Ok(result) => {
					self.avatar_cleanup = None;
					if let Err(error) = result {
						self.cache_error = true;
						self.cache_status = error;
					}
				}
				Err(std::sync::mpsc::TryRecvError::Disconnected) => {
					self.avatar_cleanup = None;
					self.cache_error = true;
					self.cache_status =
						"Avatar cache cleanup failed; cached pictures may remain on disk";
				}
				Err(std::sync::mpsc::TryRecvError::Empty) => {}
			}
		}
		if self.avatar_cleanup.is_none()
			&& let Some(account) = self.avatar_clear_account.take()
		{
			match avatars::AvatarWorker::start(
				&self.runtime,
				account,
				ctx.clone(),
				self.messaging.image_cache,
			) {
				Ok(worker) => self.avatar_cleanup = Some(worker.shutdown_and_clear()),
				Err(error) => {
					self.cache_error = true;
					self.cache_status = error;
				}
			}
		}
		if !self.fixture_only && !self.state.demo && self.state.auth != AuthState::Authenticated {
			if let Some(worker) = self.avatars.take() {
				self.avatar_cleanup = Some(worker.shutdown());
			}
			return;
		}
		if !self.avatar_start_failed
			&& self.avatars.is_none()
			&& self.avatar_cleanup.is_none()
			&& let Some(user) = &self.state.user
		{
			match if self.fixture_only || self.state.demo {
				avatars::AvatarWorker::start_bundled(&self.runtime, ctx.clone())
			} else {
				avatars::AvatarWorker::start(
					&self.runtime,
					user.id,
					ctx.clone(),
					self.messaging.image_cache,
				)
			} {
				Ok(worker) => {
					self.messaging.clear_avatars();
					self.avatars = Some(worker);
				}
				Err(error) => {
					self.avatar_start_failed = true;
					self.cache_error = true;
					self.cache_status = error;
				}
			}
		}
		if let Some(text) = self.messaging.speech_requested.take() {
			self.speech.speak(&text);
		}
		if let Some(worker) = &mut self.avatars {
			worker.set_limits(self.messaging.image_cache);
			if let Some(partition) = self.messaging.clear_image_cache.take()
				&& !worker.clear_partition(partition)
			{
				// The worker's queue is full; keep the request for the next frame.
				self.messaging.clear_image_cache = Some(partition);
				ctx.request_repaint();
			}
			self.messaging.image_cache_usage = worker.usage();
			for _ in 0..32 {
				let Some(result) = worker.poll() else {
					break;
				};
				if let Some(error) = result.error {
					self.cache_error = true;
					self.cache_status = error;
				}
				let stage = result.stage;
				if stage == avatars::DecodeStage::Cancelled {
					if !worker.has_inflight(&result.key) {
						self.messaging.cancel_avatar_request(&result.key);
					}
					continue;
				}
				self.messaging
					.accept_avatar(ctx, result.key.clone(), result.image);
				if stage == avatars::DecodeStage::Settled {
					if result.animated {
						self.messaging
							.accept_gif_animation(result.key, result.frames);
					} else {
						self.messaging.defer_avatar_animation(result.key);
					}
				}
			}
		}
	}
	fn poll_voice(&mut self, ctx: &egui::Context) {
		if let Some(command) =
			self.voice
				.poll(&self.runtime, &mut self.state, &mut self.messaging, ctx)
		{
			self.command(command);
		}
		// A heartbeat probe replaces a dead gateway socket in seconds, before the rejoin uses it.
		if std::mem::take(&mut self.voice.gateway_check)
			&& let Some(connection) = &self.connection
		{
			connection.reconnect();
		}
	}
	fn poll(&mut self, ctx: &egui::Context) {
		let mut cached = Vec::new();
		let mut presence_cache_stopped = false;
		if let Some(cache) = &self.cache {
			for _ in 0..16 {
				match cache.receive.try_recv() {
					Ok(value) => cached.push(value),
					Err(std::sync::mpsc::TryRecvError::Disconnected) => {
						if self.messaging.custom_font.busy && self.font_picker.is_none() {
							self.messaging.custom_font.busy = false;
							self.messaging.custom_font.status =
								"Local storage worker stopped. Restart Serein to save fonts.";
						}
						if self.messaging.channel_preferences_reload
							|| self.messaging.channel_preferences_load_pending
						{
							self.messaging.channel_preferences_reload = false;
							self.messaging.channel_preferences_load_pending = false;
							self.messaging.channel_preferences_status = "Local storage worker stopped; restart Serein to restore channel preferences.";
						}
						presence_cache_stopped = self.presence_load_pending;
						break;
					}
					Err(std::sync::mpsc::TryRecvError::Empty) => break,
				}
			}
		}
		if presence_cache_stopped {
			self.presence_load_pending = false;
			self.flush_deferred_connect(ctx);
		}
		for (generation, outcome, _reservation) in cached {
			self.cache_pending = self.cache_pending.saturating_sub(1);
			// Settings are global; account removal/write failures still matter after logout.
			match &outcome {
				cache::Outcome::CustomFont(result) => {
					self.accept_font(ctx, result);
					continue;
				}
				cache::Outcome::AppPreferencesSaved(result) => {
					self.app_settings.state.saving = false;
					self.app_settings.state.failed = result.is_err();
					continue;
				}
				cache::Outcome::MinimizeToTray(result) => {
					self.tray_setting.restore(*result);
					if !self.fixture_only {
						self.messaging.minimize_to_tray = self.tray_setting.enabled;
					}
					continue;
				}
				cache::Outcome::MinimizeToTraySaved(result) => {
					self.tray_setting.saving = false;
					self.tray_setting.failed = result.is_err();
					continue;
				}
				cache::Outcome::GameActivity(result) => {
					self.game_activity.restore(*result);
					if !self.state.demo && !self.fixture_only {
						self.messaging.share_game_activity = self.game_activity.enabled;
					}
					continue;
				}
				cache::Outcome::GameActivitySaved(result) => {
					self.game_activity.saving = false;
					self.game_activity.failed = result.is_err();
					continue;
				}
				cache::Outcome::ReadingPreferences(result) => {
					if let Some(value) = self.reading.restore(*result)
						&& !self.state.demo
						&& !self.fixture_only
					{
						self.messaging.apply_reading_preferences(ctx, value);
					}
					continue;
				}
				cache::Outcome::ReadingPreferencesSaved(result) => {
					self.reading.saved(*result);
					continue;
				}
				cache::Outcome::Appearance(appearance, variant) => {
					if !self.state.demo && !self.appearance_changed {
						self.appearance = match appearance {
							local_store::Appearance::System => egui::ThemePreference::System,
							local_store::Appearance::Light => egui::ThemePreference::Light,
							local_store::Appearance::Dark => egui::ThemePreference::Dark,
						};
						ctx.set_theme(self.appearance);
					}
					if !self.state.demo && !self.variant_changed {
						// Unknown keys from a newer build fall back to the default preset.
						let variant = variant
							.as_deref()
							.and_then(ui::design::Variant::from_key)
							.unwrap_or_default();
						ui::design::set_variant(variant);
						ui::design::apply(ctx);
					}
					continue;
				}
				cache::Outcome::Failed {
					error,
					message,
					draft_restore,
					history_cleanup,
				} => {
					if *history_cleanup && let Some(cache) = &self.cache {
						self.cache_clears.acknowledge(&cache.history);
					}
					let _ = error;
					self.cache_error = true;
					self.cache_status = message;
					if *draft_restore && generation == self.state.generation {
						self.messaging.draft_restore_pending = false;
						self.state.drafts.retain(|_, content| !content.is_empty());
					}
					continue;
				}
				cache::Outcome::Accounts { roster, pruned } => {
					self.roster_pending = false;
					// Pruning is already committed, so clean up regardless of the re-read.
					for account in pruned {
						if let Some(store) = &self.store {
							let _ = store.send.try_send((
								self.state.generation,
								credentials::Request::NONE,
								credentials::Operation::ForgetAccount(*account),
							));
						}
						self.queue_cache_for(*account, cache::Operation::Forget);
					}
					match roster {
						Ok(accounts) => {
							self.messaging.accounts = accounts.clone();
							if let Some(store) = &mut self.store {
								store.retain_accounts(
									accounts.iter().map(|account| account.id).collect(),
								);
							}
						}
						Err(_) => {
							self.roster_failed = true;
							self.cache_error = true;
							self.cache_status = "Could not read or update the saved account list";
						}
					}
					continue;
				}
				cache::Outcome::AccountPresences(result) => {
					self.presence_load_pending = false;
					if let Ok(rows) = result {
						self.account_presences.clone_from(rows);
					}
					self.flush_deferred_connect(ctx);
					continue;
				}
				cache::Outcome::AccountPresenceSaved(result) => {
					if result.is_err() {
						self.presence_saved = None;
					}
					continue;
				}
				cache::Outcome::HistoryCleared => {
					if let Some(cache) = &self.cache
						&& self.cache_clears.acknowledge(&cache.history)
						&& !self.cache_error
					{
						if cache.history.allows(cache.history.epoch()) {
							self.cache_status = "settings-storage-status-cleared";
						} else {
							self.cache_status = "settings-storage-status-cleared-disabled";
						}
					}
					continue;
				}
				_ => {}
			}
			if generation != self.state.generation {
				continue;
			}
			match outcome {
				cache::Outcome::ChannelPreferences(result) => {
					self.messaging.channel_preferences_load_pending = false;
					self.messaging.channel_preferences_reload = false;
					match result {
						Ok(preferences) => self.messaging.restore_channel_preferences(preferences),
						Err(error) => {
							self.messaging.channel_preferences_status = match error {
								local_store::StoreError::Incompatible => {
									"Saved channel preferences are damaged or incompatible with this build."
								}
								_ => "Could not read channel preferences from local storage.",
							};
						}
					}
				}
				cache::Outcome::ChannelPreferencesSaved(result) => {
					self.messaging.channel_preferences_save_pending = false;
					self.messaging.channel_preferences_status = if result.is_ok() {
						""
					} else {
						"Could not save channel preferences."
					};
				}
				cache::Outcome::GifFavorites(favorites) => {
					self.state.restore_gif_favorites(favorites);
				}
				cache::Outcome::Startup(startup) => {
					if let Some(startup) = startup {
						self.show_cached_startup(startup);
					}
				}
				cache::Outcome::Drafts(drafts) => {
					for (channel, content) in drafts {
						if !self
							.state
							.pending
							.iter()
							.any(|pending| pending.channel == channel)
						{
							self.state.drafts.entry(channel).or_insert(content);
						}
					}
					self.messaging.draft_restore_pending = false;
					self.state.drafts.retain(|_, content| !content.is_empty());
					if !self.cache_error {
						self.cache_status = "settings-storage-status-drafts-restored";
					}
				}
				outcome @ cache::Outcome::Channel { .. } => {
					if let Some(cache) = &self.cache {
						hydrate_cache_result(&mut self.state, &cache.history, outcome);
					}
				}
				cache::Outcome::Saved => {
					if !self.cache_error {
						self.cache_status = "settings-storage-status-saved";
					}
				}
				cache::Outcome::Appearance(..)
				| cache::Outcome::CustomFont(_)
				| cache::Outcome::AppPreferencesSaved(_)
				| cache::Outcome::MinimizeToTray(_)
				| cache::Outcome::MinimizeToTraySaved(_)
				| cache::Outcome::GameActivity(_)
				| cache::Outcome::GameActivitySaved(_)
				| cache::Outcome::ReadingPreferences(_)
				| cache::Outcome::ReadingPreferencesSaved(_)
				| cache::Outcome::Accounts { .. }
				| cache::Outcome::HistoryCleared
				| cache::Outcome::Failed { .. }
				| cache::Outcome::AccountPresences(_)
				| cache::Outcome::AccountPresenceSaved(_) => unreachable!(),
			}
		}
		self.retry_history_clears();
		self.sync_diagnostics_log(ctx);
		self.sync_diagnostics_save(ctx);
		let mut results = Vec::new();
		if let Some(store) = &mut self.store {
			for _ in 0..4 {
				match store.poll(
					std::time::Instant::now(),
					self.state.user.as_ref().map(|user| user.id),
				) {
					Some(result) => results.push(result),
					None => break,
				}
			}
			if let Some(remaining) = store.remaining(std::time::Instant::now()) {
				ctx.request_repaint_after(remaining);
			}
		}
		for (generation, outcome) in results {
			if generation != self.state.generation
				&& !matches!(outcome, credentials::Outcome::Reconciled(..))
			{
				continue;
			}
			match outcome {
				credentials::Outcome::Loaded(result) => {
					let switching = self.switching.take();
					if let Ok(Some(secret)) = result {
						// `connect()` already sets a "Connecting to Discord…" status; avoid
						// stacking a second, near-duplicate line under the restore screen.
						self.credential_status = "";
						self.connect(secret, switching.is_some(), ctx);
					} else {
						self.credential_status = credentials::loaded_status(&result);
						if let Some(account) = switching {
							// The entry stays: the owner decides whether to forget it. Signing
							// in again with "Use another account" refreshes its token, which the
							// roster must expect again.
							self.queue_cache_for(
								model::Id(0),
								cache::Operation::SetAccountToken {
									account,
									has_token: false,
								},
							);
							self.credential_status =
								"No saved login for that account. Sign in again to refresh it.";
							self.messaging.toasts.push(
								ui::design::Level::Warning,
								"That account's saved login is missing. Sign in again to refresh it.",
							);
						}
					}
				}
				credentials::Outcome::AccountSaved(account, result) => {
					if result.is_ok() {
						self.queue_cache_for(
							model::Id(0),
							cache::Operation::SetAccountToken {
								account,
								has_token: true,
							},
						);
					} else if result != Err(platform::CredentialError::NoStore) {
						self.credential_status =
							"Could not save this account for switching. Sign in again to retry.";
					}
				}
				credentials::Outcome::Saved(Ok(saved)) => {
					self.credential_status = match saved {
						platform::Saved::CredentialStore => {
							"Login saved in the OS credential store"
						}
						platform::Saved::Plaintext => {
							"No OS keyring found. The login is saved in a private file in Serein's data folder."
						}
					}
				}
				credentials::Outcome::Saved(Err(platform::CredentialError::NoStore)) => {
					self.messaging.toasts.push(
						ui::design::Level::Warning,
						"No OS keyring found, so you will need to sign in again next launch.",
					);
				}
				credentials::Outcome::Saved(Err(_)) => {
					self.credential_status =
						"Could not save the login. You will need to sign in again next time."
				}
				credentials::Outcome::AccountForgotten(result) => {
					if result.is_err_and(|error| error != platform::CredentialError::NoStore) {
						self.messaging.toasts.push(
							ui::design::Level::Error,
							"Could not remove that account's saved login from the OS credential store",
						);
					}
				}
				credentials::Outcome::Reconciled(result) => {
					if result.is_err() {
						self.messaging.toasts.push(
							ui::design::Level::Error,
							"Could not remove orphaned plaintext saved logins",
						);
					}
				}
				credentials::Outcome::Forgotten(result) => {
					self.forgetting = false;
					self.credential_status = match result {
						Ok(()) => "Saved login removed",
						// Nothing could have been saved without a credential store.
						Err(platform::CredentialError::NoStore) => "",
						Err(_) => "Could not remove the saved login from the OS credential store.",
					};
				}
			}
		}
		let mut events = Vec::new();
		let mut terminal = None;
		let mut expiry = None;
		let mut stopped = None;
		if let Some(connection) = &mut self.connection {
			for _ in 0..client_core::EVENT_SLOTS {
				match connection.events.try_recv() {
					Ok(event) => events.push(event),
					Err(_) => break,
				}
			}
			// Collect reliable events first: their preceding typing signals are now queued.
			// Apply typing first so messages/access changes retire those older signals.
			let reliable_count = events.len();
			for _ in 0..8 {
				match connection.typing.try_recv() {
					Ok(event) => events.push(event),
					Err(_) => break,
				}
			}
			let typing_count = events.len() - reliable_count;
			events.rotate_right(typing_count);
			// A local candidate failure must remain deliverable when reliable account
			// events are full. Apply queued signaling first; observe rechecks its scope.
			if let Some(failure) = connection::take_confirmation_failure(
				&mut connection.confirmation_failure,
				&connection.events,
			) {
				events.push(failure);
			}
			terminal = *connection.terminal.borrow();
			if terminal.is_some() {
				let ready = connection.ready.load(std::sync::atomic::Ordering::Relaxed);
				let gateway = connection.gateway_report.lock().ok().and_then(|slot| *slot);
				stopped = Some((ready, gateway));
				if terminal == Some(Failure::Expired) {
					expiry = Some((connection.expiry.get().cloned(), ready));
				}
			}
		}
		let mut persist_timeline = false;
		let mut full_window = false;
		let mut changed_messages = std::collections::BTreeSet::new();
		let mut refreshed_token = None;
		for mut event in events {
			if event.generation != self.state.generation {
				continue;
			}
			if let Event::TokenRefreshed(secret) = &event.event {
				if !self.token_refreshed {
					refreshed_token =
						SessionSecret::from_owner_input(secret.expose().to_owned()).ok();
				}
				continue;
			}
			let user_action_notice = user_action_notice(&event.event);
			let user_action_was_pending =
				user_action_notice.is_some() && self.state.user_action_pending();
			self.delete_cached_messages(&event.event);
			match &event.event {
				Event::Delete { channel, id } => {
					self.messaging
						.messages_deleted(ctx, *channel, std::slice::from_ref(id));
				}
				Event::DeleteBulk { channel, ids } if ids.len() <= 100 => {
					self.messaging.messages_deleted(ctx, *channel, ids);
				}
				_ => {}
			}
			let takeover_notice = voice::takeover_notice(&self.state, &event.event);
			let voice_failure = self.voice.observe(&self.state, &mut event.event);
			let ready = event.event.ready_navigation().is_some();
			let resumed = matches!(event.event, Event::Resumed);
			if (ready || resumed)
				&& let Some(connection) = &self.connection
			{
				connection.gateway_recovered();
			}
			let confirmed_channel = confirmed_recovery_channel(&self.state, &event.event);
			let deleted_shortcut = match &event.event {
				Event::Unavailable(channel)
				| Event::ThreadRemoved { id: channel, .. }
				| Event::ChannelAction(client_core::channel_actions::Event::Finished {
					channel,
					result: Ok(client_core::channel_actions::Outcome::Deleted),
					..
				}) => Some(*channel),
				_ => None,
			};
			let mut removed_channels = access_candidates(&self.state, &event.event);
			removed_channels.retain(|id| self.state.can_read_history(*id));
			let invalidate = wipes_history(&self.state, &event.event);
			let history_changed = changes_active_history(&self.state, &event.event);
			if history_changed {
				match &event.event {
					Event::Message(message)
					| Event::SendResult {
						result: Ok(message),
						..
					} => {
						changed_messages.insert(message.id);
					}
					Event::ServerAction(client_core::server_actions::Event::InviteSent {
						result: Ok(sent),
						..
					}) => {
						changed_messages.insert(sent.1.id);
					}
					Event::Edited { message, .. } => {
						changed_messages.insert(*message);
					}
					Event::Patch(patch) => {
						changed_messages.insert(patch.id);
					}
					_ => full_window = true,
				}
			}
			let guild_ack = match &event.event {
				Event::ReadState(client_core::read_state::Event::GuildAck {
					guild,
					request,
					result: Ok(()),
				}) => self.state.pending_guild_ack(*guild, *request),
				Event::ReadState(client_core::read_state::Event::AllAck {
					request,
					result: Ok(()),
					..
				}) => self.state.pending_all_ack(*request),
				_ => false,
			};
			if event.generation == self.state.generation
				&& (invalidate
					|| event.event.changes_access()
					|| guild_ack
					|| matches!(
						&event.event,
						Event::NotificationPreferences(_)
							| Event::ChannelAction(_)
							| Event::UserAction(_)
							| Event::Disconnected
							| Event::ReadState(client_core::read_state::Event::Ack { .. })
							| Event::ReadState(client_core::read_state::Event::Result {
								result: Ok(()),
								..
							})
					)) {
				self.notifications.dismiss();
			}
			let data_changes = extension_data_events::Changes::capture(&self.state, &event);
			let extension_events = if self.extensions.has_message_events(&self.state) {
				extension_events::capture(&self.state, &event.event)
			} else {
				Vec::new()
			};
			if event.generation == self.state.generation
				&& (event.event.changes_access()
					|| matches!(event.event, Event::Disconnected)
					|| matches!(&event.event, Event::HistoryFailed { channel, request, failure: Failure::Forbidden }
						if Some(*channel) == self.state.selected && *request == self.state.request && self.state.history_pending))
			{
				self.extensions.access_changed(&mut self.messaging);
			}
			log_session_event(&event.event);
			if let Event::Startup(startup) = &event.event
				&& self.state.cached_startup
				&& self
					.state
					.user
					.as_ref()
					.is_some_and(|shown| shown.id != startup.user.id)
			{
				self.forget_cached_account();
			}
			self.state.apply(event);
			if let Some(message) = takeover_notice {
				self.messaging
					.toasts
					.push(ui::design::Level::Info, ui::i18n::translate(message));
			}
			self.extensions.data_changed(data_changes);
			self.extensions.cancel_stale_message_events(&self.state);
			for candidate in extension_events {
				if let Some(event) = candidate.admit(&self.state) {
					self.extensions.message_event(&self.state, event);
				}
			}
			if user_action_was_pending
				&& !self.state.user_action_pending()
				&& let Some((level, text)) = user_action_notice
			{
				self.messaging.toasts.push(level, text);
			}
			// Only admitted service messages can establish a deleted reply target.
			// Fence pending disk writes before the post-drain timeline snapshot is saved.
			let deleted_replies = self.state.take_reply_deletions();
			if let Some(&(channel, _)) = deleted_replies.first() {
				full_window = true;
				let ids: Vec<_> = deleted_replies.into_iter().map(|(_, id)| id).collect();
				self.messaging.messages_deleted(ctx, channel, &ids);
				self.delete_cached_ids(channel, ids);
			}
			removed_channels.retain(|id| !self.state.can_read_history(*id));
			for channel in removed_channels.iter().copied().chain(deleted_shortcut) {
				if self.state.channel(channel).is_none() {
					self.messaging.channel_preferences_changed |=
						self.messaging.channel_preferences.forget(channel);
				}
			}
			if let Some(error) = voice_failure
				&& let Some(command) = self.voice.fail_or_rejoin(&mut self.state, error)
			{
				self.command(command);
			}
			// ponytail: accepted navigation removals clear account-wide history;
			// add scoped disk deletion if channel churn makes refetch cost significant.
			if invalidate || !removed_channels.is_empty() {
				self.queue_cache(cache::Operation::ClearHistory);
			}
			persist_timeline |= history_changed;
			if let Some(channel) = confirmed_channel {
				let content = recovery_draft(&self.state, channel);
				self.queue_cache(cache::Operation::SaveDraft { channel, content });
			}
			if ready && self.state.auth == AuthState::Authenticated {
				// Saved once navigation settles after READY, then periodically while connected.
				self.startup_save_due =
					Some(std::time::Instant::now() + std::time::Duration::from_secs(15));
				// The worker survives logout; each accepted account READY restores its own drafts.
				if !self.messaging.draft_restore_pending {
					self.messaging.draft_restore_pending =
						self.queue_cache(cache::Operation::LoadDrafts);
					self.queue_cache(cache::Operation::LoadGifFavorites);
				}
				if !self.messaging.channel_preferences_loaded
					&& !self.messaging.channel_preferences_load_pending
				{
					self.messaging.channel_preferences_reload = true;
				}
				if let Some(store) = &self.store {
					// The active entry restores on launch; the per-account entry backs the switcher.
					let mut queued = true;
					// A token the owner just supplied replaces whatever was stored before.
					let fresh_token = self.pending_save.is_some();
					if let Some(secret) = self.pending_save.take() {
						queued &= store
							.send
							.try_send((
								self.state.generation,
								credentials::Request::NONE,
								credentials::Operation::Save(secret),
							))
							.is_ok();
					}
					// Writing an existing entry is an access-controlled keychain operation on
					// macOS, so only write when the roster says none exists or the token is new.
					if let Some(secret) = self.pending_account_save.take()
						&& let Some(account) = self.state.user.as_ref().map(|user| user.id)
						&& (fresh_token
							|| !self
								.messaging
								.accounts
								.iter()
								.any(|saved| saved.id == account && saved.has_token))
					{
						queued &= store
							.send
							.try_send((
								self.state.generation,
								credentials::Request::NONE,
								credentials::Operation::SaveAccount(account, secret),
							))
							.is_ok();
					}
					if !queued {
						self.credential_status =
							"Could not save the login. You will need to sign in again next time.";
					}
				}
			}
			if (ready || resumed)
				&& self.state.auth == AuthState::Authenticated
				&& self.state.selected.is_some_and(|selected| {
					self.state
						.channels
						.iter()
						.any(|channel| channel.id == selected && channel.supports_text())
				}) {
				let command = self.state.history(None);
				self.command(command);
			}
		}
		if persist_timeline
			&& self.state.freshness == model::Freshness::Fresh
			&& let Some(channel) = self.state.selected
			&& self.state.can_read_history(channel)
		{
			let messages = self
				.state
				.timeline
				.iter()
				.filter(|m| full_window || changed_messages.contains(&m.id))
				.cloned()
				.collect();
			let start = self.state.older_exhausted && !self.state.timeline.older_evicted();
			let operation = if full_window {
				cache::Operation::SaveChannel {
					channel,
					messages,
					start,
				}
			} else {
				cache::Operation::SaveChanges {
					channel,
					messages,
					retained: self.state.timeline.iter().map(|m| m.id).collect(),
					start,
				}
			};
			self.queue_cache(operation);
		}
		if let Some(failure) = terminal {
			diagnostics::record_fields(
				diagnostics::Category::Session,
				diagnostics::Level::Error,
				"session stopped",
				&[
					("reason", failure.label().into()),
					(
						"source",
						expiry
							.as_ref()
							.and_then(|(cause, _)| cause.as_ref())
							.map_or("unrecorded", |cause| cause.source)
							.into(),
					),
					("ready", stopped.is_some_and(|(ready, _)| ready).into()),
				],
			);
			for (setting, scope) in [
				("SEREIN_MEMBER_DIAGNOSTICS", "members"),
				("SEREIN_GATEWAY_DIAGNOSTICS", "gateway"),
			] {
				if std::env::var_os(setting).as_deref() == Some(std::ffi::OsStr::new("1")) {
					use std::io::Write;
					// One extra fixed-label terminal line per enabled scope; closed stderr is OK.
					let _ = writeln!(
						std::io::stderr(),
						"[Serein {scope}] Session stopped: {}",
						failure.label()
					);
				}
			}
			self.state.interrupt_gif_favorites();
			self.state.interrupt_emoji_frecency();
			self.connection = None;
			self.pending_save = None;
			self.pending_account_save = None;
			self.voice.stop();
			self.messaging.camera_test_requested = false;
			self.messaging.camera_test_texture = None;
			// The transport is gone whatever the failure: a stop that does not end the session
			// in shared state must still stop reporting a connected Gateway.
			if !failure.ends_session() {
				self.state.apply(Envelope {
					generation: self.state.generation,
					event: Event::Disconnected,
				});
			}
			self.state.apply(Envelope {
				generation: self.state.generation,
				event: Event::Failure(failure),
			});
			if let Some((cause, ready)) = &expiry {
				let cause = cause.as_ref().map_or_else(
					|| "No expiry cause recorded".to_owned(),
					ToString::to_string,
				);
				let stage = if *ready {
					"after READY"
				} else {
					"before READY"
				};
				self.state.failure_detail = Some(format!("{cause} · {stage}").into());
			}
			if failure == Failure::RateLimited && self.state.failure_detail.is_none() {
				self.state.failure_detail =
					Some(ui::i18n::translate("main-sign-in-rate-limited-detail").into());
			}
			if !matches!(self.state.auth, AuthState::Expired | AuthState::Challenged) {
				self.state.auth = AuthState::Failed;
			}
			let (ready, gateway) = stopped.unwrap_or_default();
			self.last_stop = Some(SessionStop {
				reason: failure.label(),
				detail: self.state.failure_detail.clone(),
				ready,
				gateway,
				at: std::time::Instant::now(),
			});
			for pending in &mut self.state.pending {
				if pending.delivery == Delivery::Sending {
					pending.delivery = Delivery::Ambiguous;
				}
			}
			if failure == Failure::Expired
				&& let Some(store) = &self.store
			{
				let _ = store.send.try_send((
					self.state.generation,
					credentials::Request::NONE,
					credentials::Operation::Forget,
				));
			}
		}
		if let Some(due) = self.startup_save_due {
			let now = std::time::Instant::now();
			if now >= due {
				self.save_startup_snapshot();
			} else {
				ctx.request_repaint_after(due - now);
			}
		}
		// Discord replaced the login token (unofficial). Restart the session with the new one,
		// as after a sign-in, so every request uses it and it replaces the saved login.
		if let Some(secret) = refreshed_token {
			self.token_refreshed = true;
			self.connect(secret, true, ctx);
		}
		if let Some(secret) = self.native.poll(ctx) {
			self.connect(secret, true, ctx);
		}
		if let Some(login) = &self.login {
			login.pump();
			if let Some(secret) = login.token() {
				self.connect(secret, true, ctx);
			} else if login.expired() {
				let crashed = login.crashed();
				// Store the Fluent key so the banner localizes; the copied report keeps the stable
				// English wording from `failure_report`.
				let detail = login
					.failure_detail()
					.map(|detail| sign_in::login_failure_detail_key(detail).to_owned());
				let report = login.failure_report().map(Into::into);
				self.login = None;
				self.state.auth = AuthState::Challenged;
				self.state.status = if crashed {
					"The login window closed unexpectedly. Try again."
				} else {
					"Login did not finish. Try again."
				};
				self.state.failure_detail = detail.map(Into::into);
				self.state.failure_report = report;
			}
		}
		// Network and store workers request repaint only when their outcomes change.
		if let Some(connection) = &self.connection {
			connection.set_typing_channel(self.state.typing_scope());
		}
		if !self.state.demo
			&& let Some(command) = self.state.next_reaction_read()
		{
			self.command(command);
		}

		#[cfg(target_os = "linux")]
		if self.login.is_some() {
			ctx.request_repaint_after(self.frame_period().unwrap_or(Duration::from_millis(16)));
		}
		if self.login.is_some() {
			ctx.request_repaint_after(Duration::from_secs(1));
		}
	}
}
impl Desktop {
	fn sync_customization(&mut self, ctx: &egui::Context) {
		if self.messaging.primary_color != ui::design::primary_color() {
			ui::design::set_primary_color(self.messaging.primary_color);
			ui::design::apply(ctx);
			ctx.request_repaint();
		}
		let effects = (
			self.transparency_available,
			self.messaging.transparency,
			self.messaging.blur,
		);
		if effects != ui::design::default_window_effects() {
			ui::design::set_window_effects(effects.0, effects.1, effects.2);
			ui::design::apply(ctx);
			ctx.request_repaint();
		}
	}
	/// Clip the finished frame to a rounded window shape for the custom Linux title bar.
	#[cfg(target_os = "linux")]
	fn round_window_corners(&self, ctx: &egui::Context, frame: &eframe::Frame) {
		if !self.messaging.uses_custom_title_bar()
			|| viewport_is_square(ctx)
			|| !self.window_transparent
		{
			return;
		}
		let Some(state) = frame.wgpu_render_state() else {
			return;
		};
		// Debug is the topmost order, above popups and tooltips; a bare layer there is also
		// drained after the Debug areas. The radius is in native pixels so it ignores the UI
		// zoom, like the blur region, which is in surface (logical) pixels.
		let radius = round_corners::RADIUS * self.window.scale_factor() as f32;
		ctx.layer_painter(egui::LayerId::new(
			egui::Order::Debug,
			egui::Id::unique("serein-round-corners"),
		))
		.add(round_corners::Mask::callback(
			ctx.viewport_rect(),
			state.target_format,
			radius,
		));
	}
	fn sync_window_effects(&mut self, ctx: &egui::Context) {
		let effects = ui::design::window_effects();
		let user_transparent = self.transparency_available && effects_transparent();
		// The custom Linux title bar keeps alpha only while floating so its rounded corners clip
		// cleanly; maximized/fullscreen/native-decoration windows stay opaque for direct scanout.
		let custom_alpha = {
			#[cfg(target_os = "linux")]
			{
				self.messaging.uses_custom_title_bar() && !viewport_is_square(ctx)
			}
			#[cfg(not(target_os = "linux"))]
			{
				let _ = ctx;
				false
			}
		};
		let transparent = user_transparent || custom_alpha;
		if transparent != self.window_transparent {
			self.window.set_transparent(transparent);
			self.window_transparent = transparent;
		}
		if !self.transparency_available {
			return;
		}
		if let Some(window_blur) = &mut self.window_blur {
			if window_blur.clear_surface() {
				ctx.request_repaint();
			}
			#[cfg(target_os = "linux")]
			{
				let shape = custom_alpha.then(|| {
					let size = self
						.window
						.inner_size()
						.to_logical::<f64>(self.window.scale_factor());
					[
						size.width.round() as i32,
						size.height.round() as i32,
						round_corners::RADIUS as i32,
					]
				});
				window_blur.set_rounded_shape(shape);
			}
			// Only the user's own effect settings enable blur, not the custom title bar's alpha.
			window_blur.set_enabled(effects_transparent() && effects.2 > 0);
		}
	}
	/// Frame period of the display the window is on; egui otherwise assumes 60 Hz.
	fn frame_period(&self) -> Option<Duration> {
		self.monitor_period
	}
	fn refresh_monitor(&mut self) -> Option<Duration> {
		let monitor = self.window.current_monitor()?;
		// A plugin window size keeps its own minimum until the user's placement returns.
		if !self.plugin_size.active() {
			app_settings::update_window_minimum(
				self.window.as_ref(),
				&monitor,
				&mut self.window_minimum,
			);
		}
		let millihertz = monitor.refresh_rate_millihertz()?;
		(1_000..=1_000_000)
			.contains(&millihertz)
			.then(|| Duration::from_secs_f64(1000.0 / f64::from(millihertz)))
	}
}
/// Which players a logic pass stops. Signing out, hiding to the tray and closing
/// end every player; minimizing ends only video, whose frames nobody sees, while
/// attachment audio keeps playing like a call does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MediaStop {
	Everything,
	VideoOnly,
	Nothing,
}

fn media_stop(active: bool, hidden_or_closing: bool, minimized: bool) -> MediaStop {
	if !active || hidden_or_closing {
		MediaStop::Everything
	} else if minimized {
		MediaStop::VideoOnly
	} else {
		MediaStop::Nothing
	}
}

/// Whether the audio player's message still renders the card the timeline would: a retained
/// deleted message keeps its card and playback, while a removed row, an edited-away
/// attachment or an edited-away SoundCloud link does not.
fn audio_attachment_rendered(
	state: &State,
	channel: model::Id,
	id: model::Id,
	attachment: &model::Attachment,
	origin: ui::AudioOrigin,
) -> bool {
	// A thread's starter is drawn like a timeline message but is kept outside the timeline.
	let message = state
		.timeline
		.get_display(id)
		.or_else(|| state.thread_starter().filter(|message| message.id == id));
	message.is_some_and(|message| {
		message.channel == channel
			&& match origin {
				ui::AudioOrigin::Attachment => message.attachments.contains(attachment),
				ui::AudioOrigin::Sound => false,
				// The card is derived again from the message, so an edited or suppressed
				// embed ends playback like a removed attachment.
				ui::AudioOrigin::Embed => {
					!message.embeds_suppressed
						&& message.embeds.iter().any(|embed| {
							ui::soundcloud_track(embed)
								.or_else(|| ui::audio_link(embed))
								.is_some_and(|clip| clip == *attachment)
						})
				}
			}
	})
}

#[cfg(target_os = "linux")]
fn viewport_is_square(ctx: &egui::Context) -> bool {
	ctx.input(|i| {
		i.viewport().maximized.unwrap_or(false) || i.viewport().fullscreen.unwrap_or(false)
	})
}

/// Whether the user's transparency settings, not just the rounded-corner mask, show through.
fn effects_transparent() -> bool {
	let (enabled, transparency, _) = ui::design::window_effects();
	enabled && transparency > 0
}
fn paint_only_requester(frame: &eframe::Frame) -> Option<eframe::PaintOnlyRequester> {
	// `--demo-full-repaints` keeps a repaint per picture, to measure against.
	static FULL_REPAINTS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
	let full_repaints = cfg!(feature = "demo")
		&& *FULL_REPAINTS.get_or_init(|| std::env::args().any(|arg| arg == "--demo-full-repaints"));
	frame.paint_only_requester().filter(|_| !full_repaints)
}

/// `--demo-press=x,y;x,y:right;x,y:hover` plays pointer presses into the offline preview, so
/// menus and split panes can be captured without a real pointer over the window. `x,y:hold`
/// presses without releasing: a drag that later steps move. `:up` turns the wheel 60 points back.
#[cfg(feature = "demo")]
mod demo_press {
	use eframe::egui;
	use std::sync::OnceLock;

	/// Seconds before the first press and between presses.
	const START: f64 = 1.2;
	const STEP: f64 = 0.5;

	type Press = (egui::Pos2, Option<egui::PointerButton>, bool);

	fn script() -> &'static [Press] {
		static SCRIPT: OnceLock<Vec<Press>> = OnceLock::new();
		SCRIPT.get_or_init(|| {
			std::env::args()
				.find_map(|arg| arg.strip_prefix("--demo-press=").map(str::to_owned))
				.unwrap_or_default()
				.split(';')
				.filter_map(|step| {
					let (at, kind) = step.split_once(':').unwrap_or((step, ""));
					let (x, y) = at.split_once(',')?;
					let button = match kind {
						"right" => Some(egui::PointerButton::Secondary),
						"hover" | "up" => None,
						_ => Some(egui::PointerButton::Primary),
					};
					Some((
						egui::pos2(x.parse().ok()?, y.parse().ok()?),
						button,
						matches!(kind, "hold" | "up"),
					))
				})
				.collect()
		})
	}

	pub(super) fn inject(ctx: &egui::Context, input: &mut egui::RawInput) {
		let script = script();
		if script.is_empty() {
			return;
		}
		// The captured window must look focused, and a real pointer must not disturb it.
		input.focused = true;
		input.events.retain(|event| {
			!matches!(
				event,
				egui::Event::PointerMoved(_)
					| egui::Event::PointerGone
					| egui::Event::PointerButton { .. }
					| egui::Event::WindowFocused(_)
			)
		});
		// A request made before the pass begins is dropped with it, so an idle window needs a waker.
		static WAKER: std::sync::Once = std::sync::Once::new();
		WAKER.call_once(|| {
			let ctx = ctx.clone();
			std::thread::spawn(move || {
				for _ in 0..600 {
					std::thread::sleep(std::time::Duration::from_millis(20));
					ctx.request_repaint();
				}
			});
		});
		let id = egui::Id::unique("demo-press");
		let now = input.time.unwrap_or_default();
		let (began, played) = ctx.data(|d| d.get_temp(id)).unwrap_or((now, 0_usize));
		let due = now - began - START;
		let mut next = played;
		// Every press takes three phases, so it reads as move, press and release.
		if next < script.len() * 3 && due >= (next / 3) as f64 * STEP + (next % 3) as f64 * 0.08 {
			let (pos, button, hold) = script[next / 3];
			input.events.push(egui::Event::PointerMoved(pos));
			if hold && button.is_none() && next % 3 == 1 {
				input.events.push(egui::Event::MouseWheel {
					unit: egui::MouseWheelUnit::Point,
					delta: egui::vec2(0.0, 60.0),
					source: egui::MouseWheelSource::Unknown,
					phase: egui::TouchPhase::Move,
					modifiers: Default::default(),
				});
			}
			if next % 3 > 0
				&& !(hold && next % 3 == 2)
				&& let Some(button) = button
			{
				input.events.push(egui::Event::PointerButton {
					pos,
					button,
					pressed: next % 3 == 1,
					modifiers: Default::default(),
				});
			}
			next += 1;
		}
		ctx.data_mut(|d| d.insert_temp(id, (began, next)));
	}
}

impl Desktop {
	/// Drains links that arrived before the signed-in UI was ready. While the session is not
	/// authenticated and connected, the head stays queued and later links wait behind it.
	fn open_pending_deep_link(&mut self, ctx: &egui::Context, commands: &mut Vec<Command>) {
		let ready = self.state.demo
			|| (self.state.auth == AuthState::Authenticated && self.state.gateway_connected);
		// One link per frame, and never behind an unresolved channel lookup: a second link
		// would clear the first destination before its read settles. A pending channel action
		// can also refuse the one bounded read a new link needs while `link_resolution` is
		// idle, which would silently drop the URL — so wait for the action slot to free too.
		// The platform queue is bounded, so leaving the URL there cannot grow memory.
		if !ready
			|| self.state.link_resolution.awaiting().is_some()
			|| self.state.channel_action_pending()
		{
			return;
		}
		let Some(url) = platform::deep_link::take() else {
			return;
		};
		let before = commands.len();
		commands.extend(self.messaging.open_deep_link(&url, &mut self.state));
		if commands.len() == before {
			// A no-op link (already selected/retargeted) produces no command that would wake
			// the next queued link; request another pass to keep draining in order.
			ctx.request_repaint();
		}
	}
}

impl eframe::App for Desktop {
	fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
		if self.window_transparent && effects_transparent() {
			egui::Color32::TRANSPARENT.to_normalized_gamma_f32()
		} else {
			// Opaque windows need opaque pixels too, including uncovered panel corners. A
			// window transparent only for the rounded-corner mask stays opaque inside it.
			visuals.panel_fill.to_opaque().to_normalized_gamma_f32()
		}
	}
	fn persist_egui_memory(&self) -> bool {
		false
	}
	fn repaint_on_device_event(&mut self, event: &winit::event::DeviceEvent) -> Option<bool> {
		// Raw motion duplicates the window's cursor events, which still repaint for hover;
		// Serein never reads it (`PointerState::motion`).
		matches!(event, winit::event::DeviceEvent::MouseMotion { .. }).then_some(false)
	}
	fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
		#[cfg(feature = "demo")]
		if self.state.demo {
			demo_press::inject(ctx, raw_input);
		}
		#[cfg(target_os = "windows")]
		{
			let typed = self.alt_codes.take();
			if raw_input.focused {
				alt_codes::insert(&mut raw_input.events, typed);
			}
		}
		let mut restart = false;
		if raw_input.focused && !self.fixture_only && !self.state.demo {
			raw_input.events.retain(|event| {
				if let egui::Event::Key {
					key: egui::Key::R,
					pressed: true,
					repeat,
					modifiers,
					..
				} = event
					&& modifiers.matches_exact(egui::Modifiers::COMMAND)
				{
					restart |= !*repeat;
					false
				} else {
					true
				}
			});
		}
		if restart {
			self.request_app_restart(ctx);
		}
		// Before the pass begins, so the whole frame resolves System to the same theme.
		self.sync_system_theme(ctx);
		self.sync_reduced_motion(ctx);
		if self.maximize_after_show
			&& self.window.is_visible() == Some(true)
			&& !self.plugin_size.active()
		{
			self.maximize_after_show = false;
			self.window.set_maximized(true);
		}
		// Only this frame's sample may schedule the next placement wake.
		self.geometry_rest.begin_frame();
		// Read native size independently of viewport rectangles: Wayland has no global position,
		// so egui-winit cannot supply either rectangle there. Native scale excludes egui zoom.
		if !self.fixture_only
			&& !self.state.demo
			&& self.app_settings.loaded
			&& !self.maximize_after_show
			&& !self.plugin_size.active()
			&& let Some(viewport) = raw_input.viewports.get(&raw_input.viewport_id)
			&& viewport.minimized != Some(true)
			&& viewport.fullscreen != Some(true)
			&& !viewport.close_requested()
			&& self.window.is_visible() != Some(false)
		{
			// While maximized, keep the normal geometry so un-maximizing after a restart returns to it.
			let geometry = if viewport.maximized == Some(true) {
				self.geometry_rest
					.maximized_geometry(self.app_settings.current.window_geometry)
			} else {
				let size = self
					.window
					.inner_size()
					.to_logical::<u32>(self.window.scale_factor());
				local_store::WindowGeometry {
					size: [size.width, size.height],
					position: self
						.window
						.outer_position()
						.ok()
						.map(|position| [position.x, position.y]),
					maximized: false,
				}
			};
			if geometry.is_valid() {
				match self.geometry_rest.observe(
					geometry,
					self.app_settings.current.window_geometry,
					std::time::Instant::now(),
				) {
					app_settings::Observation::Saved | app_settings::Observation::Pending => {}
					app_settings::Observation::Commit => {
						self.app_settings.current.window_geometry = Some(geometry);
						self.app_settings.state.dirty = true;
					}
				}
			}
		} else if !self.fixture_only && !self.state.demo && self.app_settings.loaded {
			// A window that closes or hides before it rests still keeps its last placement.
			if let Some(geometry) = self.geometry_rest.take_pending() {
				self.app_settings.current.window_geometry = Some(geometry);
				self.app_settings.state.dirty = true;
			}
		}
		// Monitor size also detects Wayland moves without a global window position. A focus change
		// re-reads the refresh rate as well: display settings change it without moving the window.
		if let Some(viewport) = raw_input.viewports.get(&raw_input.viewport_id) {
			let geometry = (
				viewport.outer_rect,
				viewport.native_pixels_per_point,
				viewport.monitor_size,
				raw_input.focused,
			);
			if self.monitor_geometry != Some(geometry) {
				self.monitor_geometry = Some(geometry);
				self.monitor_period = self.refresh_monitor();
			}
		}
		// The client identity says whether the app is in use: focused, or in a connected call.
		discord_gateway::set_activity(
			raw_input.focused,
			self.state
				.voice
				.active
				.as_ref()
				.is_some_and(|call| matches!(call.phase, client_core::voice::Phase::Connected)),
		);
		if let Some(period) = self.frame_period() {
			raw_input.predicted_dt = period.as_secs_f32();
		}
		let track = self.messaging.tracking_pointer(ctx);
		let intercepted = self.pointer.intercept(
			raw_input,
			&self.window,
			ctx.pixels_per_point(),
			track,
			|button| self.messaging.button_claimed(button),
			self.messaging.middle_click_pastes(),
		);
		self.messaging.middle_button(intercepted.middle);
		self.messaging.side_buttons(intercepted.side);
		if track
			&& let Some(egui::Event::PointerMoved(pos)) = raw_input.events.last()
			&& !ctx.content_rect().contains(*pos)
		{
			ctx.request_repaint();
		}
	}
	fn on_exit(&mut self) {
		// Last chance for a folder saved as the window closed: no later frame
		// queues preferences, so store the finished save's folder here.
		if let Some(folder) = self.downloads.take_saved_folder() {
			self.app_settings.remember_save_folder(folder);
		}
		if !self.fixture_only && !self.state.demo {
			self.app_settings.flush_on_exit();
		}
		diagnostics::record(
			diagnostics::Category::App,
			diagnostics::Level::Info,
			"exiting",
		);
		// The storage worker is not joined at exit, so the last navigation is written here.
		if !self.fixture_only
			&& self
				.cache
				.as_ref()
				.is_some_and(|cache| cache.history.allows(cache.history.epoch()))
			&& let Some(snapshot) = self.state.startup_cache()
			&& let Ok(data) = serde_json::to_vec(&snapshot)
			&& let Ok(mut store) = local_store::LocalStore::open_default()
		{
			let _ = store.save_startup(snapshot.account(), &data);
		}
		diagnostics::flush(std::time::Duration::from_millis(500));
		// Later launches start a new client instead of waking this one while it shuts down.
		self.instance.release();
		match self.updater.finish_restart() {
			Ok(false) if self.restart_on_exit => {
				let launched = std::env::current_exe().and_then(|executable| {
					#[cfg(target_os = "linux")]
					let executable = std::env::var_os("APPIMAGE")
						.map(std::path::PathBuf::from)
						.filter(|path| path.is_absolute())
						.unwrap_or(executable);
					std::process::Command::new(executable)
						.args(std::env::args_os().skip(1))
						.spawn()
				});
				if launched.is_err() {
					eprintln!("Could not relaunch Serein.");
				}
			}
			Err(_) => eprintln!(
				"Could not hand off the prepared update. The installed app was not replaced."
			),
			Ok(_) => {}
		}
	}
	/// One UI frame: pumps workers, expires challenges, renders and drains commands.
	/// Playing video and animated artwork update their textures in place and present
	/// the last pass's shapes again: no layout or tessellation per frame.
	fn paint_only(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) -> bool {
		// The demo's pending automatic pause is decided in the ui pass.
		if self.demo_video_autoplay.is_some()
			|| self.messaging.has_stream_window()
			|| !self.video.paint_only(self.messaging.video(), ctx)
			|| !self.voice.paint_only(ctx)
		{
			return false;
		}
		let (ok, next) = self
			.messaging
			.paint_only_animations(ctx, gpu_video::update_egui_texture);
		if !ok {
			return false;
		}
		if let Some(delay) = next
			&& let Some(presenter) = paint_only_requester(frame)
		{
			presenter.request_after(delay);
		}
		true
	}
	fn keep_paint(&self) -> bool {
		self.video.active() || self.voice.shows_video() || self.messaging.has_active_animations()
	}
	fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
		// Last frame's shapes are painted; video textures retired since then can go.
		gpu_video::collect();
		let presenter = paint_only_requester(frame);
		self.video.set_presenter(presenter.clone());
		self.voice.set_presenter(presenter);
		// `raw_input_hook` samples placements before the pass begins, where a requested repaint
		// can be dropped when the pass starts, so the frame that saves a resting one is asked here.
		// Every pass asks: a discarded pass's request would arrive stale and be ignored.
		if let Some(wake) = self.geometry_rest.wake() {
			ctx.request_repaint_after(wake);
		}
		if let Some(memory) = &mut self.memory_diagnostics {
			memory.sample(ctx, &self.messaging);
		}
		let search_focused = {
			#[cfg(feature = "demo")]
			{
				self.frame_metrics.sample.is_some() && self.messaging.friends_sample_focused(ctx)
			}
			#[cfg(not(feature = "demo"))]
			{
				false
			}
		};
		self.frame_metrics.begin(ctx, search_focused);
		self.startup.sync(
			ctx,
			&self.runtime,
			&mut self.messaging,
			self.fixture_only || self.state.demo,
		);
		self.messaging.sync_reading_zoom(ctx);
		self.poll(ctx);
		// Here too, not only in `ui`: a timed status must end while the window is minimized or
		// hidden, when eframe runs only `logic`.
		self.sync_own_presence(ctx);
		if !self.fixture_only {
			self.spelling.sync(&mut self.messaging);
		}
		self.translation.sync(ctx, &mut self.messaging);
		#[cfg(feature = "demo")]
		if self.demo_loading {
			self.hold_demo_loading();
		}
		// Here, not in `ui`: a connection made while hidden in the tray must still go idle.
		if let Some(connection) = &mut self.connection {
			// shortcut: the timeout is read once per connection; a change made on another
			// device is picked up on the next connect, not live.
			if connection.idle_timeout.has_changed().unwrap_or(false) {
				if let Some(secs) = *connection.idle_timeout.borrow_and_update() {
					connection.idle_timeout_synced = Some(secs);
					self.messaging.idle_timeout_secs = secs;
				}
			} else if let Some(synced) = connection.idle_timeout_synced
				&& synced != self.messaging.idle_timeout_secs
			{
				connection.idle_timeout_synced = Some(self.messaging.idle_timeout_secs);
				connection
					.idle_timeout_edits
					.send_replace(Some(self.messaging.idle_timeout_secs));
			}
			self.messaging.idle_timeout_status =
				connection.idle_timeout_error.borrow().unwrap_or_default();
			// Not during voice calls (a failed call waiting to be dismissed is not one): the
			// poller treats `None` as off.
			let in_call = self
				.state
				.voice
				.active
				.as_ref()
				.is_some_and(|call| call.phase != client_core::voice::Phase::Failed);
			let timeout = (self.messaging.auto_idle && !in_call)
				.then(|| Duration::from_secs(self.messaging.idle_timeout().into()));
			connection
				.auto_idle
				.send_if_modified(|current| std::mem::replace(current, timeout) != timeout);
		}
		self.messaging.auto_idle_active = self
			.connection
			.as_ref()
			.is_some_and(|connection| *connection.afk.borrow());
		self.sync_fonts(ctx);
		// Raw focus follows the window even while it is hidden and runs no UI pass.
		self.hotkeys.set_activity(
			ctx.input(|input| input.raw.focused),
			// Only a text field makes a held key typing; a focused button must not end a hold.
			ctx.text_edit_focused(),
			self.state.voice.active.is_some(),
		);
		self.hotkeys.sync(
			&self.messaging.keybinds,
			self.messaging.voice_push_to_talk,
			&self.runtime,
		);
		self.messaging.global_keybind_status = self.hotkeys.status();
		let voice_toggles = self.hotkeys.take_toggle_pending()
			| self
				.messaging
				.voice_toggle_pressed(ctx, |action, chord| self.hotkeys.is_global(action, chord));
		self.toggle_voice(voice_toggles);
		if self.updater.sync(
			ctx,
			&self.runtime,
			&mut self.messaging.updates,
			!cfg!(debug_assertions)
				&& !self.fixture_only
				&& !self.state.demo
				&& (self.app_settings.loaded || self.app_settings.state.touched),
		) {
			// Installing needs a real exit, so this close must not stop at the tray.
			self.tray_window.quit(ctx);
		}
		self.state.expire_interaction(std::time::Instant::now());
		if self.state.interactions.busy() {
			ctx.request_repaint_after(Duration::from_millis(250));
		}
		self.poll_interaction_files(ctx);
		self.poll_slash_files(ctx);
		self.state.expire_verification();
		if self.state.verification().is_some() {
			ctx.request_repaint_after(Duration::from_secs(1));
		}
		if self.login.is_some()
			|| self.state.auth != AuthState::Authenticated
			|| ctx.input(|input| input.viewport().close_requested())
		{
			self.captcha.close();
			self.messaging.verification.active = false;
		}
		self.extensions.tick(
			&mut self.state,
			&mut self.messaging,
			ctx,
			&self.runtime,
			&self.window,
			self.fixture_only,
		);
		if !self.fixture_only {
			let (auth, runtime) = (&mut self.proxy_auth, &self.runtime);
			self.network.tick(
				&mut self.messaging,
				runtime.handle(),
				ctx,
				|endpoint, form| auth.tick(endpoint, form, runtime, ctx, false),
			);
		}
		self.sync_customization(ctx);
		#[cfg(feature = "demo")]
		if self.demo_typing
			&& let Some(channel) = self.state.selected
		{
			let wall = std::time::SystemTime::now();
			let timestamp = wall
				.duration_since(std::time::UNIX_EPOCH)
				.map(|age| age.as_secs())
				.unwrap_or_default();
			for user in [2, 3] {
				self.state.observe_typing_at(
					client_core::typing::Signal {
						channel,
						user: model::Id(user),
						timestamp,
					},
					wall,
					std::time::Instant::now(),
				);
			}
		}
		let mut tray_events = Vec::with_capacity(8);
		if let Some(tray) = &mut self.tray {
			// The Linux worker can refill event bits while this frame consumes them.
			for _ in 0..8 {
				let Some(event) = tray.take_event() else {
					break;
				};
				tray_events.push(event);
			}
		}
		#[cfg(target_os = "linux")]
		let quitting = tray_events.iter().any(|event| {
			matches!(
				event,
				platform::tray::Event::Quit | platform::tray::Event::Restart
			)
		});
		for event in tray_events {
			match event {
				platform::tray::Event::Quit => {
					self.tray_window.quit(ctx);
				}
				platform::tray::Event::Restart => self.request_app_restart(ctx),
				platform::tray::Event::Show => self.tray_window.show(ctx),
				platform::tray::Event::ToggleMute => self.toggle_voice(1),
				platform::tray::Event::ToggleDeafen => self.toggle_voice(2),
				platform::tray::Event::Disconnect => {
					if !self.fixture_only
						&& let Some(command) = self.state.leave_call()
					{
						self.command(command);
					}
				}
				#[cfg(target_os = "linux")]
				platform::tray::Event::Minimize => {
					if !quitting {
						self.tray_window.minimize(ctx);
					}
				}
				platform::tray::Event::Unavailable => {
					#[cfg(target_os = "linux")]
					let keep = self
						.tray
						.as_ref()
						.is_some_and(platform::tray::Tray::is_recoverable);
					#[cfg(not(target_os = "linux"))]
					let keep = false;
					if !keep {
						self.tray = None;
						self.tray_error = Some(if cfg!(target_os = "linux") {
							"Tray unavailable. Start a StatusNotifier host, then toggle the tray off/on."
						} else {
							"Tray unavailable. The window will stay visible."
						});
					}
					self.tray_window.restore(ctx);
				}
			}
		}
		if self.instance.take_show_request() {
			self.tray_window.show(ctx);
		}
		#[cfg(target_os = "macos")]
		self.app_menu(ctx);
		// Like Discord, Ctrl+Q exits even when closing the window only hides it to the tray.
		// Windows reports AltGr as Ctrl+Alt, so AltGr+Q (@ on many layouts) must not quit.
		#[cfg(not(target_os = "macos"))]
		if ctx.input_mut(|input| {
			let quit = input.events.iter().position(|event| {
				matches!(event, egui::Event::Key {
					key: egui::Key::Q, pressed: true, repeat: false, modifiers, ..
				} if modifiers.command && !modifiers.alt)
			});
			quit.map(|index| input.events.remove(index)).is_some()
		}) {
			self.tray_window.quit(ctx);
		}
		let window_visible = self.window.is_visible();
		self.tray_window.logic(
			ctx,
			self.background_available(),
			window_visible.is_some(),
			window_visible,
		);
		if self.tray_window.hidden
			|| window_visible == Some(false)
			|| ctx.input(|input| input.viewport().visible() == Some(false))
		{
			// UI normally releases these after paint, which will not run until the window returns.
			let now = std::time::Instant::now();
			if let Some(at) = self.messaging.release_hidden_artwork(now) {
				ctx.request_repaint_after(at.saturating_duration_since(now));
			}
			self.reclaim_artwork_memory();
		}
		// The hide command lands after this frame, so the flag leads reported visibility.
		// Occlusion can occur during macOS fullscreen transitions; it is not a request
		// to stop playback (which would also restore the window out of fullscreen).
		// The tray's Minimize action parks the window where minimization does not
		// exist (Hyprland); it counts as minimized, not as hiding to the tray.
		let hidden_or_closing = (self.tray_window.hidden && !self.tray_window.tray_minimized)
			|| ctx.input(|input| input.viewport().close_requested());
		let minimized = self.tray_window.tray_minimized
			|| ctx.input(|input| input.viewport().minimized == Some(true));
		let active = self.state.user.is_some()
			&& (self.state.demo || self.state.auth == AuthState::Authenticated);
		match media_stop(active, hidden_or_closing, minimized) {
			MediaStop::Everything => {
				self.audio.stop();
				self.messaging.audio().stop();
				self.video.stop();
				self.messaging.video().stop();
			}
			// Minimizing keeps attachment audio playing, like a call does: the output
			// stream and its decode worker run without a visible window, and restoring
			// shows the indicator where the output clock reached. Video stops: its
			// frames are only useful on screen.
			MediaStop::VideoOnly => {
				self.video.stop();
				self.messaging.video().stop();
			}
			MediaStop::Nothing => {}
		}
		// A deletion or eviction applied in this logic pass must stop the audio the
		// same way a rendered card leaving view does; a minimized window runs no ui
		// pass to notice it. A retained deleted message keeps its card and playback.
		// Audio started from a search or pin card was never in the timeline, so its
		// absence there says nothing; the ui pass's visibility check covers it.
		let audio_origin = self.messaging.audio().origin;
		if self.audio_in_timeline
			&& self
				.messaging
				.audio()
				.active
				.as_ref()
				.is_some_and(|(channel, id, attachment)| {
					!audio_attachment_rendered(&self.state, *channel, *id, attachment, audio_origin)
				}) {
			self.audio.stop();
			self.messaging.audio().stop();
		}
		self.video.poll(self.messaging.video(), ctx);
		let audio = self.audio.poll();
		let player = self.messaging.audio();
		player.position = audio.position.as_secs_f64();
		player.duration = audio.duration.as_secs_f64();
		player.state = match audio.state {
			audio::State::Idle => ui::AudioState::Idle,
			audio::State::Loading => ui::AudioState::Loading,
			audio::State::Playing => ui::AudioState::Playing,
			audio::State::Paused => ui::AudioState::Paused,
			audio::State::Ended => ui::AudioState::Ended,
			audio::State::Failed(error) => ui::AudioState::Failed(error),
		};
		if self.state.auth != AuthState::Authenticated && !self.state.demo {
			self.notifications.clear();
		}
		if let Some(channel) = self.notifications.take_activation()
			&& self.state.auth == AuthState::Authenticated
		{
			self.tray_window.show(ctx);
			if let Some(command) = self.state.select(channel) {
				self.command(command);
			}
		}
		if let Some(alert) = self.notification_runtime.poll(
			&mut self.state,
			&mut self.messaging,
			&self.window,
			ctx,
			self.fixture_only,
		) {
			match alert {
				notification_runtime::Alert::Message {
					channel,
					title,
					body,
					avatar_key,
					image_path,
				} => {
					if self
						.notifications
						.notify_channel(channel, title, body, image_path)
						&& let Some(worker) = &self.avatars
					{
						worker.request_with_animation(avatar_key, false);
					}
				}
			}
		}
		let talking = self.messaging.voice_push_to_talk && self.state.voice.active.is_some();
		// The voice fixture holds push-to-talk synthetically; real keybinds are unchanged.
		#[cfg(feature = "demo")]
		let demo_held = self.demo_ptt_held;
		#[cfg(not(feature = "demo"))]
		let demo_held = false;
		let held = talking
			&& (self.messaging.push_to_talk_down(ctx)
				|| self.hotkeys.push_to_talk_down()
				|| demo_held);
		let now = std::time::Instant::now();
		let chords: Vec<_> = self
			.messaging
			.keybinds
			.chords(model::KeybindAction::PushToTalk)
			.cloned()
			.collect();
		let global = self.messaging.keybinds.global_enabled;
		let rebound = std::mem::replace(&mut self.ptt_chords, (global, chords)) != self.ptt_chords;
		// Rebinding, or typing in the composer over a keyboard hold, cancels it; only a real
		// release lingers. A mouse hold is not typing.
		let mouse_hold = self
			.ptt_chords
			.1
			.iter()
			.any(|chord| model::keybinds::is_mouse_button(&chord.key));
		let cancelled = rebound
			|| (!mouse_hold
				&& ctx.input(|input| input.raw.focused)
				&& ctx.egui_wants_keyboard_input());
		if held || cancelled {
			self.ptt_release = None;
		} else if self.messaging.voice_ptt_active && self.ptt_release.is_none() {
			// After automatic suppression moved to RNNoise the longer delay is gone, and
			// holding the microphone open for it would transmit sound from after the release.
			let suppression = self.messaging.voice_processing.effective().suppression;
			let fell_back = suppression == model::voice_settings::NoiseSuppression::Auto
				&& self.messaging.voice_suppression_fell_back;
			let extra = if fell_back {
				Duration::ZERO
			} else {
				suppression.extra_delay()
			};
			let release = self.messaging.keybinds.push_to_talk_release();
			self.ptt_release = Some(now + release + extra);
		}
		// Like Discord, transmission lingers for the release delay so a word is not clipped.
		let lingering = talking && self.ptt_release.is_some_and(|until| until > now);
		match self.ptt_release {
			Some(until) if lingering => ctx.request_repaint_after(until - now),
			_ => self.ptt_release = None,
		}
		self.messaging.voice_ptt_active = held || lingering;
		self.notification_runtime.ptt(
			self.messaging.voice_push_to_talk,
			!self.fixture_only
				&& !self.state.demo
				&& self.state.auth == AuthState::Authenticated
				&& self.state.voice.active.as_ref().is_some_and(|call| {
					matches!(
						call.phase,
						client_core::voice::Phase::Connected | client_core::voice::Phase::Waiting
					)
				}),
			self.messaging.voice_ptt_active,
			self.messaging.notification_options,
			ctx,
		);
		self.messaging.voice_ptm_active = self.state.voice.active.is_some()
			&& (self.messaging.push_to_mute_down(ctx) || self.hotkeys.push_to_mute_down());
		if self.state.auth == AuthState::Authenticated || self.state.demo {
			self.poll_voice(ctx);
		} else {
			self.voice.stop();
		}
		self.sync_tray(ctx);
		if self.state.voice.active.is_some() {
			// Speaking, notices, remote video, devices, hotkeys and deadlines each wake the UI
			// themselves; this heartbeat only bounds a missed wake, so a call does not repaint at 20 Hz.
			ctx.request_repaint_after(std::time::Duration::from_secs(1));
		}
		if self.gsync.swap(false, std::sync::atomic::Ordering::Relaxed) {
			self.messaging.gsync_detected = true;
		}
		// Variable refresh rate displays follow the focused window's presents, so redrawing only on
		// change swings them between their limits and flickers (#889). The opt-in steady rate asks
		// for the next frame within half a refresh: a Fifo present blocks until the next refresh
		// anyway, and a surface that stops blocking (locked or occluded) cannot spin a core.
		if self.messaging.steady_refresh_rate
			&& ctx.input(|input| {
				input.focused
					&& input.viewport().minimized != Some(true)
					&& input.viewport().occluded != Some(true)
			}) {
			ctx.request_repaint_after(self.frame_period().unwrap_or(Duration::from_millis(16)) / 2);
		}
	}

	fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
		let ctx = ui.ctx().clone();
		#[cfg(feature = "demo")]
		if let Some(evidence) = self.demo_translation_evidence.as_mut() {
			evidence.tick(&ctx);
		}
		self.messaging.begin_animation_pass(
			ctx.cumulative_pass_nr(),
			paint_only_requester(frame).is_some(),
		);
		let title_bar_height = if self.login.is_some() {
			platform::LOGIN_HEADER_HEIGHT
		} else if self.state.user.is_some() {
			ui::design::TITLE_BAR_HEIGHT
		} else {
			sign_in::SIGN_IN_HEADER_HEIGHT
		};
		self.tray_window.ui(&ctx);
		// Change native hints before drawing, so the clear color and panel alpha
		// agree for the whole frame. OS calls happen only when an effect changes.
		self.sync_window_effects(&ctx);
		let (close_requested, dropped) = ctx.input_mut(|input| {
			(
				input.viewport().close_requested(),
				std::mem::take(&mut input.raw.dropped_files),
			)
		});
		ui::design::paint_backdrop(&ctx);
		// A history page loading while browsing must not refuse a paste or drop.
		let upload_allowed = self.state.user.is_some()
			&& self.state.gateway_connected
			&& self.state.freshness != model::Freshness::Unavailable;
		// A forum container carries its own attachment permission for a post's first message.
		let can_attach = self.state.selected.is_some_and(|channel| {
			self.state.can_attach(channel) || self.state.can_attach_post(channel)
		});
		if let Some(paste) = &self.clipboard
			&& let Some(result) = paste.poll()
		{
			if paste.generation == self.state.generation
				&& Some(paste.channel) == self.state.selected
				&& self.state.user.is_some()
				&& !self.messaging.has_edit_in(self.state.selected)
			{
				match result {
					Ok(clipboard::Content::Text(text))
						if upload_allowed && can_attach && {
							let draft = self
								.state
								.drafts
								.get(&paste.channel)
								.map_or("", String::as_str);
							model::message_options::content(draft).0.chars().count()
								+ text.chars().count()
								> self.state.content_limit()
						} =>
					{
						// Text that cannot fit one message is attached as `message.txt`, like Discord.
						if let Err(error) =
							discord_api::upload::Source::pasted_text(text).and_then(|source| {
								self.uploads.select_pasted(
									paste.generation,
									paste.channel,
									vec![source],
									self.runtime.handle(),
									&ctx,
								)
							}) {
							self.messaging.toasts.push(ui::design::Level::Error, error);
						}
					}
					Ok(clipboard::Content::Text(text)) => {
						self.messaging.pasted_text = Some((paste.channel, paste.target, text));
					}
					Ok(clipboard::Content::File(source)) if upload_allowed && can_attach => {
						if let Err(error) = self.uploads.select_pasted(
							paste.generation,
							paste.channel,
							source,
							self.runtime.handle(),
							&ctx,
						) {
							self.messaging.toasts.push(ui::design::Level::Error, error);
						}
					}
					Ok(clipboard::Content::File(..)) => self.messaging.toasts.push(
						ui::design::Level::Error,
						"Attaching files is unavailable here",
					),
					Err(error) => self.messaging.toasts.push(ui::design::Level::Error, error),
				}
			}
			self.clipboard = None;
		}
		if !can_attach {
			self.uploads.attach_denied();
		}
		let state = &self.state;
		self.uploads.follow_conversation(
			state.generation,
			state.selected,
			state.user.is_some() && state.gateway_connected,
			|channel| state.can_view(channel),
		);
		self.uploads.anonymise_names = self
			.messaging
			.interface_tweak_on(::extensions::InterfaceTweak::AnonymousUploadNames);
		self.uploads.poll(
			self.state.generation,
			self.state.selected,
			self.state.user.is_some() && self.state.gateway_connected,
			&ctx,
		);
		// A dismissed, expired or refused check releases the upload still waiting on it, so
		// its message is reported as not sent instead of holding the composer.
		if self.uploads.verifying().is_some_and(|nonce| {
			!self
				.state
				.pending
				.iter()
				.any(|p| p.nonce == nonce && p.delivery == Delivery::Sending)
		}) {
			self.uploads.cancel_transfer();
		}
		if let Some(command) = self.uploads.image_send(&mut self.state, can_attach)
			&& !self.state.demo
		{
			// Explicit artwork Send finishes asynchronously; retain its prepared thumbnails.
			self.messaging.attachment_previews = self.uploads.previews();
			self.messaging.attachment_files = self.uploads.files();
			self.messaging.attachment_keys = self.uploads.selection_keys();
			self.messaging.attachment_spoilers = self.uploads.spoilers();
			self.messaging.stage_pending_upload(&ctx, &command);
			if let Command::Send { channel, .. } = &command {
				self.messaging.draft_changes.push(*channel);
			}
			self.command(command);
		}
		// Move native handles once; never load dropped bytes on the rendering thread.
		if !dropped.is_empty() {
			if self.messaging.accepts_server_emoji_drops() {
				let paths: Vec<_> = dropped
					.into_iter()
					.take(11)
					.map(|file| file.path().to_path_buf())
					.collect();
				if !paths.is_empty() {
					self.messaging.queue_server_emoji_drop(paths);
				}
			} else if upload_allowed
				&& can_attach
				&& self.login.is_none()
				&& !self.confirming_logout
				&& !self.messaging.has_edit_in(self.state.selected)
				&& !self.downloads.is_active()
				&& let Some(channel) = self.state.selected
			{
				if let Err(error) = self.uploads.start_drop(
					self.state.generation,
					channel,
					self.runtime.handle(),
					&ctx,
					dropped,
				) {
					self.messaging.toasts.push(ui::design::Level::Error, error);
				}
			} else {
				self.messaging.toasts.push(
					ui::design::Level::Error,
					"File not attached; return to a connected conversation and drop it again",
				);
			}
		}
		// Offline fixtures may stage a synthetic attachment without any upload selection.
		if !self.state.demo || self.uploads.selection().is_some() {
			self.uploads.sync_tray(&mut self.messaging);
		}
		// Validate identity before any decode request after navigation or selection changes.
		self.messaging.validate_attachment_view(&self.state);
		// One staged image can be looked at full size; its decode runs off the render thread.
		if let Some(index) = self.messaging.attachment_view_open {
			self.uploads
				.request_view(index, self.runtime.handle(), &ctx);
			// Pending is `None` too, so a file replaced at this index never shows the old pixels.
			self.messaging.attachment_view_image = self
				.uploads
				.view_image(index)
				.map(|decoded| (index, decoded));
		} else {
			self.uploads.cancel_view();
			self.messaging.attachment_view_image = None;
		}
		self.messaging
			.external_upload
			.progress(self.uploads.public_progress());
		if let Some(result) = self.uploads.take_public_result() {
			self.messaging.external_upload.complete(result);
		}
		// An upload only holds the composer of the channel it was sent from; another
		// channel stays usable, and an attachment send there is refused by `take_source`.
		let sent_elsewhere = self
			.uploads
			.sent_from_elsewhere(self.state.generation, self.state.selected);
		let uploads_busy = if sent_elsewhere {
			self.uploads.busy_apart_from_transfer()
		} else {
			self.uploads.busy()
		};
		self.messaging.upload_busy = uploads_busy || self.clipboard.is_some();
		self.messaging.upload_sent_elsewhere = sent_elsewhere;
		self.messaging.attach_busy = !self.uploads.accepting();
		self.messaging.attachment_loading = self.uploads.loading();
		if let Some(notice) = self.uploads.take_notice() {
			self.messaging.toasts.push(ui::design::Level::Error, notice);
		}
		if !self.state.demo {
			let (progress, sending) = self.uploads.transfer_progress();
			self.messaging.update_upload_progress(progress, sending);
		}
		if self.state.user.is_none() {
			self.downloads.cancel();
		}

		let download_status = match self.downloads.poll() {
			downloads::Status::Idle | downloads::Status::Choosing => String::new(),
			downloads::Status::Downloading { total: 0, .. } => "Loading image…".into(),
			downloads::Status::Downloading { received, total } => {
				format!("Downloading: {} / {} KiB", received / 1024, total / 1024)
			}
			downloads::Status::Saved | downloads::Status::Cancelled | downloads::Status::Copied => {
				String::new()
			}
			downloads::Status::Failed(error) => (*error).into(),
		};
		// After the poll, so a save it reports as finished has already left its folder.
		if let Some(folder) = self.downloads.take_saved_folder() {
			self.app_settings.remember_save_folder(folder);
		}
		self.messaging.downloads().active = self.downloads.is_active();
		self.messaging.downloads().status = download_status;
		if close_requested && self.extensions.cleanup_pending() {
			self.extension_close_pending = true;
			ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
		}
		if self.extension_close_pending && !self.extensions.cleanup_pending() {
			self.extension_close_pending = false;
			ctx.send_viewport_cmd(egui::ViewportCommand::Close);
		}
		if close_requested {
			self.downloads.cancel();
		}
		if close_requested && self.downloads.is_active() {
			self.download_close_pending = true;
			ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
		}
		if self.download_close_pending && !self.downloads.is_active() {
			self.download_close_pending = false;
			ctx.send_viewport_cmd(egui::ViewportCommand::Close);
		}
		self.poll_avatars(&ctx);
		if let Some((scope, result)) = self.group_icon.poll(&self.state) {
			self.messaging.accept_group_icon(&ctx, scope, result);
		}
		if let Some((scope, result)) = self
			.create_server_icon
			.poll_scoped(self.state.generation, |_| true)
		{
			self.messaging
				.accept_create_server_icon(&ctx, scope, result);
		}
		let own_user = |user: model::Id| self.state.user.as_ref().is_some_and(|own| own.id == user);
		if let Some((scope, result)) = self
			.profile_avatar
			.poll_scoped(self.state.generation, own_user)
		{
			self.messaging.frame_profile_picture(&ctx, scope, result);
		}
		if let Some((scope, result)) = self
			.profile_crop
			.poll_scoped(self.state.generation, own_user)
		{
			self.messaging.accept_profile_picture(&ctx, scope, result);
		}
		if let Some((scope, result)) = self.server_icon.poll_server(&self.state) {
			self.messaging.accept_server_icon(&ctx, scope, result);
		}
		if let Some((_, result)) = self.role_icon.poll_scoped(self.state.generation, |guild| {
			self.role_icon_scope.is_some_and(|scope| {
				scope.1 == guild
					&& self.state.server_admin.guild == Some(guild)
					&& self.state.can_edit_role_icon(guild, scope.2)
			})
		}) && let Some(scope) = self.role_icon_scope.take()
		{
			self.messaging.accept_server_role_icon(&ctx, scope, result);
		}

		if let Some((scope, result)) = self.emoji_upload.poll(self.state.generation, |guild| {
			self.state.server_admin.guild == Some(guild) && self.state.can_create_guild_emoji(guild)
		}) {
			self.messaging.accept_server_emojis(&ctx, scope, result);
		}
		if let Some((scope, result)) = self.sticker_upload.poll(self.state.generation, |guild| {
			self.state.server_admin.guild == Some(guild)
				&& self.state.can_create_guild_sticker(guild)
		}) {
			self.messaging.accept_server_sticker(&ctx, scope, result);
		}
		if let Some((scope, kind, result)) =
			self.server_upload.poll(self.state.generation, |guild| {
				self.messaging.accepts_server_file(guild)
			}) {
			self.messaging.accept_server_file(&ctx, scope, kind, result);
		}
		self.messaging.voice_available = true;
		// Quitting never asks: drafts are saved as they are typed and unfinished uploads are
		// dropped. Only removals that protect logged-out or deleted data hold the window open.
		if close_requested && !self.close_approved && !self.tray_window.system_close() {
			if self.forgetting || self.cache_clears.pending() {
				ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
				self.close_after_cleanup = true;
			} else {
				self.close_approved = true;
				self.uploads.cancel();
			}
		}
		if self.close_after_cleanup && !self.forgetting && !self.cache_clears.pending() {
			self.close_after_cleanup = false;
			self.close_approved = true;
			self.uploads.cancel();
			ctx.send_viewport_cmd(egui::ViewportCommand::Close);
		}
		// The window size the interface layout shown this frame asks for.
		let mut interface_size = None;
		if self.login.is_some() {
			let p = ui::design::palette(ui);
			egui::Panel::top("login-header")
				.exact_size(platform::LOGIN_HEADER_HEIGHT)
				.show_separator_line(false)
				.frame(
					egui::Frame::NONE
						.fill(ui::design::window_palette(ui).surface)
						.stroke(egui::Stroke::new(1.0, p.border))
						.inner_margin(egui::Margin {
							left: 16,
							right: if (ui::design::WINDOW_CONTROLS_WIDTH > 0.0
								|| self.messaging.uses_custom_title_bar())
								&& !self.messaging.uses_native_title_bar()
							{
								0
							} else {
								16
							},
							top: 0,
							bottom: 0,
						}),
				)
				.show(ui, |ui| {
					if !self.messaging.uses_native_title_bar() {
						ui::design::window_drag(ui, ui.max_rect());
					}
					ui.horizontal_centered(|ui| {
						ui.add_space(self.traffic_light_inset());
						let (rect, _) =
							ui.allocate_exact_size(egui::vec2(32.0, 32.0), egui::Sense::hover());
						ui.painter().rect_filled(rect, 8, p.accent);
						ui::icons::paint(
							ui.painter(),
							ui::icons::Icon::Serein,
							rect.shrink(7.0),
							p.accent_text,
						);
						ui.add_space(4.0);
						ui.vertical(|ui| {
							ui.spacing_mut().item_spacing.y = 1.0;
							ui.label(
								ui::design::semibold(
									ui,
									ui::i18n::translate("main-ui-sign-in-to-discord"),
									15.0,
								)
								.color(p.text_strong),
							);
							ui.label(
								egui::RichText::new(ui::i18n::translate(
									"main-ui-discord-com-temporary-login-window-passwords-and-2fa-never-leave",
								))
								.size(12.0)
								.color(p.muted),
							);
						});
						ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
							if !self.messaging.uses_native_title_bar() {
								ui::design::window_controls(ui);
							}
							if ui
								.add(
									egui::Button::new(
										ui::design::medium(
											ui,
											ui::i18n::translate("main-ui-cancel"),
											13.0,
										)
										.color(p.text_strong),
									)
									.fill(p.raised)
									.stroke(egui::Stroke::new(1.0, p.border))
									.corner_radius(6)
									.min_size(egui::vec2(0.0, 32.0)),
								)
								.clicked()
							{
								self.login = None;
								self.state.auth = AuthState::Unauthenticated;
								self.state.status = "Disconnected";
							}
						});
					});
				});
			egui::CentralPanel::default()
				.frame(egui::Frame::NONE.fill(p.canvas))
				.show(ui, |ui| {
					ui.centered_and_justified(|ui| {
						ui.label(
							egui::RichText::new(ui::i18n::translate("main-ui-loading-discord-com"))
								.color(p.muted),
						);
					});
				});
			if let Some(login) = &self.login {
				login.resize(&self.window);
			}
		} else if self.state.user.is_some() {
			self.messaging.storage_status = self.cache_status;
			self.messaging.notification_status = self.notifications.status().label();
			if self.app_settings.state.failed {
				self.messaging.notification_sound_status = "Could not save device notification settings. Changes apply only until restart.";
			}
			// Deep links are applied after this pass's rendering and paste/attach
			// handling (just before `commands` execute below), not before `show`: if
			// this frame also carries a paste event for the channel currently shown,
			// applying the link first would focus the destination composer and consume
			// that paste into it instead. A paste started for the shown channel is
			// dropped by its poll check if the link then moves the selection.
			let mut commands = self.messaging.show(ui, &mut self.state);
			// The paste event egui consumed in this pass belonged to the composer
			// rendered above; bind its channel before any deep link below can move it.
			let paste_request = self.messaging.attachment_paste_requested.take();
			let paste_channel = self.state.selected;
			interface_size = self.messaging.plugin_interface_size();
			self.extensions.cancel_stale_message_events(&self.state);
			self.choose_interaction_files(&ctx);
			self.choose_slash_files(&ctx);
			if let Some(command) = self.captcha.sync(
				&mut self.state,
				&mut self.messaging,
				&self.window,
				&ctx,
				!self.fixture_only && !self.confirming_logout,
			) {
				commands.push(command);
			}
			let player = self.messaging.audio();
			if !player.seen
				|| player.active.is_none()
				|| (!self.state.demo && self.state.auth != AuthState::Authenticated)
			{
				self.audio.stop();
				player.stop();
			}
			if let Some(command) = player.command.take() {
				match command {
					ui::AudioCommand::Play(attachment) => {
						self.audio.volume(player.volume);
						if let Err(error) = self.audio.start(
							*attachment,
							player.origin,
							self.runtime.handle(),
							&ctx,
							self.fixture_only || self.state.demo,
						) {
							player.state = ui::AudioState::Failed(error);
						}
					}
					ui::AudioCommand::Pause(paused) => self.audio.pause(paused),
					ui::AudioCommand::Seek(seconds) => {
						self.audio.seek(Duration::from_secs_f64(seconds))
					}
					ui::AudioCommand::Volume(volume) => self.audio.volume(volume),
					ui::AudioCommand::Stop => self.audio.stop(),
				}
			}
			let audio_origin = self.messaging.audio().origin;
			self.audio_in_timeline =
				self.messaging
					.audio()
					.active
					.as_ref()
					.is_some_and(|(channel, id, attachment)| {
						audio_attachment_rendered(
							&self.state,
							*channel,
							*id,
							attachment,
							audio_origin,
						)
					});
			let player = self.messaging.video();
			if self.state.demo
				&& let Some(pause) = self.demo_video_autoplay
				&& let Some(message) = self.state.timeline.get(model::Id(601))
				&& let Some(attachment) = message.attachments.first().cloned()
			{
				if player.active.is_none() {
					player.active = Some((message.channel, message.id, attachment.clone()));
					player.origin = ui::VideoOrigin::Attachment;
					player.state = ui::VideoState::Loading;
					player.seen = true;
					player.command = Some(ui::VideoCommand::Play(Box::new(attachment)));
				} else if player.state == ui::VideoState::Playing && player.position > 1.0 {
					if pause {
						player.command = Some(ui::VideoCommand::Pause(true));
					}
					self.demo_video_autoplay = None;
				}
			}
			if !player.seen
				|| player.active.is_none()
				|| (!self.state.demo && self.state.auth != AuthState::Authenticated)
			{
				self.video.stop();
				player.stop();
			}
			if let Some(command) = player.command.take() {
				self.video.command(
					command,
					player,
					self.runtime.handle(),
					&ctx,
					self.fixture_only || self.state.demo,
				);
			}
			self.video.sync(player);
			// Posters download attachments too, so they follow the playback session gate.
			if !self.state.demo && self.state.auth != AuthState::Authenticated {
				player.poster_queue.clear();
			} else if !player.poster_queue.is_empty() {
				let queue = std::mem::take(&mut player.poster_queue);
				self.video.posters(
					queue,
					player,
					self.runtime.handle(),
					&ctx,
					self.fixture_only || self.state.demo,
				);
			}
			self.notifications.set_enabled(
				self.messaging.notifications_enabled
					&& (!self.fixture_only || self.messaging.notification_test_available),
			);
			if std::mem::take(&mut self.messaging.notification_test_requested)
				&& self.messaging.notification_test_available
			{
				self.notifications.notify();
			}
			// Park or restore staged files after navigation without polling workers again.
			let state = &self.state;
			self.uploads.follow_conversation(
				state.generation,
				state.selected,
				state.user.is_some() && state.gateway_connected,
				|channel| state.can_view(channel),
			);
			if !self.state.selected.is_some_and(|channel| {
				self.state.can_attach(channel) || self.state.can_attach_post(channel)
			}) {
				self.uploads.attach_denied();
			}
			if let Some(index) = self.messaging.host_attachment_requested.take()
				&& let Some(channel) = self.state.selected
				&& self.state.can_send(channel)
				&& !self.uploads.busy()
				&& let Some((filename, bytes)) = self.messaging.attachment_files.get(index).cloned()
			{
				self.messaging.external_upload.open(
					self.state.generation,
					channel,
					index,
					self.uploads.public_selection_key(index),
					filename,
					bytes,
				);
			}
			if std::mem::take(&mut self.messaging.external_upload.cancel_requested) {
				self.uploads.cancel_public();
			}
			if let Some(ui::external_upload::Request {
				generation,
				channel,
				index,
				key,
				filename,
				bytes,
				host,
			}) = self.messaging.external_upload.request.take()
			{
				let result = if generation != self.state.generation
					|| self.state.selected != Some(channel)
					|| !self.state.can_send(channel)
				{
					Err(model::public_upload::Error::ConversationChanged)
				} else {
					self.uploads.start_external(
						index,
						key,
						generation,
						channel,
						&filename,
						bytes,
						host,
						self.runtime.handle(),
						&ctx,
						self.state.demo,
					)
				};
				if let Err(error) = result {
					self.messaging.external_upload.complete(Err(error));
				}
			}
			for (key, spoiler) in std::mem::take(&mut self.messaging.attachment_spoiler_requests) {
				self.uploads.set_spoiler(key, spoiler);
			}
			if let Some(index) = self.messaging.remove_attachment_index.take()
				&& Some(index.0) == self.state.selected
			{
				self.uploads.remove_from_tray(
					index.1,
					index.2,
					&mut self.messaging,
					self.state.demo,
				);
			}
			if std::mem::take(&mut self.messaging.remove_attachment_requested) {
				// Discarding a draft drops its files; a send from another channel keeps running.
				// Checked again here, as this frame's UI pass may have changed the channel.
				self.uploads.drop_staged();
				if !self
					.uploads
					.sent_from_elsewhere(self.state.generation, self.state.selected)
				{
					self.uploads.cancel_transfer();
				}
				self.messaging.attachment = None;
				self.messaging.attachment_files.clear();
				self.messaging.attachment_previews.clear();
				self.messaging.attachment_spoilers.clear();
			}
			if std::mem::take(&mut self.messaging.cancel_upload_requested) {
				// The timeline row cancels its own upload, not files loading for the next message.
				self.uploads.cancel_transfer();
			}
			if let Some((generation, channel, assets, draft)) =
				self.messaging.image_share_requested.take()
				&& generation == self.state.generation
				&& self.state.selected == Some(channel)
				&& self.state.can_send(channel)
				&& self.state.can_attach(channel)
				&& let Err(error) = self.uploads.start_image_share(
					self.state.generation,
					channel,
					(assets, draft),
					self.runtime.handle(),
					&ctx,
					self.state.demo,
				) {
				self.state.status = error;
			}
			if let Some(request) = paste_request
				&& let Some(channel) = paste_channel
			{
				if self.clipboard.is_none() {
					self.clipboard = Some(clipboard::Paste::start(
						self.state.generation,
						channel,
						request,
						self.runtime.handle(),
						&ctx,
					));
				} else {
					self.messaging.toasts.push(
						ui::design::Level::Error,
						"Wait for the current paste to finish",
					);
				}
			}
			if std::mem::take(&mut self.messaging.attach_requested)
				&& let Some(channel) = self.state.selected
				&& (self.state.can_attach(channel) || self.state.can_attach_post(channel))
				&& let Err(error) = self.uploads.start_choose(
					self.state.generation,
					channel,
					self.runtime.handle(),
					&ctx,
					self.window.clone(),
				) {
				self.state.status = error;
			}
			if std::mem::take(&mut self.messaging.downloads().dismiss_requested) {
				self.downloads.dismiss();
			}
			if std::mem::take(&mut self.messaging.downloads().cancel_requested) {
				self.downloads.cancel();
			}
			if let Some((media, copy)) = self.messaging.downloads().embed_request.take()
				&& !self.state.demo
				&& !self.fixture_only
				&& let Err(error) = self.downloads.start_embed(
					media,
					copy,
					self.runtime.handle(),
					&ctx,
					self.window.clone(),
					self.app_settings.current.save_folder.as_deref(),
				) {
				self.state.status = error;
			}
			if let Some(attachment) = self.messaging.downloads().copy_request.take()
				&& !self.state.demo
				&& !self.fixture_only
				&& let Err(error) =
					self.downloads
						.start_copy(attachment, self.runtime.handle(), &ctx)
			{
				self.state.status = error;
			}
			if let Some(attachment) = self.messaging.downloads().request.take()
				&& !self.state.demo
				&& !self.fixture_only
				&& let Err(error) = self.downloads.start(
					attachment,
					self.runtime.handle(),
					&ctx,
					self.window.clone(),
					self.app_settings.current.save_folder.as_deref(),
				) {
				self.state.status = error;
			}

			if let Some(scope) = self.messaging.take_profile_picture_request() {
				let result = if scope.0 != self.state.generation
					|| !self
						.state
						.user
						.as_ref()
						.is_some_and(|own| own.id == scope.1)
				{
					Err("Sign in before changing your profile picture")
				} else {
					self.profile_avatar.start_source(
						scope,
						self.runtime.handle(),
						&ctx,
						self.window.clone(),
						"Choose profile picture",
					)
				};
				if let Err(error) = result {
					self.messaging
						.accept_profile_picture(&ctx, scope, Err(error));
				}
			}
			if let Some((scope, bytes, crop)) = self.messaging.take_profile_crop_request() {
				self.profile_crop
					.start_crop(scope, self.runtime.handle(), &ctx, bytes, crop, 256);
			}
			if let Some(scope) = self.messaging.take_group_icon_request() {
				let result = if scope.0 != self.state.generation || !self.state.is_group_dm(scope.1)
				{
					Err("This group is no longer available")
				} else {
					self.group_icon.start(
						scope,
						self.runtime.handle(),
						&ctx,
						self.window.clone(),
						"Choose group icon",
						256,
					)
				};
				if let Err(error) = result {
					self.messaging.accept_group_icon(&ctx, scope, Err(error));
				}
			}
			if let Some(scope) = self.messaging.take_create_server_icon_request() {
				let result = if scope.0 != self.state.generation || scope.1 != model::Id(0) {
					Err("This server draft is no longer available")
				} else {
					self.create_server_icon.start(
						scope,
						self.runtime.handle(),
						&ctx,
						self.window.clone(),
						"Choose server icon",
						256,
					)
				};
				if let Err(error) = result {
					self.messaging
						.accept_create_server_icon(&ctx, scope, Err(error));
				}
			}
			if let Some(scope) = self.messaging.take_server_role_icon_request() {
				let result = if scope.0 != self.state.generation
					|| !self.state.can_edit_role_icon(scope.1, scope.2)
				{
					Err("You can no longer change this role icon")
				} else {
					self.role_icon.start(
						(scope.0, scope.1, scope.3),
						self.runtime.handle(),
						&ctx,
						self.window.clone(),
						"Choose role icon",
						128,
					)
				};
				match result {
					Ok(()) => self.role_icon_scope = Some(scope),
					Err(error) => self
						.messaging
						.accept_server_role_icon(&ctx, scope, Err(error)),
				}
			}
			if let Some(scope) = self.messaging.take_server_icon_request() {
				let result =
					if scope.0 != self.state.generation || !self.state.can_manage_guild(scope.1) {
						Err("You can no longer manage this server")
					} else {
						self.server_icon.start(
							scope,
							self.runtime.handle(),
							&ctx,
							self.window.clone(),
							"Choose server icon",
							512,
						)
					};
				if let Err(error) = result {
					self.messaging.accept_server_icon(&ctx, scope, Err(error));
				}
			}
			if let Some((generation, guild, request, paths)) =
				self.messaging.take_server_emoji_request()
			{
				let scope = (generation, guild, request);
				let result = if generation != self.state.generation
					|| !self.state.can_create_guild_emoji(guild)
				{
					Err("You can no longer upload emoji to this server")
				} else {
					self.emoji_upload.start(
						scope,
						paths,
						self.runtime.handle(),
						&ctx,
						self.window.clone(),
					)
				};
				if let Err(error) = result {
					self.messaging.accept_server_emojis(&ctx, scope, Err(error));
				}
			}
			if let Some((generation, guild, request)) = self.messaging.take_server_sticker_request()
			{
				let scope = (generation, guild, request);
				let result = if generation != self.state.generation
					|| !self.state.can_create_guild_sticker(guild)
				{
					Err("You can no longer upload stickers to this server")
				} else {
					self.sticker_upload.start(
						scope,
						self.runtime.handle(),
						&ctx,
						self.window.clone(),
					)
				};
				if let Err(error) = result {
					self.messaging
						.accept_server_sticker(&ctx, scope, Err(error));
				}
			}
			if let Some((scope, kind)) = self.messaging.take_server_file_request() {
				let allowed = match kind {
					ui::ServerFile::Sound => self.state.can_create_guild_emoji(scope.1),
					_ => self.state.can_manage_guild(scope.1),
				};
				let result = if scope.0 != self.state.generation || !allowed {
					Err("server-file-manage-denied")
				} else {
					self.server_upload.start(
						scope,
						kind,
						self.runtime.handle(),
						&ctx,
						self.window.clone(),
					)
				};
				if let Err(error) = result {
					self.messaging
						.accept_server_file(&ctx, scope, kind, Err(error));
				}
			}
			for key in self.messaging.take_avatar_requests() {
				let animate = self.messaging.wants_avatar_animation(&key);
				if !self
					.avatars
					.as_ref()
					.is_some_and(|worker| worker.request_with_animation(key.clone(), animate))
				{
					self.messaging.accept_avatar(&ctx, key, None);
				}
			}
			if let Some(worker) = &self.avatars {
				for key in self.messaging.take_cancelled_avatar_requests() {
					worker.cancel(&key);
				}
			}
			self.reclaim_artwork_memory();
			if let Some(delay) = self.messaging.take_animation_paint_only()
				&& let Some(presenter) = paint_only_requester(frame)
			{
				presenter.request_after(delay);
			}
			// Idle frames are freed, and stalled image placeholders give way to fallback art, on a
			// pass, so an otherwise idle window wakes once for them.
			if let Some(at) = self.messaging.avatar_release_at() {
				ctx.request_repaint_after(at.saturating_duration_since(std::time::Instant::now()));
			}
			if std::mem::take(&mut self.messaging.reconnect_requested) {
				if self.state.auth == AuthState::Authenticated {
					if let Some(connection) = &self.connection {
						connection.reconnect();
						self.state.status = "Reconnecting to Discord…";
					}
				} else {
					if let Some(store) = &mut self.store {
						store.cancel_load();
					}
					let wake = ctx.clone();
					match platform::LoginView::open(self.window.clone(), move || {
						wake.request_repaint()
					}) {
						Ok(login) => self.login = Some(login),
						Err(error) => self.state.status = error.label(),
					}
				}
			}
			let draft_changes = std::mem::take(&mut self.messaging.draft_changes);
			for channel in draft_changes {
				let content = recovery_draft(&self.state, channel);
				self.queue_cache(cache::Operation::SaveDraft { channel, content });
			}
			if self.messaging.clear_cache_requested {
				self.messaging.clear_cache_requested = false;
				self.state.clear_cached_history();
				self.clear_avatars(&ctx);
				self.queue_cache(cache::Operation::ClearHistory);
			}
			if let Some(command) = self.state.take_gif_favorites_command() {
				commands.push(command);
			}
			let now = std::time::Instant::now();
			if let Some(command) = self.state.take_emoji_frecency_command(now) {
				commands.push(command);
			} else if let Some(due) = self.state.emoji_frecency_due()
				&& due > now
			{
				// A save blocked past its time waits for the event that unblocks it.
				ctx.request_repaint_after(due - now);
			}
			commands.extend(self.state.take_preload_retries());
			// Run this pass's own commands before applying any deep link: a Send created
			// in this frame stages its files against the currently selected channel, and
			// `attachment_send_allowed`/`take_source` refuse it once the selection has
			// moved. Dispatching first keeps that send valid; the link renders next frame.
			for command in commands {
				self.command(command);
			}
			// Now that this pass has rendered, bound its paste and dispatched its sends,
			// apply at most one queued deep link. Refresh the upload scope/tray for the
			// destination so it does not show files staged in the conversation left.
			{
				let mut deep_commands = Vec::new();
				let before = self.state.selected;
				self.open_pending_deep_link(&ctx, &mut deep_commands);
				if self.state.selected != before {
					let state = &self.state;
					self.uploads.follow_conversation(
						state.generation,
						state.selected,
						state.user.is_some() && state.gateway_connected,
						|channel| state.can_view(channel),
					);
					if !self.state.demo || self.uploads.selection().is_some() {
						self.uploads.sync_tray(&mut self.messaging);
					}
				}
				for command in deep_commands {
					self.command(command);
				}
			}
			// A click that adopted a hover preload sends no request of its own.
			self.load_cached_history();
			if self.messaging.logout_requested {
				self.messaging.logout_requested = false;
				self.request_session_end(&ctx, SessionEnd::Logout);
			}
		} else if let Some(stage) = self.restoring() {
			self.restoring_screen(ui, &stage);
		} else {
			self.sign_in_screen(ui);
		}
		// A start screen's window size while it shows, otherwise the interface layout's.
		let requested = self
			.start_screen
			.window()
			.map(|window| (window.width, window.height))
			.or_else(|| interface_size.map(|size| (size.width, size.height)))
			.map(|(width, height)| {
				winit::dpi::LogicalSize::new(u32::from(width), u32::from(height))
			});
		self.start_screen.retire();
		self.plugin_size.sync(
			&self.window,
			requested,
			&mut self.window_minimum,
			self.app_settings.current.window_geometry,
		);
		// Outside the signed-in branch so leaving an account still restores the window mode.
		let video = self.messaging.video().take_fullscreen_request();
		let voice = self.messaging.take_voice_fullscreen_request();
		for fullscreen in [video, voice].into_iter().flatten() {
			self.window.set_fullscreen(
				fullscreen
					.then(|| winit::window::Fullscreen::Borderless(self.window.current_monitor())),
			);
		}
		#[cfg(feature = "demo")]
		if let Some(diagnostic) = &self.rendering_demo {
			diagnostic.show(&ctx, &self.window);
		}
		let appearance = ctx.options(|options| options.theme_preference);
		#[cfg(target_os = "linux")]
		{
			let undecorated =
				self.messaging.hide_window_decorations || self.messaging.custom_title_bar;
			if self.window.is_decorated() == undecorated {
				self.window.set_decorations(!undecorated);
			}
		}
		#[cfg(target_os = "windows")]
		{
			let native_title_bar = self.messaging.uses_native_title_bar();
			if self.window.is_decorated() != native_title_bar {
				self.window.set_decorations(native_title_bar);
				align_undecorated_surface(&self.window);
			}
		}
		#[cfg(target_os = "macos")]
		if let Err(error) = platform::window::set_native_title_bar(
			&self.window,
			self.messaging.uses_native_title_bar(),
		) {
			self.messaging.hide_title_bar = false;
			self.state.status = error;
		}
		if !self.messaging.uses_native_title_bar() {
			frame.set_traffic_lights_position(&ctx, egui::Rangef::new(0.0, title_bar_height), 12.0);
		}
		self.sync_customization(&ctx);
		self.save_app_preferences();
		self.messaging.updates_save_failed = self.app_settings.state.failed;
		self.save_reading_preferences(&ctx);
		self.sync_own_presence(&ctx);
		self.sync_game_activity(&ctx);
		let offline = self.fixture_only || self.state.demo;
		self.game_mentions
			.sync(&mut self.state, &self.runtime, &ctx, offline);
		self.startup.sync(
			&ctx,
			&self.runtime,
			&mut self.messaging,
			self.fixture_only || self.state.demo,
		);
		if appearance != self.appearance {
			self.appearance = appearance;
			self.appearance_changed = true;
			let preference = match appearance {
				egui::ThemePreference::System => local_store::Appearance::System,
				egui::ThemePreference::Light => local_store::Appearance::Light,
				egui::ThemePreference::Dark => local_store::Appearance::Dark,
			};
			self.queue_cache_for(model::Id(0), cache::Operation::SaveAppearance(preference));
		}
		if std::mem::take(&mut self.state.gifs.favorites_changed) {
			let favorites = self.state.gifs.favorites.clone();
			self.queue_cache(cache::Operation::SaveGifFavorites(favorites));
		}
		if !self.fixture_only
			&& !self.state.demo
			&& let Some(user) = &self.state.user
		{
			self.cache_pending += usize::from(queue_channel_preferences(
				self.cache.as_ref(),
				&mut self.messaging,
				self.state.generation,
				user.id,
			));
		}
		if self.messaging.channel_preferences_changed
			&& !self.messaging.channel_preferences_save_pending
		{
			self.messaging.channel_preferences_changed = false;
			if !self.state.demo && !self.fixture_only {
				self.messaging.channel_preferences_save_pending =
					self.queue_cache(cache::Operation::SaveChannelPreferences(
						self.messaging.channel_preferences.clone(),
					));
				self.messaging.channel_preferences_status =
					if self.messaging.channel_preferences_save_pending {
						""
					} else {
						"Could not save channel preferences."
					};
			}
		}
		if let Some(variant) = self.messaging.theme_variant_changed.take() {
			self.variant_changed = true;
			let key = (variant != ui::design::Variant::Standard).then(|| variant.key().to_owned());
			self.queue_cache_for(model::Id(0), cache::Operation::SaveThemeVariant(key));
		}
		let switch = self.messaging.switch_account_requested.take();
		let add = std::mem::take(&mut self.messaging.add_account_requested);
		let forget = self.messaging.forget_account_requested.take();
		// Fixture builds render the switcher for captures but never end their offline session.
		if !self.fixture_only {
			if let Some(account) = switch
				&& self
					.state
					.user
					.as_ref()
					.is_none_or(|user| user.id != account)
			{
				self.request_session_end(&ctx, SessionEnd::Switch(account));
			}
			if add {
				self.request_session_end(&ctx, SessionEnd::Add);
			}
			if let Some(account) = forget {
				self.confirming_forget = Some(account);
			}
		}
		self.sync_account_roster();
		self.confirm_forget_dialog(&ctx);
		if self.confirming_logout {
			let public_upload_note = self
				.messaging
				.external_upload
				.has_unsent()
				.then(|| ui::i18n::translate("public-upload-leave"));
			let mut notes: Vec<String> = public_upload_note.into_iter().collect();
			for (pending, key) in [
				(
					self.messaging.extensions.theme_editor_dirty(),
					"app-leave-note-theme-changes",
				),
				(self.forgetting, "app-leave-note-forgetting"),
				(
					self.extensions.cleanup_pending(),
					"app-leave-note-extension-cleanup",
				),
				(self.cache_clears.pending(), "app-leave-note-cache-cleanup"),
			] {
				if pending {
					notes.push(ui::i18n::translate(key));
				}
			}
			if !self.fixture_only && self.app_settings.state.needs_attention() {
				notes.push(self.app_settings.state.status().to_owned());
			}
			if !self.fixture_only && self.reading.needs_attention() {
				notes.push(self.reading.status().to_owned());
			}
			if !self.fixture_only && self.game_activity.needs_attention() {
				notes.push(self.game_activity.status().to_owned());
			}
			if !self.fixture_only && self.tray_setting.needs_attention() {
				notes.push(self.tray_setting.status().to_owned());
			}
			let mut confirm = ui::dialog::Confirm::new(
				"leave-session",
				if !self.end_intent.forgets() {
					"app-leave-account-title"
				} else {
					"app-leave-session-title"
				},
				if !self.end_intent.forgets() {
					"app-leave-account-message"
				} else {
					"app-leave-session-message"
				},
			)
			.danger()
			.confirm_label("app-leave-confirm")
			.cancel_label("app-leave-cancel")
			.enabled(!self.forgetting);
			if !notes.is_empty() {
				confirm = confirm.note(ui::dialog::Level::Warning, notes.join("\n"));
			}
			match confirm.show(&ctx) {
				Some(ui::dialog::Choice::Confirmed) => {
					let intent = self.end_intent;
					self.finish_session_end(&ctx, intent);
				}
				Some(ui::dialog::Choice::Cancelled) => {
					self.confirming_logout = false;
					self.end_intent = SessionEnd::Logout;
					self.download_close_pending = false;
				}
				None => {}
			}
		}
		ui::design::window_resize_if(
			&ctx,
			(cfg!(target_os = "windows") && !self.messaging.uses_native_title_bar())
				|| self.messaging.uses_custom_title_bar(),
		);
		#[cfg(target_os = "linux")]
		self.round_window_corners(&ctx, frame);
		self.frame_metrics.reflows = self.messaging.timeline_reflows();
		self.frame_metrics.finish();
	}
}

/// Applies `remote`, a status set on another device, unless the owner edited theirs since the last
/// call, then ends any timer that is due. Returns whether to publish, and whether `remote` was
/// adopted. An expiry is not an edit: it runs on the adopted status, so an old local deadline
/// never publishes over a newer choice from another device.
fn reconcile_own_presence(
	ctx: &egui::Context,
	messaging: &mut ui::MessagingUi,
	remote: Option<model::OwnPresence>,
	now: u64,
) -> (bool, bool) {
	let edited = std::mem::take(&mut messaging.own_presence_changed);
	let adopted = !edited && remote.is_some();
	if let Some(remote) = remote.filter(|_| adopted) {
		messaging.adopt_account_presence(remote);
	}
	expire_timed_presence(ctx, messaging, now);
	let expired = std::mem::take(&mut messaging.own_presence_changed);
	(edited || expired, adopted)
}

/// Ends the custom status and the timed Do Not Disturb once their deadlines pass, or schedules a
/// wake-up for the nearest one. A status with a "Clear after" deadline clears itself, then
/// republishes like any edit; a timed Do Not Disturb returns to Online the same way. Takes `now`
/// so tests can pick the time.
fn expire_timed_presence(ctx: &egui::Context, messaging: &mut ui::MessagingUi, now: u64) {
	if let Some(expires) = messaging.own_presence.status_expires_at_ms {
		if now < expires {
			ctx.request_repaint_after(std::time::Duration::from_millis(
				(expires - now).min(60_000),
			));
		} else {
			messaging.own_presence_changed = true;
			if messaging.own_presence.expire_status(now)
				== Some(model::PresenceStatus::DoNotDisturb)
			{
				messaging.toasts.push(
					ui::design::Level::Info,
					ui::i18n::translate("account-menu-presence-dnd-ended"),
				);
			}
		}
	}
	let Some(expires) = messaging.own_presence_expires else {
		return;
	};
	if messaging.own_presence.custom_status.is_empty() {
		messaging.own_presence_expires = None;
		return;
	}
	if now < expires {
		// Wake once at the deadline; egui otherwise sleeps through it on an idle window.
		ctx.request_repaint_after(std::time::Duration::from_millis(
			(expires - now).min(60_000),
		));
		return;
	}
	messaging.own_presence_expires = None;
	messaging.own_presence.expires_at_ms = None;
	messaging.own_presence.custom_status.clear();
	messaging.own_presence_changed = true;
	messaging
		.toasts
		.push(ui::design::Level::Info, "Custom status cleared");
}

/// Holds logins saved where no OS keyring exists, inside the private local data directory.
fn plaintext_login_dir() -> Option<std::path::PathBuf> {
	local_store::data_dir()
		.ok()
		.map(|root| root.join("plaintext-login"))
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn gateway_resync_keeps_cached_history_while_revoked_access_still_clears_it() {
		let mut state = test_support::demo_state();
		// A reconnect after READY revokes nothing, so it must not erode the account's cache.
		assert!(!wipes_history(&state, &Event::Resync));
		assert!(!wipes_history(&state, &Event::Resumed));
		// Access loss keeps the account-wide clear that real removals already queue.
		assert!(wipes_history(&state, &Event::PermissionsChanged));
		assert!(wipes_history(&state, &Event::Unavailable(model::Id(7))));
		let channel = state.selected.unwrap();
		state.history_pending = true;
		let request = state.request;
		let forbidden = |channel, request| Event::HistoryFailed {
			channel,
			request,
			failure: Failure::Forbidden,
		};
		assert!(wipes_history(&state, &forbidden(channel, request)));
		// A forbidden read of another conversation, or one nobody awaits, is not a revocation.
		state.selected = Some(model::Id(8));
		assert!(!wipes_history(&state, &forbidden(channel, request)));
		state.selected = Some(channel);
		state.history_pending = false;
		assert!(!wipes_history(&state, &forbidden(channel, request)));
	}
	#[test]
	fn minimizing_keeps_attachment_audio_playing() {
		use MediaStop::{Everything, Nothing, VideoOnly};
		// A signed-in session keeps audio through minimize; video has no audience.
		assert_eq!(media_stop(true, false, true), VideoOnly);
		assert_eq!(media_stop(true, false, false), Nothing);
		// Hiding to the tray, closing and sign-out still end every player.
		assert_eq!(media_stop(true, true, false), Everything);
		assert_eq!(media_stop(false, false, true), Everything);
	}
	/// The logic pass stops audio of a deleted message while the window is minimized; a
	/// thread's starter is kept outside the timeline and needs the same.
	#[test]
	fn thread_starter_audio_is_tracked_until_the_starter_is_deleted() {
		let mut state = test_support::chat_demo_state();
		let permissions = test_support::permission_snapshot(&state);
		state.permissions.replace(permissions).unwrap();
		let (thread, parent) = state
			.channels
			.iter()
			.find(|c| {
				matches!(c.kind, 10..=12)
					&& c.parent_id
						.and_then(|id| state.channel(id))
						.is_some_and(|p| matches!(p.kind, 0 | 5))
			})
			.map(|c| (c.id, c.parent_id.unwrap()))
			.expect("fixture thread under a text channel");
		state.select(thread);
		let Some(client_core::Command::ThreadStarter { request, .. }) =
			state.request_thread_starter()
		else {
			panic!("thread requests its starter");
		};
		let attachment = model::Attachment {
			id: model::Id(10),
			filename: "synthetic-clip.mp3".into(),
			description: None,
			content_type: Some("audio/mpeg".into()),
			size: 64,
			media: model::EmbedMedia::default(),
			spoiler: false,
			duration_ms: None,
			waveform: vec![],
		};
		let mut starter = test_support::message(thread.0, parent);
		starter.attachments = vec![attachment.clone()];
		state.apply(Envelope {
			generation: state.generation,
			event: Event::ThreadStarter {
				thread,
				request,
				result: Ok(starter),
			},
		});
		let origin = ui::AudioOrigin::Attachment;
		assert!(audio_attachment_rendered(
			&state,
			parent,
			thread,
			&attachment,
			origin
		));
		state.apply(Envelope {
			generation: state.generation,
			event: Event::Delete {
				channel: parent,
				id: thread,
			},
		});
		assert!(!audio_attachment_rendered(
			&state,
			parent,
			thread,
			&attachment,
			origin
		));
	}
	#[test]
	fn deleted_audio_keeps_playing_only_while_its_card_is_retained() {
		let mut state = test_support::audio_demo_state();
		let channel = state.selected.unwrap();
		let cards: Vec<_> = state
			.timeline
			.iter()
			.filter(|message| !message.attachments.is_empty())
			.cloned()
			.collect();
		let message = cards[0].id;
		let attachment = cards[0].attachments[0].clone();
		let other = cards[1].attachments[0].clone();
		assert!(audio_attachment_rendered(
			&state,
			channel,
			message,
			&attachment,
			ui::AudioOrigin::Attachment
		));
		// Another message's attachment never keeps the player alive.
		assert!(!audio_attachment_rendered(
			&state,
			channel,
			message,
			&other,
			ui::AudioOrigin::Attachment
		));
		// A retained deleted message keeps its card, so playback continues.
		state.set_preserve_deleted_messages(true);
		state.apply(Envelope {
			generation: state.generation,
			event: Event::Delete {
				channel,
				id: message,
			},
		});
		assert!(state.timeline.is_deleted(message));
		assert!(audio_attachment_rendered(
			&state,
			channel,
			message,
			&attachment,
			ui::AudioOrigin::Attachment
		));
		// Dropping the retained payload removes the card with it.
		state.set_preserve_deleted_messages(false);
		assert!(!audio_attachment_rendered(
			&state,
			channel,
			message,
			&attachment,
			ui::AudioOrigin::Attachment
		));
		// A SoundCloud card plays by its embed: it is no attachment, and an edited-away link
		// ends it like a removed attachment.
		let mut state = test_support::soundcloud_demo_state();
		let message = state.timeline.get(model::Id(603)).cloned().unwrap();
		let (channel, id) = (message.channel, message.id);
		let clip = ui::soundcloud_track(&message.embeds[0]).unwrap();
		let (embed, attachment) = (ui::AudioOrigin::Embed, ui::AudioOrigin::Attachment);
		assert!(audio_attachment_rendered(&state, channel, id, &clip, embed));
		assert!(!audio_attachment_rendered(
			&state, channel, id, &clip, attachment
		));
		let mut edited = message.clone();
		edited.embeds.clear();
		state.timeline.insert(edited, false, false).unwrap();
		assert!(!audio_attachment_rendered(
			&state, channel, id, &clip, embed
		));
	}
	#[cfg(feature = "demo")]
	#[test]
	fn group_demo_loads_history_before_observing_typing() {
		let mut state = test_support::demo_state();
		select_demo_group(&mut state);
		assert_eq!(state.selected, Some(model::Id(29)));
		assert!(
			!state.history_pending,
			"group fixture must finish its history request"
		);
		assert!(state.timeline.iter().next().is_some());
		let now = std::time::Instant::now();
		let wall = std::time::SystemTime::now();
		state.observe_typing_at(
			client_core::typing::Signal {
				channel: model::Id(29),
				user: model::Id(2),
				timestamp: wall
					.duration_since(std::time::UNIX_EPOCH)
					.unwrap()
					.as_secs(),
			},
			wall,
			now,
		);
		assert_eq!(
			state.typing_users(now).collect::<Vec<_>>(),
			vec![model::Id(2)]
		);
	}
	#[test]
	fn frame_sample_is_bounded_demo_only_and_excludes_warmup() {
		for (demo, value) in [
			(false, "=8,15"),
			(true, "=0,15"),
			(true, "=8,0"),
			(true, "=601,15"),
			(true, "=8,601"),
			(true, "=8,15,1"),
			(true, "=8.5,15"),
			(true, ""),
		] {
			assert!(parse_frame_sample(demo, value).is_err());
		}
		let durations = parse_frame_sample(true, "=8,15").unwrap();
		let mut metrics = FrameMetrics::new(Some(durations));
		let ready = metrics.sample.as_ref().unwrap().ready;
		assert!(!metrics.sample_active_at(ready - Duration::from_secs(1)));
		assert_eq!(metrics.frames, 0);
		assert!(metrics.sample_active_at(ready));
		assert!(metrics.sample_active_at(ready + Duration::from_secs(14)));
		assert!(!metrics.sample_active_at(ready + Duration::from_secs(15)));
		assert!(!metrics.sample_active_at(ready + Duration::from_secs(16)));
		assert!(metrics.sample.as_ref().unwrap().complete);
	}
	#[test]
	fn disk_cache_does_not_replace_resident_previews_or_deleted_positions() {
		for deleted in [false, true] {
			let mut state = test_support::demo_state();
			let alpha = state.selected.unwrap();
			let beta = model::Id(900);
			let mut other = state
				.channels
				.iter()
				.find(|c| c.id == alpha)
				.unwrap()
				.clone();
			other.id = beta;
			other.guild = None;
			other.kind = 1;
			state.channels.push(other);
			state.timeline.clear();
			state
				.timeline
				.insert(test_support::message(1001, alpha), false, false)
				.unwrap();
			if deleted {
				state.timeline.delete(model::Id(1001)).unwrap();
			}
			state.select(beta).unwrap();
			state.apply(Envelope {
				generation: state.generation,
				event: Event::History {
					channel: beta,
					request: state.request,
					older: false,
					messages: vec![test_support::message(1002, beta)],
				},
			});
			state.select(alpha).unwrap();
			let request = state.request;
			assert_eq!(state.timeline.row_count(), 1);
			assert!(!wants_cached_history(&state, alpha, request));
			hydrate_cached_history(
				&mut state,
				alpha,
				request,
				vec![test_support::message(1003, alpha)],
				false,
			);
			assert_eq!(
				state.timeline.row_ids().collect::<Vec<_>>(),
				[model::Id(1001)]
			);
			assert_eq!(state.timeline.is_empty(), deleted);
			assert_eq!(state.freshness, model::Freshness::Loading);
			state.clear_cached_history();
			assert_eq!(
				state.timeline.row_count(),
				1,
				"Clear keeps the displayed conversation"
			);
			state.select(beta).unwrap();
			assert_eq!(
				state.timeline.row_count(),
				0,
				"Cleared dormant windows cannot return"
			);
			assert!(wants_cached_history(&state, beta, state.request));
		}
	}
	#[test]
	fn delayed_cache_results_cannot_hydrate_after_a_known_deletion() {
		let mut state = test_support::demo_state();
		let channel = state.selected.unwrap();
		state.timeline.clear();
		state.history(None);
		let request = state.request;
		let safety = cache::HistorySafety::default();
		let outcome = |epoch| cache::Outcome::Channel {
			channel,
			request,
			start: false,
			epoch,
			messages: vec![test_support::message(1000, channel)],
		};
		let old_epoch = safety.epoch();
		safety.invalidate();
		hydrate_cache_result(&mut state, &safety, outcome(old_epoch));
		assert!(state.timeline.is_empty());
		safety.block();
		hydrate_cache_result(&mut state, &safety, outcome(safety.epoch()));
		assert!(state.timeline.is_empty());
		safety.cleared();
		hydrate_cache_result(&mut state, &safety, outcome(safety.epoch()));
		assert_eq!(state.timeline.len(), 1);
	}

	#[test]
	fn an_adopted_preload_page_is_saved_like_the_clicks_own() {
		let mut state = test_support::demo_state();
		state.demo = false;
		state.auth = AuthState::Authenticated;
		state.gateway_connected = true;
		let channel = model::Id(21);
		state.observe_last_message(channel, model::Id(2_000));
		let Some(Command::Prefetch(preload)) =
			state.preload_conversation(None, Some(channel), std::time::Instant::now())
		else {
			panic!("pressed conversation preloads");
		};
		let Command::History { request, .. } = *preload else {
			panic!()
		};
		assert!(
			state.select(channel).is_none(),
			"the click adopts the preload"
		);
		let page = |request| Event::History {
			channel,
			request,
			older: false,
			messages: vec![],
		};
		assert!(changes_active_history(&state, &page(request)));
		assert!(!changes_active_history(&state, &page(request ^ 1)));
	}
	#[test]
	fn cached_history_requires_current_readable_navigation_and_pending_request() {
		let mut state = test_support::demo_state();
		let channel = state.selected.unwrap();
		state.timeline.clear();
		state.history(None);
		let request = state.request;
		hydrate_cached_history(
			&mut state,
			channel,
			request,
			vec![test_support::message(1000, channel)],
			false,
		);
		assert_eq!(state.timeline.len(), 1);
		assert_eq!(state.freshness, model::Freshness::Loading);
		state.timeline.clear();
		let permissions = state.permissions.clone();
		state.permissions.channels.remove(&channel);
		state.permissions.clear_cache();
		assert!(!state.can_read_history(channel));
		hydrate_cached_history(
			&mut state,
			channel,
			request,
			vec![test_support::message(1000, channel)],
			false,
		);
		assert!(
			state.timeline.is_empty(),
			"Loaded navigation alone does not authorize cached history"
		);
		state.permissions = permissions;
		for invalid in [
			vec![test_support::message(1001, model::Id(999))],
			vec![test_support::message(1002, channel)],
		] {
			hydrate_cached_history(&mut state, channel, request.wrapping_sub(1), invalid, false);
			assert!(state.timeline.is_empty());
		}
		hydrate_cached_history(
			&mut state,
			channel,
			request,
			vec![test_support::message(1001, model::Id(999))],
			false,
		);
		assert!(state.timeline.is_empty());
		state.history_pending = false;
		hydrate_cached_history(
			&mut state,
			channel,
			request,
			vec![test_support::message(1000, channel)],
			false,
		);
		assert!(state.timeline.is_empty());
		state.history_pending = true;
		let mut channels = state.channels.clone();
		channels.retain(|c| c.id != channel);
		state.apply(Envelope {
			generation: state.generation,
			event: Event::Ready {
				user: state.user.clone().unwrap(),
				guilds: state.guilds.clone(),
				permissions: test_support::permission_snapshot(&state),
				channels,
			},
		});
		hydrate_cached_history(
			&mut state,
			channel,
			request,
			vec![test_support::message(1000, channel)],
			false,
		);
		assert!(state.timeline.is_empty());
		// Even an inconsistent queued-cache admission state cannot bypass current navigation.
		state.selected = Some(channel);
		state.request = request;
		state.freshness = model::Freshness::Loading;
		state.history_pending = true;
		hydrate_cached_history(
			&mut state,
			channel,
			request,
			vec![test_support::message(1000, channel)],
			false,
		);
		assert!(state.timeline.is_empty());
		let mut restored = test_support::demo_state()
			.channels
			.into_iter()
			.find(|c| c.id == channel)
			.unwrap();
		restored.kind = 4; // Categories do not support text; voice channels do.
		state.channels.push(restored);
		hydrate_cached_history(
			&mut state,
			channel,
			request,
			vec![test_support::message(1000, channel)],
			false,
		);
		assert!(state.timeline.is_empty());
	}
	#[test]
	fn attachment_sends_stay_allowed_while_the_latest_page_reloads() {
		let mut state = test_support::demo_state();
		state.demo = false;
		let channel = state.selected.unwrap();
		assert!(attachment_send_allowed(&state, channel));
		// Send from older history jumps to the latest page before the upload dispatches.
		state.history(None);
		assert_eq!(state.freshness, model::Freshness::Loading);
		assert!(attachment_send_allowed(&state, channel));
		state.gateway_connected = false;
		assert!(!attachment_send_allowed(&state, channel));
		state.gateway_connected = true;
		state.freshness = model::Freshness::Unavailable;
		assert!(!attachment_send_allowed(&state, channel));
		state.freshness = model::Freshness::Fresh;
		state.selected = None;
		assert!(!attachment_send_allowed(&state, channel));
	}
	#[test]
	fn correlated_confirmation_preserves_other_pending_text_and_ignores_unrelated_events() {
		let mut state = test_support::demo_state();
		let channel = state.selected.unwrap();
		state.drafts.insert(channel, "first pending draft".into());
		let Command::Send { nonce, .. } = state.prepare_send().unwrap() else {
			panic!()
		};
		state.drafts.insert(channel, "second pending draft".into());
		state.prepare_send().unwrap();
		let mut message = test_support::message(1000, channel);
		message.author = state.user.clone().unwrap();
		message.nonce = Some(nonce.clone());
		let mut foreign = message.clone();
		foreign.author.id = model::Id(999);
		assert!(confirmed_recovery_channel(&state, &Event::Message(foreign)).is_none());
		let confirmation = Event::SendResult {
			nonce,
			result: Ok(message),
		};
		assert_eq!(
			confirmed_recovery_channel(&state, &confirmation),
			Some(channel)
		);
		state.apply(Envelope {
			generation: state.generation,
			event: confirmation,
		});
		assert_eq!(recovery_draft(&state, channel), "second pending draft");
		state.drafts.insert(channel, String::new());
		assert_eq!(recovery_draft(&state, channel), "second pending draft");
		state.drafts.insert(channel, "new unsent edit".into());
		assert_eq!(recovery_draft(&state, channel), "new unsent edit");
		assert!(!changes_active_history(
			&state,
			&Event::Message(test_support::message(1001, model::Id(999)))
		));
		assert!(!changes_active_history(
			&state,
			&Event::History {
				channel,
				request: state.request.wrapping_sub(1),
				older: false,
				messages: vec![]
			}
		));
		assert!(changes_active_history(
			&state,
			&Event::DeleteBulk {
				channel,
				ids: vec![model::Id(1000)]
			}
		));
	}
	/// The expiry runs through the plain egui logic pass, with no window painting.
	#[test]
	fn timed_do_not_disturb_ends_once_and_publishes_once() {
		let ctx = egui::Context::default();
		let mut messaging = ui::MessagingUi::default();
		let timed_dnd = |messaging: &mut ui::MessagingUi, expires| {
			messaging.own_presence.status = model::PresenceStatus::DoNotDisturb;
			messaging.own_presence.status_expires_at_ms = Some(expires);
		};
		timed_dnd(&mut messaging, 1_000);
		let sync = |messaging: &mut ui::MessagingUi, remote, now| {
			let mut result = (false, false);
			let _ = ctx.run_logic(&egui::RawInput::default(), |ctx| {
				result = reconcile_own_presence(ctx, messaging, remote, now);
			});
			result
		};
		assert_eq!(sync(&mut messaging, None, 999), (false, false));
		assert_eq!(
			messaging.own_presence.status,
			model::PresenceStatus::DoNotDisturb
		);
		assert_eq!(sync(&mut messaging, None, 1_000), (true, false));
		assert_eq!(messaging.own_presence.status, model::PresenceStatus::Online);
		assert_eq!(messaging.own_presence.status_expires_at_ms, None);
		assert_eq!(sync(&mut messaging, None, 1_001), (false, false));

		// Invisible chosen on another device arrives just as the old deadline passes. It is newer
		// than the deadline, so it stays and nothing is published over it.
		timed_dnd(&mut messaging, 2_000);
		let invisible = model::OwnPresence {
			status: model::PresenceStatus::Invisible,
			..model::OwnPresence::default()
		};
		assert_eq!(sync(&mut messaging, Some(invisible), 2_000), (false, true));
		assert_eq!(
			messaging.own_presence.status,
			model::PresenceStatus::Invisible
		);
	}
}
