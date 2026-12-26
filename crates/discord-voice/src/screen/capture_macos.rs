//! ScreenCaptureKit adapter. Native frame access and process identity queries use OS bindings.
#![allow(unsafe_code)]

use super::{
	MAX_FRAME_HEIGHT, MAX_FRAME_WIDTH, MAX_RAW_BYTES, MAX_SOURCE_HEIGHT, MAX_SOURCE_WIDTH,
	MAX_SOURCES, bounded_name,
};
use crate::screen::{RawFrame, Settings, Source, SourceId};
use screencapturekit::{
	cm::{CMSampleBufferExt, CMSampleBufferSCExt},
	content_sharing_picker::{
		SCContentSharingPicker, SCContentSharingPickerConfiguration, SCContentSharingPickerMode,
		SCPickerOutcome,
	},
	cv::CVPixelBufferLockFlags,
	prelude::*,
	stream::delegate_trait::SCStreamDelegateTrait,
};
use std::borrow::Cow;
use std::sync::{
	Arc,
	atomic::{AtomicBool, Ordering},
	mpsc::{self, SyncSender},
};

fn initialize() {
	static ONCE: std::sync::Once = std::sync::Once::new();
	ONCE.call_once(|| {
		// SAFETY: the no-argument bridge initializes CoreGraphics via CGMainDisplayID.
		unsafe { screencapturekit::ffi::sc_initialize_core_graphics() };
	});
}

pub(crate) fn sources() -> Result<Vec<Source>, &'static str> {
	// The pinned Swift bridge reads includedDisplays via KVC on older
	// systems, where a missing key can raise an Objective-C exception (#1503).
	// Use the existing explicit source list until all picker fields are public.
	if objc2::available!(macos = 15.2) && SCContentSharingPicker::is_available() {
		return Ok(vec![Source {
			id: SourceId::SystemPicker,
			name: "Choose with the macOS system picker".into(),
			width: 0,
			height: 0,
			refresh_hz: 0,
		}]);
	}
	initialize();
	let content = SCShareableContent::get().map_err(
		|_| "Screen sources are unavailable. Allow screen recording in System Settings, then refresh.",
	)?;
	let snapshot = content.snapshot().ok_or("Screen sources are unavailable")?;
	let mut sources = Vec::with_capacity(MAX_SOURCES);

	for display in snapshot.displays {
		let (Ok(width), Ok(height)) = (u32::try_from(display.width), u32::try_from(display.height))
		else {
			continue;
		};
		if width == 0 || height == 0 || width > MAX_SOURCE_WIDTH || height > MAX_SOURCE_HEIGHT {
			continue;
		}
		sources.push(Source {
			id: SourceId::Display(u64::from(display.display_id)),
			name: format!("Display {}", display.display_id),
			width,
			height,
			refresh_hz: 0,
		});
		if sources.len() == MAX_SOURCES {
			return Ok(sources);
		}
	}

	for window in snapshot.windows {
		let Some(title) = window.title.filter(|title| !title.trim().is_empty()) else {
			continue;
		};
		if window
			.owning_app_index
			.and_then(|index| snapshot.applications.get(index))
			.is_none_or(|app| app.process_id as u32 == std::process::id())
			|| !window.is_on_screen
			|| window.window_layer != 0
			|| !window.frame.size.width.is_finite()
			|| !window.frame.size.height.is_finite()
			|| window.frame.size.width <= 0.0
			|| window.frame.size.height <= 0.0
			|| window.frame.size.width > f64::from(MAX_SOURCE_WIDTH)
			|| window.frame.size.height > f64::from(MAX_SOURCE_HEIGHT)
		{
			continue;
		}
		let app = window
			.owning_app_index
			.and_then(|index| snapshot.applications.get(index))
			.map(|app| app.application_name.trim())
			.filter(|name| !name.is_empty());
		let name = app.map_or(title.clone(), |app| format!("{app} — {title}"));
		let (Ok(width), Ok(height)) = (
			u32::try_from(window.frame.size.width.round() as i64),
			u32::try_from(window.frame.size.height.round() as i64),
		) else {
			continue;
		};
		sources.push(Source {
			id: SourceId::Window(u64::from(window.window_id)),
			name: bounded_name(name),
			width,
			height,
			refresh_hz: 0,
		});
		if sources.len() == MAX_SOURCES {
			break;
		}
	}
	Ok(sources)
}

/// Wait for the picker until it answers, the deadline passes or any `stops` flag is set.
fn await_picker<T>(
	receiver: mpsc::Receiver<Result<T, &'static str>>,
	stops: &[&AtomicBool],
	deadline: std::time::Instant,
) -> Result<T, &'static str> {
	let stopped = || stops.iter().any(|stop| stop.load(Ordering::Acquire));
	loop {
		if stopped() {
			return Err("Screen sharing cancelled");
		}
		let remaining = deadline.saturating_duration_since(std::time::Instant::now());
		if remaining.is_zero() {
			return Err("Screen sharing picker timed out; share again to retry");
		}
		match receiver.recv_timeout(remaining.min(std::time::Duration::from_millis(20))) {
			Ok(result) => {
				return if stopped() {
					Err("Screen sharing cancelled")
				} else {
					result
				};
			}
			Err(mpsc::RecvTimeoutError::Timeout) => {}
			Err(mpsc::RecvTimeoutError::Disconnected) => {
				return Err("Screen sharing picker stopped");
			}
		}
	}
}

fn choose_with_system_picker(
	stop: &AtomicBool,
	teardown: &AtomicBool,
) -> Result<SCContentFilter, &'static str> {
	let mut config = SCContentSharingPickerConfiguration::try_new()
		.ok_or("The macOS sharing picker requires macOS 14 or newer")?;
	config.set_allowed_picker_modes(&[
		SCContentSharingPickerMode::SingleDisplay,
		SCContentSharingPickerMode::SingleWindow,
	]);
	config.set_allows_changing_selected_content(false);
	let (send, receive) = mpsc::sync_channel(1);
	SCContentSharingPicker::show(&config, move |outcome| {
		let result = match outcome {
			SCPickerOutcome::Picked(result) => Ok(result),
			SCPickerOutcome::Cancelled => Err("Screen sharing cancelled"),
			SCPickerOutcome::Error(_) => Err("Could not open the macOS sharing picker"),
		};
		let _ = send.try_send(result);
	});
	let result = await_picker(
		receive,
		&[stop, teardown],
		std::time::Instant::now() + std::time::Duration::from_secs(120),
	);
	if result.is_err() {
		SCContentSharingPicker::deactivate();
	}
	let picked = result?;
	let (width, height) = picked.pixel_size();
	let (points_width, points_height) = picked.size();
	if width == 0
		|| height == 0
		|| width > MAX_SOURCE_WIDTH
		|| height > MAX_SOURCE_HEIGHT
		|| !points_width.is_finite()
		|| !points_height.is_finite()
		|| points_width <= 0.0
		|| points_height <= 0.0
	{
		SCContentSharingPicker::deactivate();
		return Err("Selected screen or window is unavailable or too large");
	}
	Ok(picked.filter())
}

struct Handler {
	frames: SyncSender<RawFrame>,
	stop: Arc<AtomicBool>,
}

/// System audio as interleaved 48 kHz stereo `f32`, bounded per buffer and never stored.
struct AudioHandler {
	audio: tokio::sync::mpsc::Sender<crate::screen::AudioChunk>,
	stop: Arc<AtomicBool>,
	ready: Arc<AtomicBool>,
	audio_epoch: Arc<std::sync::atomic::AtomicU64>,
}

impl SCStreamOutputTrait for AudioHandler {
	fn did_output_sample_buffer(&self, sample: CMSampleBuffer, kind: SCStreamOutputType) {
		let epoch = self.audio_epoch.load(Ordering::Acquire);
		if kind != SCStreamOutputType::Audio
			|| self.stop.load(Ordering::Acquire)
			|| !self.ready.load(Ordering::Acquire)
			|| self.audio.capacity() == 0
		{
			return;
		}
		let Some(list) = sample.audio_buffer_list() else {
			return;
		};
		fn samples(bytes: &[u8]) -> impl Iterator<Item = f32> + '_ {
			bytes
				.as_chunks::<4>()
				.0
				.iter()
				.map(|b| f32::from_ne_bytes(*b))
				.map(|s| {
					if s.is_finite() {
						s.clamp(-1.0, 1.0)
					} else {
						0.0
					}
				})
		}

		let interleaved: Vec<f32> = match list.num_buffers() {
			// Planar: one buffer per channel.
			2 => {
				let (Some(left), Some(right)) = (list.buffer(0), list.buffer(1)) else {
					return;
				};
				samples(left.data())
					.zip(samples(right.data()))
					.take(crate::screen::MAX_AUDIO_SAMPLES / 2)
					.flat_map(|(l, r)| [l, r])
					.collect()
			}
			1 => {
				let Some(buffer) = list.buffer(0) else {
					return;
				};
				if buffer.number_channels() == 2 {
					samples(buffer.data())
						.take(crate::screen::MAX_AUDIO_SAMPLES)
						.collect()
				} else {
					samples(buffer.data())
						.take(crate::screen::MAX_AUDIO_SAMPLES / 2)
						.flat_map(|s| [s, s])
						.collect()
				}
			}
			_ => return,
		};
		if interleaved.is_empty() || !interleaved.len().is_multiple_of(2) {
			return;
		}
		// A full queue drops audio rather than blocking the capture callback.
		if self.ready.load(Ordering::Acquire) && !self.stop.load(Ordering::Acquire) {
			let _ = self.audio.try_send(crate::screen::AudioChunk {
				samples: interleaved,
				epoch,
			});
		}
	}
}

impl SCStreamOutputTrait for Handler {
	fn did_output_sample_buffer(&self, sample: CMSampleBuffer, kind: SCStreamOutputType) {
		if kind != SCStreamOutputType::Screen
			|| self.stop.load(Ordering::Acquire)
			|| sample
				.frame_status()
				.is_some_and(|status| !status.has_content())
		{
			return;
		}
		let Some(pixel_buffer) = sample.pixel_buffer() else {
			self.stop.store(true, Ordering::Release);
			return;
		};
		let Ok(guard) = pixel_buffer.lock(CVPixelBufferLockFlags::READ_ONLY) else {
			self.stop.store(true, Ordering::Release);
			return;
		};
		let (buffer_width, buffer_height) = (guard.width(), guard.height());
		// ScreenCaptureKit draws a window of another shape into the corner of the configured
		// picture; keep only that content so the encoder letterboxes it centered.
		let (left, top, width, height) =
			content_pixels(sample.content_rect(), buffer_width, buffer_height);
		let Some(row_bytes) = width.checked_mul(4) else {
			self.stop.store(true, Ordering::Release);
			return;
		};
		let stride = guard.bytes_per_row();
		let Some(source_len) = stride.checked_mul(buffer_height) else {
			self.stop.store(true, Ordering::Release);
			return;
		};
		let Some(data_len) = row_bytes.checked_mul(height) else {
			self.stop.store(true, Ordering::Release);
			return;
		};
		if width == 0
			|| height == 0
			|| buffer_width > MAX_FRAME_WIDTH as usize
			|| buffer_height > MAX_FRAME_HEIGHT as usize
			|| stride < buffer_width * 4
			|| source_len > MAX_RAW_BYTES
			|| data_len > MAX_RAW_BYTES
		{
			self.stop.store(true, Ordering::Release);
			return;
		}

		// SAFETY: the read-only lock guard owns the pixel-buffer lock for this scope;
		// the crate returns a slice spanning its declared row stride and height.
		let Some(source) = (unsafe { guard.as_slice() }) else {
			self.stop.store(true, Ordering::Release);
			return;
		};
		if source.len() < source_len {
			self.stop.store(true, Ordering::Release);
			return;
		}
		let mut data = Vec::with_capacity(data_len);
		for row in source[..source_len]
			.chunks_exact(stride)
			.skip(top)
			.take(height)
		{
			data.extend_from_slice(&row[left * 4..][..row_bytes]);
		}
		let (Ok(width), Ok(height)) = (u32::try_from(width), u32::try_from(height)) else {
			self.stop.store(true, Ordering::Release);
			return;
		};
		let _ = self.frames.try_send(RawFrame {
			width,
			height,
			stride: row_bytes,
			data,
		});
	}
}

/// The frame's content rectangle in buffer pixels: left, top, width, height. Its units are
/// points, but `scalesToFit` makes the content span the picture along one axis, which gives
/// the points-to-pixels factor without trusting a separate display-scale attachment.
fn content_pixels(
	rect: Option<screencapturekit::cg::CGRect>,
	width: usize,
	height: usize,
) -> (usize, usize, usize, usize) {
	let full = (0, 0, width, height);
	let Some(rect) = rect else {
		return full;
	};
	let (x, y, w, h) = (
		rect.origin.x,
		rect.origin.y,
		rect.size.width,
		rect.size.height,
	);
	if width == 0
		|| height == 0
		|| ![x, y, w, h].iter().all(|value| value.is_finite())
		|| x < 0.0
		|| y < 0.0
		|| w <= 0.0
		|| h <= 0.0
	{
		return full;
	}
	let scale = (width as f64 / (x + w)).min(height as f64 / (y + h));
	let left = ((x * scale).round() as usize).min(width - 1);
	let top = ((y * scale).round() as usize).min(height - 1);
	(
		left,
		top,
		((w * scale).round() as usize).clamp(1, width - left),
		((h * scale).round() as usize).clamp(1, height - top),
	)
}

struct Delegate(Arc<AtomicBool>);

impl SCStreamDelegateTrait for Delegate {
	fn did_stop_with_error(&self, _error: screencapturekit::error::SCError) {
		self.0.store(true, Ordering::Release);
	}
}

struct AudioDelegate(SyncSender<Option<i32>>);

impl SCStreamDelegateTrait for AudioDelegate {
	fn did_stop_with_error(&self, error: screencapturekit::error::SCError) {
		let _ = self
			.0
			.try_send(error.stream_error_code().map(|code| code.as_raw()));
	}
}

struct SeparateAudio {
	stream: SCStream,
	failure: mpsc::Receiver<Option<i32>>,
}

impl Drop for SeparateAudio {
	fn drop(&mut self) {
		let _ = self.stream.stop_capture();
	}
}

struct PickerSession(bool);
impl Drop for PickerSession {
	fn drop(&mut self) {
		if self.0 {
			SCContentSharingPicker::deactivate();
		}
	}
}

use client_core::screen::{AudioApp, AudioFilter};

fn audio_app(pid: i32, name: String) -> Option<AudioApp> {
	let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::uninit();
	let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
	// SAFETY: the kernel writes into a correctly sized, aligned BSD info buffer.
	let read = unsafe {
		libc::proc_pidinfo(
			pid,
			libc::PROC_PIDTBSDINFO,
			0,
			info.as_mut_ptr().cast(),
			size,
		)
	};
	if read != size {
		return None;
	}
	// SAFETY: proc_pidinfo returned the complete structure.
	let info = unsafe { info.assume_init() };
	let start = u128::from(info.pbi_start_tvsec) * 1_000_000 + u128::from(info.pbi_start_tvusec);
	AudioApp::new(pid.try_into().ok()?, start, name)
}

pub(crate) fn audio_apps(filter: AudioFilter) -> Vec<AudioApp> {
	initialize();
	let Ok(content) = SCShareableContent::get() else {
		return Vec::new();
	};
	// Prefer visible applications over background helper processes in the bounded picker.
	let mut visible = std::collections::HashSet::new();
	for window in content.windows().into_iter().take(256) {
		if window.window_layer() == 0
			&& window.is_on_screen()
			&& let Some(owner) = window.owning_application()
		{
			visible.insert(owner.process_id());
		}
	}
	let mut apps = content.applications();
	apps.sort_by_key(|app| !visible.contains(&app.process_id()));
	picker_apps(
		filter,
		apps.into_iter()
			.filter_map(|app| audio_app(app.process_id(), app.application_name())),
	)
}

fn picker_apps(filter: AudioFilter, apps: impl Iterator<Item = AudioApp>) -> Vec<AudioApp> {
	const LIMIT: usize = client_core::screen::MAX_AUDIO_APPS;
	let mut selected = Vec::new();
	let mut others = Vec::new();
	for app in apps {
		if filter.allows(app.id) {
			selected.push(app);
			if selected.len() == LIMIT {
				break;
			}
		} else if others.len() < LIMIT {
			others.push(app);
		}
	}
	selected.extend(others.into_iter().take(LIMIT - selected.len()));
	selected
}

// Use a second, audio-only stream. Filtering the picture's stream would
// change the user's selected window or display along with the sound.
fn separate_audio(
	filter: AudioFilter,
	handler: AudioHandler,
) -> Result<SeparateAudio, &'static str> {
	let content = SCShareableContent::get().map_err(|_| "Screen recording permission denied")?;
	let display = content
		.displays()
		.into_iter()
		.next()
		.ok_or("Selected display is no longer available")?;
	let audio_filter = match filter {
		AudioFilter::System => SCContentFilter::create()
			.with_display(&display)
			.with_excluding_windows(&[])
			.build(),
		AudioFilter::Apps(_) => {
			let apps = content.applications();
			let allowed: Vec<_> = apps
				.iter()
				.filter(|app| {
					audio_app(app.process_id(), app.application_name())
						.is_some_and(|app| filter.allows(app.id))
				})
				.take(client_core::screen::MAX_AUDIO_APPS)
				.collect();
			if allowed.is_empty() {
				return Err("System audio callback could not be registered");
			}
			SCContentFilter::create()
				.with_display(&display)
				.with_including_applications(&allowed, &[])
				.build()
		}
		AudioFilter::Source => unreachable!("source audio uses the picture stream"),
	};
	let config = SCStreamConfiguration::new()
		.with_width(2)
		.with_height(2)
		.with_fps(1)
		.with_captures_audio(true)
		.with_sample_rate(48_000)
		.with_channel_count(2)
		.with_excludes_current_process_audio(true);
	let (send, failure) = mpsc::sync_channel(1);
	let mut stream = SCStream::new_with_delegate(&audio_filter, &config, AudioDelegate(send));
	stream
		.add_output_handler(handler, SCStreamOutputType::Audio)
		.ok_or("System audio callback could not be registered")?;
	if stream.start_capture().is_err() {
		// A timed-out native start may still complete.
		let _ = stream.stop_capture();
		return Err("System audio capture could not be started");
	}
	Ok(SeparateAudio { stream, failure })
}

pub(crate) struct Capture {
	separate_sound: Option<SeparateAudio>,
	stream: SCStream,
	_system_picker: PickerSession,
	/// Why shared audio could not start, if it did. Video keeps flowing without it.
	audio_failure: Option<Cow<'static, str>>,
}

impl Capture {
	/// The stopped audio capture's reason, reported once. Video is unaffected.
	pub(crate) fn audio_failure(&mut self) -> Option<Cow<'static, str>> {
		if let Some(code) = self
			.separate_sound
			.as_ref()
			.and_then(|sound| sound.failure.try_recv().ok())
		{
			self.separate_sound.take();
			return Some(match code {
				Some(code) => {
					format!("System audio capture stopped (ScreenCaptureKit error {code})").into()
				}
				None => Cow::Borrowed("System audio capture stopped"),
			});
		}
		self.audio_failure.take()
	}

	pub(crate) fn start(
		settings: Settings,
		frames: SyncSender<RawFrame>,
		audio: Option<tokio::sync::mpsc::Sender<crate::screen::AudioChunk>>,
		stop: Arc<AtomicBool>,
		ready: Arc<AtomicBool>,
		audio_epoch: Arc<std::sync::atomic::AtomicU64>,
		teardown: Arc<AtomicBool>,
	) -> Result<Self, &'static str> {
		initialize();
		if settings.width == 0
			|| settings.height == 0
			|| settings.width > MAX_FRAME_WIDTH
			|| settings.height > MAX_FRAME_HEIGHT
			|| settings.fps == 0
		{
			return Err("Invalid screen capture settings");
		}
		// Own the picker before selection so every later error/cancellation deactivates it.
		let system_picker = PickerSession(settings.source == SourceId::SystemPicker);
		let filter = match settings.source {
			SourceId::SystemPicker => choose_with_system_picker(&stop, &teardown)?,
			SourceId::Display(id) => {
				let content =
					SCShareableContent::get().map_err(|_| "Screen recording permission denied")?;
				let display = content
					.displays()
					.into_iter()
					.find(|display| u64::from(display.display_id()) == id)
					.ok_or("Selected display is no longer available")?;
				if display.width() > MAX_SOURCE_WIDTH || display.height() > MAX_SOURCE_HEIGHT {
					return Err("Selected display is too large to capture");
				}
				SCContentFilter::create()
					.with_display(&display)
					.with_excluding_windows(&[])
					.build()
			}
			SourceId::Window(id) => {
				let content =
					SCShareableContent::get().map_err(|_| "Screen recording permission denied")?;
				let window = content
					.windows()
					.into_iter()
					.find(|window| u64::from(window.window_id()) == id)
					.ok_or("Selected window is no longer available")?;
				let size = window.frame().size;
				if !window.is_on_screen()
					|| window.window_layer() != 0
					|| !size.width.is_finite()
					|| !size.height.is_finite()
					|| size.width <= 0.0
					|| size.height <= 0.0
					|| size.width > f64::from(MAX_SOURCE_WIDTH)
					|| size.height > f64::from(MAX_SOURCE_HEIGHT)
				{
					return Err("Selected window is unavailable or too large");
				}
				SCContentFilter::create().with_window(&window).build()
			}
			#[allow(unreachable_patterns)] // Portal may be absent from platform-scoped models.
			_ => return Err("The desktop screen picker is available only on Linux"),
		};
		let mut config = SCStreamConfiguration::new()
			.with_width(settings.width)
			.with_height(settings.height)
			.with_pixel_format(PixelFormat::BGRA)
			.with_preserves_aspect_ratio(true)
			.with_scales_to_fit(true)
			.with_shows_cursor(settings.cursor)
			.with_fps(settings.fps)
			.with_queue_depth(3);
		if audio.is_some() && settings.audio_filter == AudioFilter::Source {
			// Serein's own playback is excluded so the call is not echoed into the stream.
			config = config
				.with_captures_audio(true)
				.with_sample_rate(48_000)
				.with_channel_count(2)
				.with_excludes_current_process_audio(true);
		}
		if !config.preserves_aspect_ratio() {
			return Err("Screen sharing requires macOS 14 or newer");
		}
		if stop.load(Ordering::Acquire) {
			return Err("Screen sharing cancelled");
		}
		let mut stream = SCStream::new_with_delegate(&filter, &config, Delegate(stop.clone()));
		if stream
			.add_output_handler(
				Handler {
					frames,
					stop: stop.clone(),
				},
				SCStreamOutputType::Screen,
			)
			.is_none()
		{
			return Err("Screen capture frame callback could not be registered");
		}
		let mut audio_failure = None;
		let mut handler = audio.map(|audio| AudioHandler {
			audio,
			stop: stop.clone(),
			ready,
			audio_epoch,
		});
		if settings.audio_filter == AudioFilter::Source
			&& let Some(handler) = handler.take()
			&& stream
				.add_output_handler(handler, SCStreamOutputType::Audio)
				.is_none()
		{
			audio_failure = Some(Cow::Borrowed(
				"System audio callback could not be registered; share without audio",
			));
		}
		if stop.load(Ordering::Acquire) {
			return Err("Screen sharing cancelled");
		}
		stream
			.start_capture()
			.map_err(|_| "Screen capture could not be started")?;
		let separate_sound = handler.and_then(|handler| {
			separate_audio(settings.audio_filter, handler)
				.map_err(|reason| {
					audio_failure = Some(Cow::Borrowed(reason));
				})
				.ok()
		});
		Ok(Self {
			separate_sound,
			stream,
			_system_picker: system_picker,
			audio_failure,
		})
	}
}

impl Drop for Capture {
	fn drop(&mut self) {
		self.separate_sound.take();
		let _ = self.stream.stop_capture();
	}
}

#[cfg(test)]
mod tests {
	use super::{AudioApp, AudioFilter, await_picker, content_pixels, picker_apps};

	#[test]
	fn audio_stop_reports_the_first_error_without_cancelling_the_picture() {
		use screencapturekit::{error::SCError, stream::delegate_trait::SCStreamDelegateTrait};
		use std::sync::{Arc, atomic::Ordering};
		let picture = super::Delegate(Arc::new(AtomicBool::new(false)));
		let (send, failure) = mpsc::sync_channel(1);
		let sound = super::AudioDelegate(send);
		sound.did_stop_with_error(SCError::from_error_code(-3801));
		sound.did_stop_with_error(SCError::from_error_code(-3802));
		assert_eq!(failure.try_recv(), Ok(Some(-3801)));
		assert!(failure.try_recv().is_err());
		assert!(!picture.0.load(Ordering::Acquire));
		picture.did_stop_with_error(SCError::from_error_code(-3802));
		assert!(picture.0.load(Ordering::Acquire));
	}

	#[test]
	fn selected_background_app_survives_visible_apps_filling_the_picker() {
		let mut ids = [0; client_core::screen::MAX_AUDIO_APPS];
		let last = ids.len() as u64 + 1;
		ids[0] = last;
		let apps = (1..=last).map(|id| AudioApp {
			id,
			name: id.to_string(),
		});
		let result = picker_apps(AudioFilter::Apps(ids), apps);
		assert_eq!(result.len(), ids.len());
		assert!(result.iter().any(|app| app.id == last));
	}
	use screencapturekit::cg::CGRect;
	use std::sync::{atomic::AtomicBool, mpsc};
	use std::time::{Duration, Instant};

	#[test]
	fn system_picker_wait_is_bounded_and_rejects_results_after_teardown() {
		let (send, receive) = mpsc::sync_channel(1);
		send.send(Ok(42u8)).unwrap();
		assert_eq!(
			await_picker(
				receive,
				&[&AtomicBool::new(false)],
				Instant::now() + Duration::from_secs(1)
			),
			Ok(42)
		);
		let (send, receive) = mpsc::sync_channel(1);
		send.send(Ok(42u8)).unwrap();
		assert_eq!(
			await_picker(
				receive,
				&[&AtomicBool::new(true)],
				Instant::now() + Duration::from_secs(1)
			),
			Err("Screen sharing cancelled")
		);
		// Call teardown cancels a pending picker even while capture itself is still running.
		let (_send, receive) = mpsc::sync_channel::<Result<(), &'static str>>(1);
		assert_eq!(
			await_picker(
				receive,
				&[&AtomicBool::new(false), &AtomicBool::new(true)],
				Instant::now() + Duration::from_secs(60)
			),
			Err("Screen sharing cancelled")
		);
		let (_send, receive) = mpsc::sync_channel::<Result<(), &'static str>>(1);
		assert_eq!(
			await_picker(receive, &[&AtomicBool::new(false)], Instant::now()),
			Err("Screen sharing picker timed out; share again to retry")
		);
		let (send, receive) = mpsc::sync_channel::<Result<(), &'static str>>(1);
		drop(send);
		assert_eq!(
			await_picker(
				receive,
				&[&AtomicBool::new(false)],
				Instant::now() + Duration::from_secs(1)
			),
			Err("Screen sharing picker stopped")
		);
	}

	#[test]
	fn content_rect_maps_to_buffer_pixels_in_any_unit() {
		// A portrait window fitted into 1920x1080 at the corner, in Retina points and pixels.
		for (rect, expected) in [
			(CGRect::new(0.0, 0.0, 270.0, 540.0), (0, 0, 540, 1080)),
			(CGRect::new(0.0, 0.0, 540.0, 1080.0), (0, 0, 540, 1080)),
			// Already centered content keeps its offset.
			(CGRect::new(345.0, 0.0, 270.0, 540.0), (690, 0, 540, 1080)),
			(CGRect::new(0.0, 0.0, 960.0, 300.0), (0, 0, 1920, 600)),
		] {
			assert_eq!(content_pixels(Some(rect), 1920, 1080), expected);
		}
		for rect in [
			None,
			Some(CGRect::new(0.0, 0.0, 0.0, 10.0)),
			Some(CGRect::new(f64::NAN, 0.0, 1.0, 1.0)),
		] {
			assert_eq!(content_pixels(rect, 1920, 1080), (0, 0, 1920, 1080));
		}
	}
}
