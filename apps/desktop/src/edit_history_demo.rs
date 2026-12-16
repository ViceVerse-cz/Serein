//! Offline native evidence for edit history: the synthetic edited-message
//! fixture rendered with retained prior versions (after) or with the history
//! cleared and disabled (before). No network, account, or saved session.
use client_core::State;
use eframe::egui;
use std::{
	path::PathBuf,
	sync::{
		Arc,
		atomic::{AtomicBool, Ordering},
		mpsc,
	},
	thread::JoinHandle,
	time::{Duration, Instant},
};

pub(crate) fn capture(output: PathBuf, enabled: bool) -> eframe::Result {
	let mut state = test_support::edited_messages_demo_state();
	if !enabled {
		// The pre-feature picture: the edited marker with nothing behind it.
		state.clear_edit_history();
		state.set_keep_edit_history(false);
	}
	let saved = Arc::new(AtomicBool::new(false));
	let saved_on_exit = saved.clone();
	let options = eframe::NativeOptions {
		viewport: egui::ViewportBuilder::default()
			.with_inner_size([1040.0, 720.0])
			.with_resizable(false),
		persist_window: false,
		persistence_path: None,
		..Default::default()
	};
	eframe::run_native(
		"Serein synthetic edit history replay",
		options,
		Box::new(move |cc| {
			ui::fonts::install(&cc.egui_ctx);
			let _ = ui::emoji::install(&cc.egui_ctx);
			ui::design::apply(&cc.egui_ctx);
			cc.egui_ctx.set_theme(egui::ThemePreference::Dark);
			cc.egui_ctx.set_pixels_per_point(1.0);
			Ok(Box::new(EvidenceApp::new(
				state,
				output,
				enabled,
				saved.clone(),
			)))
		}),
	)?;
	if !saved_on_exit.load(Ordering::Acquire) {
		return Err(eframe::Error::AppCreation(Box::new(std::io::Error::other(
			"offline screenshot was not saved",
		))));
	}
	Ok(())
}

struct EvidenceApp {
	state: State,
	enabled: bool,
	edited_id: Option<model::Id>,
	output: PathBuf,
	saved: Arc<AtomicBool>,
	requested: bool,
	screenshot: Option<mpsc::Receiver<Arc<egui::ColorImage>>>,
	writer: Option<JoinHandle<Result<(), String>>>,
	started: Instant,
	messaging: ui::MessagingUi,
}

impl EvidenceApp {
	fn new(state: State, output: PathBuf, enabled: bool, saved: Arc<AtomicBool>) -> Self {
		let mut messaging = ui::MessagingUi::default();
		messaging.keep_edit_history = enabled;
		let edited_id = enabled
			.then(|| state.timeline.iter().find(|m| m.edited).map(|m| m.id))
			.flatten();
		Self {
			state,
			enabled,
			edited_id,
			output,
			saved,
			requested: false,
			screenshot: None,
			writer: None,
			started: Instant::now(),
			messaging,
		}
	}
}

impl eframe::App for EvidenceApp {
	fn persist_egui_memory(&self) -> bool {
		false
	}

	fn raw_input_hook(&mut self, _: &egui::Context, raw_input: &mut egui::RawInput) {
		raw_input.events.clear();
	}

	fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
		let ctx = ui.ctx().clone();
		ui::design::paint_backdrop(&ctx);
		if let Some(id) = self.edited_id {
			// Re-asserted per frame: the timeline's channel-change reset drops it.
			self.messaging.preview_edit_history(id);
		}
		egui::CentralPanel::default().show(ui, |ui| {
			let _ignored_synthetic_commands = self.messaging.show(ui, &mut self.state);
		});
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
				let image = image::DynamicImage::ImageRgba8(image);
				// Encode to a caller-owned buffer first, then write, flush, and
				// verify the on-disk length before this capture counts as saved:
				// a buffered writer can otherwise report a short PNG as success.
				let mut encoded: Vec<u8> = Vec::new();
				image
					.write_to(
						&mut std::io::Cursor::new(&mut encoded),
						image::ImageFormat::Png,
					)
					.map_err(|error| error.to_string())?;
				if encoded.is_empty() || encoded.len() > 2 * 1024 * 1024 {
					return Err(
						"Screenshot-encoded PNG is empty or exceeds the 2 MiB evidence limit"
							.into(),
					);
				}
				{
					use std::io::Write;
					let mut file =
						std::fs::File::create(&output).map_err(|error| error.to_string())?;
					file.write_all(&encoded)
						.map_err(|error| error.to_string())?;
					file.flush().map_err(|error| error.to_string())?;
				}
				if std::fs::metadata(&output)
					.map_err(|error| error.to_string())?
					.len()
					!= encoded.len() as u64
				{
					return Err("Screenshot file is shorter than the encoded PNG".into());
				}
				Ok(())
			}));
		}
		if self.writer.as_ref().is_some_and(JoinHandle::is_finished) {
			match self.writer.take().unwrap().join() {
				Ok(Ok(())) => {
					self.saved.store(true, Ordering::Release);
					println!(
						"Saved offline edit history evidence ({}): {}",
						if self.enabled { "after" } else { "before" },
						self.output.display()
					);
				}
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
		if !self.requested && self.started.elapsed() >= Duration::from_secs(1) {
			self.requested = true;
			let (send, receive) = mpsc::sync_channel(1);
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
