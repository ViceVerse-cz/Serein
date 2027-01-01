//! One running client per user session. A second launch asks the running client to show its
//! window and exits, instead of starting another tray-resident instance. macOS bundles are
//! unique through LaunchServices, so there the Dock's reopen request shows the window.

#[cfg(target_os = "macos")]
use std::sync::Mutex;
use std::sync::{
	Arc,
	atomic::{AtomicBool, Ordering},
};

#[cfg(all(
	any(target_os = "windows", target_os = "linux"),
	not(feature = "development-data")
))]
const NAME: &str = "cz.viceverse.serein";
#[cfg(all(
	any(target_os = "windows", target_os = "linux"),
	feature = "development-data"
))]
const NAME: &str = "cz.viceverse.serein.development";

pub enum Launch {
	Primary(Instance),
	/// Another instance owns this session and was asked to show itself.
	Forwarded,
}

/// Owns this session's instance claim; pending show requests are read by the UI.
#[derive(Default)]
pub struct Instance {
	requested: Arc<AtomicBool>,
	#[cfg(target_os = "windows")]
	event: Option<win::Event>,
	#[cfg(target_os = "windows")]
	pipe: Option<win::Pipe>,
	#[cfg(target_os = "linux")]
	listener: Option<std::os::unix::net::UnixListener>,
	#[cfg(target_os = "linux")]
	socket: Option<linux::Socket>,
	#[cfg(target_os = "macos")]
	reopen: Option<macos::Reopen>,
	#[cfg(target_os = "macos")]
	deep_link: Option<macos::DeepLink>,
	/// Slot shared with the early-registered handler; `listen` connects it to the
	/// live show/restore callback (see [`install_early`]).
	#[cfg(target_os = "macos")]
	early_request: Option<EarlyRequest>,
}

/// The show/restore callback a macOS URL handler invokes once one exists. It starts
/// empty (cold start: no window yet, the bounded queue holds the link) and is wired by
/// `Instance::listen` via [`Instance::connect_early`], so an early-registered handler
/// shows and repaints a hidden window exactly like a running-instance delivery.
/// `None` means "queue only".
#[cfg(target_os = "macos")]
pub type EarlyRequest = Arc<Mutex<Option<Arc<dyn Fn() + Send + Sync>>>>;

/// On macOS, registers the `discord://` open-URL handler as early as the main thread
/// allows — at process start, before `claim`/window creation — so a URL that launches
/// the app while it is quit is queued instead of dispatched to no registered handler
/// and dropped. The handler queues into the bounded platform queue and, once
/// `Instance::connect_early` has wired the shared slot below, also shows/repaints.
/// Returns the handler token to keep registered for the process lifetime (adopt it with
/// [`Instance::adopt_early`]) plus the slot to connect later, or None off the main
/// thread. Non-macOS returns a no-op token. Call before `claim`.
#[cfg(target_os = "macos")]
pub fn install_early() -> (Option<macos::DeepLink>, EarlyRequest) {
	let slot: EarlyRequest = Arc::new(Mutex::new(None));
	let connected = Arc::clone(&slot);
	let request: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
		let callback = connected.lock().unwrap_or_else(|p| p.into_inner()).clone();
		if let Some(callback) = callback {
			callback();
		}
	});
	(macos::DeepLink::install(request), slot)
}

#[cfg(not(target_os = "macos"))]
pub fn install_early() {}

/// Claims this session. A failed claim never blocks startup; it only allows duplicates.
/// A URL passed on the command line is forwarded to the running instance or queued for this
/// primary one; the caller must not also open it locally.
pub fn claim(deep_link: Option<String>) -> Launch {
	// A candidate no transport can carry (oversized or carrying framing characters) is
	// replaced by the bounded REJECTED stand-in rather than dropped: it is forwarded
	// (or queued locally) like any link, and the UI reports it through the usual
	// not-a-chat toast instead of the launch exiting silently as `Forwarded`.
	let deep_link = deep_link.map(|url| crate::deep_link::queued_form(&url));
	#[cfg(target_os = "windows")]
	let launch = match win::claim(deep_link.as_deref()) {
		Some(Some(event)) => Launch::Primary(Instance {
			event: Some(event),
			pipe: None,
			..Instance::default()
		}),
		// No usable guard: the event could not be opened, or the URL could not be
		// delivered. Run fail-open and queue the URL locally instead of exiting.
		Some(None) => Launch::Primary(Instance::default()),
		None => Launch::Forwarded,
	};
	#[cfg(target_os = "linux")]
	let launch = match linux::path().map(|path| linux::claim(&path, deep_link.as_deref())) {
		Some(Some(Some((listener, socket)))) => Launch::Primary(Instance {
			listener: Some(listener),
			socket: Some(socket),
			..Instance::default()
		}),
		Some(None) => Launch::Forwarded,
		Some(Some(None)) | None => Launch::Primary(Instance::default()),
	};
	#[cfg(not(any(target_os = "windows", target_os = "linux")))]
	let launch = Launch::Primary(Instance::default());
	if let Some(url) = deep_link
		&& matches!(launch, Launch::Primary(_))
	{
		crate::deep_link::offer(url);
	}
	launch
}

impl Instance {
	/// Adopts the handler registered early by [`install_early`] (macOS) so it stays
	/// registered for the process lifetime. No-op on other platforms.
	#[cfg(target_os = "macos")]
	pub fn adopt_early(&mut self, early: Option<macos::DeepLink>) {
		if self.deep_link.is_none() {
			self.deep_link = early;
		}
	}

	/// Stores the early handler's slot so `listen` can connect it (see
	/// [`Instance::connect_early`]). No-op elsewhere.
	#[cfg(target_os = "macos")]
	pub fn adopt_early_slot(&mut self, slot: EarlyRequest) {
		self.early_request = Some(slot);
	}

	#[cfg(not(target_os = "macos"))]
	pub fn adopt_early_slot(&mut self, _slot: ()) {}

	#[cfg(not(target_os = "macos"))]
	pub fn adopt_early(&mut self, _early: ()) {}

	/// Connects the early macOS handler's shared slot to this instance's show/restore
	/// callback, so URLs arriving after `listen` starts reopen and repaint a hidden
	/// window (the running-instance case) instead of only queueing. Called by `listen`
	/// when an early handler was adopted. No-op elsewhere / without a slot.
	#[cfg(target_os = "macos")]
	fn connect_early(&self, slot: &EarlyRequest, request: &Arc<dyn Fn() + Send + Sync>) {
		*slot.lock().unwrap_or_else(|p| p.into_inner()) = Some(Arc::clone(request));
	}

	/// Starts answering later launches. `restore` runs off the UI thread before `wake`, for
	/// compositors that send no frames to a hidden window.
	pub fn listen(
		&mut self,
		#[cfg_attr(not(target_os = "macos"), allow(unused_variables))] window: Arc<
			winit::window::Window,
		>,
		restore: impl Fn() + Send + Sync + 'static,
		wake: impl Fn() + Send + Sync + 'static,
	) {
		let requested = self.requested.clone();
		let request: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
			restore();
			requested.store(true, Ordering::Release);
			wake();
		});
		#[cfg(target_os = "windows")]
		if let Some(event) = self.event.as_mut() {
			event.listen(Arc::clone(&request));
			self.pipe = win::Pipe::listen(Arc::clone(&request));
		}
		#[cfg(target_os = "linux")]
		if let Some(listener) = self.listener.take() {
			linux::listen(listener, Arc::clone(&request));
		}
		#[cfg(target_os = "macos")]
		{
			self.reopen = macos::Reopen::install(window.clone(), Arc::clone(&request));
			// The GURL handler registers at process start (`install_early`, before any
			// window exists) so a cold-start URL is queued, not dropped. Connect its
			// shared slot to the live callback now, so running-instance URLs also
			// reopen/repaint a hidden window — not just queue. Instances that never
			// adopted one (demo/no-claim) install a handler wired directly here.
			if let Some(slot) = &self.early_request {
				self.connect_early(slot, &request);
			}
			if self.deep_link.is_none() {
				self.deep_link = macos::DeepLink::install(Arc::clone(&request));
			}
		}
		#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
		let _ = request;
	}

	/// Whether another launch or a Dock reopen asked to show the window since the last call.
	pub fn take_show_request(&self) -> bool {
		self.requested.swap(false, Ordering::AcqRel)
	}

	/// Gives up the claim when shutdown begins. A shutdown that then hangs, such as a media
	/// driver's exit handler, would otherwise keep accepting and swallowing later launches.
	pub fn release(&mut self) {
		#[cfg(target_os = "windows")]
		{
			// Close (and join) the URL pipe before the event: a replacement must not
			// claim the event while this pipe still owns the only server slot, or its
			// one pipe attempt fails and it runs with no URL listener.
			drop(self.pipe.take());
			drop(self.event.take());
		}
		#[cfg(target_os = "linux")]
		if let Some(socket) = self.socket.take() {
			socket.remove();
		}
	}
}

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
mod win {
	use std::{
		sync::{
			Arc,
			atomic::{AtomicBool, Ordering},
		},
		thread::JoinHandle,
		time::Duration,
	};
	use windows::{
		Win32::{
			Foundation::{
				CloseHandle, ERROR_ALREADY_EXISTS, ERROR_PIPE_CONNECTED, GENERIC_WRITE,
				GetLastError, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT,
			},
			Storage::FileSystem::{
				CreateFileW, FILE_FLAG_OVERLAPPED, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_MODE,
				OPEN_EXISTING, PIPE_ACCESS_INBOUND, ReadFile, WriteFile,
			},
			System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
			System::Pipes::{
				ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
				PIPE_TYPE_BYTE, PIPE_WAIT, PeekNamedPipe,
			},
			System::Threading::{
				CreateEventW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, SetEvent,
				WaitForSingleObject,
			},
			UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow},
		},
		core::{HSTRING, PCWSTR},
	};

	/// A named auto-reset event in this logon session; it disappears with its last handle.
	pub struct Event {
		handle: Arc<EventHandle>,
		stopping: Arc<AtomicBool>,
		listener: Option<JoinHandle<()>>,
	}

	struct EventHandle(HANDLE);
	// SAFETY: kernel event handles may be waited on and closed from any thread.
	unsafe impl Send for EventHandle {}
	unsafe impl Sync for EventHandle {}

	impl Drop for EventHandle {
		fn drop(&mut self) {
			// SAFETY: this is the last owner of the handle.
			let _ = unsafe { CloseHandle(self.0) };
		}
	}

	fn name() -> HSTRING {
		HSTRING::from(format!("Local\\{}.show", super::NAME))
	}

	/// `None` when another instance owns the event and was signalled and the URL was
	/// delivered. `Some(None)` means no usable instance guard: either the event could not be
	/// opened or the URL could not be delivered, so the caller should run fail-open with the
	/// URL queued locally.
	pub fn claim(url: Option<&str>) -> Option<Option<Event>> {
		match claim_named(&name()) {
			Some(Some(event)) => Some(Some(event)),
			None => {
				// Another instance owns the event and was signalled by claim_named.
				let delivered = match url {
					Some(url) => {
						// The primary may still be installing its pipe server; keep trying
						// for about ten seconds instead of dropping the link after one try.
						let mut delivered = false;
						for _ in 0..200 {
							if forward(url) {
								delivered = true;
								break;
							}
							std::thread::sleep(Duration::from_millis(50));
						}
						delivered
					}
					None => true,
				};
				if delivered { None } else { Some(None) }
			}
			Some(None) => Some(None),
		}
	}

	fn session_id() -> u32 {
		use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
		use windows::Win32::System::Threading::GetCurrentProcessId;
		let mut session = 0_u32;
		// SAFETY: the process ID is valid and the output pointer is a writable u32.
		match unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) } {
			Ok(()) => session,
			Err(_) => 0,
		}
	}

	fn pipe_name() -> HSTRING {
		// Pipes live in the global \\.\pipe\ namespace, unlike Local\ event objects, so the
		// session id keeps different login sessions from sharing the endpoint.
		HSTRING::from(format!(
			r"\\.\pipe\{}.{}.deep-link",
			super::NAME,
			session_id()
		))
	}

	struct PipeHandle(HANDLE);
	// SAFETY: the handle is shared through Arc with the worker; the worker holds its own
	// Arc reference, so the handle outlives every use. Pipe::drop closes it only after
	// joining the worker, so no use races the close.
	unsafe impl Send for PipeHandle {}
	unsafe impl Sync for PipeHandle {}
	impl PipeHandle {
		fn raw(&self) -> HANDLE {
			self.0
		}
	}

	/// The primary's end of the single-instance URL channel. One pipe instance is enough:
	/// the server accepts a client, reads one newline-terminated URL, wakes the UI, and
	/// reconnects. The handle lives as long as the instance and is shared with the worker
	/// through `Arc`; Drop cancels the worker's pending operation, joins it, and only then
	/// closes the handle, so no use can race the close.
	pub(super) struct Pipe {
		handle: Arc<PipeHandle>,
		stopping: Arc<AtomicBool>,
		listener: Option<JoinHandle<()>>,
	}

	impl Pipe {
		pub(super) fn listen(request: Arc<dyn Fn() + Send + Sync>) -> Option<Self> {
			let name = pipe_name();
			// SAFETY: the name and mode are valid; a failure is reported, not panicked.
			let handle = unsafe {
				CreateNamedPipeW(
					&name,
					PIPE_ACCESS_INBOUND | FILE_FLAG_OVERLAPPED,
					PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
					1,
					0,
					0,
					0,
					None,
				)
			};
			if handle.is_invalid() {
				return None;
			}
			let handle = Arc::new(PipeHandle(handle));
			let stopping = Arc::new(AtomicBool::new(false));
			let worker_stopping = Arc::clone(&stopping);
			let thread_handle = Arc::clone(&handle);
			let thread = std::thread::Builder::new()
				.name("serein-deep-link".into())
				.spawn(move || {
					loop {
						if worker_stopping.load(Ordering::Acquire) {
							break;
						}
						// The pipe was created overlapped, so ConnectNamedPipe needs a live
						// OVERLAPPED and its completion waited out; passing None can report
						// connected before a client exists and lose the URL. A cancel on
						// shutdown (Pipe::drop) fails the wait promptly.
						let mut connect_overlapped = OVERLAPPED::default();
						// Without a completion event no overlapped operation is ever
						// issued (a null hEvent would complete it synchronously-wrong);
						// retry like any other failed connect.
						let Some(connect_event) = CompletionEvent::new() else {
							std::thread::sleep(Duration::from_millis(50));
							continue;
						};
						connect_overlapped.hEvent = connect_event.raw();
						// SAFETY: both pointers are valid for the call.
						let connected = unsafe {
							ConnectNamedPipe(thread_handle.raw(), Some(&mut connect_overlapped))
						};
						let connected = match connected {
							Ok(()) => true,
							Err(error) if error.code() == ERROR_PIPE_CONNECTED.to_hresult() => true,
							Err(error)
								if error.code()
									== windows::Win32::Foundation::ERROR_IO_PENDING
										.to_hresult() =>
							{
								// Settles the pending connect (cancelling on shutdown)
								// before this storage is released.
								wait_overlapped(
									thread_handle.raw(),
									&mut connect_overlapped,
									&worker_stopping,
								)
								.0
							}
							Err(_) => false,
						};
						if !connected {
							if worker_stopping.load(Ordering::Acquire) {
								break;
							}
							// A client that connected and wrote before this connect
							// can surface as ERROR_NO_DATA once it has closed, with its
							// URL still buffered and `forward` already reporting
							// success. Drain any buffered URL before disconnecting so
							// the link is delivered instead of dropped; disconnecting
							// then lets the next ConnectNamedPipe succeed.
							let url = read_url(thread_handle.raw(), &worker_stopping);
							if !url.is_empty() {
								crate::deep_link::offer(url);
								(*request)();
							}
							// SAFETY: the handle is the server's pipe.
							let _ = unsafe { DisconnectNamedPipe(thread_handle.raw()) };
							std::thread::sleep(Duration::from_millis(50));
							continue;
						}
						let url = read_url(thread_handle.raw(), &worker_stopping);
						if !url.is_empty() {
							crate::deep_link::offer(url);
						}
						(*request)();
						// SAFETY: disconnecting before the next connect is the documented
						// server cycle for a byte-mode pipe.
						let _ = unsafe { DisconnectNamedPipe(thread_handle.raw()) };
					}
				});
			let listener = thread.ok();
			Some(Self {
				handle,
				stopping,
				listener,
			})
		}
	}

	impl Drop for Pipe {
		fn drop(&mut self) {
			self.stopping.store(true, Ordering::Release);
			// Cancel kills the worker's pending overlapped connect/read so the join below
			// cannot block; the handle is closed only after the worker is gone, so the
			// worker never touches a closed handle.
			// SAFETY: cancelling all of this file's I/O is valid while the worker only reads
			// `stopping` afterwards.
			let _ = unsafe { CancelIoEx(self.handle.raw(), None) };
			if let Some(listener) = self.listener.take() {
				let _ = listener.join();
			}
			// SAFETY: the worker has been joined and `Pipe` owns the last handle reference.
			let _ = unsafe { CloseHandle(self.handle.raw()) };
		}
	}

	const READ_WAIT_MS: u32 = 250;
	const READ_DEADLINE_MS: u32 = 2000;

	/// An owning manual-reset completion event for an `OVERLAPPED`. `OVERLAPPED::default()`
	/// zeroes `hEvent` (waiting on that null handle fails at once), so every overlapped
	/// operation here carries a real event; dropping this wrapper closes it, including on
	/// the error paths that abandon the operation, so event handles do not leak per link.
	struct CompletionEvent(HANDLE);

	impl CompletionEvent {
		fn new() -> Option<Self> {
			// SAFETY: no attributes and no name — a plain manual-reset event.
			unsafe { CreateEventW(None, true, false, PCWSTR::null()).ok() }.map(Self)
		}
		fn raw(&self) -> HANDLE {
			self.0
		}
	}

	impl Drop for CompletionEvent {
		fn drop(&mut self) {
			// SAFETY: this wrapper owns the handle and is dropped only after the
			// operation it signalled has been settled.
			let _ = unsafe { CloseHandle(self.0) };
		}
	}

	/// Waits for one pending overlapped operation to finish (indefinitely, but stopping
	/// promptly on shutdown), then reports whether it completed successfully and how
	/// many bytes it transferred.
	///
	/// Every return path settles the operation first: on shutdown the exact structure is
	/// cancelled with `CancelIoEx` and then waited on, so the caller can safely release
	/// the `OVERLAPPED` and its buffer. `GetOverlappedResult`'s own error is inspected
	/// for still-pending instead of a separate `GetLastError` call.
	fn wait_overlapped(
		handle: HANDLE,
		overlapped: &mut OVERLAPPED,
		stopping: &AtomicBool,
	) -> (bool, u32) {
		let mut transferred = 0_u32;
		loop {
			if stopping.load(Ordering::Acquire) {
				// SAFETY: `overlapped` is live; cancel this exact operation, then drain
				// it with a blocking wait before the caller releases its storage.
				let _ = unsafe { CancelIoEx(handle, Some(overlapped)) };
				// SAFETY: the structure stays alive until the wait returns.
				let _ = unsafe { GetOverlappedResult(handle, overlapped, &mut transferred, true) };
				return (false, transferred);
			}
			// SAFETY: the structure and event are live; the wait is bounded.
			let waited = unsafe { WaitForSingleObject(overlapped.hEvent, READ_WAIT_MS) };
			if waited == WAIT_OBJECT_0 {
				// SAFETY: the operation completed; retrieving its result is valid.
				let result =
					unsafe { GetOverlappedResult(handle, overlapped, &mut transferred, false) };
				return (result.is_ok(), transferred);
			}
			if waited != WAIT_TIMEOUT {
				// SAFETY: same as above — settle the operation before returning.
				let result =
					unsafe { GetOverlappedResult(handle, overlapped, &mut transferred, false) };
				// A non-waiting result for a still-pending operation reports
				// ERROR_IO_INCOMPLETE (not ERROR_IO_PENDING); keep waiting for those.
				let still_pending = result.as_ref().err().is_some_and(|error| {
					error.code() == windows::Win32::Foundation::ERROR_IO_INCOMPLETE.to_hresult()
						|| error.code() == windows::Win32::Foundation::ERROR_IO_PENDING.to_hresult()
				});
				if still_pending {
					continue;
				}
				return (result.is_ok(), transferred);
			}
			// WAIT_TIMEOUT: loop and re-check `stopping`.
		}
	}

	/// Reads one newline-terminated URL from the overlapped pipe. The client closes its
	/// handle after writing, so a read ends at EOF; the byte mode avoids message-boundary
	/// assumptions. A silent client is dropped after the deadline (PeekNamedPipe polling
	/// keeps the synchronous overlapped call from blocking past it), so the server can
	/// accept the next client instead of letting later launches fall back to a second
	/// primary. Bytes buffered before a timeout are discarded, never offered as a partial
	/// URL.
	fn read_url(handle: HANDLE, stopping: &AtomicBool) -> String {
		let mut url = String::new();
		let mut buffer = [0_u8; 2048];
		let mut elapsed_ms: u32 = 0;
		loop {
			if elapsed_ms >= READ_DEADLINE_MS || stopping.load(Ordering::Acquire) {
				return String::new();
			}
			// A client that has sent nothing yet gets the grace period above; once bytes
			// are available, poll until the deadline instead of issuing another blocking
			// read, so a stalled writer is still dropped.
			let mut available: u32 = 0;
			// SAFETY: the handle is the server's and the output pointer is a writable u32.
			let peeked =
				unsafe { PeekNamedPipe(handle, None, 0, None, Some(&mut available), None) };
			if peeked.is_err() {
				return String::new();
			}
			if available == 0 {
				std::thread::sleep(Duration::from_millis(READ_WAIT_MS as u64));
				elapsed_ms += READ_WAIT_MS;
				continue;
			}
			let mut overlapped = OVERLAPPED::default();
			// Without a completion event, do not issue the read at all.
			let Some(read_event) = CompletionEvent::new() else {
				return String::new();
			};
			overlapped.hEvent = read_event.raw();
			let mut read = 0_u32;
			// Overlapped read: a pending operation reports ERROR_IO_PENDING; the peek
			// above already showed bytes are available, so the wait cannot block on an
			// idle client, and `wait_overlapped` cancels + drains on shutdown so this
			// storage is never released while the kernel may still reference it.
			// SAFETY: `buffer` is valid for the read, and the overlapped structure outlives
			// the call plus the completion wait below.
			let started = unsafe {
				ReadFile(
					handle,
					Some(&mut buffer),
					Some(&mut read),
					Some(&mut overlapped),
				)
			};
			let finished = match started {
				Ok(()) => true,
				Err(error)
					if error.code()
						== windows::Win32::Foundation::ERROR_IO_PENDING.to_hresult() =>
				{
					// SAFETY: `overlapped` is live and the handle is the server's.
					let (done, transferred) = wait_overlapped(handle, &mut overlapped, stopping);
					read = transferred;
					done
				}
				Err(_) => false,
			};
			if !finished {
				return String::new();
			}
			if read == 0 {
				return String::new();
			}
			let chunk = &buffer[..read as usize];
			match chunk.iter().position(|byte| *byte == b'\n') {
				Some(position) => {
					url.push_str(&String::from_utf8_lossy(&chunk[..position]));
					break;
				}
				None => url.push_str(&String::from_utf8_lossy(chunk)),
			}
			if url.len() > 2048 {
				return String::new();
			}
		}
		url
	}

	/// Sends one URL to the running instance. Returns false when no primary owns the pipe
	/// yet; the caller retries.
	fn forward(url: &str) -> bool {
		if !crate::deep_link::forwardable(url) {
			return false;
		}
		let name = pipe_name();
		// SAFETY: the name is a valid pipe path and the access rights match the server.
		let Ok(handle) = (unsafe {
			CreateFileW(
				&name,
				GENERIC_WRITE.0,
				FILE_SHARE_MODE(0),
				None,
				OPEN_EXISTING,
				FILE_FLAGS_AND_ATTRIBUTES(0),
				None,
			)
		}) else {
			return false;
		};
		let mut message = url.as_bytes().to_vec();
		message.push(b'\n');
		let mut written = 0;
		// SAFETY: `message` outlives the call and `written` points at its counter.
		let ok = unsafe { WriteFile(handle, Some(&message), Some(&mut written), None) }.is_ok()
			&& written as usize == message.len();
		// SAFETY: the handle is ours and no longer used.
		let _ = unsafe { CloseHandle(handle) };
		ok
	}

	fn claim_named(name: &HSTRING) -> Option<Option<Event>> {
		// SAFETY: the name outlives the call; default security keeps the event per-session.
		let Ok(handle) = (unsafe { CreateEventW(None, false, false, name) }) else {
			return Some(None);
		};
		// SAFETY: read immediately after the CreateEventW call that set it.
		if unsafe { GetLastError() } != ERROR_ALREADY_EXISTS {
			return Some(Some(Event {
				handle: Arc::new(EventHandle(handle)),
				stopping: Arc::new(AtomicBool::new(false)),
				listener: None,
			}));
		}
		// SAFETY: closes only the duplicate handle opened above.
		let _ = unsafe { CloseHandle(handle) };
		// SAFETY: the name outlives the call and the returned handle is closed below.
		let Ok(existing) = (unsafe { OpenEventW(EVENT_MODIFY_STATE, false, name) }) else {
			return Some(None);
		};
		// SAFETY: this launch was started by the user, so it may lend foreground rights to the
		// running instance before waking it; `existing` is a valid event handle.
		unsafe {
			let _ = AllowSetForegroundWindow(ASFW_ANY);
			let _ = SetEvent(existing);
			let _ = CloseHandle(existing);
		}
		None
	}

	impl Event {
		pub fn listen(&mut self, request: Arc<dyn Fn() + Send + Sync>) {
			if self.listener.is_some() {
				return;
			}
			let handle = self.handle.clone();
			let stopping = self.stopping.clone();
			self.listener = std::thread::Builder::new()
				.name("serein-instance".into())
				.spawn(move || {
					// SAFETY: the listener owns a reference to the handle throughout the wait.
					while unsafe { WaitForSingleObject(handle.raw(), INFINITE) } == WAIT_OBJECT_0
						&& !stopping.load(Ordering::Acquire)
					{
						(*request)();
					}
				})
				.ok();
		}
	}

	impl EventHandle {
		fn raw(&self) -> HANDLE {
			self.0
		}
	}

	impl Drop for Event {
		fn drop(&mut self) {
			if let Some(listener) = self.listener.take() {
				self.stopping.store(true, Ordering::Release);
				// SAFETY: the guard still owns the event while waking the listener.
				let _ = unsafe { SetEvent(self.handle.raw()) };
				let _ = listener.join();
			}
		}
	}

	#[cfg(test)]
	#[test]
	fn releasing_the_listener_allows_an_immediate_claim() {
		let name = HSTRING::from(format!("Local\\serein-restart-test-{}", std::process::id()));
		let mut event = claim_named(&name).flatten().expect("first claim");
		event.listen(Arc::new(|| {}));
		assert!(claim_named(&name).is_none());
		drop(event);
		assert!(claim_named(&name).flatten().is_some());
	}
}

#[cfg(target_os = "linux")]
mod linux {
	use std::{
		io::{ErrorKind, Read, Write},
		os::unix::{
			fs::MetadataExt,
			net::{UnixListener, UnixStream},
		},
		path::{Path, PathBuf},
		sync::Arc,
	};

	/// The socket file this instance bound, identified so a release never removes a newer
	/// instance's socket at the same path.
	pub struct Socket {
		path: PathBuf,
		inode: (u64, u64),
	}

	impl Socket {
		pub fn remove(self) {
			if inode(&self.path) == Some(self.inode) {
				let _ = std::fs::remove_file(&self.path);
			}
		}
	}

	fn inode(path: &Path) -> Option<(u64, u64)> {
		let metadata = std::fs::symlink_metadata(path).ok()?;
		Some((metadata.dev(), metadata.ino()))
	}

	/// The per-user runtime directory is private to this user, so only their launches connect.
	pub fn path() -> Option<PathBuf> {
		let directory = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
		directory
			.is_absolute()
			.then(|| directory.join(format!("{}.sock", super::NAME)))
	}

	/// `None` when a running instance accepted the connection, which is its show request.
	/// A URL is sent before the connection closes so the primary can queue it too.
	pub fn claim(path: &Path, url: Option<&str>) -> Option<Option<(UnixListener, Socket)>> {
		let bind = || {
			let listener = UnixListener::bind(path)?;
			let inode = inode(path).ok_or(ErrorKind::NotFound)?;
			let path = path.to_owned();
			Ok::<_, std::io::Error>((listener, Socket { path, inode }))
		};
		match bind() {
			Ok(claim) => Some(Some(claim)),
			Err(error) if error.kind() == ErrorKind::AddrInUse => {
				if let Some(url) = url {
					match UnixStream::connect(path) {
						Ok(mut stream) => {
							let delivered = stream
								.write_all(url.as_bytes())
								.and_then(|_| stream.write_all(b"\n"))
								.and_then(|_| stream.shutdown(std::net::Shutdown::Write));
							if delivered.is_ok() {
								return None;
							}
							// Connected but the transfer failed (the primary may have timed the
							// connection out while this process was paused): do not report
							// forwarded, and do not remove a live primary's socket. Run fail-open
							// with the URL queued locally. Reserve removal/rebinding for a
							// connection failure, which means there is no live listener.
							return Some(None);
						}
						Err(_) => {
							// Stale socket; fall through and replace it.
						}
					}
				} else if UnixStream::connect(path).is_ok() {
					return None;
				}
				// A crashed instance left its socket behind.
				let _ = std::fs::remove_file(path);
				Some(bind().ok())
			}
			Err(_) => Some(None),
		}
	}

	pub fn listen(listener: UnixListener, request: Arc<dyn Fn() + Send + Sync>) {
		let _ = std::thread::Builder::new()
			.name("serein-instance".into())
			.spawn(move || {
				// One reader keeps forwarded links in arrival order and bounds concurrent
				// readers to one. A silent connection gets a short grace period and then acts
				// as a show request; a URL connection has a total 2s budget and a 2048-byte
				// URL plus its framing newline.
				for stream in listener.incoming() {
					let Ok(mut stream) = stream else {
						continue;
					};
					let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(250)));
					let mut first = [0_u8; 1];
					let has_url = matches!(stream.read(&mut first), Ok(1));
					if !has_url {
						(*request)();
						continue;
					}
					let mut url = Vec::with_capacity(2049);
					url.push(first[0]);
					let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
					// Only a framing newline or a peer EOF completes a URL. A timeout or read
					// error means a partial payload (for example a channel-link prefix of a
					// message link whose rest arrives later): reject it instead of offering
					// the buffered bytes. A full 2049-byte payload must end with that newline
					// (a 2048-byte URL); otherwise it is oversized/truncated.
					let mut complete = false;
					let mut malformed = first[0] == b'\n' || first[0] == b'\r';
					while url.len() < 2049 && std::time::Instant::now() < deadline {
						let remaining = deadline
							.saturating_duration_since(std::time::Instant::now())
							.min(std::time::Duration::from_secs(1));
						let _ = stream.set_read_timeout(Some(remaining));
						let mut buffer = [0_u8; 1024];
						match stream.read(&mut buffer) {
							Ok(0) => {
								complete = true;
								break;
							}
							Ok(read) => {
								let room = 2049 - url.len();
								let chunk = &buffer[..read.min(room)];
								// An embedded newline is framing, not URL content: anything
								// after it would be a second payload, so the whole argument
								// is malformed rather than its command-line prefix.
								if let Some(position) = chunk.iter().position(|byte| *byte == b'\n')
								{
									if position + 1 < read {
										malformed = true;
									}
									url.extend_from_slice(&chunk[..position]);
									complete = true;
									break;
								}
								if chunk.contains(&b'\r') {
									malformed = true;
								}
								url.extend_from_slice(chunk);
								if url.len() == 2049 {
									complete = url.last() == Some(&b'\n');
									break;
								}
							}
							Err(_) => break,
						}
					}
					if complete && !malformed {
						// Pass the payload through unchanged (the framing newline is
						// already excluded): trimming here would accept a trailing-space
						// argument that the fresh-launch path rejects as not-a-chat.
						let url = String::from_utf8_lossy(&url);
						if !url.is_empty() {
							crate::deep_link::offer(url.into_owned());
						}
					}
					(*request)();
				}
			});
	}

	#[cfg(test)]
	mod tests {
		use super::*;

		#[test]
		fn a_released_claim_stops_taking_launches_but_keeps_a_newer_socket() {
			let mut random = [0_u8; 8];
			getrandom::fill(&mut random).unwrap();
			let root =
				std::env::temp_dir().join(format!("serein-{:x}", u64::from_le_bytes(random)));
			std::fs::create_dir(&root).unwrap();
			let path = root.join("instance.sock");
			// A process stuck in shutdown keeps its listener open without accepting; the
			// kernel backlog still completes connections, so launches were forwarded to it.
			let (_stuck, stuck) = claim(&path, None).unwrap().unwrap();
			assert!(claim(&path, None).is_none());
			stuck.remove();
			let (_current, current) = claim(&path, None).unwrap().unwrap();
			// A claim whose file was replaced must leave the newer instance's socket alone.
			std::fs::remove_file(&path).unwrap();
			let (_newer, _) = claim(&path, None).unwrap().unwrap();
			current.remove();
			assert!(claim(&path, None).is_none());
			std::fs::remove_dir_all(&root).unwrap();
		}
	}
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod macos {
	use objc2::{
		DefinedClass, MainThreadOnly, class, define_class, msg_send, rc::Retained,
		runtime::AnyObject, sel,
	};
	use objc2_foundation::{MainThreadMarker, NSObject, NSObjectProtocol, NSString};
	use std::sync::Arc;

	/// `kCoreEventClass` / `kAEReopenApplication`: Dock clicks and relaunches of a running app.
	const CORE_EVENT_CLASS: u32 = u32::from_be_bytes(*b"aevt");
	const REOPEN_APPLICATION: u32 = u32::from_be_bytes(*b"rapp");

	struct State {
		window: Arc<winit::window::Window>,
		request: Arc<dyn Fn() + Send + Sync>,
	}

	define_class!(
		// SAFETY: NSObject has no subclassing requirements. The handler stays on the main
		// thread and is retained until it is unregistered on drop.
		#[unsafe(super = NSObject)]
		#[name = "SereinReopenHandler"]
		#[thread_kind = MainThreadOnly]
		#[ivars = State]
		struct Handler;

		// SAFETY: NSObjectProtocol has no additional requirements.
		unsafe impl NSObjectProtocol for Handler {}

		impl Handler {
			#[unsafe(method(handleReopen:withReplyEvent:))]
			fn reopen(&self, _event: &AnyObject, _reply: &AnyObject) {
				let state = self.ivars();
				// A hidden window may receive no frames, so show it before waking the UI.
				state.window.set_visible(true);
				state.window.set_minimized(false);
				state.window.focus_window();
				(*state.request)();
			}
		}
	);

	pub struct Reopen {
		_handler: Retained<Handler>,
	}

	impl Reopen {
		/// Replaces AppKit's reopen handler, which only restores minimized windows.
		pub fn install(
			window: Arc<winit::window::Window>,
			request: Arc<dyn Fn() + Send + Sync>,
		) -> Option<Self> {
			let mtm = MainThreadMarker::new()?;
			let handler = Handler::alloc(mtm).set_ivars(State { window, request });
			// SAFETY: NSObject init initializes this allocated NSObject subclass.
			let handler: Retained<Handler> = unsafe { msg_send![super(handler), init] };
			// SAFETY: the selector is implemented above with the Apple event handler signature,
			// and Reopen keeps the handler alive until it is unregistered.
			unsafe {
				let manager: Retained<AnyObject> =
					msg_send![class!(NSAppleEventManager), sharedAppleEventManager];
				let _: () = msg_send![
					&manager,
					setEventHandler: &*handler,
					andSelector: sel!(handleReopen:withReplyEvent:),
					forEventClass: CORE_EVENT_CLASS,
					andEventID: REOPEN_APPLICATION,
				];
			}
			Some(Self { _handler: handler })
		}
	}

	impl Drop for Reopen {
		fn drop(&mut self) {
			// SAFETY: unregisters the handler installed above before it is released.
			unsafe {
				let manager: Retained<AnyObject> =
					msg_send![class!(NSAppleEventManager), sharedAppleEventManager];
				let _: () = msg_send![
					&manager,
					removeEventHandlerForEventClass: CORE_EVENT_CLASS,
					andEventID: REOPEN_APPLICATION,
				];
			}
		}
	}

	/// `kInternetEventClass` / `kAEGetURL`: the get-URL Apple Event macOS delivers for a
	/// registered `discord://` or `discordapp://` URL, including links clicked while running.
	const OPEN_URL_CLASS: u32 = u32::from_be_bytes(*b"GURL");
	const OPEN_URL_ID: u32 = u32::from_be_bytes(*b"GURL");
	const DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");

	struct DeepLinkState {
		// No window: the handler registers at process start, before any window exists,
		// so a URL that launches the app is queued rather than dispatched to nobody.
		// Showing/focusing happens through `request` once the UI is listening; until
		// then the bounded platform queue holds the link.
		request: Arc<dyn Fn() + Send + Sync>,
	}

	define_class!(
		// SAFETY: NSObject has no subclassing requirements; the handler stays on the main
		// thread and is retained until it is unregistered on drop.
		#[unsafe(super = NSObject)]
		#[name = "SereinDeepLinkHandler"]
		#[thread_kind = MainThreadOnly]
		#[ivars = DeepLinkState]
		struct DeepLinkHandler;

		// SAFETY: NSObjectProtocol has no additional requirements.
		unsafe impl NSObjectProtocol for DeepLinkHandler {}

		impl DeepLinkHandler {
			#[unsafe(method(handleOpenURL:withReplyEvent:))]
			fn open_url(&self, event: &AnyObject, _reply: &AnyObject) {
				let Some(url) = (unsafe { url_from_event(event) }) else {
					return;
				};
				let state = self.ivars();
				// Queue first, then ask the UI to show itself: a cold-start URL lands
				// before any window exists, and the queue is what the UI drains once
				// it is listening.
				crate::deep_link::offer(crate::deep_link::queued_form(&url));
				(*state.request)();
			}
		}
	);

	/// Reads the direct object of a GURL event as text. Apple events carry the URL as a
	/// string descriptor; `stringValue` is the stable way to read it without Core Services.
	unsafe fn url_from_event(event: &AnyObject) -> Option<String> {
		// SAFETY: the event is an NSAppleEventDescriptor owned by the Apple Event Manager.
		// Both results are Option: a GURL event with no direct object (or a non-text one)
		// must yield None, not panic inside the extern "C" callback, which would abort.
		let descriptor: Option<Retained<AnyObject>> =
			unsafe { msg_send![event, paramDescriptorForKeyword: DIRECT_OBJECT] };
		let descriptor = descriptor?;
		// SAFETY: `stringValue` is an NSObject method returning an optional NSString.
		let string: Option<Retained<NSString>> = unsafe { msg_send![&descriptor, stringValue] };
		// `Display` for NSString copies the string out; the 0.3.2 `to_str` instead needs an
		// autorelease pool argument and borrows from it.
		Some(string?.to_string())
	}

	pub struct DeepLink {
		_handler: Retained<DeepLinkHandler>,
	}

	impl DeepLink {
		/// Installs the open-URL handler next to the reopen handler. Returns None when not
		/// called on the main thread; the caller then has no deep-link delivery. Needs no
		/// window, so it can register at process start (see [`install_early`]).
		pub fn install(request: Arc<dyn Fn() + Send + Sync>) -> Option<Self> {
			let mtm = MainThreadMarker::new()?;
			let handler = DeepLinkHandler::alloc(mtm).set_ivars(DeepLinkState { request });
			// SAFETY: NSObject init initializes this allocated NSObject subclass.
			let handler: Retained<DeepLinkHandler> = unsafe { msg_send![super(handler), init] };
			// SAFETY: the selector is implemented above with the Apple event handler signature,
			// and DeepLink keeps the handler alive until it is unregistered.
			unsafe {
				let manager: Retained<AnyObject> =
					msg_send![class!(NSAppleEventManager), sharedAppleEventManager];
				let _: () = msg_send![
					&manager,
					setEventHandler: &*handler,
					andSelector: sel!(handleOpenURL:withReplyEvent:),
					forEventClass: OPEN_URL_CLASS,
					andEventID: OPEN_URL_ID,
				];
			}
			Some(Self { _handler: handler })
		}
	}

	impl Drop for DeepLink {
		fn drop(&mut self) {
			// SAFETY: unregisters the handler installed above before it is released.
			unsafe {
				let manager: Retained<AnyObject> =
					msg_send![class!(NSAppleEventManager), sharedAppleEventManager];
				let _: () = msg_send![
					&manager,
					removeEventHandlerForEventClass: OPEN_URL_CLASS,
					andEventID: OPEN_URL_ID,
				];
			}
		}
	}
}
