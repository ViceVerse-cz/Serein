//! Isolated application playback through PulseAudio (including PipeWire-Pulse).
//! The ScreenCast portal remote grants video only; this uses the existing Pulse socket.
#![allow(unsafe_code)] // Narrow, worker-owned PulseAudio C boundary and bounded niri socket connect.
use super::{AudioChunk, MAX_AUDIO_SAMPLES};
use client_core::screen::{AudioApp, AudioFilter};
use libpulse_sys as pulse;
use std::{
	cell::Cell,
	collections::VecDeque,
	ffi::{CStr, CString, c_void},
	ptr::{null, null_mut},
	sync::{
		Arc,
		atomic::{AtomicBool, AtomicU64, Ordering},
	},
	time::{Duration, Instant},
};

const UNAVAILABLE: &str =
	"Isolated application audio is unavailable; check PulseAudio/PipeWire, or share without audio";
const MAX_INPUTS: usize = 32;
const MAX_LISTED: usize = 256;
const FRAME_SAMPLES: usize = 960; // 10 ms, stereo 48 kHz.
const TICK: Duration = Duration::from_millis(10);
/// How long one application's monitor may take to connect. Sink-input indices are recycled
/// as applications restart their streams, so an attach can name an index that is already
/// gone; that attach simply never connects. Dropping it quickly and retrying with a freshly
/// listed index recovers, where waiting would stall this application indefinitely.
const CONNECT: Duration = Duration::from_secs(1);
/// How often the applications are listed again. Listing confirms the attachments that are
/// already running and picks up new applications, so it must keep running even while the
/// reported roster is churning.
const LISTING: Duration = Duration::from_millis(500);
const TIMEOUT: Duration = Duration::from_secs(3);

pub(super) struct Worker {
	thread: Option<std::thread::JoinHandle<Result<(), &'static str>>>,
	stop: Arc<AtomicBool>,
}

impl Worker {
	pub(super) fn start(
		send: tokio::sync::mpsc::Sender<AudioChunk>,
		stop: Arc<AtomicBool>,
		ready: Arc<AtomicBool>,
		epoch: Arc<AtomicU64>,
		node: Option<u32>,
		filter: AudioFilter,
	) -> Result<Self, &'static str> {
		let worker_stop = stop.clone();
		let thread = std::thread::Builder::new()
			.name("screen-audio".into())
			.spawn(move || {
				// No device/server access for a cancelled share. All native work stays off video/UI.
				if worker_stop.load(Ordering::Acquire) || send.is_closed() {
					return Ok(());
				}
				let scope = Scope::new(if filter == AudioFilter::Source {
					node
				} else {
					None
				})?;
				run(send, &worker_stop, &ready, &epoch, scope, filter)
			})
			.map_err(|_| UNAVAILABLE)?;
		Ok(Self {
			thread: Some(thread),
			stop,
		})
	}
	pub(super) fn result(&mut self) -> Option<Result<(), &'static str>> {
		if !self.thread.as_ref()?.is_finished() {
			return None;
		}
		Some(self.thread.take()?.join().unwrap_or(Err(UNAVAILABLE)))
	}
}

impl Drop for Worker {
	fn drop(&mut self) {
		if let Some(thread) = self.thread.take() {
			// `result` already joined a finished worker; retiring it must not stop video.
			self.stop.store(true, Ordering::Release);
			let _ = thread.join();
		}
	}
}

// Require an identifiable application, not a system/loopback stream that could contain the call.
// Binary matching also covers Flatpak's different host and sandbox PID namespaces.
#[derive(Clone)]
struct OwnApplication {
	pid: u32,
	binary: String,
}
impl OwnApplication {
	fn current() -> Result<Self, &'static str> {
		let path = std::env::current_exe().map_err(|_| UNAVAILABLE)?;
		let binary = path
			.file_name()
			.and_then(|v| v.to_str())
			.filter(|v| v.len() <= 256)
			.ok_or(UNAVAILABLE)?;
		Ok(Self {
			pid: std::process::id(),
			binary: binary.to_owned(),
		})
	}
	fn allows(
		&self,
		pid: Option<&str>,
		binary: Option<&str>,
		name: Option<&str>,
		app_id: Option<&str>,
	) -> bool {
		let Some(pid) = pid
			.filter(|v| v.len() <= 10)
			.and_then(|v| v.parse::<u32>().ok())
		else {
			return false;
		};
		let Some(binary) = binary.filter(|v| !v.is_empty() && v.len() <= 256) else {
			return false;
		};
		pid != 0
			&& pid != self.pid
			&& !binary.eq_ignore_ascii_case(&self.binary)
			&& !crate::screen::own_cpal_client(name, self.pid)
			&& ![Some(binary), name, app_id].into_iter().flatten().any(|v| {
				v.len() > 256
					|| v.to_ascii_lowercase().contains("serein")
					|| v.eq_ignore_ascii_case("rustcord")
			})
	}
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Input {
	index: u32,
	client: u32,
	sink: u32,
	pid: u32,
	binary: String,
	serial: Option<u64>,
	monitor: Option<CString>,
}

fn property(proplist: *const pulse::pa_proplist, key: &CStr) -> Option<String> {
	let mut data = null();
	let mut size = 0;
	// SAFETY: callback-owned info/proplist stays alive until this function returns; Pulse
	// supplies data and its length, checked before constructing a borrowed byte slice.
	unsafe {
		if proplist.is_null()
			|| pulse::pa_proplist_get(proplist, key.as_ptr(), &mut data, &mut size) < 0
			|| data.is_null()
			|| size == 0
			|| size > 257
		{
			return None;
		}
		std::str::from_utf8(std::slice::from_raw_parts(data.cast::<u8>(), size).strip_suffix(&[0])?)
			.ok()
			.map(str::to_owned)
	}
}

/// Identity properties copied out of one Pulse proplist. Native PipeWire applications
/// (Spotify, many games) name their process on the client only, never on the stream, so
/// a stream's missing fields are completed from its client before it is judged.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Identity {
	pid: Option<String>,
	binary: Option<String>,
	name: Option<String>,
	app_id: Option<String>,
	flatpak: Option<String>,
	/// Loopback, filter-chain and combine streams carry other applications' mixed audio,
	/// which includes this call once it reaches the same sink.
	linked: bool,
}
impl Identity {
	fn read(proplist: *const pulse::pa_proplist) -> Self {
		Self {
			pid: property(proplist, c"application.process.id"),
			binary: property(proplist, c"application.process.binary"),
			name: property(proplist, c"application.name"),
			app_id: property(proplist, c"application.id"),
			flatpak: property(proplist, c"flatpak.app-id"),
			linked: property(proplist, c"node.link-group").is_some(),
		}
	}
	fn or(self, client: Option<&Self>) -> Self {
		let Some(client) = client else { return self };
		Self {
			pid: self.pid.or_else(|| client.pid.clone()),
			binary: self.binary.or_else(|| client.binary.clone()),
			name: self.name.or_else(|| client.name.clone()),
			app_id: self.app_id.or_else(|| client.app_id.clone()),
			flatpak: self.flatpak.or_else(|| client.flatpak.clone()),
			linked: self.linked || client.linked,
		}
	}
}

/// Audio routers and effect processors replay every application, including this call.
const MIXERS: [&str; 7] = [
	"pipewire",
	"pipewire-pulse",
	"wireplumber",
	"pw-loopback",
	"easyeffects",
	"pulseeffects",
	"pulseaudio",
];

/// A listed stream before its client is known.
#[derive(Clone, Debug)]
struct Listed {
	index: u32,
	client: u32,
	sink: u32,
	serial: Option<u64>,
	identity: Identity,
}

/// Whether a client name carries a CPAL process ID, as in
/// cpal-pulseaudio-21701. The Pulse server keeps that name while reporting
/// itself as the stream's process, for our own clients and everyone else's.
fn proxied_cpal_pid(name: Option<&str>) -> Option<u32> {
	name.and_then(|name| name.strip_prefix("cpal-pulseaudio-"))
		.and_then(|rest| {
			rest.split(|c: char| !c.is_ascii_digit())
				.next()
				.and_then(|digits| digits.parse().ok())
		})
}

fn proxied_cpal(name: Option<&str>) -> bool {
	proxied_cpal_pid(name).is_some()
}

fn input(listed: Listed, client: Option<&Identity>, own: &OwnApplication) -> Option<Input> {
	let identity = listed.identity.or(client);
	if listed.index == pulse::PA_INVALID_INDEX
		|| listed.sink == pulse::PA_INVALID_INDEX
		|| listed.client == pulse::PA_INVALID_INDEX
		|| identity.linked
		|| !own.allows(
			identity.pid.as_deref(),
			identity.binary.as_deref(),
			identity.name.as_deref(),
			identity.app_id.as_deref(),
		)
		|| identity
			.flatpak
			.as_deref()
			.is_some_and(|v| v.eq_ignore_ascii_case("cz.viceverse.serein"))
	{
		return None;
	}
	let binary = identity.binary?;
	// PipeWire's Pulse server reports its own binary for a proxied CPAL client, so the
	// mixer names cannot judge those streams: our own CPAL client is already excluded
	// by OwnApplication::allows, and another application's stays shareable.
	if !proxied_cpal(identity.name.as_deref())
		&& MIXERS
			.iter()
			.any(|mixer| binary.eq_ignore_ascii_case(mixer))
	{
		return None;
	}
	// A proxied CPAL stream carries the Pulse server's process, not the client's:
	// window matching must use the PID in its client name. Our own CPAL client was
	// already excluded by OwnApplication::allows above.
	let pid = proxied_cpal_pid(identity.name.as_deref())
		.or_else(|| identity.pid.as_deref().and_then(|pid| pid.parse().ok()))?;
	Some(Input {
		index: listed.index,
		client: listed.client,
		sink: listed.sink,
		pid,
		binary,
		serial: listed.serial,
		monitor: None,
	})
}

struct Listing {
	own: OwnApplication,
	listed: Vec<Listed>,
	clients: Vec<(u32, Identity)>,
	monitors: Vec<(u32, CString)>,
	seen_inputs: usize,
	seen_sinks: usize,
	seen_clients: usize,
	inputs_done: bool,
	sinks_done: bool,
	clients_done: bool,
	failed: bool,
	/// Client metadata is only a fallback for stream identity. Its failure must not
	/// discard streams that already named their application.
	clients_failed: bool,
}
impl Listing {
	fn new(own: OwnApplication) -> Self {
		Self {
			own,
			listed: Vec::with_capacity(MAX_INPUTS),
			clients: Vec::with_capacity(MAX_INPUTS),
			monitors: Vec::with_capacity(MAX_INPUTS),
			seen_inputs: 0,
			seen_sinks: 0,
			seen_clients: 0,
			inputs_done: false,
			sinks_done: false,
			clients_done: false,
			failed: false,
			clients_failed: false,
		}
	}
	/// Admissible applications with their sink's monitor, at most `MAX_LISTED`. A stream
	/// whose sink appeared after the sink listing is skipped until the next listing rather
	/// than failing the whole worker.
	fn inputs(&mut self) -> Vec<Input> {
		let mut inputs = Vec::with_capacity(self.listed.len());
		for listed in std::mem::take(&mut self.listed) {
			let client = self
				.clients
				.iter()
				.find_map(|(index, identity)| (*index == listed.client).then_some(identity));
			let Some(mut input) = input(listed, client, &self.own) else {
				continue;
			};
			input.monitor = self
				.monitors
				.iter()
				.find_map(|(sink, monitor)| (*sink == input.sink).then(|| monitor.clone()));
			if input.monitor.is_some() {
				inputs.push(input);
			}
		}
		inputs.sort_by_key(|v: &Input| v.index);
		inputs
	}
}
struct Enumeration {
	operations: [*mut pulse::pa_operation; 3],
	listing: Box<Listing>,
	started: Instant,
}

impl Enumeration {
	fn start(native: &Native, own: &OwnApplication) -> Result<Self, &'static str> {
		let mut listing = Box::new(Listing::new(own.clone()));
		let data = (&mut *listing as *mut Listing).cast();
		// SAFETY: this stable Box lives until Drop cancels/unrefs every operation; callbacks
		// run only during this worker's mainloop dispatch, never concurrently with Rust reads.
		let operations = unsafe {
			[
				pulse::pa_context_get_sink_input_info_list(
					native.context,
					Some(listed_input),
					data,
				),
				pulse::pa_context_get_sink_info_list(native.context, Some(listed_sink), data),
				pulse::pa_context_get_client_info_list(native.context, Some(listed_client), data),
			]
		};
		// Drop releases whichever operations did start.
		let enumeration = Self {
			operations,
			listing,
			started: Instant::now(),
		};
		if enumeration.operations.iter().any(|op| op.is_null()) {
			return Err(UNAVAILABLE);
		}
		Ok(enumeration)
	}
	fn take(&mut self) -> Result<Option<Vec<Input>>, &'static str> {
		let listing = &mut self.listing;
		if listing.failed {
			return Err(UNAVAILABLE);
		}
		if !listing.inputs_done || !listing.sinks_done {
			return if self.started.elapsed() > TIMEOUT {
				Err(UNAVAILABLE)
			} else {
				Ok(None)
			};
		}
		// Clients only complete missing stream identity, and the next listing retries
		// them. A failed or timed-out client list therefore cannot discard streams
		// that already named their application and monitor.
		if !listing.clients_done && self.started.elapsed() <= TIMEOUT {
			return Ok(None);
		}
		Ok(Some(listing.inputs()))
	}
}
impl Drop for Enumeration {
	fn drop(&mut self) {
		// SAFETY: cancelling every operation prevents callbacks before userdata is freed.
		unsafe {
			for operation in self.operations {
				if !operation.is_null() {
					pulse::pa_operation_cancel(operation);
					pulse::pa_operation_unref(operation);
				}
			}
		}
	}
}

extern "C" fn listed_input(
	_: *mut pulse::pa_context,
	info: *const pulse::pa_sink_input_info,
	eol: i32,
	data: *mut c_void,
) {
	// SAFETY: registered with Enumeration's stable Box and cancelled before freeing it.
	let result = unsafe { &mut *data.cast::<Listing>() };
	if eol != 0 {
		result.failed |= eol < 0;
		result.inputs_done = true;
		return;
	}
	result.seen_inputs = result.seen_inputs.saturating_add(1);
	if result.seen_inputs > MAX_LISTED || info.is_null() {
		result.failed = true;
		return;
	}
	// SAFETY: Pulse guarantees info is valid for the duration of this callback; every
	// property is copied before it returns.
	let info = unsafe { &*info };
	result.listed.push(Listed {
		index: info.index,
		client: info.client,
		sink: info.sink,
		serial: property(info.proplist, c"object.serial").and_then(|v| v.parse().ok()),
		identity: Identity::read(info.proplist),
	});
}

extern "C" fn listed_client(
	_: *mut pulse::pa_context,
	info: *const pulse::pa_client_info,
	eol: i32,
	data: *mut c_void,
) {
	// SAFETY: registered with Enumeration's stable Box and cancelled before freeing it.
	let result = unsafe { &mut *data.cast::<Listing>() };
	if eol != 0 {
		result.clients_failed |= eol < 0;
		result.clients_done = true;
		return;
	}
	result.seen_clients = result.seen_clients.saturating_add(1);
	if result.seen_clients > MAX_LISTED || info.is_null() {
		result.clients_failed = true;
		return;
	}
	// SAFETY: Pulse guarantees info is valid for the duration of this callback.
	let info = unsafe { &*info };
	if info.index != pulse::PA_INVALID_INDEX {
		result
			.clients
			.push((info.index, Identity::read(info.proplist)));
	}
}

extern "C" fn listed_sink(
	_: *mut pulse::pa_context,
	info: *const pulse::pa_sink_info,
	eol: i32,
	data: *mut c_void,
) {
	// SAFETY: registered with Enumeration's stable Box and cancelled before freeing it.
	let result = unsafe { &mut *data.cast::<Listing>() };
	if eol != 0 {
		result.failed |= eol < 0;
		result.monitors.sort_by_key(|v| v.0);
		result.sinks_done = true;
		return;
	}
	result.seen_sinks = result.seen_sinks.saturating_add(1);
	if result.seen_sinks > MAX_LISTED || info.is_null() {
		result.failed = true;
		return;
	}
	// SAFETY: Pulse owns the sink info and monitor name for this callback. Copy a bounded
	// C string because pa_stream_connect_record uses it after enumeration has completed.
	let info = unsafe { &*info };
	if info.index == pulse::PA_INVALID_INDEX || info.monitor_source_name.is_null() {
		return;
	}
	let monitor = unsafe { CStr::from_ptr(info.monitor_source_name) };
	if monitor.to_bytes().is_empty() || monitor.to_bytes().len() > 256 {
		return;
	}
	if result.monitors.len() == MAX_LISTED {
		result.failed = true;
	} else {
		result.monitors.push((info.index, monitor.to_owned()));
	}
}

#[derive(Default)]
struct Events {
	revision: Cell<u64>,
	subscribed: Cell<Option<bool>>,
}
struct Native {
	mainloop: *mut pulse::pa_mainloop,
	context: *mut pulse::pa_context,
	subscription: *mut pulse::pa_operation,
	events: Box<Events>,
}
impl Native {
	fn new() -> Result<Self, &'static str> {
		// SAFETY: all native handles are exclusively owned on this worker; Drop releases
		// partially initialized objects too. No Pulse daemon is spawned by this connection.
		unsafe {
			let mut native = Self {
				mainloop: pulse::pa_mainloop_new(),
				context: null_mut(),
				subscription: null_mut(),
				events: Box::default(),
			};
			if native.mainloop.is_null() {
				return Err(UNAVAILABLE);
			}
			native.context = pulse::pa_context_new(
				pulse::pa_mainloop_get_api(native.mainloop),
				c"Serein screen audio".as_ptr(),
			);
			if native.context.is_null()
				|| pulse::pa_context_connect(
					native.context,
					null(),
					pulse::PA_CONTEXT_NOAUTOSPAWN,
					null(),
				) < 0
			{
				return Err(UNAVAILABLE);
			}
			pulse::pa_context_set_subscribe_callback(
				native.context,
				Some(changed),
				(&mut *native.events as *mut Events).cast(),
			);
			Ok(native)
		}
	}
	/// `timeout_ms` is milliseconds; `pa_mainloop_prepare` takes microseconds, so passing
	/// milliseconds straight through polls a thousand times too often and spins the worker.
	fn poll(&mut self, timeout_ms: i32) -> Result<pulse::pa_context_state_t, &'static str> {
		let timeout_us = timeout_ms.saturating_mul(1000);
		// SAFETY: the mainloop/context remain valid; only this call dispatches callbacks.
		unsafe {
			if pulse::pa_mainloop_prepare(self.mainloop, timeout_us) < 0
				|| pulse::pa_mainloop_poll(self.mainloop) < 0
				|| pulse::pa_mainloop_dispatch(self.mainloop) < 0
			{
				return Err(UNAVAILABLE);
			}
			Ok(pulse::pa_context_get_state(self.context))
		}
	}
	fn subscribe(&mut self) -> Result<(), &'static str> {
		if self.subscription.is_null() {
			// SAFETY: stable userdata is detached/cancelled in Drop before freeing events.
			self.subscription = unsafe {
				pulse::pa_context_subscribe(
					self.context,
					pulse::PA_SUBSCRIPTION_MASK_SINK_INPUT,
					Some(subscribed),
					(&mut *self.events as *mut Events).cast(),
				)
			};
			if self.subscription.is_null() {
				return Err(UNAVAILABLE);
			}
		}
		Ok(())
	}
}
impl Drop for Native {
	fn drop(&mut self) {
		// SAFETY: streams/enumerations have already been dropped by the worker. Cancel
		// and detach callbacks before releasing userdata and free the mainloop last.
		unsafe {
			if !self.subscription.is_null() {
				pulse::pa_operation_cancel(self.subscription);
				pulse::pa_operation_unref(self.subscription);
			}
			if !self.context.is_null() {
				pulse::pa_context_set_subscribe_callback(self.context, None, null_mut());
				pulse::pa_context_disconnect(self.context);
				pulse::pa_context_unref(self.context);
			}
			if !self.mainloop.is_null() {
				pulse::pa_mainloop_free(self.mainloop);
			}
		}
	}
}
extern "C" fn changed(
	_: *mut pulse::pa_context,
	_: pulse::pa_subscription_event_type_t,
	_: u32,
	data: *mut c_void,
) {
	// SAFETY: Native owns this stable userdata and detaches the callback before Drop.
	let events = unsafe { &*data.cast::<Events>() };
	events.revision.set(events.revision.get().wrapping_add(1));
}
extern "C" fn subscribed(_: *mut pulse::pa_context, ok: i32, data: *mut c_void) {
	// SAFETY: Native owns this userdata and cancels the operation before Drop.
	unsafe { &*data.cast::<Events>() }
		.subscribed
		.set(Some(ok != 0));
}

struct Capture {
	stream: *mut pulse::pa_stream,
	pending: Pending,
	input: Input,
	/// When this attachment was made, to bound how long it may take to connect.
	started: Instant,
	/// Set once a later listing showed the same application still holding this index, so the
	/// index cannot have been recycled under the attachment.
	verified: bool,
}
impl Capture {
	fn start(native: &Native, input: Input, epoch: u64) -> Result<Self, &'static str> {
		if input.index == pulse::PA_INVALID_INDEX
			|| input.sink == pulse::PA_INVALID_INDEX
			|| input.monitor.is_none()
		{
			return Err(UNAVAILABLE);
		}
		let spec = pulse::pa_sample_spec {
			format: pulse::PA_SAMPLE_FLOAT32LE,
			channels: 2,
			rate: 48_000,
		};
		// SAFETY: Pulse copies the spec and supplies a stereo default map; Native outlives
		// this stream, and Capture immediately owns the returned handle on every path.
		let stream = unsafe {
			pulse::pa_stream_new(
				native.context,
				c"Serein isolated screen audio".as_ptr(),
				&spec,
				null(),
			)
		};
		if stream.is_null() {
			return Err(UNAVAILABLE);
		}
		let capture = Self {
			stream,
			pending: Pending::new(epoch),
			input,
			started: Instant::now(),
			verified: false,
		};
		let attr = pulse::pa_buffer_attr {
			maxlength: (MAX_AUDIO_SAMPLES * 4) as u32,
			fragsize: (FRAME_SAMPLES * 4) as u32,
			tlength: u32::MAX,
			prebuf: u32::MAX,
			minreq: u32::MAX,
		};
		// Pulse requires the sink's monitor source before it can isolate one sink input.
		// DONT_MOVE forbids policy/device fallback to a microphone or another monitor.
		// SAFETY: valid unconnected stream. Set monitor BEFORE connecting; failure returns
		// without retrying a default source, so no microphone or whole-output fallback.
		unsafe {
			if pulse::pa_stream_set_monitor_stream(stream, capture.input.index) < 0
				|| pulse::pa_stream_connect_record(
					stream,
					capture.input.monitor.as_ref().unwrap().as_ptr(),
					&attr,
					pulse::PA_STREAM_DONT_MOVE | pulse::PA_STREAM_ADJUST_LATENCY,
				) < 0
			{
				return Err(UNAVAILABLE);
			}
		}
		Ok(capture)
	}
	fn state(&self) -> pulse::pa_stream_state_t {
		// SAFETY: self owns this live stream until Drop.
		unsafe { pulse::pa_stream_get_state(self.stream) }
	}
	fn read(&mut self) -> Result<(), &'static str> {
		// SAFETY: stream is Ready; returned attributes and peeked memory remain borrowed
		// from it until the next native operation. Lengths are checked before making slices.
		unsafe {
			let attr = pulse::pa_stream_get_buffer_attr(self.stream);
			if pulse::pa_stream_get_monitor_stream(self.stream) != self.input.index
				|| attr.is_null()
				|| (*attr).maxlength as usize > MAX_AUDIO_SAMPLES * 4
			{
				return Err(UNAVAILABLE);
			}
			for _ in 0..4 {
				let mut data = null();
				let mut size = 0;
				if pulse::pa_stream_peek(self.stream, &mut data, &mut size) < 0 {
					return Err(UNAVAILABLE);
				}
				if size == 0 {
					break;
				}
				if size > MAX_AUDIO_SAMPLES * 4 || !size.is_multiple_of(8) {
					return Err(UNAVAILABLE);
				}
				if data.is_null() {
					self.pending.hole(size)?;
				} else {
					self.pending
						.push(std::slice::from_raw_parts(data.cast::<u8>(), size))?;
				}
				if pulse::pa_stream_drop(self.stream) < 0 {
					return Err(UNAVAILABLE);
				}
			}
			Ok(())
		}
	}
}
impl Drop for Capture {
	fn drop(&mut self) {
		// SAFETY: uniquely owned stream; Native/context outlives it.
		unsafe {
			pulse::pa_stream_disconnect(self.stream);
			pulse::pa_stream_unref(self.stream);
		}
	}
}

struct Pending {
	samples: VecDeque<f32>,
	epoch: u64,
}
impl Pending {
	fn new(epoch: u64) -> Self {
		Self {
			samples: VecDeque::with_capacity(MAX_AUDIO_SAMPLES),
			epoch,
		}
	}
	fn reserve(&mut self, bytes: usize) -> Result<usize, &'static str> {
		if bytes > MAX_AUDIO_SAMPLES * 4 || !bytes.is_multiple_of(8) {
			return Err(UNAVAILABLE);
		}
		let samples = bytes / 4;
		let excess = (self.samples.len() + samples).saturating_sub(MAX_AUDIO_SAMPLES);
		self.samples.drain(..excess);
		Ok(samples)
	}
	fn hole(&mut self, bytes: usize) -> Result<(), &'static str> {
		let samples = self.reserve(bytes)?;
		self.samples.extend(std::iter::repeat_n(0.0, samples));
		Ok(())
	}
	fn push(&mut self, bytes: &[u8]) -> Result<(), &'static str> {
		self.reserve(bytes.len())?;
		self.samples
			.extend(bytes.as_chunks::<4>().0.iter().map(|b| {
				let value = f32::from_le_bytes(*b);
				if value.is_finite() {
					value.clamp(-1.0, 1.0)
				} else {
					0.0
				}
			}));
		Ok(())
	}
	fn mix(&mut self, output: &mut [f32; FRAME_SAMPLES], epoch: u64) {
		if self.epoch != epoch {
			self.samples.clear();
			return;
		}
		for out in output {
			*out += self.samples.pop_front().unwrap_or(0.0);
		}
	}
}

/// How long one whole compositor reply may take.
const WINDOW_QUERY: Duration = Duration::from_millis(100);
/// Niri casts can be retargeted while sharing, so the shared window is looked up again.
const WINDOW_REFRESH: Duration = Duration::from_secs(1);
/// A retarget cannot be seen while niri does not answer, so an old answer expires.
const WINDOW_STALE: Duration = Duration::from_secs(5);
const WINDOW_REPLY_BYTES: usize = 512 * 1024;
const MAX_ANCESTORS: usize = 64;

/// No usable niri answer for a niri-backed share: nothing is admitted.
const UNRESOLVED: u64 = u64::MAX;
/// The cast shows an output: every admissible application is included.
const WHOLE_SCREEN: u64 = 0;

/// Which applications a share includes. A shared window includes only the process that
/// owns it and that process's descendants (browser and Electron audio run in a child).
/// Niri names the window behind each screencast node; other portals do not say which
/// window was picked, so those shares keep every admissible application. Niri is asked on
/// its own thread so a slow compositor never stalls the audio mixer.
struct Scope {
	/// `UNRESOLVED`, `WHOLE_SCREEN`, or the shared window's owning process ID.
	answer: Arc<AtomicU64>,
	/// Millis since `started` at the last successful niri answer; `u64::MAX` before the
	/// first. Only the lookup thread writes it, so the mixer can expire an answer whose
	/// lookup thread is stalled mid-query instead of trusting its age.
	answered: Arc<AtomicU64>,
	/// Set when niri answers its version but predates cast queries. Admitting nothing
	/// would silently lose the share's audio, so the worker reports it unavailable.
	unsupported: Arc<AtomicBool>,
	lookup: Option<Arc<AtomicBool>>,
	started: Arc<Instant>,
}
impl Scope {
	fn new(node: Option<u32>) -> Result<Self, &'static str> {
		let niri = std::env::var_os("NIRI_SOCKET").is_some_and(|v| !v.is_empty());
		let Some(node) = node.filter(|_| niri) else {
			return Ok(Self::fixed(WHOLE_SCREEN));
		};
		let answer = Arc::new(AtomicU64::new(UNRESOLVED));
		let answered = Arc::new(AtomicU64::new(u64::MAX));
		let unsupported = Arc::new(AtomicBool::new(false));
		let stop = Arc::new(AtomicBool::new(false));
		let started = Arc::new(Instant::now());
		let (thread_answer, thread_answered, thread_unsupported, thread_stop, thread_started) = (
			answer.clone(),
			answered.clone(),
			unsupported.clone(),
			stop.clone(),
			started.clone(),
		);
		std::thread::Builder::new()
			.name("screen-audio-window".into())
			.spawn(move || {
				let mut known = None;
				let mut last = Instant::now();
				let mut supported = false;
				while !thread_stop.load(Ordering::Acquire) {
					if !supported {
						match niri_request("\"Version\"")
							.and_then(|version| version.as_str().and_then(niri_casts_supported))
						{
							Some(true) => supported = true,
							Some(false) => {
								thread_unsupported.store(true, Ordering::Release);
								return;
							}
							None => {}
						}
					}
					// A failed query keeps the last answer only briefly, and until the first
					// answer nothing is admitted, so a busy compositor never widens a share.
					match niri_request("\"Casts\"").and_then(|casts| cast_target(&casts, node)) {
						Some(target) => {
							let windows = || niri_request("\"Windows\"");
							let value = scope_answer(target, &mut known, windows);
							// Timestamp first: a reader that sees the new answer also sees when
							// it was answered, and can expire it without this thread.
							thread_answered.store(
								u64::try_from(thread_started.elapsed().as_millis())
									.unwrap_or(u64::MAX),
								Ordering::Release,
							);
							thread_answer.store(value, Ordering::Release);
							last = Instant::now();
						}
						None if last.elapsed() > WINDOW_STALE => {
							thread_answer.store(UNRESOLVED, Ordering::Release);
						}
						None => {}
					}
					let next = Instant::now() + WINDOW_REFRESH;
					while !thread_stop.load(Ordering::Acquire) && Instant::now() < next {
						std::thread::sleep(Duration::from_millis(50));
					}
				}
			})
			.map_err(|_| UNAVAILABLE)?;
		Ok(Self {
			answer,
			answered,
			unsupported,
			lookup: Some(stop),
			started,
		})
	}
	fn fixed(answer: u64) -> Self {
		Self {
			answer: Arc::new(AtomicU64::new(answer)),
			answered: Arc::new(AtomicU64::new(u64::MAX)),
			unsupported: Arc::new(AtomicBool::new(false)),
			lookup: None,
			started: Arc::new(Instant::now()),
		}
	}
	/// The answer to judge a whole roster by, loaded once. A niri-backed answer whose
	/// last success is older than the lookup thread's own expiry is unresolved here
	/// too, even when that thread is stalled and cannot expire it itself.
	fn snapshot(&self) -> u64 {
		self.snapshot_at(self.started.elapsed().as_millis())
	}
	fn snapshot_at(&self, elapsed_millis: u128) -> u64 {
		let answer = self.answer.load(Ordering::Acquire);
		if self.lookup.is_none() {
			return answer;
		}
		let answered_at = self.answered.load(Ordering::Acquire);
		let stale = answered_at != u64::MAX
			&& elapsed_millis
				.checked_sub(u128::from(answered_at))
				.is_some_and(|age| age > WINDOW_STALE.as_millis());
		if answered_at == u64::MAX || stale {
			UNRESOLVED
		} else {
			answer
		}
	}
	fn is_unsupported(&self) -> bool {
		self.unsupported.load(Ordering::Acquire)
	}
	fn includes(answer: u64, pid: u32) -> bool {
		match answer {
			UNRESOLVED => false,
			WHOLE_SCREEN => true,
			window => u32::try_from(window).is_ok_and(|window| descends(pid, window, parent)),
		}
	}
}
impl Drop for Scope {
	fn drop(&mut self) {
		// Not joined: a compositor that stops answering, even mid-connect, must not hold up
		// ending the share. The thread owns only its Arcs and exits after its current query.
		if let Some(stop) = self.lookup.take() {
			stop.store(true, Ordering::Release);
		}
	}
}

/// Excluded and out-of-scope applications are removed before the bound, so unrelated
/// streams can never crowd the shared window out of the `MAX_INPUTS` attachments.
fn admit(inputs: Vec<Input>, excluded: &[Input], scope: &Scope) -> Vec<Input> {
	// One snapshot for the whole roster: the lookup thread may publish a new window
	// mid-roster, and streams from two windows must never be admitted together.
	let answer = scope.snapshot();
	inputs
		.into_iter()
		.filter(|input| !excluded.contains(input) && Scope::includes(answer, input.pid))
		.take(MAX_INPUTS)
		.collect()
}

/// Whether a niri version string includes cast queries. Casts with pw_node_id
/// landed in niri 26.04; older compositors answer Version but know no Casts.
/// None when the string carries no version to judge.
fn niri_casts_supported(version: &str) -> Option<bool> {
	let start = version.find(|c: char| c.is_ascii_digit())?;
	let leading = |part: &str| -> Option<u32> {
		let end = part
			.find(|c: char| !c.is_ascii_digit())
			.unwrap_or(part.len());
		part[..end].parse().ok()
	};
	let mut parts = version[start..].split(".");
	let major = leading(parts.next()?)?;
	let minor = leading(parts.next()?)?;
	Some(major > 26 || (major == 26 && minor >= 4))
}

/// Connects to the niri socket within the query deadline. A blocking AF_UNIX
/// connect can wait on the compositor listener queue with no timeout, which
/// would strand the lookup thread past the answer expiry; the mixer enforces
/// expiry regardless, and this bound lets the thread recover and retry.
fn connect_bounded(
	path: &std::ffi::OsStr,
	deadline: Instant,
) -> Option<std::os::unix::net::UnixStream> {
	use std::os::unix::ffi::OsStrExt;
	use std::os::unix::io::FromRawFd;
	// SAFETY: the fd is this function alone from socket() until from_raw_fd takes
	// ownership on success or close() on failure. The address buffer is zeroed
	// first and holds a NUL-terminated pathname within its capacity.
	unsafe {
		let mut address: libc::sockaddr_un = std::mem::zeroed();
		let bytes = path.as_bytes();
		if bytes.is_empty() || bytes.len() >= address.sun_path.len() {
			return None;
		}
		address.sun_family = libc::AF_UNIX as libc::sa_family_t;
		for (slot, byte) in address.sun_path.iter_mut().zip(bytes.iter()) {
			*slot = *byte as libc::c_char;
		}
		let fd = libc::socket(
			libc::AF_UNIX,
			libc::SOCK_STREAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
			0,
		);
		if fd < 0 {
			return None;
		}
		let length = std::mem::size_of::<libc::sockaddr_un>() as libc::socklen_t;
		let result = libc::connect(
			fd,
			std::ptr::addr_of!(address).cast::<libc::sockaddr>(),
			length,
		);
		let connected = if result == 0 {
			true
		} else if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINPROGRESS) {
			let mut poller = libc::pollfd {
				fd,
				events: libc::POLLOUT,
				revents: 0,
			};
			loop {
				let Some(left) = deadline
					.checked_duration_since(Instant::now())
					.filter(|left| !left.is_zero())
				else {
					break false;
				};
				let waited = libc::poll(
					std::ptr::addr_of_mut!(poller),
					1,
					left.as_millis().min(1_000) as libc::c_int,
				);
				if waited > 0 {
					let mut error: libc::c_int = 0;
					let mut error_len = std::mem::size_of_val(&error) as libc::socklen_t;
					break libc::getsockopt(
						fd,
						libc::SOL_SOCKET,
						libc::SO_ERROR,
						std::ptr::addr_of_mut!(error).cast(),
						&mut error_len,
					) == 0
						&& error == 0;
				} else if waited == 0 {
					continue;
				} else if std::io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
					break false;
				}
			}
		} else {
			false
		};
		if !connected {
			libc::close(fd);
			return None;
		}
		let stream = std::os::unix::net::UnixStream::from_raw_fd(fd);
		// The bounded reads below set their own timeouts and expect a blocking socket.
		stream.set_nonblocking(false).ok()?;
		Some(stream)
	}
}

fn niri_request(request: &str) -> Option<serde_json::Value> {
	use std::io::{Read, Write};
	let path = std::env::var_os("NIRI_SOCKET")?;
	let deadline = Instant::now() + WINDOW_QUERY;
	let mut socket = connect_bounded(&path, deadline)?;
	let left = deadline
		.checked_duration_since(Instant::now())
		.filter(|left| !left.is_zero())?;
	socket.set_write_timeout(Some(left)).ok()?;
	socket.write_all(request.as_bytes()).ok()?;
	socket.write_all(b"\n").ok()?;
	socket.shutdown(std::net::Shutdown::Write).ok()?;
	// The deadline covers the whole reply, so a trickling answer cannot extend it read by read.
	let mut reply = Vec::new();
	let mut chunk = [0; 8192];
	loop {
		let left = deadline
			.checked_duration_since(Instant::now())
			.filter(|left| !left.is_zero())?;
		socket.set_read_timeout(Some(left)).ok()?;
		let read = socket.read(&mut chunk).ok()?;
		reply.extend_from_slice(&chunk[..read]);
		if reply.len() > WINDOW_REPLY_BYTES {
			return None;
		}
		if read == 0 || chunk[..read].contains(&b'\n') {
			break;
		}
	}
	let line = reply.split(|byte| *byte == b'\n').next()?;
	let mut reply: serde_json::Value = serde_json::from_slice(line).ok()?;
	Some(
		reply
			.get_mut("Ok")?
			.get_mut(request.trim_matches('"'))?
			.take(),
	)
}

/// What one niri cast shows.
#[derive(Debug, PartialEq)]
enum Target {
	/// Not yet set, or cleared.
	Nothing,
	Output,
	Window(u64),
}

/// `None` when niri does not list the cast.
fn cast_target(casts: &serde_json::Value, node: u32) -> Option<Target> {
	let cast = casts
		.as_array()?
		.iter()
		.find(|cast| cast.get("pw_node_id").and_then(|v| v.as_u64()) == Some(node.into()))?;
	let target = cast.get("target")?;
	if let Some(window) = target.get("Window") {
		return Some(
			window
				.get("id")
				.unwrap_or(window)
				.as_u64()
				.map_or(Target::Nothing, Target::Window),
		);
	}
	// Only an explicit output shares every application; `Nothing` and unknown targets share none.
	Some(if target.get("Output").is_some() {
		Target::Output
	} else {
		Target::Nothing
	})
}

/// The `Scope` answer for a cast. `known` remembers the last window's owning process, which
/// cannot change while niri keeps that window ID. A window whose process cannot be found is
/// unresolved, so retargeting never keeps the previous output's or application's audio.
fn scope_answer(
	target: Target,
	known: &mut Option<(u64, u32)>,
	windows: impl FnOnce() -> Option<serde_json::Value>,
) -> u64 {
	match target {
		Target::Nothing => UNRESOLVED,
		Target::Output => WHOLE_SCREEN,
		Target::Window(id) => {
			if known.is_none_or(|(window, _)| window != id) {
				*known = windows()
					.and_then(|windows| window_pid(&windows, id))
					.map(|pid| (id, pid));
			}
			known.map_or(UNRESOLVED, |(_, pid)| u64::from(pid))
		}
	}
}

fn window_pid(windows: &serde_json::Value, id: u64) -> Option<u32> {
	windows
		.as_array()?
		.iter()
		.find(|window| window.get("id").and_then(|v| v.as_u64()) == Some(id))?
		.get("pid")?
		.as_u64()
		.and_then(|pid| u32::try_from(pid).ok())
		.filter(|pid| *pid > 1)
}

fn process_field<T: std::str::FromStr>(pid: u32, field: usize) -> Option<T> {
	let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
	// The command name may contain spaces and parentheses; fields resume after the last ')'.
	stat.get(stat.rfind(')')? + 1..)?
		.split_whitespace()
		.nth(field - 3)?
		.parse()
		.ok()
}

fn parent(pid: u32) -> Option<u32> {
	process_field(pid, 4)
}

fn audio_app(input: &Input) -> Option<AudioApp> {
	// /proc stat field 22 is the start tick. Also bind the server-assigned
	// Pulse client so a different client cannot reuse reported PID/name metadata.
	audio_app_with_start(input, process_field(input.pid, 22))
}

fn audio_app_with_start(input: &Input, start: Option<u64>) -> Option<AudioApp> {
	// Flatpak may hide the host process. In that case grant only this Pulse
	// stream. Keep the two identity spaces disjoint even for equal numbers.
	let identity = match start {
		Some(0) => return None,
		Some(ticks) => u128::from(ticks),
		None => (1_u128 << 64) | u128::from(input.serial?),
	};
	let instance = (identity << 32) | u128::from(input.client);
	AudioApp::new(input.pid, instance, input.binary.clone())
}

fn descends(mut pid: u32, ancestor: u32, parent: impl Fn(u32) -> Option<u32>) -> bool {
	for _ in 0..MAX_ANCESTORS {
		if pid == ancestor {
			return true;
		}
		match parent(pid) {
			Some(next) if next > 1 && next != pid => pid = next,
			_ => return false,
		}
	}
	false
}

fn prioritize_apps(filter: AudioFilter, apps: impl Iterator<Item = AudioApp>) -> Vec<AudioApp> {
	let mut apps: Vec<_> = apps.collect();
	if matches!(filter, AudioFilter::Apps(_)) {
		apps.sort_by_key(|app| !filter.allows(app.id));
	}
	apps
}

pub(super) fn audio_apps(filter: AudioFilter) -> Result<Vec<AudioApp>, &'static str> {
	let own = OwnApplication::current()?;
	let mut native = Native::new()?;
	let started = Instant::now();
	let mut listing: Option<Enumeration> = None;
	// Enumeration owns its own deadline, including the optional client fallback.
	loop {
		match native.poll(10)? {
			pulse::PA_CONTEXT_READY if listing.is_some() || started.elapsed() < TIMEOUT => {}
			_ if started.elapsed() >= TIMEOUT => break,
			pulse::PA_CONTEXT_FAILED | pulse::PA_CONTEXT_TERMINATED => break,
			_ => continue,
		}
		if let Some(request) = &mut listing {
			if let Some(inputs) = request.take()? {
				return Ok(prioritize_apps(filter, inputs.iter().filter_map(audio_app)));
			}
		} else {
			listing = Some(Enumeration::start(&native, &own)?);
		}
	}
	Err(UNAVAILABLE)
}

fn run(
	send: tokio::sync::mpsc::Sender<AudioChunk>,
	stop: &AtomicBool,
	ready: &AtomicBool,
	epoch: &AtomicU64,
	scope: Scope,
	filter: AudioFilter,
) -> Result<(), &'static str> {
	let own = OwnApplication::current()?;
	let mut metrics = crate::diagnostics::Metrics::new(crate::diagnostics::Scope::ScreenAudio);
	let mut native = Native::new()?;
	let mut listing: Option<Enumeration> = None;
	let mut captures: Vec<Capture> = Vec::new();
	// Applications whose monitor was refused. Their audio is dropped, not the share.
	let mut excluded: Vec<Input> = Vec::new();
	let mut active_epoch = epoch.load(Ordering::Acquire);
	let mut active_scope = scope.snapshot();
	let mut active_revision = native.events.revision.get();
	let started = Instant::now();
	let mut next_listing = started;
	let mut last_tick = started;
	while !stop.load(Ordering::Acquire) && !send.is_closed() {
		// Advance a fixed cadence instead of accumulating scheduler delay. A late tick
		// catches up one frame per dispatch; >=100 ms stalls discard queued samples.
		let timeout_ms = if captures.iter().any(|capture| capture.verified) {
			TICK.saturating_sub(last_tick.elapsed())
				.as_micros()
				.div_ceil(1000) as i32
		} else {
			10
		};
		match native.poll(timeout_ms)? {
			pulse::PA_CONTEXT_READY => {}
			pulse::PA_CONTEXT_FAILED | pulse::PA_CONTEXT_TERMINATED => return Err(UNAVAILABLE),
			_ if started.elapsed() > TIMEOUT => return Err(UNAVAILABLE),
			_ => continue,
		}
		native.subscribe()?;
		match native.events.subscribed.get() {
			Some(true) => {}
			Some(false) => return Err(UNAVAILABLE),
			None if started.elapsed() > TIMEOUT => return Err(UNAVAILABLE),
			None => continue,
		}
		// An encryption transition, or a share that is no longer secure, must drop every
		// captured sample: queued audio belongs to the generation that produced it.
		let current_epoch = epoch.load(Ordering::Acquire);
		if !ready.load(Ordering::Acquire) || current_epoch != active_epoch {
			if !captures.is_empty() {
				metrics.poll(true, 0, false, 0);
			}
			captures.clear();
			listing = None;
			active_epoch = current_epoch;
			next_listing = Instant::now();
		}
		if scope.is_unsupported() {
			return Err(UNAVAILABLE);
		}
		// A narrower cast scope applies before the next chunk is mixed, not only once a
		// listing completes: retire every capture (and its pending samples) so only
		// streams admitted under the new answer can be sent from here on.
		let current_scope = scope.snapshot();
		if current_scope != active_scope {
			if !captures.is_empty() {
				metrics.poll(true, 0, false, 0);
			}
			captures.clear();
			active_scope = current_scope;
			next_listing = Instant::now();
		}
		// A reported roster change only brings the next listing forward. It never tears down
		// a running attachment, because these reports arrive continuously on some servers and
		// rebuilding for each one would never finish confirming anything.
		let current_revision = native.events.revision.get();
		if current_revision != active_revision {
			active_revision = current_revision;
			next_listing = Instant::now();
		}
		// Coalesce events while one bounded request completes. Do not accumulate callbacks.
		if let Some(request) = listing.as_mut()
			&& let Some(inputs) = request.take()?
		{
			listing = None;
			if ready.load(Ordering::Acquire) {
				let mut inputs = inputs;
				if matches!(filter, AudioFilter::Apps(_)) {
					inputs.retain(|item| audio_app(item).is_some_and(|app| filter.allows(app.id)));
				}
				let inputs = admit(inputs, &excluded, &scope);
				metrics.add(crate::diagnostics::Stage::CaptureRestart, Duration::ZERO);
				metrics.capture(crate::diagnostics::Capture::Inputs, inputs.len() as u64);
				// Applications that stopped, and indices that now belong to someone else.
				captures.retain(|capture| inputs.contains(&capture.input));
				// Listed again under the same identity, so the index cannot have been
				// recycled under the attachment: the same guarantee the paired listing gave.
				for capture in &mut captures {
					if !capture.verified && capture.state() == pulse::PA_STREAM_READY {
						capture.verified = true;
						metrics.capture(crate::diagnostics::Capture::Ready, 1);
					}
				}
				for input in inputs {
					if captures.len() >= MAX_INPUTS
						|| captures.iter().any(|capture| capture.input == input)
					{
						continue;
					}
					// One application refusing to be captured must not cost the others.
					match Capture::start(&native, input.clone(), active_epoch) {
						Ok(capture) => {
							metrics.capture(crate::diagnostics::Capture::Started, 1);
							captures.push(capture);
						}
						Err(_) => {
							metrics.capture(crate::diagnostics::Capture::Excluded, 1);
							exclude(&mut excluded, input);
						}
					}
				}
			}
		}
		if !ready.load(Ordering::Acquire) {
			continue;
		}
		// An attachment that failed, or that never connected, names an index its application
		// has already replaced. Retry from the next listing rather than excluding the
		// application, whose new stream is listed under a new index.
		let before = captures.len();
		captures.retain(|capture| {
			let state = capture.state();
			!matches!(state, pulse::PA_STREAM_FAILED | pulse::PA_STREAM_TERMINATED)
				&& (state == pulse::PA_STREAM_READY || capture.started.elapsed() <= CONNECT)
		});
		if captures.len() != before {
			metrics.capture(
				crate::diagnostics::Capture::Dropped,
				(before - captures.len()) as u64,
			);
			next_listing = Instant::now();
		}
		if listing.is_none() && Instant::now() >= next_listing {
			listing = Some(Enumeration::start(&native, &own)?);
			next_listing = Instant::now() + LISTING;
		}
		if !captures.iter().any(|capture| capture.verified) || last_tick.elapsed() < TICK {
			continue;
		}
		let stalled = last_tick.elapsed() >= Duration::from_millis(100);
		metrics.poll(false, 0, stalled, 0);
		last_tick = if stalled {
			Instant::now()
		} else {
			last_tick + TICK
		};
		let mut mixed = [0.0; FRAME_SAMPLES];
		captures.retain_mut(|capture| {
			if !capture.verified || capture.state() != pulse::PA_STREAM_READY {
				return true;
			}
			let start = metrics.start();
			// Validation failures need not change Pulse's READY state. Retire the attachment
			// explicitly so the next listing can reconnect it without retaining stale PCM.
			if capture.read().is_err() {
				metrics.capture(crate::diagnostics::Capture::Dropped, 1);
				next_listing = Instant::now();
				return false;
			}
			metrics.finish(crate::diagnostics::Stage::CaptureRead, start);
			if stalled {
				capture.pending.samples.clear();
			}
			capture.pending.mix(&mut mixed, active_epoch);
			true
		});
		if ready.load(Ordering::Acquire)
			&& epoch.load(Ordering::Acquire) == active_epoch
			&& !stop.load(Ordering::Acquire)
			&& let Ok(permit) = send.try_reserve()
		{
			permit.send(AudioChunk {
				samples: mixed.into_iter().map(|v| v.clamp(-1.0, 1.0)).collect(),
				epoch: active_epoch,
			});
			metrics.add(crate::diagnostics::Stage::CaptureQueue, Duration::ZERO);
			metrics.capture(crate::diagnostics::Capture::Chunks, 1);
		}
	}
	Ok(())
}

/// Drops one application's audio after its monitor was refused, keeping the rest of the
/// share. The list is bounded, so a machine that keeps refusing simply ends up sharing no
/// audio rather than no screen.
fn exclude(excluded: &mut Vec<Input>, input: Input) {
	if excluded.len() < MAX_INPUTS && !excluded.contains(&input) {
		excluded.push(input);
	}
}

/// Device-free check shared with the Linux video debug example.
#[allow(dead_code)] // Called by the standalone offline example and the unit test.
pub(super) fn check_isolation() {
	let own = OwnApplication {
		pid: 42,
		binary: "serein".into(),
	};
	assert!(!own.allows(Some("42"), Some("renamed-client"), None, None));
	assert!(!own.allows(Some("999"), Some("serein"), None, None));
	assert!(!own.allows(Some("999"), Some("other"), Some("Serein call"), None));
	// PipeWire's PulseAudio server reports itself as the process of a proxied CPAL client, so
	// only the client name still carries our own process ID (issue #1041).
	assert!(!own.allows(
		Some("1995"),
		Some("pipewire"),
		Some("cpal-pulseaudio-42"),
		None
	));
	// Another process's CPAL client is a different application and stays shareable.
	assert!(own.allows(
		Some("1995"),
		Some("pipewire"),
		Some("cpal-pulseaudio-999"),
		None
	));
	assert!(!own.allows(
		Some("999"),
		Some("other"),
		None,
		Some("cz.viceverse.serein")
	));
	assert!(!own.allows(None, Some("game"), None, None));
	assert!(!own.allows(Some("123"), None, None, None));
	assert!(own.allows(Some("123"), Some("game"), None, None));
	// Synthetic Pulse metadata only: allocating a proplist never opens a server/device.
	// SAFETY: pa_sink_input_info/pa_client_info consist of C integers/enums/pointers for
	// which zero is valid; proplists are owned here and freed after all borrowed accesses.
	unsafe {
		let set = |props: *mut pulse::pa_proplist, key: &CStr, value: &CStr| {
			assert_eq!(
				pulse::pa_proplist_sets(props, key.as_ptr(), value.as_ptr()),
				0
			);
		};
		let props = pulse::pa_proplist_new();
		assert!(!props.is_null());
		set(props, c"application.process.id", c"123");
		set(props, c"application.process.binary", c"game");
		let mut info: pulse::pa_sink_input_info = std::mem::zeroed();
		info.index = 7;
		info.client = 4;
		info.sink = 2;
		info.proplist = props;
		let mut list = Listing::new(own.clone());
		let data = (&mut list as *mut Listing).cast();
		listed_input(null_mut(), &info, 0, data);
		let mut sink: pulse::pa_sink_info = std::mem::zeroed();
		sink.index = 2;
		sink.monitor_source_name = c"game-output.monitor".as_ptr();
		listed_sink(null_mut(), &sink, 0, data);
		let inputs = list.inputs();
		assert_eq!(inputs.len(), 1);
		assert_eq!(inputs[0].monitor.as_deref(), Some(c"game-output.monitor"));
		let selected = inputs[0].clone();
		// A new Serein playback stream reusing a former game index is never admitted.
		set(props, c"application.process.binary", c"serein");
		listed_input(null_mut(), &info, 0, data);
		assert!(list.inputs().is_empty());
		set(props, c"application.process.binary", c"game");
		info.client = 5;
		listed_input(null_mut(), &info, 0, data);
		assert_ne!(
			list.inputs()[0],
			selected,
			"post-attachment identity must detect index reuse"
		);
		// Effect processors and loopbacks replay the whole mix, including this call.
		set(props, c"application.process.binary", c"easyeffects");
		listed_input(null_mut(), &info, 0, data);
		assert!(list.inputs().is_empty());
		set(props, c"application.process.binary", c"game");
		set(props, c"node.link-group", c"loopback-1");
		listed_input(null_mut(), &info, 0, data);
		assert!(list.inputs().is_empty());
		pulse::pa_proplist_unset(props, c"node.link-group".as_ptr());
		// PipeWire-Pulse reports its own binary for proxied CPAL clients. Another
		// application's stream is shareable; our own and the server's own are not.
		assert!(proxied_cpal(Some("cpal-pulseaudio-999")));
		assert!(!proxied_cpal(Some("cpal-pulseaudio-")));
		assert!(!proxied_cpal(Some("PipeWire")));
		assert!(!proxied_cpal(None));
		set(props, c"application.process.binary", c"pipewire");
		set(props, c"application.name", c"cpal-pulseaudio-999");
		listed_input(null_mut(), &info, 0, data);
		let proxied = list.inputs();
		assert_eq!(
			proxied.len(),
			1,
			"another application's CPAL stream is not a mixer"
		);
		assert_eq!(
			proxied[0].pid, 999,
			"window matching uses the CPAL client's own pid, not the Pulse server's"
		);
		assert_eq!(
			admit(proxied.clone(), &[], &Scope::fixed(999)).len(),
			1,
			"the shared window's CPAL stream is admitted"
		);
		assert!(
			admit(proxied, &[], &Scope::fixed(999_999)).is_empty(),
			"another window's CPAL stream is not"
		);
		set(props, c"application.name", c"cpal-pulseaudio-42");
		listed_input(null_mut(), &info, 0, data);
		assert!(
			list.inputs().is_empty(),
			"our own CPAL stream stays excluded"
		);
		set(props, c"application.name", c"PipeWire");
		listed_input(null_mut(), &info, 0, data);
		assert!(
			list.inputs().is_empty(),
			"the Pulse server's own stream is a mixer"
		);
		pulse::pa_proplist_unset(props, c"application.name".as_ptr());
		set(props, c"application.process.binary", c"game");
		// A stream on a sink missing from this listing waits for the next one.
		info.sink = 99;
		listed_input(null_mut(), &info, 0, data);
		assert!(list.inputs().is_empty());
		info.sink = 2;
		info.index = pulse::PA_INVALID_INDEX;
		listed_input(null_mut(), &info, 0, data);
		assert!(
			list.inputs().is_empty(),
			"invalid monitor index would reset isolation"
		);
		info.index = 7;
		info.sink = pulse::PA_INVALID_INDEX;
		listed_input(null_mut(), &info, 0, data);
		assert!(list.inputs().is_empty());
		info.sink = 2;
		for _ in 0..MAX_INPUTS + 4 {
			listed_input(null_mut(), &info, 0, data);
		}
		let roster = list.inputs();
		assert_eq!(roster.len(), MAX_INPUTS + 4);
		assert!(!list.failed);
		let whole = Scope::fixed(WHOLE_SCREEN);
		assert_eq!(
			admit(roster.clone(), &[], &whole).len(),
			MAX_INPUTS,
			"excess applications are bounded"
		);
		// The shared window's stream is admitted even behind a full roster of others.
		let mut crowded = roster;
		crowded.push(Input {
			pid: std::process::id(),
			..crowded[0].clone()
		});
		let window = Scope::fixed(u64::from(std::process::id()));
		let admitted = admit(crowded.clone(), &[], &window);
		assert_eq!(admitted.len(), 1);
		assert_eq!(admitted[0].pid, std::process::id());
		assert!(
			admit(crowded, &[], &Scope::fixed(UNRESOLVED)).is_empty(),
			"nothing is shared before niri names the window"
		);
		// Native PipeWire applications name their process only on the client.
		let bare = pulse::pa_proplist_new();
		set(bare, c"application.name", c"Spotify");
		info.proplist = bare;
		info.client = 592;
		listed_input(null_mut(), &info, 0, data);
		assert!(list.inputs().is_empty(), "no identity, no capture");
		let client_props = pulse::pa_proplist_new();
		set(client_props, c"application.process.id", c"21701");
		set(client_props, c"application.process.binary", c"spotify");
		let mut client: pulse::pa_client_info = std::mem::zeroed();
		client.index = 592;
		client.proplist = client_props;
		listed_client(null_mut(), &client, 0, data);
		listed_input(null_mut(), &info, 0, data);
		let inputs = list.inputs();
		assert_eq!(
			(inputs[0].pid, inputs[0].binary.as_str()),
			(21701, "spotify")
		);
		set(client_props, c"application.process.binary", c"serein");
		list.clients.clear();
		listed_client(null_mut(), &client, 0, data);
		listed_input(null_mut(), &info, 0, data);
		assert!(list.inputs().is_empty(), "client identity is still checked");
		// Client metadata is only a fallback: a failed, overflowing client list
		// cannot discard a stream that already named its application and monitor.
		set(props, c"application.process.binary", c"game");
		info.proplist = props;
		info.client = 4;
		let mut bounded = Listing::new(own.clone());
		let bounded_data = (&mut bounded as *mut Listing).cast();
		listed_input(null_mut(), &info, 0, bounded_data);
		listed_sink(null_mut(), &sink, 0, bounded_data);
		listed_input(null_mut(), &info, 1, bounded_data);
		listed_sink(null_mut(), &sink, 1, bounded_data);
		let mut extra: pulse::pa_client_info = std::mem::zeroed();
		extra.index = 999;
		for _ in 0..=MAX_LISTED {
			listed_client(null_mut(), &extra, 0, bounded_data);
		}
		listed_client(null_mut(), &extra, -1, bounded_data);
		assert!(bounded.clients_failed && !bounded.failed);
		let mut enumeration = Enumeration {
			operations: [null_mut(); 3],
			listing: Box::new(bounded),
			started: Instant::now(),
		};
		enumeration.listing.clients_done = false;
		assert!(enumeration.take().unwrap().is_none());
		enumeration.started -= TIMEOUT + Duration::from_millis(1);
		let inputs = enumeration.take().unwrap().unwrap();
		assert_eq!(inputs.len(), 1);
		assert_eq!(inputs[0].binary, "game");
		pulse::pa_proplist_free(client_props);
		pulse::pa_proplist_free(bare);
		pulse::pa_proplist_free(props);
	}
	// Window shares follow the owning process tree only.
	let casts = serde_json::json!([
		{"pw_node_id": 180, "target": {"Output": {"name": "DP-2"}}},
		{"pw_node_id": 255, "target": {"Window": {"id": 19}}},
		{"pw_node_id": 300, "target": {"Nothing": {}}},
	]);
	assert_eq!(cast_target(&casts, 180), Some(Target::Output));
	assert_eq!(cast_target(&casts, 255), Some(Target::Window(19)));
	assert_eq!(cast_target(&casts, 300), Some(Target::Nothing));
	assert_eq!(cast_target(&casts, 1), None);
	assert_eq!(niri_casts_supported("26.04.0"), Some(true));
	assert_eq!(niri_casts_supported("niri-ipc-26.4.0"), Some(true));
	assert_eq!(niri_casts_supported("25.11.0"), Some(false));
	assert_eq!(niri_casts_supported("26.03.9"), Some(false));
	assert_eq!(niri_casts_supported("27.0"), Some(true));
	assert_eq!(niri_casts_supported("niri"), None);
	assert_eq!(niri_casts_supported("26"), None);
	let windows = serde_json::json!([{"id": 4, "pid": 1685}, {"id": 19, "pid": 21701}]);
	assert_eq!(window_pid(&windows, 19), Some(21701));
	assert_eq!(window_pid(&windows, 5), None);
	let mut known = None;
	let listed = || Some(windows.clone());
	assert_eq!(
		scope_answer(Target::Nothing, &mut known, listed),
		UNRESOLVED,
		"a cleared cast shares no application"
	);
	assert_eq!(
		scope_answer(Target::Output, &mut known, listed),
		WHOLE_SCREEN
	);
	assert_eq!(
		scope_answer(Target::Window(19), &mut known, || None),
		UNRESOLVED,
		"retargeting to an unresolved window drops the output's audio"
	);
	assert_eq!(scope_answer(Target::Window(19), &mut known, listed), 21701);
	assert_eq!(
		scope_answer(Target::Window(19), &mut known, || None),
		21701,
		"the same window keeps its owner without asking again"
	);
	assert_eq!(
		scope_answer(Target::Window(4), &mut known, || None),
		UNRESOLVED,
		"retargeting to another window drops the previous application"
	);
	let tree = |pid| match pid {
		1804 => Some(1685),
		1685 => Some(900),
		900 => Some(1),
		_ => None,
	};
	assert!(descends(1685, 1685, tree));
	assert!(
		descends(1804, 1685, tree),
		"browser audio runs in a child process"
	);
	assert!(
		!descends(900, 1685, tree),
		"a launcher is not part of its game"
	);
	assert!(!descends(21701, 1685, tree));
	let unrestricted = Scope::new(None).unwrap();
	assert_eq!(unrestricted.snapshot(), WHOLE_SCREEN);
	assert!(Scope::includes(unrestricted.snapshot(), 21701));
	assert!(!unrestricted.is_unsupported());
	assert!(Scope::includes(
		Scope::fixed(WHOLE_SCREEN).snapshot(),
		21701
	));
	assert!(!Scope::includes(Scope::fixed(UNRESOLVED).snapshot(), 21701));
	// A lookup thread stalled mid-query cannot keep an old answer admissible past
	// its expiry: the mixer judges the answer age from the last success itself.
	let expiring = Scope {
		answer: Arc::new(AtomicU64::new(WHOLE_SCREEN)),
		answered: Arc::new(AtomicU64::new(1_000)),
		unsupported: Arc::new(AtomicBool::new(false)),
		lookup: Some(Arc::new(AtomicBool::new(false))),
		started: Arc::new(Instant::now()),
	};
	assert_eq!(expiring.snapshot_at(1_000), WHOLE_SCREEN);
	assert_eq!(
		expiring.snapshot_at(1_000 + WINDOW_STALE.as_millis() + 1),
		UNRESOLVED,
		"an answer older than the stale bound is never admitted"
	);
	expiring.answered.store(u64::MAX, Ordering::Release);
	assert_eq!(
		expiring.snapshot_at(1_000),
		UNRESOLVED,
		"no answer yet admits nothing"
	);
	let mut first = Pending::new(0);
	let mut second = Pending::new(0);
	let bytes = [0.25f32.to_le_bytes(), 0.5f32.to_le_bytes()]
		.concat()
		.repeat(FRAME_SAMPLES / 2);
	first.push(&bytes).unwrap();
	second.push(&bytes).unwrap();
	let mut mixed = [0.0; FRAME_SAMPLES];
	first.mix(&mut mixed, 0);
	second.mix(&mut mixed, 0);
	assert_eq!(&mixed[..4], &[0.5, 1.0, 0.5, 1.0]);
	for _ in 0..20 {
		first.push(&bytes).unwrap();
	}
	assert_eq!(first.samples.len(), MAX_AUDIO_SAMPLES);
	let mut after_rekey = [0.0; FRAME_SAMPLES];
	first.mix(&mut after_rekey, 1);
	assert!(first.samples.is_empty());
	assert!(after_rekey.iter().all(|v| *v == 0.0));
	assert!(first.hole(MAX_AUDIO_SAMPLES * 4 + 8).is_err());
	assert!(first.push(&[0; 7]).is_err());
	first.samples.clear();
	first
		.push(&[f32::NAN.to_le_bytes(), 4.0f32.to_le_bytes()].concat())
		.unwrap();
	assert_eq!(
		first.samples.iter().copied().collect::<Vec<_>>(),
		[0.0, 1.0]
	);
}

#[cfg(test)]
mod tests {
	#[test]
	fn recreated_selected_input_precedes_the_picker_limit() {
		use super::{AudioApp, AudioFilter, prioritize_apps};
		use client_core::screen::MAX_AUDIO_APPS;
		let selected = MAX_AUDIO_APPS as u64 + 1;
		let mut ids = [0; MAX_AUDIO_APPS];
		ids[0] = selected;
		let inputs = (1..=selected).map(|id| AudioApp {
			id,
			name: id.to_string(),
		});
		let apps = prioritize_apps(AudioFilter::Apps(ids), inputs);
		assert_eq!(apps[0].id, selected);
		assert_eq!(apps[1].id, 1);
	}

	use super::{Input, audio_app_with_start};

	#[test]
	fn hidden_host_process_needs_the_same_pulse_stream_and_client() {
		let mut input = Input {
			index: 3,
			client: 4,
			sink: 5,
			pid: std::process::id() + 1,
			binary: "game".into(),
			serial: None,
			monitor: None,
		};
		assert!(audio_app_with_start(&input, None).is_none());
		input.serial = Some(7);
		let grant = audio_app_with_start(&input, None).unwrap().id;
		assert_ne!(grant, audio_app_with_start(&input, Some(7)).unwrap().id);
		input.serial = Some(8);
		assert_ne!(grant, audio_app_with_start(&input, None).unwrap().id);
		input.serial = Some(7);
		input.client += 1;
		assert_ne!(grant, audio_app_with_start(&input, None).unwrap().id);
	}

	#[test]
	fn application_isolation_and_bounded_stereo_mix() {
		super::check_isolation();
	}
}
