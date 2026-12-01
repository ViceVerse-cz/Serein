//! The macOS system lane for inline attachments: `AVPlayer` demuxes, decodes, keeps audio and
//! video in sync and plays the audio; pictures are pulled from an `AVPlayerItemVideoOutput`
//! as IOSurface-backed NV12 [`Surface`]s, which the Metal renderer samples without a copy.
//!
//! The asset is addressed by a private URL scheme that names nothing. AVFoundation asks the
//! resource loader delegate for byte ranges and every byte comes from the caller's anonymous
//! [`ReadSeek`] stream, so no service URL or account token ever reaches AVFoundation.
//!
//! Threads. `AVPlayer` and `AVPlayerItem` belong to the main thread: they are created, sent
//! every command, read and released inside closures run on the main queue ([`on_main`]),
//! and the handle that carries them elsewhere cannot be opened without a main-thread
//! marker. Those hops are rare: commands, and a state read about ten times a second. The
//! process's main thread therefore has to be running its run loop, as the app's event loop
//! does, and must never wait for the thread that owns a [`Player`], which may itself be
//! waiting for the main queue. Pictures and the media time come from the
//! `AVPlayerItemVideoOutput`, which may be asked from any thread, so the per-picture path
//! never leaves the caller's thread. AVFoundation asks for bytes on the loader's own serial
//! dispatch queue, which only queues the request; one loader thread owns the stream and
//! answers the queued requests in turn, a bounded chunk at a time, so no request waits for
//! another to finish. Loading requests may be answered from any thread.
//!
//! Reading ahead. Left alone, AVFoundation reads tens of mebibytes ahead as fast as the
//! stream delivers them, whatever forward buffer the item prefers. Two bounds apply here.
//! A request is answered with at most [`WINDOW`] bytes and then finished, whatever it asked
//! for, so AVFoundation has to ask again for what follows. And the loader thread hands over
//! bytes only up to a budget ([`Pace`]): a burst worth [`FORWARD_BUFFER`] seconds at the
//! file's average byte rate, renewed by a seek, plus the media played since at a little
//! over that rate. A player that waits for data while the budget is spent is given more,
//! so a file whose bytes are not laid out evenly stalls briefly instead of stopping.
//! Finishing a request short of what it asked for is not something AVFoundation documents,
//! but it is what makes the pacing work: measured on a 60-second clip, the player asked
//! again for the rest each time and played through, and a seek far ahead showed its picture
//! in about a tenth of a second; with requests left open to the end of the resource
//! instead, the same seek showed nothing for ten seconds.
//!
//! Colour. An SDR source's pictures are handed over as the decoder made them (8-bit NV12 in
//! the stream's own range, with its colour tags), so AVFoundation converts nothing and the
//! renderer applies the tagged matrix as it does for the owned lane. A source the probe
//! or the track's own format description reports as PQ, HLG or BT.2020 is asked for as
//! video-range BT.709 instead, which makes AVFoundation
//! tone-map it to SDR; the result of that mapping is the system's and is not verified here.
#![allow(unsafe_code)]

use super::{
	INVALID, MAX_SECONDS, ReadSeek, Surface, TOO_LONG, UNSUPPORTED,
	probe::{Container, Probe, Transfer},
};
use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchRetained};
use objc2::{
	AnyThread, DefinedClass, MainThreadMarker, Message, define_class, msg_send,
	rc::{Retained, autoreleasepool},
	runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject},
};
use objc2_av_foundation::{
	AVAssetResourceLoader, AVAssetResourceLoaderDelegate, AVAssetResourceLoadingRequest,
	AVAssetTrack, AVAudioSpatializationFormats, AVKeyValueStatus, AVMediaTypeVideo, AVPlayer,
	AVPlayerActionAtItemEnd, AVPlayerItem, AVPlayerItemStatus, AVPlayerItemVideoOutput,
	AVPlayerStatus, AVPlayerTimeControlStatus, AVURLAsset, AVVideoColorPrimaries_ITU_R_709_2,
	AVVideoColorPrimariesKey, AVVideoColorPropertiesKey, AVVideoTransferFunction_ITU_R_709_2,
	AVVideoTransferFunctionKey, AVVideoYCbCrMatrix_ITU_R_709_2, AVVideoYCbCrMatrixKey,
};
use objc2_core_foundation::CFString;
use objc2_core_media::{
	CMFormatDescription, CMTime, CMTimeFlags, kCMFormatDescriptionColorPrimaries_ITU_R_2020,
	kCMFormatDescriptionExtension_ColorPrimaries, kCMFormatDescriptionExtension_TransferFunction,
	kCMFormatDescriptionTransferFunction_ITU_R_2100_HLG,
	kCMFormatDescriptionTransferFunction_SMPTE_ST_2084_PQ,
};
use objc2_core_video::{
	kCVPixelBufferHeightKey, kCVPixelBufferIOSurfacePropertiesKey,
	kCVPixelBufferMetalCompatibilityKey, kCVPixelBufferPixelFormatTypeKey, kCVPixelBufferWidthKey,
	kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
	kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
};
use objc2_foundation::{NSArray, NSData, NSDictionary, NSError, NSNumber, NSString, NSURL};
use std::{
	cell::Cell,
	collections::VecDeque,
	io::SeekFrom,
	sync::{
		Arc, Condvar, Mutex,
		atomic::{AtomicBool, AtomicU64, Ordering},
	},
	time::{Duration, Instant},
};

/// The stream failed or ended early while AVFoundation was reading it. Another decoder
/// would read the same stream, so this is not a reason to try one.
pub const SOURCE_FAILED: &str = "Video download failed; retry or download to play externally";
/// The asset did not become ready within [`OPEN_TIMEOUT`].
pub const TIMED_OUT: &str = "Video buffering stalled; retry or download to play externally";
/// The caller's flag stopped the wait; not shown.
pub const CANCELLED: &str = "Video playback was cancelled";

/// Most bytes handed to AVFoundation in one response; the loader thread's only buffer.
const CHUNK: usize = 256 * 1024;
/// Most bytes one loading request is answered with before it is finished; AVFoundation asks
/// again for what follows when it wants it.
const WINDOW: u64 = 2 * 1024 * 1024;
/// Bytes added to the budget each time a player is found waiting for data it withholds.
const BOOST: u64 = WINDOW;
/// Seconds of media kept loaded ahead of the position: the item's preference, and the size
/// of the loader's burst.
const FORWARD_BUFFER: f64 = 12.0;
/// The smallest burst: enough for a header and the first pictures of any attachment.
const MIN_BURST: u64 = 4 * 1024 * 1024;
/// The budget grows this much faster than the average byte rate while media plays.
const PACE_SLACK: f64 = 1.25;
/// After a seek the budget follows the position again once it is this close to the target.
const PACE_SETTLE: f64 = 1.0;
/// The item's clock is read again this long after the last read while it runs, and this
/// long while it stands still or a command (play, pause, seek) was sent within
/// [`CLOCK_SETTLE`]. Each read asks the audio device for its time, which is too slow to do
/// for every picture.
const CLOCK_RUNNING: Duration = Duration::from_millis(250);
const CLOCK_STOPPED: Duration = Duration::from_millis(15);
const CLOCK_SETTLE: Duration = Duration::from_secs(1);
/// The budget is passed to the loader thread when it has grown by this much.
const PACE_STEP: u64 = 64 * 1024;
/// Loading requests held at once. AVFoundation keeps a handful open; more are refused.
const MAX_REQUESTS: usize = 16;
/// Longest wait for the container header to load, including the stream's own reads.
const OPEN_TIMEOUT: Duration = Duration::from_secs(30);
/// Seeks while scrubbing may land this far from the target if a keyframe is there.
const SCRUB_TOLERANCE: f64 = 0.25;
/// Ticks per second for times handed to AVFoundation.
const TIMESCALE: i32 = 60_000;

/// The uniform type identifier AVFoundation is told and the extension of the private URL,
/// from the probe's container; `None` for a container the system player is not given.
fn names(container: Container) -> Option<(&'static str, &'static str)> {
	match container {
		Container::Mp4 => Some(("public.mpeg-4", "mp4")),
		Container::QuickTime => Some(("com.apple.quicktime-movie", "mov")),
		_ => None,
	}
}

/// One byte range AVFoundation is waiting for.
struct Pending {
	request: Retained<AVAssetResourceLoadingRequest>,
	/// Next byte to hand over.
	offset: u64,
	/// One past the last byte this request is answered with: what it asked for, cut to
	/// [`WINDOW`] and to the stream's length.
	end: u64,
}
// SAFETY: A loading request is made to be answered asynchronously from any thread; each one
// is answered by the loader thread only, and the delegate queue only reads its identity.
unsafe impl Send for Pending {}

#[derive(Default)]
struct Queue {
	requests: VecDeque<Pending>,
	/// The player is gone; nothing more is read or answered.
	stopped: bool,
	/// A read of the stream failed; the player reports [`SOURCE_FAILED`].
	failed: bool,
	/// Bytes handed to AVFoundation so far.
	served: u64,
	/// Nothing is handed over while `served` has reached this.
	limit: u64,
	/// A request is waiting for `limit` to rise.
	starved: bool,
	/// The loader thread holds a request it took off `requests` and may put back.
	active: bool,
}

/// The byte range a data request is answered with: what it asked for, cut to [`WINDOW`]
/// and to the stream's length. `None` refuses a request outside the stream.
fn answered(offset: i64, length: isize, to_end: bool, len: u64) -> Option<(u64, u64)> {
	let offset = u64::try_from(offset).ok().filter(|offset| *offset <= len)?;
	let length = u64::try_from(length).ok()?;
	let end = if to_end {
		len
	} else {
		offset.saturating_add(length).min(len)
	};
	Some((offset, end.min(offset.saturating_add(WINDOW))))
}

/// How many bytes the loader may have handed over, from where playback is.
#[derive(Clone, Copy)]
struct Pace {
	/// Bytes per second of media played.
	rate: f64,
	burst: u64,
	/// The position the budget counts from, and the budget there.
	origin: f64,
	base: u64,
	/// A seek to `origin` is under way; positions far from it belong to before the seek.
	settling: bool,
	/// The limit last passed to the loader thread.
	granted: u64,
}

impl Pace {
	/// The budget for a stream of `len` bytes and `duration` seconds that has `served`
	/// bytes behind it already (its header).
	fn new(len: u64, duration: f64, served: u64) -> Self {
		let average = len as f64 / duration.max(0.001);
		let burst = ((average * FORWARD_BUFFER) as u64).max(MIN_BURST);
		Self {
			rate: average * PACE_SLACK,
			burst,
			origin: 0.0,
			base: served.saturating_add(burst),
			settling: false,
			granted: served.saturating_add(burst),
		}
	}

	/// A seek to `target` starts a new burst on top of what was `served`; returns the
	/// limit to pass on.
	fn seek(&mut self, target: f64, served: u64) -> u64 {
		self.origin = target;
		self.base = served.saturating_add(self.burst);
		self.settling = true;
		self.granted = self.base;
		self.granted
	}

	/// The player waits for data the budget withholds: [`BOOST`] more than was granted,
	/// for good. Returns the limit to pass on.
	fn boost(&mut self) -> u64 {
		self.base = self.base.saturating_add(BOOST);
		self.granted = self.granted.saturating_add(BOOST);
		self.granted
	}

	/// The limit to pass on now that playback is at `position`, once it has grown by
	/// [`PACE_STEP`] over the last one.
	fn advance(&mut self, position: f64) -> Option<u64> {
		let limit = self.limit(position);
		(limit >= self.granted.saturating_add(PACE_STEP)).then(|| {
			self.granted = limit;
			limit
		})
	}

	/// The limit with playback at `position`.
	fn limit(&mut self, position: f64) -> u64 {
		if self.settling {
			if (position - self.origin).abs() > PACE_SETTLE {
				return self.base;
			}
			self.settling = false;
		}
		self.base
			.saturating_add(((position - self.origin).max(0.0) * self.rate) as u64)
	}
}

/// Shared by the delegate (dispatch queue), the loader thread and the player.
struct Shared {
	len: u64,
	content_type: &'static str,
	queue: Mutex<Queue>,
	wake: Condvar,
}

impl Shared {
	fn stop(&self) {
		if let Ok(mut queue) = self.queue.lock() {
			queue.stopped = true;
		}
		self.wake.notify_all();
	}

	fn failed(&self) -> bool {
		self.queue.lock().map_or(true, |queue| queue.failed)
	}

	fn served(&self) -> u64 {
		self.queue.lock().map_or(0, |queue| queue.served)
	}

	fn starved(&self) -> bool {
		self.queue.lock().is_ok_and(|queue| queue.starved)
	}

	fn set_limit(&self, limit: u64) {
		if let Ok(mut queue) = self.queue.lock() {
			queue.limit = limit;
			queue.starved = false;
		}
		self.wake.notify_all();
	}

	/// The message for a failed load or item. A stream that failed explains every other
	/// failure; damaged media is told apart from media the system has no decoder for.
	fn failure(&self, error: Option<&NSError>) -> &'static str {
		/// `AVErrorDecodeFailed` and `AVErrorFileFailedToParse`.
		const DAMAGED: [isize; 2] = [-11821, -11829];
		if self.failed() {
			SOURCE_FAILED
		} else if error.is_some_and(|error| DAMAGED.contains(&error.code())) {
			INVALID
		} else {
			UNSUPPORTED
		}
	}
}

define_class!(
	// SAFETY: `NSObject` has no subclassing requirements and this class has no `Drop`.
	#[unsafe(super(NSObject))]
	#[name = "SereinVideoResourceLoader"]
	#[ivars = Arc<Shared>]
	struct Delegate;

	// SAFETY: `NSObject` implements the protocol.
	unsafe impl NSObjectProtocol for Delegate {}

	// SAFETY: Both methods have the signatures `AVAssetResourceLoaderDelegate` declares.
	unsafe impl AVAssetResourceLoaderDelegate for Delegate {
		#[unsafe(method(resourceLoader:shouldWaitForLoadingOfRequestedResource:))]
		fn should_wait(
			&self,
			_loader: &AVAssetResourceLoader,
			request: &AVAssetResourceLoadingRequest,
		) -> bool {
			self.accept(request)
		}

		#[unsafe(method(resourceLoader:didCancelLoadingRequest:))]
		fn did_cancel(&self, _loader: &AVAssetResourceLoader, request: &AVAssetResourceLoadingRequest) {
			// A request the loader thread holds right now is dropped there, by `isCancelled`.
			if let Ok(mut queue) = self.ivars().queue.lock() {
				queue
					.requests
					.retain(|pending| !std::ptr::eq(&*pending.request, request));
			}
		}
	}
);

impl Delegate {
	fn new(shared: Arc<Shared>) -> Retained<Self> {
		let this = Self::alloc().set_ivars(shared);
		// SAFETY: `NSObject`'s `init` takes no arguments and returns the initialized object.
		unsafe { msg_send![super(this), init] }
	}

	/// Describes the stream and queues the byte range; `false` refuses the request.
	fn accept(&self, request: &AVAssetResourceLoadingRequest) -> bool {
		let shared = self.ivars();
		// SAFETY: `request` is live for this call and these are its documented accessors;
		// the content information is filled in before the request is answered.
		unsafe {
			if let Some(information) = request.contentInformationRequest() {
				information.setContentType(Some(&NSString::from_str(shared.content_type)));
				information.setContentLength(shared.len as i64);
				information.setByteRangeAccessSupported(true);
			}
			let Some(data) = request.dataRequest() else {
				request.finishLoading();
				return true;
			};
			let Some((offset, end)) = answered(
				data.requestedOffset(),
				data.requestedLength(),
				data.requestsAllDataToEndOfResource(),
				shared.len,
			) else {
				return false;
			};
			let Ok(mut queue) = shared.queue.lock() else {
				return false;
			};
			if queue.stopped || queue.requests.len() + usize::from(queue.active) >= MAX_REQUESTS {
				return false;
			}
			queue.requests.push_back(Pending {
				request: request.retain(),
				offset,
				end,
			});
		}
		shared.wake.notify_all();
		true
	}
}

/// The loader thread: answers the queued requests in turn, one bounded chunk each and only
/// within the budget, until the player stops it. It owns the stream, so the stream is released when this returns.
fn serve(shared: &Shared, mut source: Box<dyn ReadSeek>) {
	let mut buffer = vec![0; CHUNK];
	loop {
		let mut pending = {
			let Ok(mut queue) = shared.queue.lock() else {
				return;
			};
			loop {
				if queue.stopped {
					// Unanswered requests are released with the queue; the asset that made
					// them has already been told to cancel loading.
					queue.requests.clear();
					return;
				}
				if queue.served < queue.limit {
					if let Some(pending) = queue.requests.pop_front() {
						// It still counts against `MAX_REQUESTS` while it is out of the queue.
						queue.active = true;
						break pending;
					}
				} else if !queue.requests.is_empty() {
					queue.starved = true;
				}
				let Ok(woken) = shared.wake.wait(queue) else {
					return;
				};
				queue = woken;
			}
		};
		// Responses and errors are autoreleased by AVFoundation; this thread has no pool.
		let (again, served) = autoreleasepool(|_| {
			// SAFETY: The request is retained and only this thread answers it.
			unsafe {
				if pending.request.isCancelled() || pending.request.isFinished() {
					return (false, 0);
				}
				if pending.offset >= pending.end {
					pending.request.finishLoading();
					return (false, 0);
				}
				let count = (pending.end - pending.offset).min(CHUNK as u64) as usize;
				if read_at(source.as_mut(), pending.offset, &mut buffer[..count]).is_err() {
					if let Ok(mut queue) = shared.queue.lock() {
						queue.failed = true;
					}
					let error = NSError::new(-1, &NSString::from_str("SereinVideoSource"));
					pending.request.finishLoadingWithError(Some(&error));
					return (false, 0);
				}
				if pending.request.isCancelled() {
					return (false, 0);
				}
				if let Some(data) = pending.request.dataRequest() {
					data.respondWithData(&NSData::with_bytes(&buffer[..count]));
				}
				pending.offset += count as u64;
				if pending.offset >= pending.end {
					pending.request.finishLoading();
					return (false, count as u64);
				}
				(true, count as u64)
			}
		});
		if let Ok(mut queue) = shared.queue.lock() {
			queue.served = queue.served.saturating_add(served);
			queue.active = false;
			if again {
				// Behind the others, so several open ranges advance together.
				queue.requests.push_back(pending);
			}
		}
	}
}

fn read_at(source: &mut dyn ReadSeek, offset: u64, buffer: &mut [u8]) -> std::io::Result<()> {
	source.seek(SeekFrom::Start(offset))?;
	source.read_exact(buffer)
}

/// Owns the asset's side of the loader and stops it, whichever way opening or playback ends.
struct Loader {
	asset: Retained<AVURLAsset>,
	// The resource loader keeps its delegate weakly.
	_delegate: Retained<Delegate>,
	_queue: DispatchRetained<DispatchQueue>,
	shared: Arc<Shared>,
}

impl Drop for Loader {
	fn drop(&mut self) {
		// SAFETY: Plain messages to the live asset; after them AVFoundation asks for nothing.
		unsafe {
			self.asset.cancelLoading();
			self.asset.resourceLoader().setDelegate_queue(None, None);
		}
		self.shared.stop();
	}
}

/// What the player is doing, as [`Player::status`] reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Status {
	/// Buffering, or asked to play and not yet started.
	Loading,
	Playing,
	Paused,
	/// Stopped at the end of the item.
	Ended,
	Failed(&'static str),
}

/// The item's clock as the output last reported it; the host clock carries it on from there.
#[derive(Clone, Copy)]
struct Clock {
	media: f64,
	at: Instant,
	/// Media seconds per second: zero while paused or waiting.
	rate: f64,
}

/// The player and its item, which only the main thread may touch.
struct MainObjects {
	player: Retained<AVPlayer>,
	item: Retained<AVPlayerItem>,
}

/// Carries [`MainObjects`] through other threads unopened.
struct MainBound(MainObjects);
// SAFETY: Other threads only hold and move this value. The objects inside are reached
// through `get`, which takes the marker only the main thread can have, and are created and
// released inside `on_main` closures; no message is sent to them anywhere else.
unsafe impl Send for MainBound {}
// SAFETY: As above: a shared reference gives nothing without the main thread's marker.
unsafe impl Sync for MainBound {}

impl MainBound {
	fn get(&self, _main: MainThreadMarker) -> &MainObjects {
		&self.0
	}
}

/// Runs `work` on the main thread and waits for it: in place when this is the main thread,
/// otherwise through the main queue, which the main run loop serves. `None` if the main
/// queue is being drained by another thread, which the app never arranges.
fn on_main<R: Send>(work: impl FnOnce(MainThreadMarker) -> R + Send) -> Option<R> {
	if let Some(main) = MainThreadMarker::new() {
		// Queueing behind itself would wait forever.
		return Some(work(main));
	}
	let mut result = None;
	DispatchQueue::main().exec_sync(|| {
		if let Some(main) = MainThreadMarker::new() {
			result = Some(autoreleasepool(|_| work(main)));
		}
	});
	result
}

unsafe extern "C" {
	fn mach_absolute_time() -> u64;
	fn mach_timebase_info(info: *mut [u32; 2]) -> i32;
}

/// One attachment in an `AVPlayer`. See the module documentation for threading.
// Field order: the loader stops after `Drop` has taken the item from the player.
pub struct Player {
	/// `None` only while dropping.
	main: Option<MainBound>,
	output: Retained<AVPlayerItemVideoOutput>,
	loader: Loader,
	duration: f64,
	display_size: (u32, u32),
	frame_rate: f32,
	rotation: u16,
	/// Host clock ticks per second.
	ticks: f64,
	pace: Cell<Pace>,
	clock: Cell<Option<Clock>>,
	/// Seeks sent, and the number of the last one that finished.
	seeks: Arc<(AtomicU64, AtomicU64)>,
	/// The last command was [`Self::play`], not [`Self::pause`].
	playing: Cell<bool>,
	/// Until then a command may still be changing the clock.
	settled: Cell<Instant>,
}

impl Player {
	/// Opens `len` bytes of `source` and waits, bounded and until `cancelled`, for the
	/// header to load. [`UNSUPPORTED`] and [`INVALID`] mean AVFoundation cannot play this
	/// file; the owned lane may. `container` is what the header probe found.
	pub fn open(
		source: Box<dyn ReadSeek>,
		len: u64,
		probe: &Probe,
		cancelled: &AtomicBool,
	) -> Result<Self, &'static str> {
		let (content_type, extension) = names(probe.container).ok_or(UNSUPPORTED)?;
		let tone_map = probe.transfer != Transfer::Sdr;
		let shared = Arc::new(Shared {
			len,
			content_type,
			// Nothing is withheld until the header has loaded and says how long the media is.
			queue: Mutex::new(Queue {
				limit: u64::MAX,
				..Queue::default()
			}),
			wake: Condvar::new(),
		});
		let served = shared.clone();
		std::thread::Builder::new()
			.name("serein-video-loader".into())
			.spawn(move || serve(&served, source))
			.map_err(|_| UNSUPPORTED)?;
		autoreleasepool(|_| Self::open_asset(shared, extension, tone_map, cancelled))
	}

	fn open_asset(
		shared: Arc<Shared>,
		extension: &str,
		tone_map: bool,
		cancelled: &AtomicBool,
	) -> Result<Self, &'static str> {
		static NEXT: AtomicU64 = AtomicU64::new(0);
		// The scheme is not one AVFoundation can load itself, so every byte is asked of the
		// delegate; the name is a counter and says nothing about the attachment.
		let address = format!(
			"serein-video://attachment/{}.{extension}",
			NEXT.fetch_add(1, Ordering::Relaxed)
		);
		let delegate = Delegate::new(shared.clone());
		let queue = DispatchQueue::new("app.serein.video-loader", None);
		let Some(url) = NSURL::URLWithString(&NSString::from_str(&address)) else {
			shared.stop();
			return Err(INVALID);
		};
		// SAFETY: No options are passed; the delegate and its queue outlive the asset's use
		// of them because `Loader` detaches the delegate before either is released.
		let loader = unsafe {
			let asset = AVURLAsset::URLAssetWithURL_options(&url, None);
			asset
				.resourceLoader()
				.setDelegate_queue(Some(ProtocolObject::from_ref(&*delegate)), Some(&queue));
			Loader {
				asset,
				_delegate: delegate,
				_queue: queue,
				shared,
			}
		};
		let deadline = Instant::now() + OPEN_TIMEOUT;
		load_keys(
			&loader.asset,
			&["tracks", "duration", "playable"],
			deadline,
			cancelled,
			&loader.shared,
		)?;
		// SAFETY: The asset's tracks were loaded above, so asking for them does not block.
		let track: Retained<AVAssetTrack> = unsafe {
			#[allow(deprecated)]
			loader
				.asset
				.tracksWithMediaType(AVMediaTypeVideo.ok_or(UNSUPPORTED)?)
				.firstObject()
				.ok_or(UNSUPPORTED)?
		};
		// A track's own properties load separately from the asset's, within the same bound.
		load_keys(
			&track,
			&[
				"playable",
				"decodable",
				"naturalSize",
				"preferredTransform",
				"nominalFrameRate",
				"formatDescriptions",
			],
			deadline,
			cancelled,
			&loader.shared,
		)?;
		// SAFETY: Every value read below was loaded above, so none of these block; the
		// video output's settings are the documented pixel buffer and colour keys.
		unsafe {
			if !loader.asset.isPlayable() || !track.isPlayable() || !track.isDecodable() {
				return Err(UNSUPPORTED);
			}
			let duration = seconds(loader.asset.duration()).ok_or(INVALID)?;
			if duration <= 0.0 {
				return Err(INVALID);
			}
			if duration > MAX_SECONDS {
				return Err(TOO_LONG);
			}
			let natural = track.naturalSize();
			if !(1.0..=f64::from(u32::MAX)).contains(&natural.width)
				|| !(1.0..=f64::from(u32::MAX)).contains(&natural.height)
			{
				return Err(INVALID);
			}
			let coded = (natural.width.round() as u32, natural.height.round() as u32);
			// Pictures leave AVFoundation already inside the playback surface budget.
			let fitted = super::playback_dimensions(coded.0, coded.1)?;
			let transform = track.preferredTransform();
			let rotation = rotation(transform.a, transform.b, transform.c, transform.d);
			// The container's colour box may be missing where the codec's own header says
			// HDR; AVFoundation has read both.
			let tone_map = tone_map || wide_colour(&track);
			let output = video_output((fitted != coded).then_some(fitted), tone_map)?;
			let mut timebase = [0_u32; 2];
			if mach_timebase_info(&mut timebase) != 0 || timebase[0] == 0 {
				return Err(UNSUPPORTED);
			}
			let (asset, video) = (&*loader.asset, &*output);
			let main = on_main(move |main| {
				let item = AVPlayerItem::playerItemWithAsset(asset, main);
				item.setPreferredForwardBufferDuration(FORWARD_BUFFER);
				// Mono and stereo attachments are played as they are: the spatial audio
				// renderer costs CPU on the audio thread and memory for nothing here.
				item.setAllowedAudioSpatializationFormats(AVAudioSpatializationFormats(0));
				item.addOutput(video);
				let player = AVPlayer::playerWithPlayerItem(Some(&item), main);
				player.setActionAtItemEnd(AVPlayerActionAtItemEnd::Pause);
				// A private attachment is not offered to AirPlay receivers.
				player.setAllowsExternalPlayback(false);
				MainBound(MainObjects { player, item })
			})
			.ok_or(UNSUPPORTED)?;
			let pace = Pace::new(loader.shared.len, duration, loader.shared.served());
			loader.shared.set_limit(pace.granted);
			Ok(Self {
				pace: Cell::new(pace),
				clock: Cell::new(None),
				seeks: Arc::default(),
				playing: Cell::new(false),
				settled: Cell::new(Instant::now() + CLOCK_SETTLE),
				main: Some(main),
				output,
				loader,
				duration,
				display_size: if matches!(rotation, 90 | 270) {
					(fitted.1, fitted.0)
				} else {
					fitted
				},
				frame_rate: track.nominalFrameRate(),
				rotation,
				ticks: 1e9 * f64::from(timebase[1]) / f64::from(timebase[0]),
			})
		}
	}

	/// Runs `work` with the player on the main thread; one hop there and back.
	fn with<R: Send>(&self, work: impl FnOnce(&MainObjects) -> R + Send) -> Option<R> {
		let bound = self.main.as_ref()?;
		on_main(move |main| work(bound.get(main)))
	}

	/// Seconds of media.
	pub fn duration(&self) -> f64 {
		self.duration
	}

	/// Size of the pictures on screen, after rotation and fitting.
	pub fn display_size(&self) -> (u32, u32) {
		self.display_size
	}

	/// The video track's average pictures per second; zero when the file does not say.
	pub fn frame_rate(&self) -> f32 {
		self.frame_rate
	}

	pub fn play(&self) {
		// SAFETY: A plain message on the main thread.
		self.with(|main| unsafe { main.player.play() });
		self.playing.set(true);
		self.unsettle();
	}

	pub fn pause(&self) {
		// SAFETY: A plain message on the main thread.
		self.with(|main| unsafe { main.player.pause() });
		self.playing.set(false);
		self.unsettle();
	}

	/// A command was sent: the clock is read afresh, and often, until it has taken effect.
	fn unsettle(&self) {
		self.clock.set(None);
		self.settled.set(Instant::now() + CLOCK_SETTLE);
	}

	/// Linear gain from 0 (silent) to 1.
	pub fn set_volume(&self, volume: f32) {
		let volume = if volume.is_finite() {
			volume.clamp(0.0, 1.0)
		} else {
			0.0
		};
		// SAFETY: A plain message on the main thread.
		self.with(|main| unsafe { main.player.setVolume(volume) });
	}

	/// Moves to `seconds`, replacing any seek still under way. A `precise` seek shows the
	/// picture at exactly that time; otherwise a keyframe within [`SCRUB_TOLERANCE`] is
	/// taken when there is one, which is quicker while scrubbing.
	pub fn seek(&self, seconds: f64, precise: bool) {
		if !seconds.is_finite() {
			return;
		}
		let seconds = seconds.clamp(0.0, self.duration);
		let mut pace = self.pace.get();
		let limit = pace.seek(seconds, self.loader.shared.served());
		self.pace.set(pace);
		self.loader.shared.set_limit(limit);
		let target = time(seconds);
		let tolerance = time(if precise { 0.0 } else { SCRUB_TOLERANCE });
		let number = self.seeks.0.fetch_add(1, Ordering::AcqRel) + 1;
		let done = self.seeks.clone();
		self.with(move |main| {
			// A seek that a newer one replaced reports that it did not finish.
			let handler = RcBlock::new(move |finished: Bool| {
				if finished.as_bool() {
					done.1.fetch_max(number, Ordering::AcqRel);
				}
			});
			// SAFETY: Valid times, on the main thread; the block is copied by the callee.
			unsafe {
				main.player
					.seekToTime_toleranceBefore_toleranceAfter_completionHandler(
						target, tolerance, tolerance, &handler,
					);
			}
		});
		self.unsettle();
	}

	/// Whether the last [`Self::seek`] is still under way. Once it is not, the picture at
	/// the new position is out, or is the one already shown: a seek to where the player
	/// stands brings no new picture.
	pub fn seeking(&self) -> bool {
		self.seeks.1.load(Ordering::Acquire) < self.seeks.0.load(Ordering::Acquire)
	}

	/// The caller is waiting for a picture or for playback to start: if the loader is
	/// holding back a request for lack of budget, it is given more. Playing and waiting
	/// players are handled by [`Self::status`]; this is for a paused one after a seek.
	pub fn need_data(&self) {
		if self.loader.shared.starved() {
			let mut pace = self.pace.get();
			let limit = pace.boost();
			self.pace.set(pace);
			self.loader.shared.set_limit(limit);
		}
	}

	/// Reads the item's clock from the output; `None` until the item has one.
	fn read_clock(&self, at: Instant) -> Option<Clock> {
		// SAFETY: Reading the host clock has no preconditions, and the output converts host
		// times on any thread.
		let (now, later) = unsafe {
			let host = mach_absolute_time() as f64;
			(
				self.output.itemTimeForMachAbsoluteTime(host as i64),
				self.output
					.itemTimeForMachAbsoluteTime((host + self.ticks) as i64),
			)
		};
		let media = seconds(now)?;
		// Where the clock will be a second from now says how fast it runs.
		let rate = seconds(later).map_or(0.0, |later| (later - media).clamp(0.0, 4.0));
		Some(Clock { media, at, rate })
	}

	/// The item's media time `lead` seconds from now; `None` until the item has a clock.
	fn media_time(&self, lead: f64) -> Option<f64> {
		let now = Instant::now();
		let clock = match self.clock.get() {
			Some(clock)
				if now.duration_since(clock.at)
					< if clock.rate > 0.0 && now >= self.settled.get() {
						CLOCK_RUNNING
					} else {
						CLOCK_STOPPED
					} =>
			{
				clock
			}
			_ => {
				let clock = self.read_clock(now);
				self.clock.set(clock);
				clock?
			}
		};
		let position = clock.media
			+ (now.duration_since(clock.at).as_secs_f64() + lead.clamp(0.0, 1.0)) * clock.rate;
		// Playback moving on is what lets the loader read on.
		let mut pace = self.pace.get();
		if let Some(limit) = pace.advance(position) {
			self.loader.shared.set_limit(limit);
		}
		self.pace.set(pace);
		Some(position)
	}

	/// Seconds of media played, read without leaving this thread; follows a seek once the
	/// player has moved. `None` until the item is ready.
	pub fn position(&self) -> Option<f64> {
		self.media_time(0.0)
			.map(|position| position.clamp(0.0, self.duration))
	}

	/// Reads the player's state on the main thread: one hop there and back, so ask a few
	/// times a second and keep the answer, not once per picture.
	pub fn status(&self) -> Status {
		let (shared, duration) = (&*self.loader.shared, self.duration);
		// The player pauses itself only where the item ends; a pause that was asked for is
		// a pause wherever it is, and the session goes on from it.
		let playing = self.playing.get();
		if shared.failed() {
			return Status::Failed(SOURCE_FAILED);
		}
		// SAFETY: Plain accessors on the main thread.
		let status = self
			.with(move |main| unsafe {
				if main.item.status() == AVPlayerItemStatus::Failed {
					return Status::Failed(shared.failure(main.item.error().as_deref()));
				}
				if main.player.status() == AVPlayerStatus::Failed {
					return Status::Failed(shared.failure(main.player.error().as_deref()));
				}
				let control = main.player.timeControlStatus();
				if control == AVPlayerTimeControlStatus::Playing {
					Status::Playing
				} else if control == AVPlayerTimeControlStatus::WaitingToPlayAtSpecifiedRate {
					Status::Loading
				} else if playing
					&& seconds(main.player.currentTime()).is_some_and(|position| {
						position >= duration - END_SLACK.min(duration / 2.0)
					}) {
					Status::Ended
				} else {
					Status::Paused
				}
			})
			.unwrap_or(Status::Failed(UNSUPPORTED));
		if status == Status::Loading {
			self.need_data();
		}
		status
	}

	/// The picture due `lead` seconds from now, if it is one this has not handed out yet:
	/// its media time, the media time that was asked for, and the surface. Paused and after
	/// a seek, that is the picture at the position. Never leaves the calling thread.
	pub fn frame(&self, lead: f64) -> Result<Option<(f64, f64, Surface)>, &'static str> {
		let Some(asked) = self.media_time(lead) else {
			return Ok(None);
		};
		let due = time(asked);
		autoreleasepool(|_| {
			// SAFETY: The output may be asked on any thread; `shown` is a valid out-pointer
			// for the call.
			unsafe {
				if !self.output.hasNewPixelBufferForItemTime(due) {
					return Ok(None);
				}
				let mut shown = time(0.0);
				let Some(pixels) = self
					.output
					.copyPixelBufferForItemTime_itemTimeForDisplay(due, &mut shown)
				else {
					return Ok(None);
				};
				// Not the bounded NV12 IOSurface that was asked for: nothing can show it.
				let surface = Surface::new(&pixels, self.rotation).ok_or(UNSUPPORTED)?;
				if Instant::now() < self.settled.get() {
					// A picture arriving after a command means the clock has just moved.
					self.clock.set(None);
				}
				Ok(Some((seconds(shown).unwrap_or(asked), asked, surface)))
			}
		})
	}
}

impl Drop for Player {
	fn drop(&mut self) {
		let (Some(bound), output) = (self.main.take(), &*self.output) else {
			return;
		};
		// The item leaves the player, and both are released, on the main thread, before the
		// loader (dropped after this) stops answering.
		on_main(move |main| {
			let objects = bound.get(main);
			// SAFETY: Plain messages on the main thread.
			unsafe {
				objects.player.pause();
				objects.item.removeOutput(output);
				objects.player.replaceCurrentItemWithPlayerItem(None);
			}
			drop(bound);
		});
	}
}

/// How close to the end a player that stopped while asked to play counts as ended.
const END_SLACK: f64 = 0.1;

fn time(seconds: f64) -> CMTime {
	CMTime {
		value: (seconds * f64::from(TIMESCALE)).round() as i64,
		timescale: TIMESCALE,
		flags: CMTimeFlags::Valid,
		epoch: 0,
	}
}

/// A numeric time in seconds; indefinite, infinite and invalid times are `None`.
fn seconds(time: CMTime) -> Option<f64> {
	// A rounded time is as numeric as an exact one.
	(time.flags.contains(CMTimeFlags::Valid)
		&& !time.flags.intersects(CMTimeFlags::ImpliedValueFlagsMask)
		&& time.timescale > 0)
		.then(|| time.value as f64 / f64::from(time.timescale))
}

/// Clockwise quarter turns of a track's display transform; anything else shows unrotated.
fn rotation(a: f64, b: f64, c: f64, d: f64) -> u16 {
	match (
		a.round() as i8,
		b.round() as i8,
		c.round() as i8,
		d.round() as i8,
	) {
		(0, 1, -1, 0) => 90,
		(-1, 0, 0, -1) => 180,
		(0, -1, 1, 0) => 270,
		_ => 0,
	}
}

/// Loads `keys` of an asset or a track and waits for them, until `deadline` or `cancelled`.
/// A key that did not load fails with the reason the loader or AVFoundation gives.
fn load_keys(
	object: &AnyObject,
	keys: &[&str],
	deadline: Instant,
	cancelled: &AtomicBool,
	shared: &Shared,
) -> Result<(), &'static str> {
	let keys: Vec<_> = keys.iter().copied().map(NSString::from_str).collect();
	let loaded = Arc::new((Mutex::new(false), Condvar::new()));
	let signal = loaded.clone();
	let handler = RcBlock::new(move || {
		if let Ok(mut done) = signal.0.lock() {
			*done = true;
		}
		signal.1.notify_all();
	});
	// SAFETY: `object` is an `AVAsset` or `AVAssetTrack`, which both load values by key, and
	// the keys are property names of theirs; the block is copied by the callee.
	unsafe {
		let _: () = msg_send![
			object,
			loadValuesAsynchronouslyForKeys: &*NSArray::from_retained_slice(&keys),
			completionHandler: &*handler,
		];
	}
	let mut done = loaded.0.lock().map_err(|_| INVALID)?;
	while !*done {
		if cancelled.load(Ordering::Acquire) {
			return Err(CANCELLED);
		}
		if Instant::now() >= deadline {
			return Err(TIMED_OUT);
		}
		done = loaded
			.1
			.wait_timeout(done, Duration::from_millis(20))
			.map_err(|_| INVALID)?
			.0;
	}
	drop(done);
	for key in &keys {
		let mut error: Option<Retained<NSError>> = None;
		// SAFETY: `statusOfValueForKey:error:` returns the status and may store an
		// autoreleased error, which the out-parameter retains.
		let status: AVKeyValueStatus =
			unsafe { msg_send![object, statusOfValueForKey: &**key, error: Some(&mut error)] };
		if status != AVKeyValueStatus::Loaded {
			return Err(shared.failure(error.as_deref()));
		}
	}
	Ok(())
}

/// Whether the track's format description says PQ, HLG or BT.2020 primaries.
fn wide_colour(track: &AVAssetTrack) -> bool {
	// SAFETY: A video track's format descriptions are `CMFormatDescription`s, which the
	// array keeps alive for this call; the keys and values compared are constant strings.
	unsafe {
		let Some(first) = track.formatDescriptions().firstObject() else {
			return false;
		};
		let description = &*Retained::as_ptr(&first).cast::<CMFormatDescription>();
		let tagged = |key: &CFString, values: &[&CFString]| {
			description.extension(key).is_some_and(|value| {
				value
					.downcast_ref::<CFString>()
					.is_some_and(|value| values.contains(&value))
			})
		};
		tagged(
			kCMFormatDescriptionExtension_TransferFunction,
			&[
				kCMFormatDescriptionTransferFunction_SMPTE_ST_2084_PQ,
				kCMFormatDescriptionTransferFunction_ITU_R_2100_HLG,
			],
		) || tagged(
			kCMFormatDescriptionExtension_ColorPrimaries,
			&[kCMFormatDescriptionColorPrimaries_ITU_R_2020],
		)
	}
}

/// An output of 8-bit NV12 IOSurfaces a Metal device can sample, scaled to `size` when the
/// source is larger than the playback surface. Without `tone_map` the pictures keep the
/// decoder's own YCbCr, range and colour tags, so nothing is converted for an 8-bit SDR
/// source and [`Surface`] reads the matrix from the buffer. With it AVFoundation converts
/// every picture to video-range BT.709, which is how HDR becomes SDR.
fn video_output(
	size: Option<(u32, u32)>,
	tone_map: bool,
) -> Result<Retained<AVPlayerItemVideoOutput>, &'static str> {
	// SAFETY: The statics are constant strings of the frameworks; the dictionaries hold
	// the value types their keys document.
	unsafe {
		let video_range = NSNumber::new_u32(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange);
		let full_range = NSNumber::new_u32(kCVPixelFormatType_420YpCbCr8BiPlanarFullRange);
		let either = NSArray::from_slice(&[&*video_range, &*full_range]);
		let surface = NSDictionary::<NSString, AnyObject>::new();
		let yes = NSNumber::new_bool(true);
		let mut keys: Vec<&NSString> = vec![
			kCVPixelBufferPixelFormatTypeKey.as_ref(),
			kCVPixelBufferIOSurfacePropertiesKey.as_ref(),
			kCVPixelBufferMetalCompatibilityKey.as_ref(),
		];
		let format: &AnyObject = if tone_map { &video_range } else { &either };
		let mut values: Vec<&AnyObject> = vec![format, &surface, &yes];
		let scaled =
			size.map(|(width, height)| (NSNumber::new_u32(width), NSNumber::new_u32(height)));
		if let Some((width, height)) = &scaled {
			keys.extend([
				AsRef::<NSString>::as_ref(kCVPixelBufferWidthKey),
				kCVPixelBufferHeightKey.as_ref(),
			]);
			values.extend([&**width as &AnyObject, &**height]);
		}
		if !tone_map {
			let attributes = NSDictionary::<NSString, AnyObject>::from_slices(&keys, &values);
			return Ok(AVPlayerItemVideoOutput::initWithPixelBufferAttributes(
				AVPlayerItemVideoOutput::alloc(),
				Some(&attributes),
			));
		}
		let color_keys = [
			AVVideoColorPrimariesKey,
			AVVideoTransferFunctionKey,
			AVVideoYCbCrMatrixKey,
		];
		let color_values = [
			AVVideoColorPrimaries_ITU_R_709_2,
			AVVideoTransferFunction_ITU_R_709_2,
			AVVideoYCbCrMatrix_ITU_R_709_2,
		];
		let (Some(color_keys), Some(color_values), Some(color_key)) = (
			color_keys.into_iter().collect::<Option<Vec<_>>>(),
			color_values.into_iter().collect::<Option<Vec<_>>>(),
			AVVideoColorPropertiesKey,
		) else {
			return Err(UNSUPPORTED);
		};
		let color = NSDictionary::<NSString, NSString>::from_slices(&color_keys, &color_values);
		keys.push(color_key);
		values.push(&color);
		let settings = NSDictionary::<NSString, AnyObject>::from_slices(&keys, &values);
		Ok(AVPlayerItemVideoOutput::initWithOutputSettings(
			AVPlayerItemVideoOutput::alloc(),
			Some(&settings),
		))
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// A request is never answered past the window or the stream, whatever it asks for.
	#[test]
	fn requests_are_answered_within_the_window_and_the_stream() {
		let len = 10 * WINDOW;
		// To the end of the resource, and a length longer than the window.
		assert_eq!(answered(0, 2, true, len), Some((0, WINDOW)));
		assert_eq!(answered(5, isize::MAX, false, len), Some((5, 5 + WINDOW)));
		assert_eq!(answered(100, 50, false, len), Some((100, 150)));
		// The tail, a length past the end, and nothing at the very end.
		assert_eq!(
			answered(len as i64 - 10, 4096, true, len),
			Some((len - 10, len))
		);
		assert_eq!(answered(len as i64, 1, false, len), Some((len, len)));
		assert_eq!(answered(len as i64 + 1, 1, false, len), None);
		assert_eq!(answered(-1, 1, false, len), None);
		assert_eq!(answered(0, -1, false, len), None);
		assert_eq!(
			answered(i64::MAX, isize::MAX, true, u64::MAX),
			Some((i64::MAX as u64, i64::MAX as u64 + WINDOW))
		);
	}

	/// The budget follows playback at a little over the average rate, a seek starts a new
	/// burst from what was served, and the position from before a backward seek buys nothing.
	#[test]
	fn the_loading_budget_follows_playback_and_seeks() {
		// 60 MiB over 60 s; the header took 1 MiB.
		let mib = 1024 * 1024;
		let mut pace = Pace::new(60 * mib, 60.0, mib);
		let burst = (FORWARD_BUFFER as u64) * mib;
		assert_eq!(pace.limit(0.0), mib + burst);
		let played = pace.limit(10.0) - (mib + burst);
		assert_eq!(played, (10.0 * PACE_SLACK * mib as f64) as u64);
		// Seeking back from 50 s to 2 s with 40 MiB served: the stale position is ignored
		// until the player has arrived.
		pace.seek(2.0, 40 * mib);
		assert_eq!(pace.limit(50.0), 40 * mib + burst);
		assert_eq!(
			pace.limit(2.1),
			40 * mib + burst + (0.1 * PACE_SLACK * mib as f64) as u64
		);
		assert!(
			pace.limit(50.0) > 90 * mib,
			"an arrived player is followed again"
		);
		// A short file gets the minimum burst.
		let mut short = Pace::new(100_000, 3.0, 0);
		assert_eq!(short.limit(0.0), MIN_BURST);
		// A waiting player is given more than it already had, not more than the burst:
		// playback had raised the grant well above the base by then.
		let mut pace = Pace::new(60 * mib, 60.0, mib);
		let granted = pace.advance(20.0).unwrap();
		assert_eq!(
			granted,
			mib + burst + (20.0 * PACE_SLACK * mib as f64) as u64
		);
		assert_eq!(pace.advance(20.0), None);
		assert_eq!(pace.boost(), granted + BOOST);
		assert_eq!(pace.advance(20.0), None);
		assert_eq!(pace.limit(20.0), granted + BOOST);
		// A seek starts over from what was served.
		assert_eq!(pace.seek(5.0, 30 * mib), 30 * mib + burst);
	}

	/// Rounded times are numeric; indefinite, infinite and invalid ones are not.
	#[test]
	fn rounded_times_are_numeric() {
		let flagged = |flags| {
			seconds(CMTime {
				value: 1500,
				timescale: 1000,
				flags,
				epoch: 0,
			})
		};
		assert_eq!(flagged(CMTimeFlags::Valid), Some(1.5));
		assert_eq!(
			flagged(CMTimeFlags::Valid | CMTimeFlags::HasBeenRounded),
			Some(1.5)
		);
		assert_eq!(flagged(CMTimeFlags::Valid | CMTimeFlags::Indefinite), None);
		assert_eq!(
			flagged(CMTimeFlags::Valid | CMTimeFlags::PositiveInfinity),
			None
		);
		assert_eq!(flagged(CMTimeFlags(0)), None);
	}
}
