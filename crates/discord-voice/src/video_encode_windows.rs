//! Bounded Media Foundation hardware H.264/AV1 encoder for Windows screen sharing and camera video.
#![allow(unsafe_code)]

use super::{Config, Profile};
use crate::screen::i420_to_nv12;
use std::{
	marker::PhantomData,
	rc::Rc,
	time::{Duration, Instant},
};
use windows::{
	Win32::{
		Media::MediaFoundation::*,
		System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize},
		System::Variant::VARIANT,
	},
	core::Interface,
};

const UNAVAILABLE: &str = "Windows hardware video encoding is unavailable";
const FAILED: &str = "Windows hardware video encoding failed";

#[derive(Clone, Copy, PartialEq, Eq)]
enum OutputCodec {
	H264,
	Av1,
}

struct Runtime(PhantomData<Rc<()>>);

impl Runtime {
	fn open() -> Result<Self, &'static str> {
		// SAFETY: The screen encoder owns this worker thread and balances both calls in Drop.
		unsafe {
			CoInitializeEx(None, COINIT_MULTITHREADED)
				.ok()
				.map_err(|_| UNAVAILABLE)?;
			if MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET).is_err() {
				CoUninitialize();
				return Err(UNAVAILABLE);
			}
		}
		Ok(Self(PhantomData))
	}
}

impl Drop for Runtime {
	fn drop(&mut self) {
		// SAFETY: Balanced with Runtime::open on the same worker thread.
		unsafe {
			let _ = MFShutdown();
			CoUninitialize();
		}
	}
}

pub(crate) struct Encoder {
	transform: IMFTransform,
	events: IMFMediaEventGenerator,
	codec: ICodecAPI,
	output_codec: OutputCodec,
	_activate: Activated,
	_runtime: Runtime,
	frame: i64,
	duration: i64,
	need_input: usize,
	have_output: usize,
	provides_samples: bool,
	max_bytes: usize,
	max_buffer_bytes: usize,
}

struct Activated(IMFActivate);

impl Drop for Activated {
	fn drop(&mut self) {
		// SAFETY: The activation and its object stay on the Media Foundation worker.
		unsafe {
			let _ = self.0.ShutdownObject();
		}
	}
}

impl Encoder {
	pub(crate) fn new(config: Config) -> Result<Self, &'static str> {
		Self::new_with_output(config, MFVideoFormat_H264, OutputCodec::H264)
	}

	/// Reuse Media Foundation's bounded MFT path instead of adding a separate AMF/FFmpeg
	/// native dependency and build stack.
	pub(crate) fn new_av1(config: Config) -> Result<Self, &'static str> {
		Self::new_with_output(config, MFVideoFormat_AV1, OutputCodec::Av1)
	}

	fn new_with_output(
		config: Config,
		output_subtype: windows::core::GUID,
		output_codec: OutputCodec,
	) -> Result<Self, &'static str> {
		let runtime = Runtime::open()?;
		// SAFETY: Media Foundation owns returned COM objects; the activation array is cleared
		// before its CoTaskMem allocation is released.
		unsafe {
			let activate = Activated(hardware_encoder(output_subtype)?);
			let transform: IMFTransform = activate.0.ActivateObject().map_err(|_| UNAVAILABLE)?;
			let attributes = transform.GetAttributes().map_err(|_| UNAVAILABLE)?;
			if attributes.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) == 0 {
				return Err(UNAVAILABLE);
			}
			attributes
				.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)
				.map_err(|_| UNAVAILABLE)?;
			let _ = attributes.SetUINT32(&MF_LOW_LATENCY, 1);
			let codec: ICodecAPI = transform.cast().map_err(|_| UNAVAILABLE)?;
			let _ = codec.SetValue(&CODECAPI_AVLowLatencyMode, &VARIANT::from(true));
			// Request peak-constrained VBR for both output formats. On AMD's H.264 MFT, strict
			// CBR padded every picture with filler NAL units and let IDRs overshoot the buffer,
			// driving packet loss and repeated keyframe requests. VBR avoids that observed
			// H.264 behavior and leaves headroom for viewer-requested keyframes.
			let _ = codec.SetValue(
				&CODECAPI_AVEncCommonRateControlMode,
				&VARIANT::from(eAVEncCommonRateControlMode_PeakConstrainedVBR.0 as u32),
			);
			let _ = rate(&codec, config.bit_rate);
			let _ = codec.SetValue(
				&CODECAPI_AVEncCommonBufferSize,
				&VARIANT::from(buffer_bytes(config.bit_rate)),
			);
			let _ = codec.SetValue(
				&CODECAPI_AVEncCommonQualityVsSpeed,
				&VARIANT::from(QUALITY_VS_SPEED),
			);
			let _ = codec.SetValue(
				&CODECAPI_AVEncMPVDefaultBPictureCount,
				&VARIANT::from(0_u32),
			);
			let _ = codec.SetValue(
				&CODECAPI_AVEncMPVGOPSize,
				&VARIANT::from(config.fps.saturating_mul(keyframe_seconds(config.profile))),
			);

			let output = video_type(config, output_subtype)?;
			output
				.SetUINT32(&MF_MT_AVG_BITRATE, config.bit_rate)
				.map_err(|_| UNAVAILABLE)?;
			if output_codec == OutputCodec::H264 {
				// Advisory: an encoder that rejects the attribute keeps its own default profile.
				let _ = output.SetUINT32(
					&MF_MT_MPEG2_PROFILE,
					match config.profile {
						Profile::Baseline => eAVEncH264VProfile_Base.0 as u32,
						Profile::Main => eAVEncH264VProfile_Main.0 as u32,
					},
				);
			}
			transform
				.SetOutputType(0, &output, 0)
				.map_err(|_| UNAVAILABLE)?;

			let input = video_type(config, MFVideoFormat_NV12)?;
			input
				.SetUINT32(&MF_MT_DEFAULT_STRIDE, config.width)
				.map_err(|_| UNAVAILABLE)?;
			transform
				.SetInputType(0, &input, 0)
				.map_err(|_| UNAVAILABLE)?;

			let info = transform.GetOutputStreamInfo(0).map_err(|_| UNAVAILABLE)?;
			// cbSize is minimum output-buffer capacity, not the encoded sample length.
			// Permit a bounded raw-picture-sized allocation while keeping the transport's
			// compressed frame cap enforced by sample_bytes after ProcessOutput.
			let max_buffer_bytes = (config.width as usize)
				.checked_mul(config.height as usize)
				.and_then(|pixels| pixels.checked_mul(4))
				.filter(|bytes| *bytes <= crate::screen::MAX_RAW_BYTES)
				.ok_or(UNAVAILABLE)?
				.max(config.max_bytes);
			let provides_samples = info.dwFlags
				& (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32
					| MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0 as u32)
				!= 0;
			if !provides_samples {
				output_buffer_size(&info, max_buffer_bytes)?;
			}
			let events = transform.cast().map_err(|_| UNAVAILABLE)?;
			transform
				.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)
				.map_err(|_| UNAVAILABLE)?;
			transform
				.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)
				.map_err(|_| UNAVAILABLE)?;
			Ok(Self {
				transform,
				events,
				codec,
				output_codec,
				_activate: activate,
				_runtime: runtime,
				frame: 0,
				duration: 10_000_000 / i64::from(config.fps),
				max_bytes: config.max_bytes,
				max_buffer_bytes,
				need_input: 0,
				have_output: 0,
				provides_samples,
			})
		}
	}

	pub(crate) fn probe_av1() -> bool {
		let (width, height) = (320_u32, 240_u32);
		let config = Config {
			width,
			height,
			fps: 30,
			bit_rate: 500_000,
			max_bytes: 256 * 1024,
			profile: Profile::Main,
		};
		let Ok(mut encoder) = Self::new_av1(config) else {
			return false;
		};
		let length = (width * height * 3 / 2) as usize;
		encoder
			.encode_with(length, true, |picture| {
				let (luma, chroma) = picture.split_at_mut((width * height) as usize);
				luma.fill(16);
				chroma.fill(128);
				Ok(())
			})
			.is_ok_and(|(_, keyframe)| keyframe)
	}

	pub(crate) fn set_bitrate(&mut self, bitrate: u32) -> Result<(), &'static str> {
		// SAFETY: Dynamic codec control stays on the encoder's owning worker.
		unsafe { rate(&self.codec, bitrate).map_err(|_| FAILED) }
	}

	pub(crate) fn encode(
		&mut self,
		y: &[u8],
		u: &[u8],
		v: &[u8],
		force_keyframe: bool,
	) -> Result<(Vec<u8>, bool), &'static str> {
		let length = y
			.len()
			.checked_add(u.len())
			.and_then(|length| length.checked_add(v.len()))
			.filter(|_| u.len() == v.len() && y.len() == u.len() * 4)
			.ok_or(FAILED)?;
		self.encode_with(length, force_keyframe, |picture| {
			i420_to_nv12(y, u, v, picture)
		})
	}

	/// Encode one `length`-byte NV12 picture that `fill` writes into the native buffer.
	pub(crate) fn encode_with(
		&mut self,
		length: usize,
		force_keyframe: bool,
		fill: impl FnOnce(&mut [u8]) -> Result<(), &'static str>,
	) -> Result<(Vec<u8>, bool), &'static str> {
		self.wait_for_input()?;
		if force_keyframe {
			// SAFETY: Codec control is called on the owning worker before this input sample.
			unsafe {
				self.codec
					// Microsoft specifies ULONG (VT_UI4), not VARIANT_BOOL. A rejected
					// command otherwise silently sends camera and screen share to software.
					.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &force_keyframe_value())
					.map_err(|_| FAILED)?;
			}
		}
		// SAFETY: The allocation is exactly the validated NV12 size; Lock is balanced by Unlock.
		unsafe {
			let native_length = u32::try_from(length).map_err(|_| FAILED)?;
			let buffer = MFCreateMemoryBuffer(native_length).map_err(|_| FAILED)?;
			let mut data = std::ptr::null_mut();
			let mut capacity = 0;
			buffer
				.Lock(&mut data, Some(&mut capacity), None)
				.map_err(|_| FAILED)?;
			if data.is_null() || capacity < native_length {
				let _ = buffer.Unlock();
				return Err(FAILED);
			}
			let destination = std::slice::from_raw_parts_mut(data, length);
			if fill(destination).is_err() {
				let _ = buffer.Unlock();
				return Err(FAILED);
			}
			buffer.Unlock().map_err(|_| FAILED)?;
			buffer.SetCurrentLength(native_length).map_err(|_| FAILED)?;
			let sample = MFCreateSample().map_err(|_| FAILED)?;
			sample.AddBuffer(&buffer).map_err(|_| FAILED)?;
			sample
				.SetSampleTime(self.frame * self.duration)
				.map_err(|_| FAILED)?;
			sample
				.SetSampleDuration(self.duration)
				.map_err(|_| FAILED)?;
			self.frame += 1;
			self.transform
				.ProcessInput(0, &sample, 0)
				.map_err(|_| FAILED)?;
		}
		self.wait_for_output()?;
		self.take_output()
	}

	fn wait_for_input(&mut self) -> Result<(), &'static str> {
		self.wait_until(|encoder| encoder.need_input != 0)?;
		self.need_input -= 1;
		Ok(())
	}

	fn wait_for_output(&mut self) -> Result<(), &'static str> {
		self.wait_until(|encoder| encoder.have_output != 0)?;
		self.have_output -= 1;
		Ok(())
	}

	fn wait_until(&mut self, ready: impl Fn(&Self) -> bool) -> Result<(), &'static str> {
		let deadline = Instant::now() + Duration::from_millis(250);
		while !ready(self) {
			// SAFETY: Event polling stays on the worker that owns this MFT.
			let event = unsafe { self.events.GetEvent(MF_EVENT_FLAG_NO_WAIT) };
			match event {
				Ok(event) => unsafe {
					if event.GetStatus().map_err(|_| FAILED)?.is_err() {
						return Err(FAILED);
					}
					match event.GetType().map_err(|_| FAILED)? as i32 {
						kind if kind == METransformNeedInput.0 => self.need_input += 1,
						kind if kind == METransformHaveOutput.0 => self.have_output += 1,
						kind if kind == MEError.0 => return Err(FAILED),
						_ => {}
					}
				},
				Err(error) if error.code() == MF_E_NO_EVENTS_AVAILABLE => {
					if Instant::now() >= deadline {
						return Err(FAILED);
					}
					std::thread::sleep(Duration::from_millis(1));
				}
				Err(_) => return Err(FAILED),
			}
		}
		Ok(())
	}

	fn take_output(&self) -> Result<(Vec<u8>, bool), &'static str> {
		// SAFETY: The output struct is fully initialized. We take ownership of either the
		// transform-provided sample or our cloned sample before releasing its native fields.
		unsafe {
			let own = if self.provides_samples {
				None
			} else {
				let info = self.transform.GetOutputStreamInfo(0).map_err(|_| FAILED)?;
				let size = output_buffer_size(&info, self.max_buffer_bytes)?;
				let buffer = MFCreateMemoryBuffer(size).map_err(|_| FAILED)?;
				let sample = MFCreateSample().map_err(|_| FAILED)?;
				sample.AddBuffer(&buffer).map_err(|_| FAILED)?;
				Some(sample)
			};
			let mut output = MFT_OUTPUT_DATA_BUFFER {
				dwStreamID: 0,
				pSample: std::mem::ManuallyDrop::new(own.clone()),
				dwStatus: 0,
				pEvents: std::mem::ManuallyDrop::new(None),
			};
			let mut status = 0;
			let result =
				self.transform
					.ProcessOutput(0, std::slice::from_mut(&mut output), &mut status);
			let sample = std::mem::ManuallyDrop::into_inner(output.pSample).or(own);
			drop(std::mem::ManuallyDrop::into_inner(output.pEvents));
			result.map_err(|_| FAILED)?;
			let sample = sample.ok_or(FAILED)?;
			let data = sample_bytes(&sample, self.max_bytes)?;
			let keyframe = match self.output_codec {
				OutputCodec::H264 => {
					crate::video::validate_source(&data).map_err(|_| FAILED)?;
					crate::video_receive::is_keyframe(&data)
				}
				OutputCodec::Av1 => crate::video_av1::validate_encoded(&data, self.max_bytes)
					.map(|info| info.keyframe)
					.ok_or(FAILED)?,
			};
			Ok((data, keyframe))
		}
	}
}

#[derive(Default)]
struct ProbeState {
	started: bool,
	result: Option<bool>,
}

struct ProbeCoordinator {
	state: std::sync::Mutex<ProbeState>,
	completed: std::sync::Condvar,
}

pub(crate) fn probe_av1_cached() -> bool {
	static PROBE: std::sync::LazyLock<ProbeCoordinator> =
		std::sync::LazyLock::new(|| ProbeCoordinator {
			state: std::sync::Mutex::new(ProbeState::default()),
			completed: std::sync::Condvar::new(),
		});
	let deadline = Instant::now() + Duration::from_secs(2);
	let coordinator = &*PROBE;
	let mut state = coordinator
		.state
		.lock()
		.unwrap_or_else(|poisoned| poisoned.into_inner());
	if let Some(result) = state.result {
		return result;
	}
	if !state.started {
		if Instant::now() >= deadline {
			// Cache the failure: a later caller must not start the probe after this one
			// already reported AV1 unavailable.
			state.result = Some(false);
			coordinator.completed.notify_all();
			return false;
		}
		state.started = true;
		let worker = coordinator;
		let spawned = std::thread::Builder::new()
			.name("av1-probe".to_owned())
			.spawn(move || {
				// The whole probe, including native initialization and teardown, runs here,
				// so a stall cannot hold the caller's thread.
				let result = std::panic::catch_unwind(Encoder::probe_av1).unwrap_or(false);
				let mut state = worker
					.state
					.lock()
					.unwrap_or_else(|poisoned| poisoned.into_inner());
				if state.result.is_none() {
					state.result = Some(result && Instant::now() < deadline);
					worker.completed.notify_all();
				}
			});
		if spawned.is_err() {
			state.result = Some(false);
			coordinator.completed.notify_all();
		}
	}
	loop {
		if let Some(result) = state.result {
			return result;
		}
		let remaining = deadline.saturating_duration_since(Instant::now());
		let timed_out = if remaining.is_zero() {
			true
		} else {
			let (next, timeout) = coordinator
				.completed
				.wait_timeout(state, remaining)
				.unwrap_or_else(|poisoned| poisoned.into_inner());
			state = next;
			timeout.timed_out() && state.result.is_none()
		};
		if timed_out {
			// One cached failure for every caller, and a late success cannot replace it.
			state.result = Some(false);
			coordinator.completed.notify_all();
			return false;
		}
	}
}

/// Seconds between periodic keyframes. Screen sharing (the only Main-profile caller) keeps a
/// rare safety refresh: viewers request keyframes on join and on loss, and every periodic
/// keyframe is a burst the pacer must absorb. The camera keeps its documented cadence.
const SCREEN_KEYFRAME_SECONDS: u32 = 10;

fn keyframe_seconds(profile: Profile) -> u32 {
	match profile {
		Profile::Main => SCREEN_KEYFRAME_SECONDS,
		Profile::Baseline => 2,
	}
}

/// Leans toward quality: 0–33 is the speed preset, 34–66 balanced and 67–100 quality on
/// AMD's MFT. One 1080p60 stream leaves a dedicated encoder block plenty of headroom.
const QUALITY_VS_SPEED: u32 = 70;

/// Short-term peak above the mean. Bounds transport bursts while a keyframe or scene change
/// spends the buffer.
fn peak_bits(bitrate: u32) -> u32 {
	bitrate.saturating_add(bitrate / 2)
}

/// Rate-control (HRD) buffer: 250 ms at the mean rate. H.264 takes this in bytes, not bits.
/// Advisory; AMD's MFT ignores it, so the encoder cannot bound a single IDR and only rare
/// keyframes keep bursts infrequent.
fn buffer_bytes(bitrate: u32) -> u32 {
	bitrate / 32
}

/// Mean and peak rate; only a rejected mean counts as failure. A rejected peak write keeps
/// the encoder's previous peak, which after a live change can stay above the new mean's
/// 1.5x: the mean still follows congestion, while reopening for the peak alone would cost an
/// IDR per rate change. AMD's MFT accepts a live peak and reads it back.
unsafe fn rate(codec: &ICodecAPI, bitrate: u32) -> windows::core::Result<()> {
	unsafe {
		codec.SetValue(&CODECAPI_AVEncCommonMeanBitRate, &VARIANT::from(bitrate))?;
		let _ = codec.SetValue(
			&CODECAPI_AVEncCommonMaxBitRate,
			&VARIANT::from(peak_bits(bitrate)),
		);
		Ok(())
	}
}

fn force_keyframe_value() -> VARIANT {
	VARIANT::from(1_u32)
}

fn output_buffer_size(info: &MFT_OUTPUT_STREAM_INFO, limit: usize) -> Result<u32, &'static str> {
	if info.cbSize == 0 || info.cbSize as usize > limit {
		return Err(FAILED);
	}
	Ok(info.cbSize)
}

impl Drop for Encoder {
	fn drop(&mut self) {
		// SAFETY: Stop immediately; unsent video is disposable and flushing avoids blocking teardown.
		unsafe {
			let _ = self.transform.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
			let _ = self
				.transform
				.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
		}
	}
}

unsafe fn hardware_encoder(
	output_subtype: windows::core::GUID,
) -> Result<IMFActivate, &'static str> {
	unsafe {
		let input = MFT_REGISTER_TYPE_INFO {
			guidMajorType: MFMediaType_Video,
			guidSubtype: MFVideoFormat_NV12,
		};
		let output = MFT_REGISTER_TYPE_INFO {
			guidMajorType: MFMediaType_Video,
			guidSubtype: output_subtype,
		};
		let mut entries = std::ptr::null_mut();
		let mut count = 0;
		MFTEnumEx(
			MFT_CATEGORY_VIDEO_ENCODER,
			MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_ASYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER,
			Some(&input),
			Some(&output),
			&mut entries,
			&mut count,
		)
		.map_err(|_| UNAVAILABLE)?;
		select_activation(entries, count)
	}
}

unsafe fn select_activation(
	entries: *mut Option<IMFActivate>,
	count: u32,
) -> Result<IMFActivate, &'static str> {
	unsafe {
		if entries.is_null() {
			return Err(UNAVAILABLE);
		}
		if count == 0 {
			CoTaskMemFree(Some(entries.cast()));
			return Err(UNAVAILABLE);
		}
		let entries_slice = std::slice::from_raw_parts_mut(entries, count as usize);
		let selected = entries_slice.first_mut().and_then(Option::take);
		for entry in entries_slice {
			*entry = None;
		}
		CoTaskMemFree(Some(entries.cast()));
		selected.ok_or(UNAVAILABLE)
	}
}

unsafe fn video_type(
	config: Config,
	subtype: windows::core::GUID,
) -> Result<IMFMediaType, &'static str> {
	unsafe {
		let media_type = MFCreateMediaType().map_err(|_| UNAVAILABLE)?;
		media_type
			.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
			.map_err(|_| UNAVAILABLE)?;
		media_type
			.SetGUID(&MF_MT_SUBTYPE, &subtype)
			.map_err(|_| UNAVAILABLE)?;
		media_type
			.SetUINT64(
				&MF_MT_FRAME_SIZE,
				(u64::from(config.width) << 32) | u64::from(config.height),
			)
			.map_err(|_| UNAVAILABLE)?;
		media_type
			.SetUINT64(&MF_MT_FRAME_RATE, u64::from(config.fps) << 32 | 1)
			.map_err(|_| UNAVAILABLE)?;
		media_type
			.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, 1_u64 << 32 | 1)
			.map_err(|_| UNAVAILABLE)?;
		media_type
			.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
			.map_err(|_| UNAVAILABLE)?;
		Ok(media_type)
	}
}

fn sample_bytes(sample: &IMFSample, max_bytes: usize) -> Result<Vec<u8>, &'static str> {
	// SAFETY: Length is bounded before allocation; Lock's pointer is borrowed until Unlock.
	unsafe {
		if sample.GetTotalLength().map_err(|_| FAILED)? as usize > max_bytes {
			return Err(FAILED);
		}
		let buffer = sample.ConvertToContiguousBuffer().map_err(|_| FAILED)?;
		let mut data = std::ptr::null_mut();
		let mut capacity = 0;
		let mut length = 0;
		buffer
			.Lock(&mut data, Some(&mut capacity), Some(&mut length))
			.map_err(|_| FAILED)?;
		let result = if data.is_null() || length > capacity || length as usize > max_bytes {
			Err(FAILED)
		} else {
			Ok(std::slice::from_raw_parts(data, length as usize).to_vec())
		};
		buffer.Unlock().map_err(|_| FAILED)?;
		result
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// Regression for AMD's MFT: in CBR it padded every picture with filler NAL units and
	/// sent an oversized IDR every two seconds, which drove a 720p30 share into a
	/// loss/keyframe loop. Encodes a synthetic desktop (static detail, a scroll, a scene cut).
	/// `cargo test --release -p discord-voice hardware_encoder_sends_no_filler -- --ignored --nocapture`
	#[test]
	#[ignore = "needs a hardware H.264 encoder"]
	fn hardware_encoder_sends_no_filler_or_periodic_keyframes() {
		let (width, height, fps) = (1280_u32, 720_u32, 30_u32);
		let bit_rate = 4_000_000;
		let config = Config {
			width,
			height,
			fps,
			bit_rate,
			max_bytes: crate::screen::MAX_ENCODED_BYTES,
			profile: Profile::Main,
		};
		let mut encoder = Encoder::new(config).expect("hardware encoder");
		let length = (width * height * 3 / 2) as usize;
		let (mut total, mut keyframes) = (0, Vec::new());
		let frames = (fps * SCREEN_KEYFRAME_SECONDS) as usize;
		for frame in 0..frames {
			let (data, keyframe) = encoder
				.encode_with(length, frame == 0, |picture| {
					let scroll = frame.clamp(60, 120) - 60;
					let seed: u32 = if frame >= 150 {
						0x2545_f491
					} else {
						0x85eb_ca6b
					};
					let (luma, chroma) = picture.split_at_mut((width * height) as usize);
					for (row, line) in luma.chunks_exact_mut(width as usize).enumerate() {
						let y = (row + scroll * 6) as u32;
						for (x, pixel) in line.iter_mut().enumerate() {
							let hash = (x as u32 / 3)
								.wrapping_mul(0x9e37_79b9)
								.wrapping_add((y / 2).wrapping_mul(seed));
							*pixel = if (hash >> 13) & 3 == 0 { 30 } else { 220 };
						}
					}
					chroma.fill(128);
					Ok(())
				})
				.unwrap_or_else(|error| panic!("frame {frame}: {error}"));
			assert!(
				!crate::video_codec::Codec::H264
					.nals(&data)
					.any(|nal| nal[0] & 31 == 12),
				"frame {frame} carries filler data"
			);
			if keyframe {
				keyframes.push((frame, data.len()));
			}
			total += data.len();
		}
		println!(
			"keyframes={keyframes:?} average={} kbps",
			total * 8 * fps as usize / frames / 1000
		);
		assert_eq!(keyframes.len(), 1, "only the requested IDR: {keyframes:?}");
	}

	#[test]
	#[ignore = "requires AMD Windows hardware with an AV1-capable Media Foundation MFT"]
	fn hardware_av1_encoder_emits_a_bounded_keyframe() {
		let (width, height) = (320_u32, 240_u32);
		let config = Config {
			width,
			height,
			fps: 30,
			bit_rate: 500_000,
			max_bytes: 256 * 1024,
			profile: Profile::Main,
		};
		let mut encoder = Encoder::new_av1(config).expect("AV1 hardware MFT");
		let length = (width * height * 3 / 2) as usize;
		let (data, keyframe) = encoder
			.encode_with(length, true, |picture| {
				let (luma, chroma) = picture.split_at_mut((width * height) as usize);
				luma.fill(16);
				chroma.fill(128);
				Ok(())
			})
			.expect("synthetic AV1 keyframe");
		assert!(keyframe);
		assert!(
			crate::video_av1::validate_encoded(&data, config.max_bytes)
				.is_some_and(|info| info.keyframe && info.sequence)
		);
	}

	#[test]
	fn larger_native_buffer_does_not_relax_encoded_sample_limit() {
		let _runtime = Runtime::open().unwrap();
		let limit = crate::camera::MAX_ENCODED_BYTES;
		// Synthetic memory only: no transform, GPU, capture device or transport.
		unsafe {
			let capacity = 640 * 480 * 3 / 2;
			assert!(capacity > limit);
			let buffer = MFCreateMemoryBuffer(capacity as u32).unwrap();
			let mut data = std::ptr::null_mut();
			buffer.Lock(&mut data, None, None).unwrap();
			std::ptr::write_bytes(data, 0x2a, capacity);
			buffer.Unlock().unwrap();
			buffer.SetCurrentLength(limit as u32).unwrap();
			let sample = MFCreateSample().unwrap();
			sample.AddBuffer(&buffer).unwrap();
			let encoded = sample_bytes(&sample, limit).unwrap();
			assert_eq!(encoded.len(), limit);
			assert!(encoded.iter().all(|&byte| byte == 0x2a));
			buffer.SetCurrentLength(limit as u32 + 1).unwrap();
			assert!(sample_bytes(&sample, limit).is_err());
		}

		{
			let mut info = MFT_OUTPUT_STREAM_INFO {
				dwFlags: 0,
				cbSize: 1280 * 720 * 3 / 2,
				cbAlignment: 0,
			};
			assert!(info.cbSize as usize > crate::camera::MAX_ENCODED_BYTES);
			assert_eq!(
				output_buffer_size(&info, 1280 * 720 * 4).unwrap(),
				info.cbSize
			);
			assert!(output_buffer_size(&info, 1024).is_err());
			info.cbSize = 0;
			assert!(output_buffer_size(&info, 1280 * 720 * 4).is_err());
			info.cbSize = u32::MAX;
			assert!(output_buffer_size(&info, 1280 * 720 * 4).is_err());
		}

		{
			let value = force_keyframe_value();
			assert_eq!(value.vt(), windows::Win32::System::Variant::VT_UI4);
			assert_eq!(u32::try_from(&value).unwrap(), 1);
		}
	}
	#[test]
	fn missing_av1_mft_activation_returns_unavailable() {
		let result = unsafe { select_activation(std::ptr::null_mut(), 0) };
		assert_eq!(result.err(), Some(UNAVAILABLE));
	}
	#[test]
	fn av1_mft_enumeration_failure_returns_unavailable_without_panicking() {
		let _runtime = Runtime::open().expect("Media Foundation runtime");
		if let Err(error) = unsafe { hardware_encoder(MFVideoFormat_AV1) } {
			assert_eq!(error, UNAVAILABLE);
		}
	}
}
