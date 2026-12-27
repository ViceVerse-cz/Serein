//! The operating system's "reduce motion" accessibility preference.
//!
//! macOS and Windows answer a cheap query, repeated at most once a second while frames are
//! drawn. Linux reads the freedesktop Settings portal off the UI thread and follows its changes;
//! desktops without that key answer through GNOME's `enable-animations` once.

#[cfg(not(target_os = "linux"))]
pub struct ReducedMotion {
	seen: std::cell::Cell<Option<(std::time::Instant, bool)>>,
}

#[cfg(not(target_os = "linux"))]
impl ReducedMotion {
	pub fn watch(
		_runtime: &tokio::runtime::Runtime,
		_wake: impl Fn() + Send + Sync + 'static,
	) -> Self {
		Self {
			seen: std::cell::Cell::new(None),
		}
	}
	/// Whether the system asks applications to avoid motion; unknown counts as no.
	pub fn on(&self) -> bool {
		let now = std::time::Instant::now();
		if let Some((at, on)) = self.seen.get()
			&& now.duration_since(at) < std::time::Duration::from_secs(1)
		{
			return on;
		}
		let on = query();
		self.seen.set(Some((now, on)));
		on
	}
}

#[cfg(target_os = "macos")]
fn query() -> bool {
	objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

/// Settings › Accessibility › Visual effects › Animation effects.
#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
fn query() -> bool {
	use windows::Win32::UI::WindowsAndMessaging::{
		SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
	};
	let mut animations: i32 = 1;
	// SAFETY: this action writes one 32-bit BOOL to the pointer, which outlives the call.
	let read = unsafe {
		SystemParametersInfoW(
			SPI_GETCLIENTAREAANIMATION,
			0,
			Some(std::ptr::from_mut(&mut animations).cast()),
			SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
		)
	};
	read.is_ok() && animations == 0
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
fn query() -> bool {
	false
}

#[cfg(target_os = "linux")]
pub struct ReducedMotion {
	state: std::sync::Arc<std::sync::atomic::AtomicBool>,
	task: tokio::task::JoinHandle<()>,
}

#[cfg(target_os = "linux")]
impl ReducedMotion {
	/// Starts watching the desktop preference and calls `wake` whenever it changes.
	pub fn watch(
		runtime: &tokio::runtime::Runtime,
		wake: impl Fn() + Send + Sync + 'static,
	) -> Self {
		use std::sync::atomic::{AtomicBool, Ordering};
		let state = std::sync::Arc::new(AtomicBool::new(false));
		let task = runtime.spawn({
			let state = state.clone();
			async move {
				let publish = |on: bool| {
					if state.swap(on, Ordering::Relaxed) != on {
						wake();
					}
				};
				// A portal that restarts closes the stream; one without the key is not retried.
				while follow(&publish).await {
					tokio::time::sleep(std::time::Duration::from_secs(3)).await;
				}
			}
		});
		Self { state, task }
	}
	/// Whether the system asks applications to avoid motion; unknown counts as no.
	pub fn on(&self) -> bool {
		self.state.load(std::sync::atomic::Ordering::Relaxed)
	}
}

#[cfg(target_os = "linux")]
impl Drop for ReducedMotion {
	fn drop(&mut self) {
		self.task.abort();
	}
}

/// Follows `org.freedesktop.appearance reduced-motion` until the stream closes. Returns `false`
/// when the portal does not have it, after publishing GNOME's older switch where there is one.
#[cfg(target_os = "linux")]
async fn follow(publish: &impl Fn(bool)) -> bool {
	use ashpd::desktop::settings::{ReducedMotion as Preference, Settings};
	use futures_util::StreamExt;
	use tokio::time::timeout;
	const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);
	let Ok(Ok(settings)) = timeout(TIMEOUT, async {
		let connection = ashpd::zbus::connection::Builder::session()
			.max_queued(std::num::NonZeroUsize::new(8).unwrap())
			.build()
			.await?;
		Settings::with_connection(connection).await
	})
	.await
	else {
		return false;
	};
	// Subscribe before reading so a change between the two is not lost.
	let changes = timeout(TIMEOUT, settings.receive_reduced_motion_changed()).await;
	let read = || async {
		let read = timeout(TIMEOUT, settings.reduced_motion()).await;
		Some(read.ok()?.ok()? == Preference::ReducedMotion)
	};
	let (Ok(Ok(changes)), Some(on)) = (changes, read().await) else {
		if let Ok(Ok(animations)) = timeout(
			TIMEOUT,
			settings.read::<bool>("org.gnome.desktop.interface", "enable-animations"),
		)
		.await
		{
			publish(!animations);
		}
		return false;
	};
	publish(on);
	let mut changes = std::pin::pin!(changes);
	while changes.next().await.is_some() {
		let Some(on) = read().await else {
			break;
		};
		publish(on);
	}
	true
}
