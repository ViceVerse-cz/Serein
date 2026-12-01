//! VideoToolbox for the owned lane: the session the macOS system decoder uses, configured
//! for the codecs that decoder does not take from MP4 (VP9, AV1) and for anything in WebM.
//! Pictures stay on the decoder's IOSurface where the renderer can sample them.
use super::{Held, Packet, Tracks, VideoConfig};
use crate::video::apple;
use objc2_core_media::{kCMVideoCodecType_AV1, kCMVideoCodecType_VP9};
use std::collections::VecDeque;

/// Tick rate of the times handed to VideoToolbox.
const TIMESCALE: f64 = 1_000_000.0;
/// Pictures held until display order is certain. With decode times the buffer only fills
/// when the stream really reorders that deep, and 16 is the deepest H.264 and HEVC allow,
/// so a conforming stream is never released early. Without them (Matroska H.264 and HEVC)
/// depth is the only signal and the usual B-pyramid depth is assumed.
const REORDER: usize = 16;
const REORDER_UNTIMED: usize = 4;

pub(super) struct Decoder {
	video: apple::Video,
	/// VP9 and AV1 leave the decoder in display order.
	ordered: bool,
	reorder: Vec<apple::Decoded>,
	last_dts: Option<i64>,
	/// How far a picture may present before it decodes, in ticks; zero or negative.
	lead: i64,
}

impl Decoder {
	pub(super) fn new(tracks: &Tracks) -> Result<Self, &'static str> {
		let (width, height) = (tracks.width, tracks.height);
		let (format, ordered) = match &tracks.video {
			VideoConfig::H264 {
				nal_length,
				parameter_sets,
			} => (
				apple::parameter_set_format(parameter_sets, *nal_length, false)?,
				false,
			),
			VideoConfig::Hevc {
				nal_length,
				parameter_sets,
			} => (
				apple::parameter_set_format(parameter_sets, *nal_length, true)?,
				false,
			),
			VideoConfig::Vp9 { record } => (
				apple::atom_format(kCMVideoCodecType_VP9, width, height, "vpcC", record)?,
				true,
			),
			VideoConfig::Av1 { record } => (
				apple::atom_format(kCMVideoCodecType_AV1, width, height, "av1C", record)?,
				true,
			),
		};
		Ok(Self {
			video: apple::Video::new(format, TIMESCALE as u32, u32::from(tracks.rotation))?,
			ordered,
			reorder: Vec::new(),
			last_dts: None,
			lead: (tracks.lead * TIMESCALE).floor() as i64,
		})
	}

	pub(super) fn surfaces(&self, enabled: bool) {
		self.video.surfaces(enabled);
	}

	pub(super) fn reset(&mut self) -> Result<(), &'static str> {
		self.reorder.clear();
		self.last_dts = None;
		self.video.clear()
	}

	/// Decodes one packet, or with `None` releases what is held at the end of the stream.
	/// Pictures whose place in display order is settled are appended to `ready`.
	pub(super) fn decode(
		&mut self,
		packet: Option<&Packet>,
		ready: &mut VecDeque<(f64, Held)>,
	) -> Result<(), &'static str> {
		let ticks = |seconds: f64| (seconds * TIMESCALE).round() as i64;
		if let Some(packet) = packet {
			let dts = packet.dts.map(ticks);
			self.video.decode(&packet.data, ticks(packet.pts), dts)?;
			self.last_dts = dts;
			self.video.take(&mut self.reorder)?;
		}
		let depth = if self.last_dts.is_some() {
			REORDER
		} else {
			REORDER_UNTIMED
		};
		// The earliest held picture is final once decode time has passed its presentation
		// time (less the track's lead: later packets cannot present before that), once
		// enough later pictures are held, or once the stream has ended.
		while let Some((index, earliest)) = self
			.reorder
			.iter()
			.enumerate()
			.min_by_key(|(_, frame)| frame.pts)
		{
			let settled = self.ordered
				|| packet.is_none()
				|| self.reorder.len() > depth
				|| self
					.last_dts
					.is_some_and(|dts| earliest.pts <= dts.saturating_add(self.lead));
			if !settled {
				break;
			}
			let frame = self.reorder.swap_remove(index);
			ready.push_back((
				frame.pts as f64 / TIMESCALE,
				match frame.picture {
					apple::Held::Packed(picture) => Held::Packed(picture),
					apple::Held::Surface(surface) => Held::Surface(surface),
				},
			));
		}
		Ok(())
	}
}
