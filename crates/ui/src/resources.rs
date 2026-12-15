//! The live resource-use section in Settings > Updates. Sampling is driven by the desktop
//! host, which only calls the platform sampler while this section was drawn on the previous
//! frame; nothing samples in the background. Readings the host placed in the pending
//! slot are folded into the bounded history here, together with the in-app counters
//! this process can account for itself.
use crate::{MessagingUi, design};
use client_core::State;
use diagnostics::resource::{AppCounters, Monitor, RawReading, Sample};
use std::time::Instant;

/// Host-fed monitor state: the section's own history, the last reading the host sampled,
/// and whether the section was visible on the previous frame (the host's cue to sample).
#[derive(Default)]
pub(crate) struct ResourceUi {
	pub monitor: Monitor,
	pub pending: Option<RawReading>,
	pub wanted: bool,
	pub copied_until: Option<f64>,
}

impl MessagingUi {
	/// Whether the host should sample now, consuming the visibility cue: the section
	/// was drawn last frame and the monitor's interval has elapsed (or nothing has
	/// been sampled yet). Consuming here is what stops sampling on frames where
	/// `show` never runs (the login window), because the cue cannot survive a
	/// frame the host did not act on.
	pub fn resource_sample_due(&mut self) -> bool {
		std::mem::take(&mut self.resources.wanted) && self.resources.monitor.due(Instant::now())
	}

	/// Places a raw reading sampled by the host; the next frame the section draws folds
	/// it into the history with that frame's app counters. A newer reading replaces an
	/// unconsumed older one rather than queueing.
	pub fn set_resource_reading(&mut self, reading: RawReading) {
		self.resources.pending = Some(reading);
	}

	/// Drops a reading that was never drawn. The host calls this before polling
	/// its sampler every frame, including frames where `show` never runs. The
	/// visibility cue itself is consumed by `resource_sample_due`, not here, so
	/// the cue set by last frame's draw is still there to be acted on.
	pub fn begin_resource_frame(&mut self) {
		self.resources.pending = None;
	}

	fn resource_counters(&self, state: &State, ctx: &egui::Context) -> AppCounters {
		let (texture_count, texture_bytes) = ctx
			.tex_manager()
			.read()
			.allocated()
			.fold((0usize, 0usize), |(count, bytes), (_, meta)| {
				(count + 1, bytes + meta.bytes_used())
			});
		let image_working_set_bytes = self
			.avatars
			.usage()
			.iter()
			.map(|(_, _, bytes)| *bytes)
			.sum::<usize>();
		let disk_cache_bytes = self
			.image_cache_usage
			.as_ref()
			.map(|usage| usage.iter().map(|u| u.bytes).sum::<u64>());
		AppCounters {
			resident_rows: state.resident_history_rows() as u64,
			resident_bytes: state.resident_history_bytes() as u64,
			image_working_set_bytes: image_working_set_bytes as u64,
			texture_bytes: texture_bytes as u64,
			texture_count: texture_count as u64,
			disk_cache_bytes,
			gateway_connected: state.gateway_connected,
		}
	}

	/// A plain-text resource snapshot of the newest sample, safe for a bug report.
	pub fn resource_snapshot(&self) -> Option<String> {
		let platform = format!("{} ({})", std::env::consts::OS, std::env::consts::ARCH);
		self.resources.monitor.snapshot_text(&platform)
	}

	/// The Settings > Updates resource section. Draws the newest sample, a small
	/// working-set sparkline over the kept history, helper processes and app counters.
	pub(crate) fn resource_section(&mut self, ui: &mut egui::Ui, state: &State) {
		// Updates sits in a scroll area with this section at the bottom: only cue
		// sampling (and the periodic repaint that drives it) while the section's
		// start is inside the visible clip, not merely laid out below the fold.
		let visible = ui.cursor().min.y < ui.clip_rect().bottom();
		if visible {
			self.resources.wanted = true;
			ui.ctx()
				.request_repaint_after(diagnostics::resource::SAMPLE_INTERVAL);
		}
		if let Some(reading) = self.resources.pending.take() {
			let counters = self.resource_counters(state, ui.ctx());
			self.resources
				.monitor
				.ingest(reading, counters, Instant::now());
		}
		if visible && self.resources.monitor.is_empty() {
			// Ask the host for the first reading on the next frame, not a second later.
			ui.ctx().request_repaint();
		}
		let latest = self.resources.monitor.latest().cloned();
		design::group(ui, &crate::i18n::translate("resources-title"), |ui| {
			design::hint(ui, &crate::i18n::translate("resources-description"));
			ui.add_space(6.0);
			match &latest {
				None => {
					ui.label(crate::i18n::translate("resources-waiting"));
				}
				Some(sample) if !sample.available => {
					ui.label(crate::i18n::translate("resources-unavailable"));
					self.resource_rows(ui, sample);
				}
				Some(sample) => {
					self.resource_rows(ui, sample);
					self.resource_sparkline(ui);
					if !sample.helpers.is_empty() {
						ui.add_space(4.0);
						ui.label(crate::i18n::translate("resources-helpers"));
						for helper in &sample.helpers {
							ui.label(format!(
								"{} — {} · {} · {}",
								helper.label,
								helper.working_set_bytes.map_or_else(
									|| "—".to_owned(),
									diagnostics::resource::format_bytes
								),
								helper
									.cpu_percent
									.map_or_else(|| "—".to_owned(), |p| format!("{p:.1}%")),
								helper
									.thread_count
									.map_or_else(|| "—".to_owned(), |n| n.to_string()),
							));
						}
					}
				}
			}
			design::card_divider(ui);
			let copied = self
				.resources
				.copied_until
				.is_some_and(|until| ui.input(|i| i.time) < until);
			design::row(
				ui,
				"resources-copy-snapshot",
				Some("resources-copy-snapshot-description"),
				|ui| {
					let enabled = latest.is_some();
					ui.add_enabled_ui(enabled, |ui| {
						if design::button(
							ui,
							&crate::i18n::translate_if_key(if copied {
								"resources-copied"
							} else {
								"resources-copy"
							}),
							design::ButtonKind::Outline,
						)
						.clicked()
							&& let Some(text) = self.resource_snapshot()
						{
							ui.ctx().copy_text(text);
							self.resources.copied_until = Some(ui.input(|i| i.time) + 2.5);
							ui.ctx()
								.request_repaint_after(std::time::Duration::from_secs(3));
						}
					});
				},
			);
		});
	}

	fn resource_rows(&self, ui: &mut egui::Ui, sample: &Sample) {
		let row = |ui: &mut egui::Ui, key: &str, value: String| {
			ui.horizontal(|ui| {
				ui.label(crate::i18n::translate(key));
				ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
					ui.label(value);
				});
			});
		};
		let bytes = |value: Option<u64>| {
			value.map_or_else(|| "—".to_owned(), diagnostics::resource::format_bytes)
		};
		row(ui, "resources-working-set", bytes(sample.working_set_bytes));
		row(ui, "resources-private", bytes(sample.private_bytes));
		row(
			ui,
			"resources-cpu",
			sample
				.cpu_percent
				.map_or_else(|| "—".to_owned(), |p| format!("{p:.1}%")),
		);
		row(
			ui,
			"resources-threads",
			sample
				.thread_count
				.map_or_else(|| "—".to_owned(), |n| n.to_string()),
		);
		row(
			ui,
			"resources-uptime",
			sample
				.uptime
				.map_or_else(|| "—".to_owned(), diagnostics::resource::format_duration),
		);
		let counters = sample.counters;
		row(
			ui,
			"resources-resident",
			format!(
				"{} · {}",
				counters.resident_rows,
				diagnostics::resource::format_bytes(counters.resident_bytes)
			),
		);
		row(
			ui,
			"resources-images",
			diagnostics::resource::format_bytes(counters.image_working_set_bytes),
		);
		row(
			ui,
			"resources-textures",
			format!(
				"{} · {}",
				diagnostics::resource::format_bytes(counters.texture_bytes),
				counters.texture_count
			),
		);
		if let Some(bytes) = counters.disk_cache_bytes {
			row(
				ui,
				"resources-disk-cache",
				diagnostics::resource::format_bytes(bytes),
			);
		}
	}

	/// Working-set history as a polyline, scaled to the largest kept sample.
	fn resource_sparkline(&self, ui: &mut egui::Ui) {
		let values: Vec<f64> = self
			.resources
			.monitor
			.samples()
			.filter_map(|sample| sample.working_set_bytes)
			.map(|bytes| bytes as f64)
			.collect();
		if values.len() < 2 {
			return;
		}
		let colors = design::palette(ui);
		let (rect, _) =
			ui.allocate_exact_size(egui::vec2(ui.available_width(), 44.0), egui::Sense::hover());
		let max = values.iter().copied().fold(1.0_f64, f64::max);
		let points: Vec<egui::Pos2> = values
			.iter()
			.enumerate()
			.map(|(index, value)| {
				let x = rect.left() + rect.width() * index as f32 / (values.len() - 1) as f32;
				let y = rect.bottom() - (value / max) as f32 * rect.height();
				egui::pos2(x, y)
			})
			.collect();
		ui.painter().add(egui::Shape::line(
			points,
			egui::Stroke::new(1.5, colors.accent),
		));
	}
}
