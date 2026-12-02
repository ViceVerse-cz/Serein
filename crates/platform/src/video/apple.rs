//! VideoToolbox for attachment video on macOS. [`Video`] is the decompression session the
//! owned lane feeds: it only ever receives individual compressed pictures plus their codec
//! configuration, never a URL or a file. [`Surface`] is a decoded picture left on its
//! IOSurface, which the system player's output hands over too.
#![allow(unsafe_code)]

use super::{Color, INVALID, Layout, MAX_BYTES, Matrix, Picture, UNSUPPORTED, picture::pack_plane};
use objc2_core_foundation::{
	CFArray, CFBoolean, CFData, CFDictionary, CFNumber, CFRetained, CFString, CFType,
	kCFBooleanTrue,
};
use objc2_core_media::{
	CMBlockBuffer, CMFormatDescription, CMSampleBuffer, CMSampleTimingInfo, CMTime, CMTimeFlags,
	CMVideoFormatDescriptionCreate, CMVideoFormatDescriptionCreateFromH264ParameterSets,
	CMVideoFormatDescriptionCreateFromHEVCParameterSets, kCMBlockBufferAssureMemoryNowFlag,
	kCMFormatDescriptionExtension_SampleDescriptionExtensionAtoms, kCMVideoCodecType_AV1,
};
use objc2_core_video::{
	CVImageBuffer, CVPixelBuffer, CVPixelBufferCreate, CVPixelBufferGetBaseAddressOfPlane,
	CVPixelBufferGetBytesPerRowOfPlane, CVPixelBufferGetHeight, CVPixelBufferGetHeightOfPlane,
	CVPixelBufferGetIOSurface, CVPixelBufferGetPixelFormatType, CVPixelBufferGetPlaneCount,
	CVPixelBufferGetWidth, CVPixelBufferGetWidthOfPlane, CVPixelBufferLockBaseAddress,
	CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress, kCVImageBufferYCbCrMatrix_ITU_R_601_4,
	kCVImageBufferYCbCrMatrix_ITU_R_709_2, kCVImageBufferYCbCrMatrix_ITU_R_2020,
	kCVImageBufferYCbCrMatrix_SMPTE_240M_1995, kCVImageBufferYCbCrMatrixKey,
	kCVPixelBufferIOSurfacePropertiesKey, kCVPixelBufferMetalCompatibilityKey,
	kCVPixelBufferPixelFormatTypeKey, kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
	kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
};
use objc2_metal::{
	MTLDevice, MTLPixelFormat, MTLTextureDescriptor, MTLTextureType, MTLTextureUsage,
};
use objc2_video_toolbox::{
	VTDecodeFrameFlags, VTDecodeInfoFlags, VTDecompressionOutputCallbackRecord,
	VTDecompressionSession, VTIsHardwareDecodeSupported, VTPixelTransferSession,
	VTRegisterSupplementalVideoDecoderIfAvailable, kVTVideoDecoderBadDataErr,
};
use std::{
	ffi::c_void,
	ptr::{NonNull, null, null_mut},
	sync::{Arc, Mutex},
};
pub(super) struct Decoded {
	/// Presentation time in video track ticks.
	pub(super) pts: i64,
	pub(super) picture: Held,
}

/// A decoded picture as the output callback keeps it.
pub(super) enum Held {
	Packed(Picture),
	Surface(Surface),
}

/// A decoded picture left on the decoder's own surface: bi-planar 4:2:0 in an IOSurface
/// that a Metal renderer samples in place, so the planes are never copied through memory.
/// Ask a [`Decoder`] for these with [`Decoder::surfaces`].
#[derive(Clone)]
pub struct Surface {
	pixels: CFRetained<CVPixelBuffer>,
	width: u32,
	height: u32,
	color: Color,
	rotation: u16,
}
// SAFETY: Core Video counts references atomically, and this type only reads the buffer.
// The decoder does not write a buffer again while a reference to it is held: its pool
// reuses a buffer only once every reference is gone.
unsafe impl Send for Surface {}
// SAFETY: As above; every method takes `&self` and only reads.
unsafe impl Sync for Surface {}

impl Surface {
	/// Keeps `image` if it is a bounded NV12 picture backed by an IOSurface.
	pub(super) fn new(image: &CVImageBuffer, rotation: u16) -> Option<Self> {
		let (width, height, color) = nv12_layout(image, super::check_dimensions).ok()?;
		CVPixelBufferGetIOSurface(Some(image))?;
		Some(Self {
			// SAFETY: `image` is a live Core Video buffer; this takes its own reference.
			pixels: unsafe { CFRetained::retain(NonNull::from(image)) },
			width,
			height,
			color,
			rotation,
		})
	}

	/// Coded size of the luma plane; the chroma plane is half of it, rounded up.
	pub fn size(&self) -> (u32, u32) {
		(self.width, self.height)
	}

	/// Size on screen, after [`Self::rotation`].
	pub fn display_size(&self) -> (u32, u32) {
		if matches!(self.rotation, 90 | 270) {
			(self.height, self.width)
		} else {
			(self.width, self.height)
		}
	}

	pub fn color(&self) -> Color {
		self.color
	}

	/// Clockwise quarter turns the display applies: 0, 90, 180 or 270.
	pub fn rotation(&self) -> u16 {
		self.rotation
	}

	/// Copies the planes into memory, for anything that cannot sample the surface.
	pub fn to_picture(&self) -> Result<Picture, &'static str> {
		// SAFETY: `pixels` is a live pixel buffer; the copy locks it and checks every bound.
		let mut picture = unsafe { copy_nv12(&self.pixels, super::check_dimensions) }?;
		picture.rotation = self.rotation;
		Ok(picture)
	}

	/// The luma (`R8Unorm`) and chroma (`Rg8Unorm`) planes as textures of `device` that
	/// alias the surface. `None` when `device` is not a Metal device or refuses the
	/// surface; [`Self::to_picture`] is the way out then. Each texture keeps the surface
	/// alive until the device has finished every command that reads it.
	pub fn textures(&self, device: &wgpu::Device) -> Option<[wgpu::Texture; 2]> {
		let surface = CVPixelBufferGetIOSurface(Some(&self.pixels))?;
		// SAFETY: The raw Metal device is used only to create textures, which leaves
		// every invariant wgpu keeps about its device untouched.
		let hal = unsafe { device.as_hal::<wgpu::hal::api::Metal>() }?;
		let chroma = (self.width.div_ceil(2), self.height.div_ceil(2));
		let plane = |index: usize, size: (u32, u32), raw_format, format| {
			// SAFETY: A plain 2D descriptor with a format and size the surface plane has.
			let descriptor = unsafe {
				MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
					raw_format,
					size.0 as usize,
					size.1 as usize,
					false,
				)
			};
			descriptor.setUsage(MTLTextureUsage::ShaderRead);
			let raw = hal.raw_device().newTextureWithDescriptor_iosurface_plane(
				&descriptor,
				&surface,
				index,
			)?;
			let keep = self.clone();
			// SAFETY: `raw` is a 2D texture with one layer and one mip level in `format`
			// and `size`, exactly as described to wgpu here and below. It comes from this
			// device, is fully written by the decoder, and is only ever sampled.
			unsafe {
				let texture = wgpu::hal::metal::Device::texture_from_raw(
					raw,
					format,
					MTLTextureType::Type2D,
					1,
					1,
					wgpu::hal::CopyExtent {
						width: size.0,
						height: size.1,
						depth: 1,
					},
					Some(Box::new(move || drop(keep))),
				);
				Some(device.create_texture_from_hal::<wgpu::hal::api::Metal>(
					texture,
					&wgpu::TextureDescriptor {
						label: Some("video-surface"),
						size: wgpu::Extent3d {
							width: size.0,
							height: size.1,
							depth_or_array_layers: 1,
						},
						mip_level_count: 1,
						sample_count: 1,
						dimension: wgpu::TextureDimension::D2,
						format,
						usage: wgpu::TextureUsages::TEXTURE_BINDING,
						view_formats: &[],
					},
					wgpu::TextureUses::RESOURCE,
				))
			}
		};
		Some([
			plane(
				0,
				(self.width, self.height),
				MTLPixelFormat::R8Unorm,
				wgpu::TextureFormat::R8Unorm,
			)?,
			plane(
				1,
				chroma,
				MTLPixelFormat::RG8Unorm,
				wgpu::TextureFormat::Rg8Unorm,
			)?,
		])
	}
}

/// The decoders' native bi-planar 4:2:0 outputs; VideoToolbox picks the stream's own range,
/// so no pixel transfer runs before the renderer converts colour.
pub(super) const NV12_FORMATS: [u32; 2] = [
	kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
	kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
];

/// Shared with the VideoToolbox output callback: decoded frames or the first failure.
struct Output {
	timescale: u32,
	rotation: u32,
	/// Hand pictures over as [`Surface`]s where the decoder's buffer allows it.
	surfaces: bool,
	frames: Vec<Decoded>,
	scaler: Option<Scaler>,
	error: Option<&'static str>,
}

/// One reusable, bounded native destination, serialized by Output's mutex.
struct Scaler {
	session: CFRetained<VTPixelTransferSession>,
	buffer: CFRetained<CVPixelBuffer>,
	size: (u32, u32),
	format: u32,
}
// SAFETY: Output's mutex serializes all transfer operations and teardown across callbacks.
unsafe impl Send for Scaler {}
impl Drop for Scaler {
	fn drop(&mut self) {
		// SAFETY: No callback can access this session while Output's mutex is held/dropped.
		unsafe { self.session.invalidate() };
	}
}
impl Scaler {
	fn new(size: (u32, u32), format: u32) -> Result<Self, &'static str> {
		let mut session = null_mut();
		let mut buffer = null_mut();
		// SAFETY: Initialized out pointers; successful create calls return owned references.
		unsafe {
			if VTPixelTransferSession::create(None, NonNull::from(&mut session)) != 0 {
				return Err(UNSUPPORTED);
			}
			let session = NonNull::new(session)
				.map(|p| CFRetained::from_raw(p))
				.ok_or(INVALID)?;
			if CVPixelBufferCreate(
				None,
				size.0 as usize,
				size.1 as usize,
				format,
				None,
				NonNull::from(&mut buffer),
			) != 0
			{
				return Err(UNSUPPORTED);
			}
			let buffer = NonNull::new(buffer)
				.map(|p| CFRetained::from_raw(p))
				.ok_or(INVALID)?;
			Ok(Self {
				session,
				buffer,
				size,
				format,
			})
		}
	}
}

pub(super) struct Session(pub(super) CFRetained<VTDecompressionSession>);
impl Drop for Session {
	fn drop(&mut self) {
		// SAFETY: Invalidate stops callbacks before the shared output slot is released.
		unsafe { self.0.invalidate() };
	}
}

/// One VideoToolbox decompression session and the pictures its callback has produced.
// Field order matters: the session must invalidate before `output` drops.
pub(super) struct Video {
	session: Session,
	format: CFRetained<CMFormatDescription>,
	output: Arc<Mutex<Output>>,
	timescale: i32,
}
// SAFETY: The session and format description are reference-counted Core Foundation objects
// that VideoToolbox allows on any thread; all use goes through `&self` calls that decode
// synchronously, and the shared output is behind a mutex.
unsafe impl Send for Video {}

impl Video {
	/// `timescale` is the tick rate of the times passed to [`Self::decode`]; `rotation` is
	/// stamped on every picture for the renderer to apply.
	pub(super) fn new(
		format: CFRetained<CMFormatDescription>,
		timescale: u32,
		rotation: u32,
	) -> Result<Self, &'static str> {
		let output = Arc::new(Mutex::new(Output {
			timescale,
			rotation,
			surfaces: false,
			frames: Vec::new(),
			scaler: None,
			error: None,
		}));
		let session = create_session(
			&format,
			Arc::as_ptr(&output).cast_mut().cast::<c_void>(),
			output_frame,
			&NV12_FORMATS,
			None,
		)?;
		Ok(Self {
			session,
			format,
			output,
			timescale: i32::try_from(timescale).map_err(|_| INVALID)?,
		})
	}

	/// Hand pictures over as [`Surface`]s where the decoder's buffer allows it.
	pub(super) fn surfaces(&self, enabled: bool) {
		if let Ok(mut output) = self.output.lock() {
			output.surfaces = enabled;
		}
	}

	/// Drops pictures decoded before a seek.
	pub(super) fn clear(&self) -> Result<(), &'static str> {
		self.output.lock().map_err(|_| INVALID)?.frames.clear();
		Ok(())
	}

	/// Moves the pictures decoded so far into `into`, or reports the first decode failure.
	pub(super) fn take(&self, into: &mut Vec<Decoded>) -> Result<(), &'static str> {
		let mut output = self.output.lock().map_err(|_| INVALID)?;
		if let Some(error) = output.error {
			return Err(error);
		}
		into.append(&mut output.frames);
		Ok(())
	}

	/// Decodes one compressed picture; its output is ready for [`Self::take`] on return.
	/// `dts` is `None` when the container records presentation times only.
	pub(super) fn decode(
		&self,
		bytes: &[u8],
		pts: i64,
		dts: Option<i64>,
	) -> Result<(), &'static str> {
		let timescale = self.timescale;
		let time = |value: i64| CMTime {
			value,
			timescale,
			flags: CMTimeFlags::Valid,
			epoch: 0,
		};
		let timing = CMSampleTimingInfo {
			duration: time(0),
			presentationTimeStamp: time(pts),
			decodeTimeStamp: dts.map_or(
				CMTime {
					value: 0,
					timescale: 0,
					flags: CMTimeFlags(0),
					epoch: 0,
				},
				time,
			),
		};
		// SAFETY: Every out-pointer refers to an initialized local. The block buffer owns a
		// private copy of the sample bytes, so `bytes` may drop after this function returns.
		unsafe {
			let mut block: *mut CMBlockBuffer = null_mut();
			let status = CMBlockBuffer::create_with_memory_block(
				None,
				null_mut(),
				bytes.len(),
				None,
				null(),
				0,
				bytes.len(),
				kCMBlockBufferAssureMemoryNowFlag,
				NonNull::from(&mut block),
			);
			let block = NonNull::new(block)
				.filter(|_| status == 0)
				.map(|ptr| CFRetained::from_raw(ptr))
				.ok_or(INVALID)?;
			if CMBlockBuffer::replace_data_bytes(
				NonNull::from(bytes).cast::<c_void>(),
				&block,
				0,
				bytes.len(),
			) != 0
			{
				return Err(INVALID);
			}
			let sizes = [bytes.len()];
			let mut sample: *mut CMSampleBuffer = null_mut();
			let status = CMSampleBuffer::create_ready(
				None,
				Some(&block),
				Some(&self.format),
				1,
				1,
				&timing,
				1,
				sizes.as_ptr(),
				NonNull::from(&mut sample),
			);
			let sample = NonNull::new(sample)
				.filter(|_| status == 0)
				.map(|ptr| CFRetained::from_raw(ptr))
				.ok_or(INVALID)?;
			let mut flags = VTDecodeInfoFlags(0);
			// Synchronous decode: the output callback runs before this call returns.
			let status =
				self.session
					.0
					.decode_frame(&sample, VTDecodeFrameFlags(0), null_mut(), &mut flags);
			match status {
				0 => Ok(()),
				status if status == kVTVideoDecoderBadDataErr => Err(INVALID),
				_ => Err(UNSUPPORTED),
			}
		}
	}
}

/// Whether VideoToolbox decodes AV1 in hardware; it has no software AV1 decoder.
pub(super) fn hardware_av1() -> bool {
	// SAFETY: A plain capability query taking a codec constant.
	unsafe { VTIsHardwareDecodeSupported(kCMVideoCodecType_AV1) }
}

/// A format description for a codec configured by one sample-description atom (`vpcC`,
/// `av1C`). Decoders VideoToolbox ships separately (VP9) are registered first.
pub(super) fn atom_format(
	codec: u32,
	width: u32,
	height: u32,
	atom: &str,
	record: &[u8],
) -> Result<CFRetained<CMFormatDescription>, &'static str> {
	let atoms = CFDictionary::<CFString, CFType>::from_slices(
		&[&*CFString::from_str(atom)],
		&[CFData::from_bytes(record).as_ref() as &CFType],
	);
	let mut out: *const CMFormatDescription = null();
	// SAFETY: The extension dictionary maps the documented key to a dictionary of atom
	// payloads and is copied by the call; `out` is an initialized local.
	let status = unsafe {
		VTRegisterSupplementalVideoDecoderIfAvailable(codec);
		let extensions = CFDictionary::<CFString, CFType>::from_slices(
			&[kCMFormatDescriptionExtension_SampleDescriptionExtensionAtoms],
			&[atoms.as_ref() as &CFType],
		);
		CMVideoFormatDescriptionCreate(
			None,
			codec,
			i32::try_from(width).map_err(|_| INVALID)?,
			i32::try_from(height).map_err(|_| INVALID)?,
			Some(extensions.as_opaque()),
			NonNull::from(&mut out),
		)
	};
	if status != 0 {
		return Err(UNSUPPORTED);
	}
	// SAFETY: Create functions return a +1 reference on success.
	NonNull::new(out.cast_mut())
		.map(|ptr| unsafe { CFRetained::from_raw(ptr) })
		.ok_or(UNSUPPORTED)
}

pub(super) fn parameter_set_format(
	sets: &[Vec<u8>],
	nal_length: u8,
	hevc: bool,
) -> Result<CFRetained<CMFormatDescription>, &'static str> {
	let mut pointers: Vec<NonNull<u8>> = sets
		.iter()
		.map(|set| NonNull::from(set.as_slice()).cast::<u8>())
		.collect();
	let mut sizes: Vec<usize> = sets.iter().map(Vec::len).collect();
	let mut out: *const CMFormatDescription = null();
	// SAFETY: Parameter-set pointers and sizes stay live for the call; `out` is initialized.
	let status = unsafe {
		let pointers = NonNull::new(pointers.as_mut_ptr()).ok_or(INVALID)?;
		let sizes = NonNull::new(sizes.as_mut_ptr()).ok_or(INVALID)?;
		if hevc {
			CMVideoFormatDescriptionCreateFromHEVCParameterSets(
				None,
				sets.len(),
				pointers,
				sizes,
				i32::from(nal_length),
				None,
				NonNull::from(&mut out),
			)
		} else {
			CMVideoFormatDescriptionCreateFromH264ParameterSets(
				None,
				sets.len(),
				pointers,
				sizes,
				i32::from(nal_length),
				NonNull::from(&mut out),
			)
		}
	};
	if status != 0 {
		return Err(UNSUPPORTED);
	}
	// SAFETY: Create functions return a +1 reference on success.
	NonNull::new(out.cast_mut())
		.map(|ptr| unsafe { CFRetained::from_raw(ptr) })
		.ok_or(UNSUPPORTED)
}

pub(super) fn create_session(
	format: &CMFormatDescription,
	refcon: *mut c_void,
	callback: unsafe extern "C-unwind" fn(
		*mut c_void,
		*mut c_void,
		i32,
		VTDecodeInfoFlags,
		*mut CVImageBuffer,
		CMTime,
		CMTime,
	),
	pixel_formats: &[u32],
	decoder_specification: Option<&CFDictionary>,
) -> Result<Session, &'static str> {
	let numbers: Vec<_> = pixel_formats
		.iter()
		.map(|format| CFNumber::new_i32(*format as i32))
		.collect();
	let formats = CFArray::from_retained_objects(&numbers);
	// Decoded buffers are asked to be IOSurfaces a Metal device can sample, which is what
	// the hardware decoders produce anyway; `Surface` relies on it.
	let surface_properties = CFDictionary::<CFString, CFType>::empty();
	// SAFETY: The static keys are valid CFStrings and `kCFBooleanTrue` is a valid constant;
	// the dictionary is a plain attribute map.
	let attributes = unsafe {
		let yes: &CFBoolean = kCFBooleanTrue.ok_or(UNSUPPORTED)?;
		CFDictionary::<CFString, CFType>::from_slices(
			&[
				kCVPixelBufferPixelFormatTypeKey,
				kCVPixelBufferIOSurfacePropertiesKey,
				kCVPixelBufferMetalCompatibilityKey,
			],
			&[
				formats.as_ref() as &CFType,
				surface_properties.as_ref() as &CFType,
				yes.as_ref() as &CFType,
			],
		)
	};
	let record = VTDecompressionOutputCallbackRecord {
		decompressionOutputCallback: Some(callback),
		decompressionOutputRefCon: refcon,
	};
	let mut session: *mut VTDecompressionSession = null_mut();
	// SAFETY: The callback record and attribute dictionary outlive the call; `refcon` points
	// at the decoder's `Arc<Mutex<Output>>`, which outlives the session (see field order).
	let status = unsafe {
		VTDecompressionSession::create(
			None,
			format,
			decoder_specification,
			Some(attributes.as_opaque()),
			&record,
			NonNull::from(&mut session),
		)
	};
	if status != 0 {
		return Err(UNSUPPORTED);
	}
	// SAFETY: Create returns a +1 reference on success.
	NonNull::new(session)
		.map(|ptr| Session(unsafe { CFRetained::from_raw(ptr) }))
		.ok_or(UNSUPPORTED)
}

unsafe extern "C-unwind" fn output_frame(
	refcon: *mut c_void,
	_frame_refcon: *mut c_void,
	status: i32,
	flags: VTDecodeInfoFlags,
	image: *mut CVImageBuffer,
	pts: CMTime,
	_duration: CMTime,
) {
	if refcon.is_null() {
		return;
	}
	// SAFETY: `refcon` is the `Mutex<Output>` owned by the live decoder; sessions are
	// invalidated before that allocation is released.
	let output = unsafe { &*refcon.cast::<Mutex<Output>>() };
	let Ok(mut output) = output.lock() else {
		return;
	};
	if output.error.is_some() {
		return;
	}
	if status != 0 {
		output.error = Some(if status == kVTVideoDecoderBadDataErr {
			INVALID
		} else {
			UNSUPPORTED
		});
		return;
	}
	if image.is_null() || flags.contains(VTDecodeInfoFlags::FrameDropped) {
		return;
	}
	if !pts.flags.contains(CMTimeFlags::Valid) || pts.timescale <= 0 {
		output.error = Some(INVALID);
		return;
	}
	let ticks = if pts.timescale as u32 == output.timescale {
		pts.value
	} else {
		(pts.value as f64 / f64::from(pts.timescale) * f64::from(output.timescale)).round() as i64
	};
	// SAFETY: VideoToolbox keeps the image buffer alive for the duration of the callback.
	let image = unsafe { &*image };
	// The renderer applies the track rotation; the planes stay in coded orientation.
	let rotation = output.rotation as u16;
	let picture = match unscaled_surface(&output, image, rotation) {
		Some(surface) => {
			output.scaler = None;
			Ok(Held::Surface(surface))
		}
		// SAFETY: As above, `image` is live for the whole callback.
		None => unsafe { scaled_nv12(&mut output, image) }.map(|mut picture| {
			picture.rotation = rotation;
			Held::Packed(picture)
		}),
	};
	match picture {
		Ok(picture) => output.frames.push(Decoded {
			pts: ticks,
			picture,
		}),
		Err(error) => output.error = Some(error),
	}
}

/// The decoder's own buffer, when surfaces were asked for and the picture already fits the
/// playback bound; a larger one goes through the scaler and is copied.
fn unscaled_surface(output: &Output, image: &CVImageBuffer, rotation: u16) -> Option<Surface> {
	if !output.surfaces {
		return None;
	}
	let source = (
		u32::try_from(CVPixelBufferGetWidth(image)).ok()?,
		u32::try_from(CVPixelBufferGetHeight(image)).ok()?,
	);
	(super::playback_dimensions(source.0, source.1) == Ok(source))
		.then(|| Surface::new(image, rotation))
		.flatten()
}

/// Scale on the callback's native surface before copying into the bounded frame queue.
unsafe fn scaled_nv12(output: &mut Output, image: &CVImageBuffer) -> Result<Picture, &'static str> {
	let source = (
		u32::try_from(CVPixelBufferGetWidth(image)).map_err(|_| INVALID)?,
		u32::try_from(CVPixelBufferGetHeight(image)).map_err(|_| INVALID)?,
	);
	let size = super::playback_dimensions(source.0, source.1)?;
	if size == source {
		output.scaler = None;
		return unsafe { copy_nv12(image, super::check_dimensions) };
	}
	let format = CVPixelBufferGetPixelFormatType(image);
	if !NV12_FORMATS.contains(&format) {
		return Err(INVALID);
	}
	if output
		.scaler
		.as_ref()
		.is_none_or(|s| s.size != size || s.format != format)
	{
		output.scaler = None;
		output.scaler = Some(Scaler::new(size, format)?);
	}
	let scaler = output.scaler.as_ref().ok_or(INVALID)?;
	// Match source colour attachments on every frame, including after colour metadata changes.
	scaler.buffer.remove_all_attachments();
	image.propagate_attachments(&scaler.buffer);
	// SAFETY: Both buffers remain live and the mutex prevents concurrent transfer/reuse.
	if unsafe { scaler.session.transfer_image(image, &scaler.buffer) } != 0 {
		return Err(UNSUPPORTED);
	}
	unsafe { copy_nv12(&scaler.buffer, super::check_dimensions) }
}

/// Checks that `pixels` is a bounded bi-planar 4:2:0 picture; returns its size and colour.
fn nv12_layout(
	pixels: &CVImageBuffer,
	check_dimensions: fn(u32, u32) -> Result<(), &'static str>,
) -> Result<(u32, u32, Color), &'static str> {
	let width = CVPixelBufferGetWidth(pixels);
	let height = CVPixelBufferGetHeight(pixels);
	let (w, h) = (
		u32::try_from(width).map_err(|_| INVALID)?,
		u32::try_from(height).map_err(|_| INVALID)?,
	);
	check_dimensions(w, h)?;
	let format = CVPixelBufferGetPixelFormatType(pixels);
	if !NV12_FORMATS.contains(&format) {
		return Err(INVALID);
	}
	let full_range = format == kCVPixelFormatType_420YpCbCr8BiPlanarFullRange;
	let (chroma_width, chroma_height) = (width.div_ceil(2), height.div_ceil(2));
	if CVPixelBufferGetPlaneCount(pixels) != 2
		|| CVPixelBufferGetWidthOfPlane(pixels, 0) != width
		|| CVPixelBufferGetHeightOfPlane(pixels, 0) != height
		|| CVPixelBufferGetWidthOfPlane(pixels, 1) != chroma_width
		|| CVPixelBufferGetHeightOfPlane(pixels, 1) != chroma_height
	{
		return Err(INVALID);
	}
	// SAFETY: The static keys are valid CFStrings and the attachment is a retained copy.
	let matrix = unsafe {
		pixels
			.attachment(kCVImageBufferYCbCrMatrixKey, null_mut())
			.and_then(|value| {
				let value = value.downcast_ref::<CFString>()?;
				[
					(kCVImageBufferYCbCrMatrix_ITU_R_709_2, Matrix::Bt709),
					(kCVImageBufferYCbCrMatrix_ITU_R_601_4, Matrix::Bt601),
					(kCVImageBufferYCbCrMatrix_ITU_R_2020, Matrix::Bt2020),
					(kCVImageBufferYCbCrMatrix_SMPTE_240M_1995, Matrix::Smpte240m),
				]
				.into_iter()
				.find_map(|(tag, matrix)| (value == tag).then_some(matrix))
			})
	};
	let color = match matrix {
		Some(matrix) => Color { matrix, full_range },
		None => Color::untagged(h, full_range),
	};
	Ok((w, h, color))
}

/// Copy one bi-planar 4:2:0 picture into tightly packed NV12 after checking every bound.
pub(super) unsafe fn copy_nv12(
	pixels: &CVImageBuffer,
	check_dimensions: fn(u32, u32) -> Result<(), &'static str>,
) -> Result<Picture, &'static str> {
	let (w, h, color) = nv12_layout(pixels, check_dimensions)?;
	let (width, height) = (w as usize, h as usize);
	let (chroma_width, chroma_height) = (width.div_ceil(2), height.div_ceil(2));
	let len = Layout::Nv12.len(w, h).ok_or(INVALID)?;
	if len > MAX_BYTES {
		return Err(INVALID);
	}
	// SAFETY: The buffer is locked read-only for the copy and always unlocked afterwards;
	// each plane is read only within its own reported stride and row count.
	let mut data = Vec::with_capacity(len);
	unsafe {
		if CVPixelBufferLockBaseAddress(pixels, CVPixelBufferLockFlags::ReadOnly) != 0 {
			return Err(INVALID);
		}
		let mut copied = Some(());
		for (plane, row_bytes, rows) in [(0, width, height), (1, chroma_width * 2, chroma_height)] {
			let base = CVPixelBufferGetBaseAddressOfPlane(pixels, plane);
			let stride = CVPixelBufferGetBytesPerRowOfPlane(pixels, plane);
			copied = copied.and_then(|()| {
				let total = stride
					.checked_mul(rows)
					.filter(|total| *total <= MAX_BYTES)?;
				(!base.is_null()).then_some(())?;
				let source = std::slice::from_raw_parts(base.cast::<u8>(), total);
				pack_plane(&mut data, source, stride, row_bytes, rows)
			});
		}
		CVPixelBufferUnlockBaseAddress(pixels, CVPixelBufferLockFlags::ReadOnly);
		copied.ok_or(INVALID)?;
	}
	let picture = Picture {
		width: w,
		height: h,
		layout: Layout::Nv12,
		color,
		rotation: 0,
		data,
	};
	picture.is_valid().then_some(picture).ok_or(INVALID)
}
