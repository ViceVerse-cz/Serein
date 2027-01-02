//! Session end notice for Linux logout/shutdown across desktop environments:
//!
//! 1. The XDG Desktop Portal `Inhibit` monitor (`CreateMonitor` / `StateChanged`), which covers
//!    GNOME and KDE Plasma 6.9+ (`plasma-workspace` commit `2c959a57`).
//! 2. KDE Plasma < 6.9 via `org.kde.Shutdown` bus-name ownership and
//!    `org.kde.ksmserver`'s `isShuttingDown()` method, because `plasma-shutdown` in Plasma 6.8
//!    and earlier never calls `org.kde.SessionState.endSession` before KWin closes Wayland
//!    windows.
//! 3. `org.freedesktop.login1.Manager.PrepareForShutdown` on the system bus as a fallback for
//!    `systemctl poweroff`/`reboot` and compositors whose portal lacks `Inhibit`.
//!
//! Plasma closes every Wayland window once at logout and waits until each is destroyed. Discord
//! (Electron) passes because hiding to the tray destroys its toplevel; winit cannot unmap a
//! Wayland surface, so a window hidden to the tray still exists there. Knowing the session is
//! ending lets that close exit instead of hiding again.

#[cfg(any(target_os = "linux", test))]
use std::sync::atomic::AtomicU64;
use std::sync::{
	Arc,
	atomic::{AtomicBool, AtomicU8, Ordering},
};

const RUNNING: u8 = 1;
const QUERY_END: u8 = 2;
const ENDING: u8 = 3;

const PROBE_IDLE: u8 = 0;
const PROBE_PENDING: u8 = 1;
const PROBE_DONE: u8 = 2;

/// Outcome of a deferred KDE shutdown check triggered while `org.kde.Shutdown` is on the bus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseCheck {
	/// Wait for the asynchronous `ksmserver.isShuttingDown()` reply.
	Pending,
	/// The desktop session is ending; let the close exit.
	Ending,
	/// The desktop session is not ending; hide to the tray normally.
	NotEnding,
}

#[derive(Debug)]
struct Shared {
	portal_state: AtomicU8,
	logind_ending: AtomicBool,
	kde_shutdown_owner: AtomicBool,
	kde_ending: AtomicBool,
	kde_probe: AtomicU8,
	/// Incremented on every `org.kde.Shutdown` ownership transition so a stale reply cannot
	/// authorize `system_close` after the shutdown owner has gone away.
	#[cfg(any(target_os = "linux", test))]
	kde_epoch: AtomicU64,
}

impl Default for Shared {
	fn default() -> Self {
		Self {
			portal_state: AtomicU8::new(RUNNING),
			logind_ending: AtomicBool::new(false),
			kde_shutdown_owner: AtomicBool::new(false),
			kde_ending: AtomicBool::new(false),
			kde_probe: AtomicU8::new(PROBE_IDLE),
			#[cfg(any(target_os = "linux", test))]
			kde_epoch: AtomicU64::new(0),
		}
	}
}

impl Shared {
	fn ending(&self) -> bool {
		self.portal_state.load(Ordering::Acquire) >= QUERY_END
			|| self.logind_ending.load(Ordering::Acquire)
			|| self.kde_ending.load(Ordering::Acquire)
	}

	/// `kde_ending` is intentionally excluded here: `ksmserver.isShuttingDown()` is also true
	/// during manual `Checkpoint` session saves, which do not close windows. Treating it as
	/// `ending` (not `ended`) exits when KWin actually sends `CloseRequested` without quitting
	/// on a manual save.
	fn ended(&self) -> bool {
		self.portal_state.load(Ordering::Acquire) == ENDING
			|| self.logind_ending.load(Ordering::Acquire)
	}

	/// Checks whether a window close is already ending or should wait for
	/// `ksmserver.isShuttingDown()`. Returns [`CloseCheck::Pending`] only while
	/// `org.kde.Shutdown` currently owns its D-Bus name, so ordinary close clicks
	/// never block or touch D-Bus.
	fn request_kde_close_check(&self) -> CloseCheck {
		if self.ending() {
			return CloseCheck::Ending;
		}
		if !self.kde_shutdown_owner.load(Ordering::Acquire) {
			return CloseCheck::NotEnding;
		}
		self.kde_probe.store(PROBE_PENDING, Ordering::Release);
		CloseCheck::Pending
	}

	#[cfg(any(target_os = "linux", test))]
	fn kde_epoch(&self) -> u64 {
		self.kde_epoch.load(Ordering::Acquire)
	}

	#[cfg(any(target_os = "linux", test))]
	fn set_kde_ending_for_epoch(&self, epoch: u64, shutting_down: bool) -> bool {
		if self.kde_epoch.load(Ordering::Acquire) != epoch
			|| !self.kde_shutdown_owner.load(Ordering::Acquire)
		{
			return false;
		}
		let was_ending = self.kde_ending.swap(shutting_down, Ordering::AcqRel);
		shutting_down != was_ending
	}

	#[cfg(any(target_os = "linux", test))]
	fn finish_kde_probe(&self, epoch: u64, shutting_down: bool) -> bool {
		let current = self.kde_epoch.load(Ordering::Acquire) == epoch
			&& self.kde_shutdown_owner.load(Ordering::Acquire);
		if current {
			self.kde_ending.store(shutting_down, Ordering::Release);
		}
		let _ = self.kde_probe.compare_exchange(
			PROBE_PENDING,
			PROBE_DONE,
			Ordering::AcqRel,
			Ordering::Acquire,
		);
		current
	}

	#[cfg(any(target_os = "linux", test))]
	fn set_kde_shutdown_owner(&self, present: bool) -> bool {
		self.kde_epoch.fetch_add(1, Ordering::AcqRel);
		self.kde_shutdown_owner.store(present, Ordering::Release);
		if !present {
			let was_ending = self.kde_ending.swap(false, Ordering::AcqRel);
			let resolved_probe = self
				.kde_probe
				.compare_exchange(
					PROBE_PENDING,
					PROBE_DONE,
					Ordering::AcqRel,
					Ordering::Acquire,
				)
				.is_ok();
			return was_ending || resolved_probe;
		}
		false
	}

	fn take_close_check(&self) -> CloseCheck {
		if self.ending() {
			self.kde_probe.store(PROBE_IDLE, Ordering::Release);
			return CloseCheck::Ending;
		}
		match self.kde_probe.load(Ordering::Acquire) {
			PROBE_PENDING if self.kde_shutdown_owner.load(Ordering::Acquire) => CloseCheck::Pending,
			PROBE_PENDING | PROBE_DONE => {
				self.kde_probe.store(PROBE_IDLE, Ordering::Release);
				CloseCheck::NotEnding
			}
			_ => CloseCheck::NotEnding,
		}
	}
}

#[derive(Clone, Debug)]
pub struct Monitor {
	shared: Arc<Shared>,
	#[cfg(target_os = "linux")]
	kde_notify: Arc<tokio::sync::Notify>,
}

impl Monitor {
	/// Watches on the current Tokio runtime; `wake` runs after every state change.
	#[cfg(target_os = "linux")]
	pub fn start(wake: impl Fn() + Send + Sync + 'static) -> Option<Self> {
		let runtime = tokio::runtime::Handle::try_current().ok()?;
		let shared = Arc::new(Shared::default());
		let kde_notify = Arc::new(tokio::sync::Notify::new());
		let wake = Arc::new(wake);
		{
			let shared = shared.clone();
			let wake = wake.clone();
			runtime.spawn(watch_portal_with_retry(shared, wake));
		}
		{
			let shared = shared.clone();
			let wake = wake.clone();
			runtime.spawn(async move {
				let _ = watch_logind(&shared, &*wake).await;
			});
		}
		if is_kde_session() {
			let shared = shared.clone();
			let notify = kde_notify.clone();
			runtime.spawn(async move {
				if let Err(error) = watch_kde_shutdown(&shared, &notify, &*wake).await {
					eprintln!(
						"KDE shutdown monitor unavailable ({error}); logout on Plasma < 6.9 may wait for Serein."
					);
				}
			});
		}
		Some(Self { shared, kde_notify })
	}

	/// Other platforms end the session through their own window or app events.
	#[cfg(not(target_os = "linux"))]
	pub fn start(_wake: impl Fn() + Send + Sync + 'static) -> Option<Self> {
		None
	}

	/// The user asked to end the session (it may still be cancelled), or it is ending.
	pub fn ending(&self) -> bool {
		self.shared.ending()
	}

	/// The session is ending and will not be cancelled.
	pub fn ended(&self) -> bool {
		self.shared.ended()
	}

	/// Starts an async `ksmserver.isShuttingDown()` check when `org.kde.Shutdown` is active.
	/// Distinguishes [`CloseCheck::Ending`] from [`CloseCheck::NotEnding`] so a transition to
	/// ending between an earlier [`Self::ending`] snapshot and this call cannot park the window.
	pub fn request_close_check(&self) -> CloseCheck {
		let result = self.shared.request_kde_close_check();
		#[cfg(target_os = "linux")]
		if result == CloseCheck::Pending {
			self.kde_notify.notify_one();
		}
		result
	}

	/// Polls and consumes a completed check started by [`Self::request_close_check`].
	pub fn take_close_check(&self) -> CloseCheck {
		self.shared.take_close_check()
	}
}

#[cfg(target_os = "linux")]
fn is_kde_session() -> bool {
	std::env::var("XDG_CURRENT_DESKTOP")
		.ok()
		.is_some_and(|desktop| {
			desktop
				.split(':')
				.any(|name| name.eq_ignore_ascii_case("KDE"))
		})
}

#[cfg(target_os = "linux")]
async fn watch_portal_with_retry(shared: Arc<Shared>, wake: Arc<dyn Fn() + Send + Sync>) {
	const MAX_RETRIES: u8 = 5;
	let mut retries = 0;
	let mut ever_established = false;
	loop {
		let established = match watch_portal(&shared, &*wake).await {
			Ok(established) => established,
			Err(error) => {
				if retries == 0 && !ever_established {
					eprintln!(
						"Session end monitor unavailable ({error}); logout may wait for Serein."
					);
				}
				false
			}
		};
		ever_established |= established;
		// Only retry if a monitor previously ran (e.g. xdg-desktop-portal restarted). Portals
		// without Inhibit fail during setup, so retrying them would be pointless noise.
		if !ever_established || retries >= MAX_RETRIES {
			return;
		}
		retries += 1;
		tokio::time::sleep(std::time::Duration::from_secs(2)).await;
	}
}

#[cfg(target_os = "linux")]
async fn watch_portal(shared: &Shared, wake: &(impl Fn() + ?Sized)) -> ashpd::Result<bool> {
	use ashpd::desktop::inhibit::{InhibitProxy, SessionState};
	use futures_util::StreamExt;
	const PORTAL_BUS_NAME: &str = "org.freedesktop.portal.Desktop";
	let proxy = InhibitProxy::new().await?;
	// zbus keeps `receive_state_changed()` open across `NameOwnerChanged`, so watch the portal
	// owner separately and recreate the monitor session when the portal daemon restarts.
	let dbus = zbus::fdo::DBusProxy::new(proxy.connection()).await?;
	let mut owner_changes = std::pin::pin!(
		dbus.receive_name_owner_changed_with_args(&[(0, PORTAL_BUS_NAME)])
			.await?
	);
	// Subscribe first: the portal sends the current state right after creating the monitor.
	let mut changes = std::pin::pin!(proxy.receive_state_changed().await?);
	let session = proxy.create_monitor(None, Default::default()).await?;
	let portal_owner = dbus
		.get_name_owner(PORTAL_BUS_NAME.try_into().unwrap())
		.await
		.ok();
	loop {
		tokio::select! {
			changed = owner_changes.next() => {
				let Some(signal) = changed else {
					break;
				};
				let Ok(args) = signal.args() else {
					continue;
				};
				let new_owner = args.new_owner().as_ref();
				if portal_owner.is_some()
					&& new_owner.map(|owner| owner.as_str())
						== portal_owner.as_ref().map(|owner| owner.as_str())
				{
					// Ignore the activation event for the portal instance that served create_monitor.
					continue;
				}
				break;
			}
			next = changes.next() => {
				let Some(change) = next else {
					break;
				};
				let value = change.session_state();
				shared.portal_state.store(value as u8, Ordering::Release);
				wake();
				if value == SessionState::QueryEnd {
					// Serein never blocks logout, so answer at once instead of making the session wait.
					if let Err(error) = proxy.query_end_response(&session).await {
						eprintln!("Session end response failed ({error}); continuing to watch session.");
					}
				}
			}
		}
	}
	Ok(true)
}

#[cfg(target_os = "linux")]
async fn watch_logind(shared: &Shared, wake: &(impl Fn() + ?Sized)) -> zbus::Result<()> {
	use futures_util::StreamExt;
	let bus = zbus::Connection::system().await?;
	let manager = zbus::Proxy::new(
		&bus,
		"org.freedesktop.login1",
		"/org/freedesktop/login1",
		"org.freedesktop.login1.Manager",
	)
	.await?;
	let mut signals = std::pin::pin!(manager.receive_signal("PrepareForShutdown").await?);
	while let Some(signal) = signals.next().await {
		if let Ok(ending) = signal.body().deserialize::<bool>() {
			shared.logind_ending.store(ending, Ordering::Release);
			wake();
		}
	}
	Ok(())
}

#[cfg(target_os = "linux")]
async fn watch_kde_shutdown(
	shared: &Shared,
	notify: &tokio::sync::Notify,
	wake: &(impl Fn() + ?Sized),
) -> zbus::Result<()> {
	use futures_util::StreamExt;
	const SHUTDOWN_BUS_NAME: &str = "org.kde.Shutdown";
	const QUERY_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(500);

	let bus = zbus::Connection::session().await?;
	let dbus = zbus::fdo::DBusProxy::new(&bus).await?;
	// Subscribe before querying initial ownership so a name appearing in between is not missed.
	let mut owner_changes = std::pin::pin!(
		dbus.receive_name_owner_changed_with_args(&[(0, SHUTDOWN_BUS_NAME)])
			.await?
	);
	let initial = tokio::time::timeout(
		QUERY_TIMEOUT,
		dbus.name_has_owner(SHUTDOWN_BUS_NAME.try_into().unwrap()),
	)
	.await;
	if matches!(initial, Ok(Ok(true))) {
		shared.set_kde_shutdown_owner(true);
		let epoch = shared.kde_epoch();
		let shutting_down =
			query_ksmserver_shutting_down_if_owned(&bus, &dbus, SHUTDOWN_BUS_NAME, QUERY_TIMEOUT)
				.await;
		if shutting_down && shared.set_kde_ending_for_epoch(epoch, true) {
			wake();
		}
	}
	loop {
		tokio::select! {
			changed = owner_changes.next() => {
				let Some(signal) = changed else {
					break;
				};
				let Ok(args) = signal.args() else {
					continue;
				};
				let present = args.new_owner().as_ref().is_some_and(|owner| !owner.is_empty());
				if !present {
					if shared.set_kde_shutdown_owner(false) {
						wake();
					}
					continue;
				}
				shared.set_kde_shutdown_owner(true);
				let epoch = shared.kde_epoch();
				let shutting_down = query_ksmserver_shutting_down_if_owned(
					&bus,
					&dbus,
					SHUTDOWN_BUS_NAME,
					QUERY_TIMEOUT,
				)
				.await;
				if shared.set_kde_ending_for_epoch(epoch, shutting_down) {
					wake();
				}
			}
			_ = notify.notified() => {
				if !shared.kde_shutdown_owner.load(Ordering::Acquire) {
					shared.finish_kde_probe(shared.kde_epoch(), false);
					wake();
					continue;
				}
				let epoch = shared.kde_epoch();
				let shutting_down = query_ksmserver_shutting_down_if_owned(
					&bus,
					&dbus,
					SHUTDOWN_BUS_NAME,
					QUERY_TIMEOUT,
				)
				.await;
				shared.finish_kde_probe(epoch, shutting_down);
				wake();
			}
		}
	}
	if shared.set_kde_shutdown_owner(false) {
		wake();
	}
	Ok(())
}

#[cfg(target_os = "linux")]
async fn query_ksmserver_shutting_down_if_owned(
	bus: &zbus::Connection,
	dbus: &zbus::fdo::DBusProxy<'_>,
	shutdown_name: &str,
	timeout: std::time::Duration,
) -> bool {
	let shutting_down = matches!(
		tokio::time::timeout(timeout, async {
			let ksmserver = zbus::Proxy::new(
				bus,
				"org.kde.ksmserver",
				"/KSMServer",
				"org.kde.KSMServerInterface",
			)
			.await?;
			ksmserver.call::<_, _, bool>("isShuttingDown", &()).await
		})
		.await,
		Ok(Ok(true))
	);
	if !shutting_down {
		return false;
	}
	// Re-check ownership right after the positive reply so a concurrent owner loss cannot slip
	// through while `owner_changes` waits to be polled.
	matches!(
		tokio::time::timeout(
			timeout,
			dbus.name_has_owner(shutdown_name.try_into().unwrap()),
		)
		.await,
		Ok(Ok(true))
	)
}

#[cfg(test)]
mod tests {
	use super::{CloseCheck, ENDING, QUERY_END, RUNNING, Shared};
	use std::sync::atomic::Ordering;

	#[test]
	fn kde_close_check_only_defers_while_shutdown_service_is_present() {
		let shared = Shared::default();
		assert_eq!(shared.request_kde_close_check(), CloseCheck::NotEnding);
		assert_eq!(shared.take_close_check(), CloseCheck::NotEnding);

		shared.set_kde_shutdown_owner(true);
		let epoch = shared.kde_epoch();
		assert_eq!(shared.request_kde_close_check(), CloseCheck::Pending);
		assert_eq!(shared.take_close_check(), CloseCheck::Pending);

		shared.finish_kde_probe(epoch, true);
		assert!(shared.ending());
		assert!(
			!shared.ended(),
			"KDE Checkpoint state must not quit without a close request"
		);
		assert_eq!(shared.take_close_check(), CloseCheck::Ending);
		assert_eq!(shared.request_kde_close_check(), CloseCheck::Ending);

		// Dropping org.kde.Shutdown clears both ownership and ending state.
		shared.set_kde_shutdown_owner(false);
		assert!(!shared.ending());
		assert_eq!(shared.request_kde_close_check(), CloseCheck::NotEnding);
	}

	#[test]
	fn kde_owner_loss_resolves_pending_close_check_without_hanging() {
		let shared = Shared::default();
		shared.set_kde_shutdown_owner(true);
		let stale_epoch = shared.kde_epoch();
		assert_eq!(shared.request_kde_close_check(), CloseCheck::Pending);
		assert_eq!(shared.take_close_check(), CloseCheck::Pending);

		assert!(shared.set_kde_shutdown_owner(false));
		assert!(!shared.finish_kde_probe(stale_epoch, true));
		assert!(
			!shared.ending(),
			"stale reply must not set ending after owner loss"
		);
		assert_eq!(shared.take_close_check(), CloseCheck::NotEnding);
	}

	#[test]
	fn kde_non_shutdown_probe_allows_hide_to_tray() {
		let shared = Shared::default();
		shared.set_kde_shutdown_owner(true);
		let epoch = shared.kde_epoch();
		assert_eq!(shared.request_kde_close_check(), CloseCheck::Pending);
		shared.finish_kde_probe(epoch, false);
		assert!(!shared.ending());
		assert_eq!(shared.take_close_check(), CloseCheck::NotEnding);
	}

	#[test]
	fn logind_prepare_for_shutdown_sets_and_clears_ended() {
		let shared = Shared::default();
		assert!(!shared.ending());
		assert!(!shared.ended());

		shared.logind_ending.store(true, Ordering::Release);
		assert!(shared.ending());
		assert!(shared.ended());

		shared.logind_ending.store(false, Ordering::Release);
		assert!(!shared.ending());
		assert!(!shared.ended());

		shared.portal_state.store(QUERY_END, Ordering::Release);
		assert!(shared.ending());
		assert!(!shared.ended());

		shared.portal_state.store(ENDING, Ordering::Release);
		assert!(shared.ended());

		shared.portal_state.store(RUNNING, Ordering::Release);
		assert!(!shared.ending());
	}
}
