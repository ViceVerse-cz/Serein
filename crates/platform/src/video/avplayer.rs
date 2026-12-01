//! The macOS system lane for inline attachments: `AVPlayer` demuxes, decodes, keeps audio and
//! video in sync and plays the audio; pictures are pulled from an `AVPlayerItemVideoOutput`
//! as IOSurface-backed NV12 [`Surface`]s, which the Metal renderer samples without a copy.
//!
//! The asset is addressed by a private URL scheme that names nothing. AVFoundation asks the
//! resource loader delegate for byte ranges and every byte comes from the caller's anonymous
//! [`ReadSeek`] stream, so no service URL or account token ever reaches AVFoundation.
//!
//! Threads. A [`Player`] is neither `Send` nor `Sync`: it is opened, driven and dropped on one
//! thread. AVFoundation asks for bytes on the loader's own serial dispatch queue, which only
//! queues the request; one loader thread owns the stream and answers the queued requests in
//! turn, a bounded chunk at a time, so no request waits for another to finish. Loading
//! requests may be answered from any thread. objc2 marks `AVPlayer` and `AVPlayerItem` as
//! main-thread-only because their Swift interface is `@MainActor`; the Objective-C classes
//! guard their state on internal queues and are used here from the owning thread only, never
//! concurrently. Nothing here observes key-value changes: the owner polls. `AVPlayer` still
//! moves its own state forward through the main queue, so the process's main thread has to
//! be running its run loop, as the app's event loop does; without one an item never
//! becomes ready and [`Player::status`] stays [`Status::Loading`].
//!
//! Colour. The output asks for 8-bit BT.709 video-range NV12. AVFoundation converts every
//! source to that, which tone-maps HDR (PQ/HLG, BT.2020) pictures to SDR itself; the result
//! of that mapping is the system's and is not verified here.
#![allow(unsafe_code)]

use super::{INVALID, MAX_SECONDS, ReadSeek, Surface, TOO_LONG, UNSUPPORTED};
use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchRetained};
use objc2::{
	AnyThread, DefinedClass, MainThreadMarker, Message, define_class, msg_send,
	rc::{Retained, autoreleasepool},
	runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject},
};
use objc2_av_foundation::{
	AVAssetResourceLoader, AVAssetResourceLoaderDelegate, AVAssetResourceLoadingRequest,
	AVAssetTrack, AVAsynchronousKeyValueLoading, AVKeyValueStatus, AVMediaTypeVideo, AVPlayer,
	AVPlayerActionAtItemEnd, AVPlayerItem, AVPlayerItemStatus, AVPlayerItemVideoOutput,
	AVPlayerStatus, AVPlayerTimeControlStatus, AVURLAsset, AVVideoColorPrimaries_ITU_R_709_2,
	AVVideoColorPrimariesKey, AVVideoColorPropertiesKey, AVVideoTransferFunction_ITU_R_709_2,
	AVVideoTransferFunctionKey, AVVideoYCbCrMatrix_ITU_R_709_2, AVVideoYCbCrMatrixKey,
};
use objc2_core_media::{CMTime, CMTimeFlags};
use objc2_core_video::{
	kCVPixelBufferHeightKey, kCVPixelBufferIOSurfacePropertiesKey,
	kCVPixelBufferMetalCompatibilityKey, kCVPixelBufferPixelFormatTypeKey, kCVPixelBufferWidthKey,
	kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
};
use objc2_foundation::{NSArray, NSData, NSDictionary, NSError, NSNumber, NSString, NSURL};
use std::{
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
/// Loading requests held at once. AVFoundation keeps a handful open; more are refused.
const MAX_REQUESTS: usize = 16;
/// Longest wait for the container header to load, including the stream's own reads.
const OPEN_TIMEOUT: Duration = Duration::from_secs(30);
/// Seeks while scrubbing may land this far from the target if a keyframe is there.
const SCRUB_TOLERANCE: f64 = 0.25;
/// Ticks per second for times handed to AVFoundation.
const TIMESCALE: i32 = 60_000;

/// What the first box says the file is; AVFoundation is told, it does not guess.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Container {
	Mpeg4,
	QuickTime,
	M4v,
}

impl Container {
	/// `head` is the start of the file. Anything that is not an ISO base media or QuickTime
	/// file is refused before AVFoundation is involved.
	fn sniff(head: &[u8], content_type: Option<&str>) -> Option<Self> {
		let kind = head.get(4..8)?;
		if kind == b"ftyp" {
			return Some(match head.get(8..12)? {
				b"qt  " => Self::QuickTime,
				b"M4V " | b"M4VH" | b"M4VP" => Self::M4v,
				// A generic brand says little; the attachment's declared type may say more.
				_ => match content_type {
					Some("video/quicktime") => Self::QuickTime,
					Some("video/x-m4v") => Self::M4v,
					_ => Self::Mpeg4,
				},
			});
		}
		// QuickTime files older than `ftyp` start with one of these atoms.
		[b"moov", b"mdat", b"wide", b"free", b"skip", b"pnot"]
			.iter()
			.any(|atom| kind == *atom)
			.then_some(Self::QuickTime)
	}

	/// Uniform type identifier and the extension of the private URL.
	fn names(self) -> (&'static str, &'static str) {
		match self {
			Self::Mpeg4 => ("public.mpeg-4", "mp4"),
			Self::QuickTime => ("com.apple.quicktime-movie", "mov"),
			Self::M4v => ("com.apple.m4v-video", "m4v"),
		}
	}
}

/// One byte range AVFoundation is waiting for.
struct Pending {
	request: Retained<AVAssetResourceLoadingRequest>,
	/// Next byte to hand over.
	offset: u64,
	/// One past the last byte asked for, never beyond the stream's length.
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
			let (Ok(offset), Ok(length)) = (
				u64::try_from(data.requestedOffset()),
				u64::try_from(data.requestedLength()),
			) else {
				return false;
			};
			if offset > shared.len {
				return false;
			}
			let end = if data.requestsAllDataToEndOfResource() {
				shared.len
			} else {
				offset.saturating_add(length).min(shared.len)
			};
			let Ok(mut queue) = shared.queue.lock() else {
				return false;
			};
			if queue.stopped || queue.requests.len() >= MAX_REQUESTS {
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

/// The loader thread: answers the queued requests in turn, one bounded chunk each, until the
/// player stops it. It owns the stream, so the stream is released when this returns.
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
				if let Some(pending) = queue.requests.pop_front() {
					break pending;
				}
				let Ok(woken) = shared.wake.wait(queue) else {
					return;
				};
				queue = woken;
			}
		};
		// Responses and errors are autoreleased by AVFoundation; this thread has no pool.
		let again = autoreleasepool(|_| {
			// SAFETY: The request is retained and only this thread answers it.
			unsafe {
				if pending.request.isCancelled() || pending.request.isFinished() {
					return false;
				}
				if pending.offset >= pending.end {
					pending.request.finishLoading();
					return false;
				}
				let count = (pending.end - pending.offset).min(CHUNK as u64) as usize;
				if read_at(source.as_mut(), pending.offset, &mut buffer[..count]).is_err() {
					if let Ok(mut queue) = shared.queue.lock() {
						queue.failed = true;
					}
					let error = NSError::new(-1, &NSString::from_str("SereinVideoSource"));
					pending.request.finishLoadingWithError(Some(&error));
					return false;
				}
				if pending.request.isCancelled() {
					return false;
				}
				if let Some(data) = pending.request.dataRequest() {
					data.respondWithData(&NSData::with_bytes(&buffer[..count]));
				}
				pending.offset += count as u64;
				if pending.offset >= pending.end {
					pending.request.finishLoading();
					return false;
				}
				true
			}
		});
		if again && let Ok(mut queue) = shared.queue.lock() {
			// Behind the others, so several open ranges advance together.
			queue.requests.push_back(pending);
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

/// One attachment in an `AVPlayer`. See the module documentation for threading.
// Field order: the player lets go of the item and output before the loader stops.
pub struct Player {
	player: Retained<AVPlayer>,
	item: Retained<AVPlayerItem>,
	output: Retained<AVPlayerItemVideoOutput>,
	loader: Loader,
	duration: f64,
	display_size: (u32, u32),
	frame_rate: f32,
	rotation: u16,
}

impl Player {
	/// Opens `len` bytes of `source` and waits, bounded and until `cancelled`, for the
	/// header to load. [`UNSUPPORTED`] and [`INVALID`] mean AVFoundation cannot play this
	/// file; another decoder may. `content_type` is the attachment's declared MIME type.
	pub fn open(
		mut source: Box<dyn ReadSeek>,
		len: u64,
		content_type: Option<&str>,
		cancelled: &AtomicBool,
	) -> Result<Self, &'static str> {
		let mut head = [0; 12];
		if len < head.len() as u64 {
			return Err(INVALID);
		}
		read_at(source.as_mut(), 0, &mut head).map_err(|_| SOURCE_FAILED)?;
		let (content_type, extension) = Container::sniff(&head, content_type)
			.ok_or(UNSUPPORTED)?
			.names();
		let shared = Arc::new(Shared {
			len,
			content_type,
			queue: Mutex::default(),
			wake: Condvar::new(),
		});
		let served = shared.clone();
		std::thread::Builder::new()
			.name("serein-video-loader".into())
			.spawn(move || serve(&served, source))
			.map_err(|_| UNSUPPORTED)?;
		autoreleasepool(|_| Self::open_asset(shared, extension, cancelled))
	}

	fn open_asset(
		shared: Arc<Shared>,
		extension: &str,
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
		let keys = ["tracks", "duration", "playable"].map(NSString::from_str);
		let loaded = Arc::new((Mutex::new(false), Condvar::new()));
		let signal = loaded.clone();
		let handler = RcBlock::new(move || {
			if let Ok(mut done) = signal.0.lock() {
				*done = true;
			}
			signal.1.notify_all();
		});
		// SAFETY: The keys are property names of `AVAsset`; the block is copied by the callee.
		unsafe {
			loader
				.asset
				.loadValuesAsynchronouslyForKeys_completionHandler(
					&NSArray::from_retained_slice(&keys),
					Some(&handler),
				);
		}
		let deadline = Instant::now() + OPEN_TIMEOUT;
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
			let status: AVKeyValueStatus = unsafe {
				msg_send![&*loader.asset, statusOfValueForKey: &**key, error: Some(&mut error)]
			};
			if status != AVKeyValueStatus::Loaded {
				return Err(loader.failure(error.as_deref()));
			}
		}
		// SAFETY: The values read below were loaded above, so none of these block; the
		// video output's settings are the documented pixel buffer and colour keys.
		unsafe {
			#[allow(deprecated)]
			let tracks = loader
				.asset
				.tracksWithMediaType(AVMediaTypeVideo.ok_or(UNSUPPORTED)?);
			let track: Retained<AVAssetTrack> = tracks.firstObject().ok_or(UNSUPPORTED)?;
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
			let output = video_output((fitted != coded).then_some(fitted))?;
			// SAFETY: See the module documentation: the marker stands for the one thread
			// that owns this player, which is what the Objective-C classes require.
			let owner = MainThreadMarker::new_unchecked();
			let item = AVPlayerItem::playerItemWithAsset(&loader.asset, owner);
			item.addOutput(&output);
			let player = AVPlayer::playerWithPlayerItem(Some(&item), owner);
			player.setActionAtItemEnd(AVPlayerActionAtItemEnd::Pause);
			// A private attachment is not offered to AirPlay receivers.
			player.setAllowsExternalPlayback(false);
			Ok(Self {
				player,
				item,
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
			})
		}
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
		// SAFETY: A plain message on the owning thread.
		unsafe { self.player.play() };
	}

	pub fn pause(&self) {
		// SAFETY: A plain message on the owning thread.
		unsafe { self.player.pause() };
	}

	/// Linear gain from 0 (silent) to 1.
	pub fn set_volume(&self, volume: f32) {
		let volume = if volume.is_finite() {
			volume.clamp(0.0, 1.0)
		} else {
			0.0
		};
		// SAFETY: A plain message on the owning thread.
		unsafe { self.player.setVolume(volume) };
	}

	/// Moves to `seconds`, replacing any seek still under way. A `precise` seek shows the
	/// picture at exactly that time; otherwise a keyframe within [`SCRUB_TOLERANCE`] is
	/// taken when there is one, which is quicker while scrubbing.
	pub fn seek(&self, seconds: f64, precise: bool) {
		if !seconds.is_finite() {
			return;
		}
		let tolerance = time(if precise { 0.0 } else { SCRUB_TOLERANCE });
		// SAFETY: Valid times on the owning thread.
		unsafe {
			self.player.seekToTime_toleranceBefore_toleranceAfter(
				time(seconds.clamp(0.0, self.duration)),
				tolerance,
				tolerance,
			);
		}
	}

	/// Seconds of media played; follows a seek at once.
	pub fn position(&self) -> f64 {
		// SAFETY: A plain accessor on the owning thread.
		seconds(unsafe { self.player.currentTime() })
			.unwrap_or(0.0)
			.clamp(0.0, self.duration)
	}

	pub fn status(&self) -> Status {
		if self.loader.shared.failed() {
			return Status::Failed(SOURCE_FAILED);
		}
		autoreleasepool(|_| {
			// SAFETY: Plain accessors on the owning thread.
			unsafe {
				if self.item.status() == AVPlayerItemStatus::Failed {
					return Status::Failed(self.loader.failure(self.item.error().as_deref()));
				}
				if self.player.status() == AVPlayerStatus::Failed {
					return Status::Failed(self.loader.failure(self.player.error().as_deref()));
				}
				let control = self.player.timeControlStatus();
				if control == AVPlayerTimeControlStatus::Playing {
					Status::Playing
				} else if control == AVPlayerTimeControlStatus::WaitingToPlayAtSpecifiedRate {
					Status::Loading
				} else if self.position() >= self.duration - END_SLACK.min(self.duration / 2.0) {
					Status::Ended
				} else {
					Status::Paused
				}
			}
		})
	}

	/// The picture due `lead` seconds from now, with its media time, if it is one this has
	/// not handed out yet. Paused and after a seek, that is the picture at the position.
	pub fn frame(&self, lead: f64) -> Result<Option<(f64, Surface)>, &'static str> {
		autoreleasepool(|_| {
			// SAFETY: The output's accessors may be called on any thread; `shown` is a valid
			// out-pointer for the call.
			unsafe {
				let Some(now) = seconds(self.player.currentTime()) else {
					return Ok(None);
				};
				let due = time(now + lead.clamp(0.0, 1.0));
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
				Ok(Some((seconds(shown).unwrap_or(now), surface)))
			}
		})
	}
}

impl Drop for Player {
	fn drop(&mut self) {
		// SAFETY: Plain messages on the owning thread; the item leaves the player before
		// the loader (dropped next) stops answering it.
		autoreleasepool(|_| unsafe {
			self.player.pause();
			self.item.removeOutput(&self.output);
			self.player.replaceCurrentItemWithPlayerItem(None);
		});
	}
}

impl Loader {
	/// The message for a failed load or item. A stream that failed explains every other
	/// failure; damaged media is told apart from media the system has no decoder for.
	fn failure(&self, error: Option<&NSError>) -> &'static str {
		/// `AVErrorDecodeFailed` and `AVErrorFileFailedToParse`.
		const DAMAGED: [isize; 2] = [-11821, -11829];
		if self.shared.failed() {
			SOURCE_FAILED
		} else if error.is_some_and(|error| DAMAGED.contains(&error.code())) {
			INVALID
		} else {
			UNSUPPORTED
		}
	}
}

/// How close to the end a stopped player counts as ended.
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
	(time.flags == CMTimeFlags::Valid && time.timescale > 0)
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

/// An output of 8-bit BT.709 video-range NV12 IOSurfaces a Metal device can sample, scaled
/// to `size` when the source is larger than the playback surface.
fn video_output(
	size: Option<(u32, u32)>,
) -> Result<Retained<AVPlayerItemVideoOutput>, &'static str> {
	// SAFETY: The statics are constant strings of the frameworks; the dictionaries hold
	// the value types their keys document.
	unsafe {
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
		let format = NSNumber::new_u32(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange);
		let surface = NSDictionary::<NSString, AnyObject>::new();
		let yes = NSNumber::new_bool(true);
		let mut keys: Vec<&NSString> = vec![
			kCVPixelBufferPixelFormatTypeKey.as_ref(),
			kCVPixelBufferIOSurfacePropertiesKey.as_ref(),
			kCVPixelBufferMetalCompatibilityKey.as_ref(),
			color_key,
		];
		let mut values: Vec<&AnyObject> = vec![&format, &surface, &yes, &color];
		let scaled =
			size.map(|(width, height)| (NSNumber::new_u32(width), NSNumber::new_u32(height)));
		if let Some((width, height)) = &scaled {
			keys.extend([
				AsRef::<NSString>::as_ref(kCVPixelBufferWidthKey),
				kCVPixelBufferHeightKey.as_ref(),
			]);
			values.extend([&**width as &AnyObject, &**height]);
		}
		let settings = NSDictionary::<NSString, AnyObject>::from_slices(&keys, &values);
		Ok(AVPlayerItemVideoOutput::initWithOutputSettings(
			AVPlayerItemVideoOutput::alloc(),
			Some(&settings),
		))
	}
}
