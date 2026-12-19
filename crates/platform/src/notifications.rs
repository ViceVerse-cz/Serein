//! Device-preference-controlled OS alerts. Message previews are bounded before reaching this worker.
use std::sync::{
	Arc, Mutex,
	atomic::{AtomicU64, Ordering},
	mpsc::{self, Receiver, SyncSender},
};

use crate::compositor::Valid;

// Windows delivers activation through its callback; other platforms retain one cancellable future.
#[cfg(target_os = "windows")]
type NotificationHandle = ();
#[cfg(not(target_os = "windows"))]
struct NotificationHandle {
	response: Option<std::pin::Pin<Box<dyn std::future::Future<Output = ()>>>>,
	close: Box<dyn FnOnce()>,
}

/// Restores the window from the notification thread, applying the desktop's activation
/// token when one was delivered with the click. The second argument rechecks that the alert
/// generation is still current, so a deferred compositor restore can discard a dismissed click.
type Restore = Arc<dyn Fn(Option<&str>, Valid) + Send + Sync>;

#[derive(Clone)]
struct Activation {
	send: SyncSender<(u64, Option<model::Id>)>,
	generation: u64,
	channel: Option<model::Id>,
	wake: Arc<dyn Fn() + Send + Sync>,
	restore: Restore,
	/// Shared with `Notifications`; the lifecycle lock keeps the generation check and the
	/// restore in one step so a dismissal cannot land between them.
	current: Arc<AtomicU64>,
	lifecycle: Arc<Mutex<()>>,
}
impl Activation {
	/// `token` is the compositor activation token attached to the click, when the desktop
	/// provides one. Generic alerts have no channel but still restore the window.
	fn clicked(&self, token: Option<&str>) {
		let _lifecycle = self
			.lifecycle
			.lock()
			.unwrap_or_else(|error| error.into_inner());
		let current = self.current.load(Ordering::Acquire);
		if current != self.generation || current & 1 == 0 {
			return;
		}
		if self.send.try_send((self.generation, self.channel)).is_ok() {
			// The compositor restores on another thread or through a queued backend. It rechecks
			// this predicate immediately before the IPC, so a later dismissal still wins.
			let shared = Arc::clone(&self.current);
			let generation = self.generation;
			let valid: Valid = Arc::new(move || {
				shared.load(Ordering::Acquire) == generation && generation & 1 == 1
			});
			(self.restore)(token, valid);
			(self.wake)();
		}
	}
}

// Eight bounded commands; overflow drops an alert, never message state.
const QUEUE_ITEMS: usize = 8;
const GENERIC_BODY: &str = "You have a new message.";
const TITLE_BYTES: usize = 256;
const BODY_BYTES: usize = 512;
const IMAGE_PATH_BYTES: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Status {
	Disabled,
	Enabling,
	Ready,
	Denied,
	Unavailable,
	QueueFull,
	/// A delivery attempt failed after the platform preflight succeeded; the next alert retries.
	Failed,
}

impl Status {
	pub fn label(self) -> &'static str {
		match self {
			Self::Disabled => "System notifications are off in Serein settings.",
			Self::Enabling => "Checking system notification permission…",
			Self::Ready => "",
			Self::Denied => "System notifications are disabled in your OS settings.",
			Self::QueueFull => {
				"Notification queue full; an alert was skipped. Unread indicators are retained."
			}
			Self::Unavailable | Self::Failed => {
				#[cfg(target_os = "macos")]
				{
					"System notifications unavailable. Run the packaged Serein.app and check System Settings > Notifications."
				}
				#[cfg(target_os = "windows")]
				{
					"System notifications unavailable. Register the packaged Start Menu shortcut with install-notifications.ps1 and check Windows notification settings."
				}
				#[cfg(not(any(target_os = "macos", target_os = "windows")))]
				{
					"System notifications unavailable. Check your desktop notification service and settings."
				}
			}
		}
	}
}

struct Alert {
	title: Box<str>,
	body: Box<str>,
	image_path: Option<Box<str>>,
}

struct Command {
	generation: u64,
	channel: Option<model::Id>,
	alert: Option<Alert>,
}

/// Created without OS calls or a thread. The worker starts only when the device setting is enabled.
pub struct Notifications {
	activated: Receiver<(u64, Option<model::Id>)>,
	activation_send: SyncSender<(u64, Option<model::Id>)>,
	send: Option<SyncSender<Command>>,
	generation: Arc<AtomicU64>,
	status: Arc<AtomicU64>,
	lifecycle: Arc<Mutex<()>>,
	wake: Arc<dyn Fn() + Send + Sync>,
	restore: Restore,
}

impl Notifications {
	/// `restore` runs on the notification thread when a click needs the window shown; a hidden
	/// window may receive no frames until then. Its first argument is the desktop's activation
	/// token, which is what lets GNOME unminimize and focus the window on Wayland; the second
	/// rechecks that the alert generation is still current.
	pub fn new(
		wake: impl Fn() + Send + Sync + 'static,
		restore: impl Fn(Option<&str>, Valid) + Send + Sync + 'static,
	) -> Self {
		let (activation_send, activated) = mpsc::sync_channel(QUEUE_ITEMS);
		Self {
			activated,
			activation_send,
			send: None,
			generation: Arc::new(AtomicU64::new(0)),
			status: Arc::new(AtomicU64::new(0)),
			lifecycle: Arc::new(Mutex::new(())),
			wake: Arc::new(wake),
			restore: Arc::new(restore),
		}
	}

	/// Enable for this session only. macOS may ask for OS permission; never blocks rendering.
	pub fn set_enabled(&mut self, enabled: bool) {
		if (self.generation.load(Ordering::Acquire) & 1 != 0) == enabled {
			return;
		}
		let generation = {
			let _lifecycle = self
				.lifecycle
				.lock()
				.unwrap_or_else(|error| error.into_inner());
			let generation = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
			self.status.store(
				encoded(
					generation,
					if enabled {
						Status::Enabling
					} else {
						Status::Disabled
					},
				),
				Ordering::Release,
			);
			generation
		};
		if enabled && self.send.is_none() {
			let (send, receive) = mpsc::sync_channel(QUEUE_ITEMS);
			let current = Arc::clone(&self.generation);
			let status = Arc::clone(&self.status);
			let lifecycle = Arc::clone(&self.lifecycle);
			let wake = Arc::clone(&self.wake);
			let restore = Arc::clone(&self.restore);
			let activated = self.activation_send.clone();
			if std::thread::Builder::new()
				.name("serein-notifications".into())
				.spawn(move || {
					worker(
						receive, current, status, wake, restore, activated, lifecycle,
					)
				})
				.is_err()
			{
				self.status
					.store(encoded(generation, Status::Unavailable), Ordering::Release);
				return;
			}
			self.send = Some(send);
		}
		// If full, the next queued command also observes the changed generation and clears.
		if let Some(send) = &self.send {
			let _ = send.try_send(Command {
				generation,
				channel: None,
				alert: None,
			});
		}
	}

	/// Cancel queued alerts and close the outstanding alert where supported. OS history may remain.
	pub fn clear(&mut self) {
		self.set_enabled(false);
	}

	/// Invalidate pending/outstanding alerts after read, mute, DND or connection changes.
	/// Retains the session opt-in and does not request OS authorization again.
	pub fn dismiss(&mut self) {
		let generation = {
			let _lifecycle = self
				.lifecycle
				.lock()
				.unwrap_or_else(|error| error.into_inner());
			let result = match self.status() {
				Status::QueueFull => Status::Ready,
				result => result,
			};
			let generation = self.generation.fetch_add(2, Ordering::AcqRel) + 2;
			self.status
				.store(encoded(generation, result), Ordering::Release);
			generation
		};
		if let Some(send) = &self.send {
			let _ = send.try_send(Command {
				generation,
				channel: None,
				alert: None,
			});
		}
	}

	/// Queue a privacy-preserving generic alert. False means disabled, unavailable or overloaded.
	pub fn notify(&self) -> bool {
		self.enqueue(Alert {
			title: "Serein".into(),
			body: GENERIC_BODY.into(),
			image_path: None,
		})
	}
	pub fn notify_message(&self, title: String, body: String, image_path: Option<String>) -> bool {
		self.message(None, title, body, image_path)
	}
	pub fn notify_channel(
		&self,
		channel: model::Id,
		title: String,
		body: String,
		image_path: Option<String>,
	) -> bool {
		self.message(Some(channel), title, body, image_path)
	}
	/// The channel of a click (if the alert had one) and the predicate that keeps its restore
	/// valid. `None` means no current click. A generic alert still restores the window, so it
	/// is returned with a `None` channel.
	pub fn take_activation(&self) -> Option<(Option<model::Id>, Valid)> {
		let current = self.generation.load(Ordering::Acquire);
		self.activated.try_iter().find_map(|(generation, channel)| {
			(current & 1 != 0 && current == generation).then(|| {
				let shared = Arc::clone(&self.generation);
				let valid: Valid = Arc::new(move || {
					shared.load(Ordering::Acquire) == generation && generation & 1 == 1
				});
				(channel, valid)
			})
		})
	}
	fn message(
		&self,
		channel: Option<model::Id>,
		title: String,
		body: String,
		image_path: Option<String>,
	) -> bool {
		if title.len() > TITLE_BYTES
			|| body.len() > BODY_BYTES
			|| image_path
				.as_ref()
				.is_some_and(|path| path.len() > IMAGE_PATH_BYTES)
		{
			return false;
		}
		self.enqueue_channel(
			Alert {
				title: title.into_boxed_str(),
				body: body.into_boxed_str(),
				image_path: image_path.map(String::into_boxed_str),
			},
			channel,
		)
	}
	fn enqueue(&self, alert: Alert) -> bool {
		self.enqueue_channel(alert, None)
	}
	fn enqueue_channel(&self, alert: Alert, channel: Option<model::Id>) -> bool {
		// `Failed` is a post-preflight delivery failure: the next alert must reach the worker
		// so it can retry. `Unavailable` means preflight could not establish readiness.
		if !matches!(
			self.status(),
			Status::Ready | Status::QueueFull | Status::Failed
		) {
			return false;
		}
		let generation = self.generation.load(Ordering::Acquire);
		let Some(send) = &self.send else { return false };
		match send.try_send(Command {
			generation,
			channel,
			alert: Some(alert),
		}) {
			Ok(()) => true,
			Err(error) => {
				let status = match error {
					mpsc::TrySendError::Full(_) => Status::QueueFull,
					mpsc::TrySendError::Disconnected(_) => Status::Unavailable,
				};
				self.status
					.store(encoded(generation, status), Ordering::Release);
				false
			}
		}
	}

	pub fn status(&self) -> Status {
		let generation = self.generation.load(Ordering::Acquire);
		let value = self.status.load(Ordering::Acquire);
		if value >> 8 != generation {
			return if generation & 1 == 0 {
				Status::Disabled
			} else {
				Status::Enabling
			};
		}
		match value & 255 {
			0 => Status::Disabled,
			1 => Status::Enabling,
			2 => Status::Ready,
			3 => Status::Denied,
			5 => Status::QueueFull,
			6 => Status::Failed,
			_ => Status::Unavailable,
		}
	}
}

impl Drop for Notifications {
	fn drop(&mut self) {
		self.clear();
		// Dropping the sole sender wakes the worker; never join an OS call on the UI thread.
	}
}

fn encoded(generation: u64, status: Status) -> u64 {
	(generation << 8) | status as u64
}

fn worker(
	receive: Receiver<Command>,
	current: Arc<AtomicU64>,
	status: Arc<AtomicU64>,
	wake: Arc<dyn Fn() + Send + Sync>,
	restore: Restore,
	activated: SyncSender<(u64, Option<model::Id>)>,
	lifecycle: Arc<Mutex<()>>,
) {
	let mut generation = 0;
	let mut outcome = Status::Disabled;
	let mut outstanding: Option<NotificationHandle> = None;
	loop {
		#[cfg(not(target_os = "windows"))]
		if let Some(handle) = &mut outstanding
			&& let Some(response) = &mut handle.response
			&& response
				.as_mut()
				.poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
				.is_ready()
		{
			handle.response = None;
		}
		#[cfg(not(target_os = "windows"))]
		let waiting = outstanding
			.as_ref()
			.is_some_and(|handle| handle.response.is_some());
		#[cfg(target_os = "windows")]
		let waiting = false;
		let command = if waiting {
			match receive.recv_timeout(std::time::Duration::from_millis(100)) {
				Ok(command) => command,
				Err(mpsc::RecvTimeoutError::Timeout) => continue,
				Err(mpsc::RecvTimeoutError::Disconnected) => break,
			}
		} else {
			let Ok(command) = receive.recv() else { break };
			command
		};
		let active = current.load(Ordering::Acquire);
		if active != generation {
			close(&mut outstanding);
			let was_enabled = generation & 1 != 0;
			generation = active;
			outcome = if generation & 1 == 0 {
				Status::Disabled
			} else if !was_enabled
				|| status.load(Ordering::Acquire) == encoded(generation, Status::Enabling)
			{
				authorize()
			} else {
				outcome
			};
			publish(&status, generation, outcome);
			wake();
		}
		if outcome == Status::Disabled
			|| command.alert.is_none()
			|| command.generation != generation
			|| current.load(Ordering::Acquire) != generation
		{
			continue;
		}
		// Keep at most one notification/response handle, including in OS history where supported.
		close(&mut outstanding);
		let activation = Activation {
			send: activated.clone(),
			generation,
			channel: command.channel,
			wake: Arc::clone(&wake),
			restore: Arc::clone(&restore),
			current: Arc::clone(&current),
			lifecycle: Arc::clone(&lifecycle),
		};
		outcome = match show(command.alert.as_ref().expect("checked above"), activation) {
			Ok(handle) => {
				outstanding = Some(handle);
				Status::Ready
			}
			Err(()) => Status::Failed,
		};
		if current.load(Ordering::Acquire) != generation {
			close(&mut outstanding);
		}
		publish(&status, generation, outcome);
		wake();
	}
	close(&mut outstanding);
}

fn publish(status: &AtomicU64, generation: u64, outcome: Status) {
	// An OS result must not overwrite the next session/dismissal's state.
	let _ = status.try_update(Ordering::AcqRel, Ordering::Acquire, |current| {
		(current >> 8 == generation).then_some(encoded(generation, outcome))
	});
}

fn authorize() -> Status {
	#[cfg(target_os = "macos")]
	{
		if notify_rust::check_bundle().is_err() {
			return Status::Unavailable;
		}
		request_badge_authorization();
		match notify_rust::request_auth_blocking() {
			Ok(true) => Status::Ready,
			Ok(false) => Status::Denied,
			Err(_) => Status::Unavailable,
		}
	}
	#[cfg(target_os = "windows")]
	{
		use windows::{UI::Notifications::ToastNotificationManager, core::HSTRING};
		let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(
			"cz.viceverse.serein",
		));
		match notifier {
			Ok(notifier) => windows_setting_status(notifier.Setting(), windows_shortcut_exists()),
			Err(_) => Status::Unavailable,
		}
	}
	#[cfg(not(any(target_os = "macos", target_os = "windows")))]
	{
		Status::Ready
	}
}

/// mac-usernotifications 0.3.1 requests only alerts and sounds, which leaves the Dock unread
/// badge without a Notifications setting. Asking for all three first keeps a single prompt;
/// the crate's request afterwards installs its delegate and reports the decided status.
#[cfg(target_os = "macos")]
fn request_badge_authorization() {
	use objc2_user_notifications::{UNAuthorizationOptions, UNUserNotificationCenter};
	let (send, decided) = std::sync::mpsc::sync_channel(1);
	UNUserNotificationCenter::currentNotificationCenter()
		.requestAuthorizationWithOptions_completionHandler(
			UNAuthorizationOptions::Alert
				| UNAuthorizationOptions::Sound
				| UNAuthorizationOptions::Badge,
			&block2::RcBlock::new(
				move |_: objc2::runtime::Bool, _: *mut objc2_foundation::NSError| {
					let _ = send.try_send(());
				},
			),
		);
	let _ = decided.recv();
}

#[cfg(target_os = "windows")]
fn windows_setting_status(
	setting: windows::core::Result<windows::UI::Notifications::NotificationSetting>,
	has_shortcut: bool,
) -> Status {
	use windows::{UI::Notifications::NotificationSetting, core::HRESULT};
	match setting {
		Ok(NotificationSetting::Enabled) => Status::Ready,
		Ok(_) => Status::Denied,
		// Windows may not have a settings entry for an unpackaged desktop app yet.
		// Its notifier can still submit a toast; show() reports delivery errors.
		Err(error) if has_shortcut && error.code() == HRESULT(0x80070490_u32 as i32) => {
			Status::Ready
		}
		Err(_) => Status::Unavailable,
	}
}

#[cfg(target_os = "windows")]
fn windows_shortcut_exists() -> bool {
	std::env::var_os("APPDATA").is_some_and(|root| {
		std::path::PathBuf::from(root)
			.join("Microsoft/Windows/Start Menu/Programs/Serein.lnk")
			.is_file()
	})
}

fn show(alert: &Alert, activation: Activation) -> Result<NotificationHandle, ()> {
	#[cfg(target_os = "macos")]
	{
		// The blocking wrapper mistakes a busy AppKit run loop for a stopped one.
		// Await the OS completion on this worker; never block the native UI thread.
		let native = mac_usernotifications::Notification::from(&notification(alert));
		let handle = futures_lite::future::block_on(native.send()).map_err(|_| ())?;
		let id = handle.notification_id().to_owned();
		Ok(NotificationHandle {
			response: Some(Box::pin(async move {
				if handle
					.response()
					.await
					.is_ok_and(|response| response.is_default_action())
				{
					activation.clicked(None);
				}
			})),
			close: Box::new(move || {
				futures_lite::future::block_on(mac_usernotifications::close_delivered(&id))
			}),
		})
	}
	#[cfg(target_os = "linux")]
	{
		let shown = zbus::block_on(linux::show(alert)).map_err(|_| ())?;
		let close_connection = shown.connection.clone();
		let close_server = shown.server.clone();
		let id = shown.id;
		Ok(NotificationHandle {
			response: Some(Box::pin(async move {
				if let Some(token) = linux::wait(shown).await {
					activation.clicked(token.as_deref());
				}
			})),
			close: Box::new(move || {
				linux::close(&close_connection, close_server.as_deref(), id);
			}),
		})
	}
	#[cfg(all(unix, not(any(target_os = "macos", target_os = "linux"))))]
	{
		let handle = Arc::new(notification(alert).show().map_err(|_| ())?);
		let response_handle = Arc::clone(&handle);
		Ok(NotificationHandle {
			response: Some(Box::pin(async move {
				response_handle
					.wait_for_action_async(|response| {
						if response.is_default_action() {
							activation.clicked(None);
						}
					})
					.await;
			})),
			close: Box::new(move || {
				if let Ok(handle) = Arc::try_unwrap(handle) {
					handle.close();
				}
			}),
		})
	}
	#[cfg(target_os = "windows")]
	{
		use tauri_winrt_notification::{IconCrop, Toast};
		let mut toast = Toast::new("cz.viceverse.serein")
			.title(&alert.title)
			.text1(&alert.body)
			.on_activated(move |_| {
				activation.clicked(None);
				Ok(())
			})
			.sound(None);
		if let Some(path) = &alert.image_path
			&& std::path::Path::new(path.as_ref()).is_file()
		{
			toast = toast.icon(
				std::path::Path::new(path.as_ref()),
				IconCrop::Circular,
				&alert.title,
			);
		}
		toast.show().map_err(|_| ())
	}
}

#[cfg(any(
	test,
	target_os = "macos",
	all(unix, not(any(target_os = "linux", target_os = "macos")))
))]
fn notification(alert: &Alert) -> notify_rust::Notification {
	let mut notification = notify_rust::Notification::new();
	notification
		.appname("Serein")
		.summary(&alert.title)
		.body(&alert.body)
		.timeout(5_000);
	#[cfg(not(any(target_os = "macos", target_os = "windows")))]
	notification.action("default", "Open channel");
	if let Some(path) = &alert.image_path
		&& std::path::Path::new(path.as_ref()).is_file()
	{
		notification.image_path(path);
	}
	// Sound is played independently by the bounded local audio worker.
	#[cfg(target_os = "linux")]
	notification
		.hint(notify_rust::Hint::DesktopEntry(
			"cz.viceverse.serein".into(),
		))
		.hint(notify_rust::Hint::SuppressSound(true));
	notification
}

/// Linux sends and listens on one connection. GNOME directs `ActivationToken`,
/// `ActionInvoked` and `NotificationClosed` to the connection that called `Notify`, so a
/// separate listener connection would never receive the token or the click.
#[cfg(target_os = "linux")]
mod linux {
	use futures_util::{
		StreamExt as _,
		future::{Either, select},
		pin_mut,
	};
	use std::{collections::HashMap, collections::VecDeque, path::Path, time::Duration};
	use zbus::{MatchRule, message::Type, zvariant::Value};

	pub(super) const DESKTOP_ENTRY: &str = "cz.viceverse.serein";
	const INTERFACE: &str = "org.freedesktop.Notifications";
	const PATH: &str = "/org/freedesktop/Notifications";
	const TIMEOUT: i32 = 5_000;
	/// Bounds each whole call, including the socket write; the connection also applies it to
	/// reply waits.
	const METHOD_TIMEOUT: Duration = Duration::from_secs(2);
	const EARLY_EVENTS: usize = 8;
	const EARLY_TOKENS: usize = 4;
	const EARLY_BODY: usize = 4 * 1024;

	pub(super) struct Shown {
		pub(super) connection: zbus::Connection,
		pub(super) stream: zbus::MessageStream,
		pub(super) id: u32,
		/// Unique name of the connection that answered `Notify`; only it may report this alert.
		pub(super) server: Option<String>,
		/// Tokens seen before the reply, kept apart from other events and validated after the
		/// reply. A flood of forged tokens can still evict a genuine one; the queue is bounded.
		pub(super) early_tokens: VecDeque<zbus::Message>,
		pub(super) early: VecDeque<zbus::Message>,
	}

	pub(super) enum Event {
		Token(String),
		Action,
		Closed,
	}

	pub(super) fn hints(alert: &super::Alert) -> HashMap<&'static str, Value<'_>> {
		let mut hints = HashMap::new();
		hints.insert("desktop-entry", Value::from(DESKTOP_ENTRY));
		hints.insert("suppress-sound", Value::from(true));
		if let Some(path) = &alert.image_path
			&& Path::new(path.as_ref()).is_file()
		{
			hints.insert("image-path", Value::from(path.as_ref()));
		}
		hints
	}

	pub(super) async fn show(alert: &super::Alert) -> zbus::Result<Shown> {
		// `method_timeout` starts after the connection exists, so bound setup separately.
		let connection = tokio::time::timeout(
			METHOD_TIMEOUT,
			zbus::connection::Builder::session()?
				.method_timeout(METHOD_TIMEOUT)
				.build(),
		)
		.await
		.map_err(|_| zbus::Error::Failure("notification connection timed out".into()))??;
		show_on(&connection, alert).await
	}

	/// Subscribes, sends `Notify`, and keeps draining incoming traffic until the reply
	/// arrives. zbus stops reading the socket while a full queue is not drained, so waiting
	/// on the reply alone can stall the reader that dispatches that reply.
	pub(super) async fn show_on(
		connection: &zbus::Connection,
		alert: &super::Alert,
	) -> zbus::Result<Shown> {
		// Click matching is best-effort: GNOME directs its signals to this connection and they
		// arrive without a rule, and an alert must still be displayed when a match cannot be
		// registered. Sender and alert-id verification still gate every accepted signal.
		if let Ok(Ok(dbus)) =
			tokio::time::timeout(METHOD_TIMEOUT, zbus::fdo::DBusProxy::new(connection)).await
		{
			for member in ["ActionInvoked", "ActivationToken", "NotificationClosed"] {
				if let Ok(rule) = MatchRule::builder()
					.msg_type(Type::Signal)
					.interface(INTERFACE)
					.and_then(|builder| builder.member(member))
					.map(|builder| builder.build())
				{
					let _ = tokio::time::timeout(METHOD_TIMEOUT, dbus.add_match_rule(rule)).await;
				}
			}
		}
		// Activate the receiver before Notify so a broadcast server's signal cannot arrive
		// before the stream exists.
		let mut stream = zbus::MessageStream::from(connection);
		let args = (
			"Serein",
			0u32,
			"",
			alert.title.as_ref(),
			alert.body.as_ref(),
			vec!["default".to_owned(), "Open channel".to_owned()],
			hints(alert),
			TIMEOUT,
		);
		let notify = tokio::time::timeout(
			METHOD_TIMEOUT,
			connection.call_method(Some(INTERFACE), PATH, Some(INTERFACE), "Notify", &args),
		);
		pin_mut!(notify);
		let mut early = VecDeque::new();
		let mut early_tokens = VecDeque::new();
		loop {
			let next = stream.next();
			pin_mut!(next);
			match select(notify.as_mut(), next).await {
				Either::Left((reply, _)) => {
					let reply = reply.map_err(|_| {
						zbus::Error::Failure("notification call timed out".into())
					})??;
					let header = reply.header();
					let server = header.sender().map(|name| name.as_str().to_owned());
					let id = reply.body().deserialize::<u32>()?;
					return Ok(Shown {
						connection: connection.clone(),
						stream,
						id,
						server,
						early_tokens,
						early,
					});
				}
				Either::Right((Some(Ok(message)), _)) => {
					retain_early(&mut early, &mut early_tokens, message);
				}
				Either::Right((Some(Err(error)), _)) => return Err(error),
				Either::Right((None, _)) => {
					return Err(zbus::Error::Failure("notification stream closed".into()));
				}
			}
		}
	}

	/// Keeps shape-valid signals until the reply identifies the server and alert id. A
	/// forged message cannot be told apart before the reply, so it is validated again when
	/// the queue is consumed. The queue and each body are bounded.
	pub(super) fn retain_early(
		early: &mut VecDeque<zbus::Message>,
		tokens: &mut VecDeque<zbus::Message>,
		message: zbus::Message,
	) {
		let member = {
			let header = message.header();
			if header.message_type() != Type::Signal
				|| header.path().is_none_or(|path| path.as_str() != PATH)
				|| header
					.interface()
					.is_none_or(|interface| interface.as_str() != INTERFACE)
			{
				return;
			}
			header.member().map(|member| member.as_str().to_owned())
		};
		match member.as_deref() {
			Some("ActivationToken") => {
				if message.body().len() <= EARLY_BODY
					&& let Ok((_, value)) = message.body().deserialize::<(u32, String)>()
					&& value.len() <= EARLY_BODY
				{
					if tokens.len() == EARLY_TOKENS {
						tokens.pop_front();
					}
					tokens.push_back(message);
				}
			}
			Some("ActionInvoked" | "NotificationClosed") if message.body().len() <= EARLY_BODY => {
				if early.len() == EARLY_EVENTS {
					early.pop_front();
				}
				early.push_back(message);
			}
			_ => {}
		}
	}

	/// Accepts only a signal from this alert's server with the expected shape and id.
	pub(super) fn accept(message: &zbus::Message, id: u32, server: Option<&str>) -> Option<Event> {
		let header = message.header();
		if header.message_type() != Type::Signal
			|| header.path().is_none_or(|path| path.as_str() != PATH)
			|| header
				.interface()
				.is_none_or(|interface| interface.as_str() != INTERFACE)
			|| !header
				.sender()
				.is_some_and(|sender| server.is_some_and(|server| sender.as_str() == server))
		{
			return None;
		}
		match header.member().map(|member| member.as_str()) {
			Some("ActivationToken") => {
				let (nid, value) = message.body().deserialize::<(u32, String)>().ok()?;
				(nid == id).then_some(Event::Token(value))
			}
			Some("ActionInvoked") => {
				let (nid, action) = message.body().deserialize::<(u32, String)>().ok()?;
				(nid == id && action == "default").then_some(Event::Action)
			}
			Some("NotificationClosed") => {
				let (nid, _) = message.body().deserialize::<(u32, u32)>().ok()?;
				(nid == id).then_some(Event::Closed)
			}
			_ => None,
		}
	}

	pub(super) fn close(connection: &zbus::Connection, server: Option<&str>, id: u32) {
		// Address the service that returned this id; a replacement instance may have reused it.
		let Some(server) = server else { return };
		let _ = zbus::block_on(async {
			tokio::time::timeout(
				METHOD_TIMEOUT,
				connection.call_method(
					Some(server),
					PATH,
					Some(INTERFACE),
					"CloseNotification",
					&(id,),
				),
			)
			.await
		});
	}

	/// `Some(token)` when the default action was invoked; `None` when the alert closed or
	/// another action fired. GNOME sends `ActivationToken` immediately before the action on
	/// this same connection, so the token is available when the click is handled. Every
	/// message is checked against the server that answered `Notify`.
	pub(super) async fn wait(shown: Shown) -> Option<Option<String>> {
		let Shown {
			connection: _connection,
			mut stream,
			id,
			server,
			early_tokens,
			early,
		} = shown;
		let server = server.as_deref();
		let mut token = None;
		for message in early_tokens {
			if let Some(Event::Token(value)) = accept(&message, id, server) {
				token = Some(value);
			}
		}
		for message in early {
			match accept(&message, id, server) {
				Some(Event::Token(value)) => token = Some(value),
				Some(Event::Action) => return Some(token),
				Some(Event::Closed) => return None,
				None => {}
			}
		}
		while let Some(Ok(message)) = stream.next().await {
			match accept(&message, id, server) {
				Some(Event::Token(value)) => token = Some(value),
				Some(Event::Action) => return Some(token),
				Some(Event::Closed) => return None,
				None => {}
			}
		}
		None
	}
}

fn close(outstanding: &mut Option<NotificationHandle>) {
	#[cfg(not(target_os = "windows"))]
	if let Some(handle) = outstanding.take() {
		drop(handle.response);
		(handle.close)();
	}
	#[cfg(target_os = "windows")]
	if outstanding.take().is_some() {
		use windows::{UI::Notifications::ToastNotificationManager, core::HSTRING};
		let _ = ToastNotificationManager::History()
			.and_then(|history| history.ClearWithId(&HSTRING::from("cz.viceverse.serein")));
	}
}

/// Synthetic handoff check: never sends an OS notification or starts a worker.
#[cfg(debug_assertions)]
pub fn debug_activation_check(channel: model::Id) -> model::Id {
	let restored = Arc::new(std::sync::Mutex::new(Vec::new()));
	let recorded = Arc::clone(&restored);
	let mut notifications = Notifications::new(
		|| {},
		move |token: Option<&str>, _: Valid| {
			recorded.lock().unwrap().push(token.map(str::to_owned));
		},
	);
	notifications.generation.store(1, Ordering::Release);
	let click = Activation {
		send: notifications.activation_send.clone(),
		generation: 1,
		channel: Some(channel),
		wake: Arc::clone(&notifications.wake),
		restore: Arc::clone(&notifications.restore),
		current: Arc::clone(&notifications.generation),
		lifecycle: Arc::clone(&notifications.lifecycle),
	};
	click.clicked(Some("debug-token"));
	let (selected, _) = notifications
		.take_activation()
		.expect("click retains its channel");
	let selected = selected.expect("the debug click has a channel");
	assert_eq!(selected, channel);
	assert_eq!(
		restored.lock().unwrap().as_slice(),
		&[Some("debug-token".to_owned())]
	);
	// A generic alert has no channel but must still restore the window.
	let anonymous = Activation {
		channel: None,
		..click.clone()
	};
	anonymous.clicked(None);
	assert!(matches!(
		notifications.take_activation(),
		Some((None, valid)) if valid()
	));
	click.clicked(None);
	notifications.dismiss();
	assert!(notifications.take_activation().is_none());
	click.clicked(None);
	notifications.clear();
	assert!(notifications.take_activation().is_none());
	selected
}

#[cfg(test)]
mod tests {
	use super::*;

	/// Bounds stream reads so a rejected response fails the test instead of hanging it.
	#[cfg(target_os = "linux")]
	async fn wait_within(shown: linux::Shown) -> Option<Option<String>> {
		tokio::time::timeout(std::time::Duration::from_secs(5), linux::wait(shown))
			.await
			.expect("a notification response arrives")
	}

	#[cfg(debug_assertions)]
	#[test]
	fn activation_click_restores_generic_alerts_and_keeps_the_token() {
		assert_eq!(debug_activation_check(model::Id(22)), model::Id(22));
	}

	/// GNOME directs the token and action to the Notify sender. This keeps the listener on
	/// that one connection and verifies the token reaches the click before the action.
	#[cfg(target_os = "linux")]
	#[test]
	fn linux_listener_reads_directed_token_before_the_default_action() {
		use std::{
			io::{BufRead, BufReader},
			process::{Command, Stdio},
		};

		struct Bus(std::process::Child);
		impl Drop for Bus {
			fn drop(&mut self) {
				let _ = self.0.kill();
				let _ = self.0.wait();
			}
		}

		let Ok(mut child) = Command::new("dbus-daemon")
			.args(["--session", "--nofork", "--print-address=1"])
			.stdout(Stdio::piped())
			.stderr(Stdio::null())
			.spawn()
		else {
			eprintln!("skipping: dbus-daemon is unavailable");
			return;
		};
		let mut address = String::new();
		if BufReader::new(child.stdout.take().expect("piped stdout"))
			.read_line(&mut address)
			.is_err()
		{
			let _ = child.kill();
			let _ = child.wait();
			eprintln!("skipping: dbus-daemon did not print an address");
			return;
		}
		let _bus = Bus(child);
		let address = address.trim();

		zbus::block_on(async {
			let emitter = zbus::connection::Builder::address(address)
				.unwrap()
				.build()
				.await
				.unwrap();
			let sender = zbus::connection::Builder::address(address)
				.unwrap()
				.build()
				.await
				.unwrap();
			let name = sender.unique_name().unwrap().to_string();
			let stream = zbus::MessageStream::from(&sender);
			emitter
				.emit_signal(
					Some(name.as_str()),
					"/org/freedesktop/Notifications",
					"org.freedesktop.Notifications",
					"ActivationToken",
					&(7u32, "tok"),
				)
				.await
				.unwrap();
			emitter
				.emit_signal(
					Some(name.as_str()),
					"/org/freedesktop/Notifications",
					"org.freedesktop.Notifications",
					"ActionInvoked",
					&(7u32, "default"),
				)
				.await
				.unwrap();
			let shown = linux::Shown {
				connection: sender,
				stream,
				id: 7,
				server: emitter.unique_name().map(|name| name.to_string()),
				early_tokens: std::collections::VecDeque::new(),
				early: std::collections::VecDeque::new(),
			};
			assert_eq!(linux::wait(shown).await, Some(Some("tok".to_owned())));

			let sender = zbus::connection::Builder::address(address)
				.unwrap()
				.build()
				.await
				.unwrap();
			let name = sender.unique_name().unwrap().to_string();
			let stream = zbus::MessageStream::from(&sender);
			emitter
				.emit_signal(
					Some(name.as_str()),
					"/org/freedesktop/Notifications",
					"org.freedesktop.Notifications",
					"NotificationClosed",
					&(8u32, 2u32),
				)
				.await
				.unwrap();
			let shown = linux::Shown {
				connection: sender,
				stream,
				id: 8,
				server: emitter.unique_name().map(|name| name.to_string()),
				early_tokens: std::collections::VecDeque::new(),
				early: std::collections::VecDeque::new(),
			};
			assert_eq!(linux::wait(shown).await, None);
		});
	}

	#[cfg(target_os = "linux")]
	#[test]
	fn linux_alert_identity_matches_packaged_launcher() {
		let desktop = include_str!("../../../packaging/linux/serein.desktop");
		let app_id = desktop
			.lines()
			.find_map(|line| line.strip_prefix("StartupWMClass="))
			.expect("packaged launcher has an application ID");
		assert_eq!(app_id, linux::DESKTOP_ENTRY);
		assert!(
			desktop
				.lines()
				.any(|line| line == "X-GNOME-UsesNotifications=true")
		);
		let alert = Alert {
			title: "Notification test".into(),
			body: GENERIC_BODY.into(),
			image_path: None,
		};
		let hints = linux::hints(&alert);
		assert!(hints.contains_key("desktop-entry"));
		assert!(hints.contains_key("suppress-sound"));
	}
	#[cfg(target_os = "windows")]
	#[test]
	fn missing_windows_settings_entry_allows_delivery_but_denials_do_not() {
		use windows::{
			UI::Notifications::NotificationSetting,
			core::{Error, HRESULT},
		};
		assert_eq!(
			windows_setting_status(
				Err(Error::from_hresult(HRESULT(0x80070490_u32 as i32))),
				true
			),
			Status::Ready
		);
		assert_eq!(
			windows_setting_status(
				Err(Error::from_hresult(HRESULT(0x80070490_u32 as i32))),
				false
			),
			Status::Unavailable
		);
		assert_eq!(
			windows_setting_status(Ok(NotificationSetting::DisabledForUser), true),
			Status::Denied
		);
		assert_eq!(
			windows_setting_status(
				Err(Error::from_hresult(HRESULT(0x80004005_u32 as i32))),
				true
			),
			Status::Unavailable
		);
	}

	#[test]
	fn disabled_is_lazy_and_fixed_queue_is_bounded_and_invalidated() {
		let alert = notification(&Alert {
			title: "Serein".into(),
			body: GENERIC_BODY.into(),
			image_path: None,
		});
		assert_eq!(alert.summary, "Serein");
		assert_eq!(alert.body, "You have a new message.");
		let mut notifications = Notifications::new(|| {}, |_, _| {});
		assert_eq!(notifications.status(), Status::Disabled);
		assert!(notifications.send.is_none());
		assert!(!notifications.notify());
		// Substitute only the queue; tests never authorize or contact an OS notification service.
		let (send, receive) = mpsc::sync_channel(QUEUE_ITEMS);
		notifications.send = Some(send);
		notifications.generation.store(1, Ordering::Release);
		notifications
			.status
			.store(encoded(1, Status::Ready), Ordering::Release);
		for _ in 0..QUEUE_ITEMS {
			assert!(notifications.notify());
		}
		assert!(!notifications.notify());
		assert_eq!(notifications.status(), Status::QueueFull);
		notifications.dismiss();
		assert_eq!(notifications.status(), Status::Ready);
		for command in receive.try_iter().filter(|command| command.alert.is_some()) {
			assert_ne!(
				command.generation,
				notifications.generation.load(Ordering::Acquire)
			);
		}
		assert!(notifications.notify());
		notifications.clear();
		assert_eq!(notifications.status(), Status::Disabled);
		assert!(!notifications.notify());
		for command in receive.try_iter().filter(|command| command.alert.is_some()) {
			assert_ne!(
				command.generation,
				notifications.generation.load(Ordering::Acquire)
			);
		}
		assert!(
			(std::mem::size_of::<Command>() + TITLE_BYTES + BODY_BYTES + IMAGE_PATH_BYTES)
				* QUEUE_ITEMS
				<= 16 * 1024
		);
		let active_status = notifications.status.load(Ordering::Acquire);
		publish(&notifications.status, 1, Status::Unavailable);
		assert_eq!(notifications.status.load(Ordering::Acquire), active_status);
		assert_eq!(notifications.status(), Status::Disabled);

		{
			let mut notifications = Notifications::new(|| {}, |_, _| {});
			let (send, receive) = mpsc::sync_channel(QUEUE_ITEMS);
			notifications.send = Some(send);
			notifications.generation.store(1, Ordering::Release);
			notifications
				.status
				.store(encoded(1, Status::Ready), Ordering::Release);
			assert!(notifications.notify_message("A sender".into(), "Hello there".into(), None));
			let alert = receive.try_recv().unwrap().alert.unwrap();
			assert_eq!((&*alert.title, &*alert.body), ("A sender", "Hello there"));
			assert!(!notifications.notify_message(
				"x".repeat(TITLE_BYTES + 1),
				"Message".into(),
				None
			));
			assert!(receive.try_recv().is_err());
		}
	}

	/// A dismissed or cleared generation must not enqueue a restore, even for a click that
	/// was already delivered to the app.
	#[test]
	fn dismissed_or_cleared_click_does_not_restore() {
		use std::sync::atomic::AtomicUsize;

		let restored = Arc::new(AtomicUsize::new(0));
		let recorded = Arc::clone(&restored);
		let mut notifications = Notifications::new(
			|| {},
			move |_, _| {
				recorded.fetch_add(1, Ordering::AcqRel);
			},
		);
		notifications.generation.store(1, Ordering::Release);
		let click = Activation {
			send: notifications.activation_send.clone(),
			generation: 1,
			channel: Some(model::Id(3)),
			wake: Arc::clone(&notifications.wake),
			restore: Arc::clone(&notifications.restore),
			current: Arc::clone(&notifications.generation),
			lifecycle: Arc::clone(&notifications.lifecycle),
		};

		// dismiss() adds two, keeping the enabled parity but invalidating the click.
		notifications.dismiss();
		click.clicked(Some("token"));
		assert_eq!(restored.load(Ordering::Acquire), 0);
		assert!(notifications.take_activation().is_none());

		// A click for the new generation is valid until clear() disables notifications.
		let next = Activation {
			generation: 3,
			..click.clone()
		};
		next.clicked(None);
		assert_eq!(restored.load(Ordering::Acquire), 1);
		let (channel, _) = notifications
			.take_activation()
			.expect("the current click is retained");
		assert_eq!(channel, Some(model::Id(3)));
		notifications.clear();
		next.clicked(None);
		assert_eq!(restored.load(Ordering::Acquire), 1);

		// A disabled generation is invalid even when the click matches it exactly.
		Activation {
			generation: 4,
			..click
		}
		.clicked(None);
		assert_eq!(restored.load(Ordering::Acquire), 1);
	}

	/// Dismissal must not slip between the generation check and the restore.
	#[test]
	fn click_holds_the_lifecycle_lock_across_restore() {
		use std::{sync::atomic::AtomicUsize, time::Duration};

		let current = Arc::new(AtomicU64::new(1));
		let lifecycle = Arc::new(Mutex::new(()));
		let (send, receive) = mpsc::sync_channel(QUEUE_ITEMS);
		let restored = Arc::new(AtomicUsize::new(0));
		let (entered, entered_receive) = mpsc::channel();
		let release = Arc::new(std::sync::Barrier::new(2));
		let activation = Activation {
			send,
			generation: 1,
			channel: Some(model::Id(3)),
			wake: Arc::new(|| {}),
			restore: {
				let restored = Arc::clone(&restored);
				let release = Arc::clone(&release);
				Arc::new(move |_, _| {
					restored.fetch_add(1, Ordering::AcqRel);
					let _ = entered.send(());
					release.wait();
				})
			},
			current: Arc::clone(&current),
			lifecycle: Arc::clone(&lifecycle),
		};
		let click = std::thread::spawn({
			let activation = activation.clone();
			move || activation.clicked(Some("token"))
		});
		entered_receive
			.recv_timeout(Duration::from_secs(2))
			.expect("restore started");
		assert!(
			lifecycle.try_lock().is_err(),
			"dismissal must wait for an in-flight restore"
		);
		release.wait();
		click.join().expect("click thread");
		assert_eq!(restored.load(Ordering::Acquire), 1);
		assert_eq!(receive.try_recv(), Ok((1, Some(model::Id(3)))));
	}

	/// The deferred compositor restore gets a predicate that dismissal and clear revoke after
	/// `clicked` returns, so queued backend work can discard the restore.
	#[test]
	fn deferred_restore_predicate_follows_dismissal_and_clear() {
		use std::sync::Mutex;

		let captured: Arc<Mutex<Option<Valid>>> = Arc::new(Mutex::new(None));
		let slot = Arc::clone(&captured);
		let mut notifications = Notifications::new(
			|| {},
			move |_, valid| {
				*slot.lock().unwrap() = Some(valid);
			},
		);
		notifications.generation.store(1, Ordering::Release);
		let click = Activation {
			send: notifications.activation_send.clone(),
			generation: 1,
			channel: Some(model::Id(3)),
			wake: Arc::clone(&notifications.wake),
			restore: Arc::clone(&notifications.restore),
			current: Arc::clone(&notifications.generation),
			lifecycle: Arc::clone(&notifications.lifecycle),
		};

		click.clicked(Some("token"));
		let valid = captured.lock().unwrap().clone().expect("restore ran");
		assert!(valid(), "the clicked generation is current");
		notifications.dismiss();
		assert!(!valid(), "a later dismissal revokes the queued restore");

		// The next generation is valid until clear() disables notifications.
		let next = Activation {
			generation: 3,
			..click.clone()
		};
		next.clicked(None);
		let valid = captured.lock().unwrap().clone().expect("restore ran");
		assert!(valid());
		notifications.clear();
		assert!(!valid(), "clear disables the queued restore");
	}
	/// Private bus and a controllable notification service for the Linux listener tests.
	#[cfg(target_os = "linux")]
	mod bus {
		use std::{
			collections::HashMap,
			io::{BufRead, BufReader},
			process::{Child, Command, Stdio},
			sync::{
				Arc,
				atomic::{AtomicBool, Ordering},
			},
			time::Duration,
		};
		use zbus::{message::Header, zvariant::Value};

		const PATH: &str = "/org/freedesktop/Notifications";
		const INTERFACE: &str = "org.freedesktop.Notifications";

		pub(super) struct Bus(Child);
		impl Bus {
			pub(super) fn start() -> Option<(Self, String)> {
				let mut child = Command::new("dbus-daemon")
					.args(["--session", "--nofork", "--print-address=1"])
					.stdout(Stdio::piped())
					.stderr(Stdio::null())
					.spawn()
					.ok()?;
				let mut address = String::new();
				let started =
					child.stdout.take().is_some_and(|stdout| {
						BufReader::new(stdout).read_line(&mut address).is_ok()
					}) && !address.trim().is_empty();
				if !started {
					let _ = child.kill();
					let _ = child.wait();
					return None;
				}
				Some((Self(child), address.trim().to_owned()))
			}
		}
		impl Drop for Bus {
			fn drop(&mut self) {
				let _ = self.0.kill();
				let _ = self.0.wait();
			}
		}

		/// Answers `Notify` with a fixed id. When `flood` is set, it emits that many
		/// unrelated signals before the reply so an undrained client queue fills.
		pub(super) struct Server {
			pub(super) id: u32,
			pub(super) flood: usize,
			pub(super) reply: Arc<AtomicBool>,
			/// Emits the real `ActivationToken` just before replying.
			pub(super) token: bool,
			/// Emits a forged early token before the reply.
			pub(super) forger: Option<zbus::Connection>,
		}
		#[zbus::interface(name = "org.freedesktop.Notifications")]
		impl Server {
			#[allow(clippy::too_many_arguments)]
			async fn notify(
				&self,
				#[zbus(header)] header: Header<'_>,
				#[zbus(connection)] connection: &zbus::Connection,
				_app_name: &str,
				_replaces_id: u32,
				_app_icon: &str,
				_summary: &str,
				_body: &str,
				_actions: Vec<String>,
				_hints: HashMap<String, Value<'_>>,
				_expire_timeout: i32,
			) -> u32 {
				let Some(destination) = header.sender().map(|name| name.to_string()) else {
					return 0;
				};
				for _ in 0..self.flood {
					let _ = connection
						.emit_signal(
							Some(destination.as_str()),
							PATH,
							INTERFACE,
							"ActionInvoked",
							&(999u32, "other"),
						)
						.await;
				}
				if !self.reply.load(Ordering::Acquire) {
					return std::future::pending().await;
				}
				if let Some(forger) = &self.forger {
					let _ = forger
						.emit_signal(
							Some(destination.as_str()),
							PATH,
							INTERFACE,
							"ActivationToken",
							&(self.id, "forged-early"),
						)
						.await;
				}
				if self.token {
					let _ = connection
						.emit_signal(
							Some(destination.as_str()),
							PATH,
							INTERFACE,
							"ActivationToken",
							&(self.id, "early-token"),
						)
						.await;
				}
				self.id
			}

			async fn close_notification(&self, _id: u32) {}

			async fn get_capabilities(&self) -> Vec<String> {
				Vec::new()
			}
		}

		pub(super) async fn start_server(address: &str, server: Server) -> zbus::Connection {
			let connection = zbus::connection::Builder::address(address)
				.expect("bus address")
				.build()
				.await
				.expect("server connection");
			connection
				.object_server()
				.at(PATH, server)
				.await
				.expect("export notification service");
			connection
				.request_name(INTERFACE)
				.await
				.expect("own notification name");
			connection
		}

		pub(super) async fn client(address: &str, timeout: Duration) -> zbus::Connection {
			zbus::connection::Builder::address(address)
				.expect("bus address")
				.method_timeout(timeout)
				.build()
				.await
				.expect("client connection")
		}

		pub(super) fn alert() -> super::Alert {
			super::Alert {
				title: "Serein".into(),
				body: super::GENERIC_BODY.into(),
				image_path: None,
			}
		}

		pub(super) async fn emit_text(
			connection: &zbus::Connection,
			destination: &str,
			path: &str,
			member: &str,
			body: &(u32, &str),
		) {
			connection
				.emit_signal(Some(destination), path, INTERFACE, member, body)
				.await
				.expect("emit signal");
		}

		pub(super) async fn emit_close(
			connection: &zbus::Connection,
			destination: &str,
			path: &str,
			body: &(u32, u32),
		) {
			connection
				.emit_signal(
					Some(destination),
					path,
					INTERFACE,
					"NotificationClosed",
					body,
				)
				.await
				.expect("emit signal");
		}
	}

	/// Only the connection that answered `Notify` may report this alert, and only with the
	/// expected path, interface, member and id.
	#[cfg(target_os = "linux")]
	#[test]
	fn linux_accepts_only_the_notification_server() {
		use std::time::Duration;

		let Some((_bus, address)) = bus::Bus::start() else {
			eprintln!("skipping: dbus-daemon is unavailable");
			return;
		};
		zbus::block_on(async {
			let server = bus::start_server(
				&address,
				bus::Server {
					id: 5,
					flood: 0,
					reply: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
					token: true,
					forger: None,
				},
			)
			.await;
			let client = bus::client(&address, Duration::from_secs(2)).await;
			let shown = linux::show_on(&client, &bus::alert())
				.await
				.expect("notification shown");
			assert_eq!(shown.id, 5);
			let destination = client.unique_name().expect("unique name").to_string();
			let attacker = bus::client(&address, Duration::from_secs(2)).await;

			// A second connection knows the id and the action name but is not the server.
			bus::emit_text(
				&attacker,
				&destination,
				"/org/freedesktop/Notifications",
				"ActivationToken",
				&(5u32, "forged"),
			)
			.await;
			bus::emit_text(
				&attacker,
				&destination,
				"/org/freedesktop/Notifications",
				"ActionInvoked",
				&(5u32, "default"),
			)
			.await;
			bus::emit_close(
				&attacker,
				&destination,
				"/org/freedesktop/Notifications",
				&(5u32, 2u32),
			)
			.await;
			// The real server, but the wrong shape or id.
			bus::emit_close(&server, &destination, "/elsewhere", &(5u32, 2u32)).await;
			bus::emit_close(
				&server,
				&destination,
				"/org/freedesktop/Notifications",
				&(6u32, 2u32),
			)
			.await;
			bus::emit_text(
				&server,
				&destination,
				"/org/freedesktop/Notifications",
				"ActivationToken",
				&(5u32, "real"),
			)
			.await;
			bus::emit_text(
				&server,
				&destination,
				"/org/freedesktop/Notifications",
				"ActionInvoked",
				&(5u32, "default"),
			)
			.await;
			assert_eq!(wait_within(shown).await, Some(Some("real".to_owned())));
		});
	}

	/// zbus stops reading the socket while an undrained queue is full, so a delayed reply
	/// must not be starved by incoming traffic.
	#[cfg(target_os = "linux")]
	#[test]
	fn linux_drains_a_flooded_stream_before_the_reply() {
		use std::time::Duration;

		let Some((_bus, address)) = bus::Bus::start() else {
			eprintln!("skipping: dbus-daemon is unavailable");
			return;
		};
		zbus::block_on(async {
			let server = bus::start_server(
				&address,
				bus::Server {
					id: 9,
					flood: 100,
					reply: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
					token: true,
					forger: None,
				},
			)
			.await;
			let client = bus::client(&address, Duration::from_secs(5)).await;
			let shown = linux::show_on(&client, &bus::alert())
				.await
				.expect("reply is read while the stream keeps draining");
			assert_eq!(shown.id, 9);
			let destination = client.unique_name().expect("unique name").to_string();
			bus::emit_text(
				&server,
				&destination,
				"/org/freedesktop/Notifications",
				"ActionInvoked",
				&(9u32, "default"),
			)
			.await;
			assert_eq!(
				wait_within(shown).await,
				Some(Some("early-token".to_owned()))
			);
		});
	}

	/// A timed-out `Notify` must not stop later alerts from being delivered.
	#[cfg(target_os = "linux")]
	#[test]
	fn linux_timeout_does_not_disable_the_next_alert() {
		use std::{
			sync::{
				Arc,
				atomic::{AtomicBool, Ordering},
			},
			time::Duration,
		};

		let Some((_bus, address)) = bus::Bus::start() else {
			eprintln!("skipping: dbus-daemon is unavailable");
			return;
		};
		zbus::block_on(async {
			let reply = Arc::new(AtomicBool::new(false));
			let _server = bus::start_server(
				&address,
				bus::Server {
					id: 3,
					flood: 0,
					reply: Arc::clone(&reply),
					token: true,
					forger: None,
				},
			)
			.await;
			let first = bus::client(&address, Duration::from_millis(200)).await;
			assert!(
				linux::show_on(&first, &bus::alert()).await.is_err(),
				"an unanswered Notify times out"
			);
			reply.store(true, Ordering::Release);
			let second = bus::client(&address, Duration::from_millis(500)).await;
			let shown = linux::show_on(&second, &bus::alert())
				.await
				.expect("the next alert is delivered");
			assert_eq!(shown.id, 3);
		});
	}

	/// A token retained before the reply is still checked against the server that answered.
	#[cfg(target_os = "linux")]
	#[test]
	fn linux_early_token_requires_the_server() {
		use std::time::Duration;

		let Some((_bus, address)) = bus::Bus::start() else {
			eprintln!("skipping: dbus-daemon is unavailable");
			return;
		};
		zbus::block_on(async {
			let forger = bus::client(&address, Duration::from_secs(2)).await;
			let server = bus::start_server(
				&address,
				bus::Server {
					id: 11,
					flood: 0,
					reply: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
					token: false,
					forger: Some(forger),
				},
			)
			.await;
			let client = bus::client(&address, Duration::from_secs(2)).await;
			let shown = linux::show_on(&client, &bus::alert())
				.await
				.expect("notification shown");
			assert_eq!(shown.id, 11);
			let destination = client.unique_name().expect("unique name").to_string();
			bus::emit_text(
				&server,
				&destination,
				"/org/freedesktop/Notifications",
				"ActionInvoked",
				&(11u32, "default"),
			)
			.await;
			assert_eq!(
				wait_within(shown).await,
				Some(None),
				"a forged early token is not used by a real click"
			);
		});
	}
	/// The pre-reply token slot keeps the newest token and still rejects it when the reply
	/// names a different server or another alert id.
	#[cfg(target_os = "linux")]
	#[test]
	fn linux_early_slot_keeps_the_newest_token_for_the_right_server() {
		use std::{collections::VecDeque, time::Duration};

		use futures_util::TryStreamExt as _;

		let Some((_bus, address)) = bus::Bus::start() else {
			eprintln!("skipping: dbus-daemon is unavailable");
			return;
		};
		zbus::block_on(async {
			let server = bus::client(&address, Duration::from_secs(2)).await;
			let client = bus::client(&address, Duration::from_secs(2)).await;
			let server_name = server.unique_name().expect("server name").to_string();
			let destination = client.unique_name().expect("client name").to_string();
			let mut stream = zbus::MessageStream::from(&client);
			bus::emit_text(
				&server,
				&destination,
				"/org/freedesktop/Notifications",
				"ActivationToken",
				&(7u32, "first"),
			)
			.await;
			bus::emit_text(
				&server,
				&destination,
				"/org/freedesktop/Notifications",
				"ActivationToken",
				&(7u32, "newest"),
			)
			.await;
			let mut early = VecDeque::new();
			let mut retained = VecDeque::new();
			// The bus also delivers bootstrap traffic such as NameAcquired; only the two
			// tokens under test matter here.
			tokio::time::timeout(Duration::from_secs(5), async {
				let mut tokens = 0;
				while tokens < 2 {
					let message = stream.try_next().await.expect("stream").expect("message");
					if message
						.header()
						.member()
						.is_some_and(|member| member.as_str() == "ActivationToken")
					{
						tokens += 1;
					}
					linux::retain_early(&mut early, &mut retained, message);
				}
			})
			.await
			.expect("both tokens arrive");
			assert_eq!(retained.len(), 2);
			let retained = retained.back().expect("tokens retained");
			assert!(matches!(
				linux::accept(retained, 7, Some(&server_name)),
				Some(linux::Event::Token(ref value)) if value == "newest"
			));
			assert!(linux::accept(retained, 7, Some(":1.999")).is_none());
			assert!(linux::accept(retained, 8, Some(&server_name)).is_none());
		});
	}

	/// A delivery failure must not stop the producer, but a failed platform preflight must.
	#[test]
	fn delivery_failure_retries_while_preflight_failure_blocks() {
		let mut notifications = Notifications::new(|| {}, |_, _| {});
		let (send, receive) = mpsc::sync_channel(QUEUE_ITEMS);
		notifications.send = Some(send);
		notifications.generation.store(1, Ordering::Release);
		notifications
			.status
			.store(encoded(1, Status::Unavailable), Ordering::Release);
		assert_eq!(notifications.status(), Status::Unavailable);
		assert!(!notifications.notify());
		notifications
			.status
			.store(encoded(1, Status::Failed), Ordering::Release);
		assert_eq!(notifications.status(), Status::Failed);
		assert!(notifications.notify());
		assert!(
			receive
				.try_recv()
				.is_ok_and(|command| command.alert.is_some())
		);
	}
}
