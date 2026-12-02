//! Chooses the lane for a probed attachment: the operating system's decoder, the owned lane
//! (this crate's demuxers and bundled decoders), or a specific reason it cannot play. The
//! policy is a pure function of the probe, the operating system and whether that system
//! has a decoder for the codec, so every platform's decisions are tested on every platform.
use super::probe::{AudioCodec, Container, Probe, Transfer, VideoCodec};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
	/// The operating system's decoder.
	System,
	/// This crate's demuxers with VideoToolbox, rav1d or OpenH264.
	Owned,
	/// Neither lane plays it; the reason is shown in the video card.
	Unsupported(&'static str),
}

pub const CONTAINER: &str = "This video's container format is not supported for inline playback.";
pub const CODEC: &str = "This video's codec is not supported for inline playback.";
pub const VP8: &str = "This video uses VP8, which this system can't decode.";
pub const H264_HIGH_10: &str = "This video uses 10-bit H.264, which this system can't decode.";
pub const H264_CHROMA: &str =
	"This video uses H.264 with 4:2:2 or 4:4:4 colour, which this system can't decode.";
pub const DOLBY_VISION_5: &str =
	"This video uses Dolby Vision profile 5, which can't be played inline.";
pub const WINDOWS_HEVC: &str =
	"This video uses HEVC. Install HEVC Video Extensions from the Microsoft Store to play it here.";
pub const WINDOWS_VP9: &str =
	"This video uses VP9. Install VP9 Video Extensions from the Microsoft Store to play it here.";
pub const WINDOWS_VP8: &str =
	"This video uses VP8. Install VP9 Video Extensions from the Microsoft Store to play it here.";
pub const LINUX_VP9: &str = "This video uses VP9, and no VP9 decoder is installed. Install GStreamer's VP8/VP9 plugin (gst-plugins-good with libvpx, or gst-libav) to play it here.";
pub const LINUX_VP8: &str = "This video uses VP8, and no VP8 decoder is installed. Install GStreamer's VP8/VP9 plugin (gst-plugins-good with libvpx, or gst-libav) to play it here.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Os {
	Mac,
	Windows,
	Linux,
}

impl Os {
	pub(super) const CURRENT: Self = if cfg!(target_os = "macos") {
		Self::Mac
	} else if cfg!(target_os = "windows") {
		Self::Windows
	} else {
		Self::Linux
	};
}

/// What the owned lane decodes on `os`: AV1 through rav1d and 8-bit 4:2:0 H.264 through
/// OpenH264 everywhere; on macOS also everything VideoToolbox takes.
pub(super) fn owned_decodes(os: Os, probe: &Probe) -> bool {
	if !matches!(
		probe.container,
		Container::Mp4 | Container::QuickTime | Container::WebM | Container::Matroska
	) {
		return false;
	}
	match probe.video {
		VideoCodec::Av1 => true,
		VideoCodec::H264 => probe.bit_depth == 8 && probe.subsampled,
		VideoCodec::Hevc | VideoCodec::Vp9 => os == Os::Mac,
		_ => false,
	}
}

/// An MP4 or QuickTime file the owned lane plays as well as the macOS system player does,
/// and starts sooner: 8-bit 4:2:0 SDR H.264 or HEVC with no sound or mono/stereo sound in
/// a codec the owned lane decodes, and no edit list worth applying. Everything else in
/// these containers is the system player's: 10-bit, HDR (a 10-bit HEVC track counts even
/// where the container does not tag it), BT.2020, Dolby Vision, 4:2:2 and 4:4:4, ProRes,
/// AC-3, multichannel or unrecognised sound, edit lists, and fragmented files, whose
/// codec the probe leaves as [`VideoCodec::Other`].
pub(super) fn plain(probe: &Probe) -> bool {
	matches!(probe.container, Container::Mp4 | Container::QuickTime)
		&& matches!(probe.video, VideoCodec::H264 | VideoCodec::Hevc)
		&& probe.bit_depth == 8
		&& probe.subsampled
		&& probe.transfer == Transfer::Sdr
		&& !probe.wide_gamut
		&& probe.dolby_vision.is_none()
		&& !probe.edited
		&& match probe.audio {
			AudioCodec::None => true,
			AudioCodec::Aac
			| AudioCodec::Mp3
			| AudioCodec::Alac
			| AudioCodec::Flac
			| AudioCodec::Opus => matches!(probe.channels, 1 | 2),
			_ => false,
		}
}

/// `system_decodes` answers whether the operating system has a decoder for a codec; on
/// macOS the only open question is hardware AV1. It is asked at most once.
pub(super) fn route(
	os: Os,
	probe: &Probe,
	system_decodes: impl FnOnce(VideoCodec) -> bool,
) -> Route {
	let ebml = match probe.container {
		Container::Mp4 | Container::QuickTime => false,
		Container::WebM | Container::Matroska => true,
		_ => return Route::Unsupported(CONTAINER),
	};
	// Profile 5 has no HEVC-compatible base layer: decoding it as HEVC shows wrong colours.
	if probe.dolby_vision == Some(5) {
		return Route::Unsupported(DOLBY_VISION_5);
	}
	let codec = probe.video;
	let owned = owned_decodes(os, probe);
	match os {
		Os::Mac if ebml => match codec {
			_ if owned => Route::Owned,
			// A header the probe could not read: the owned lane reports why (too long,
			// damaged, encrypted) instead of a codec the probe never saw.
			VideoCodec::Other => Route::Owned,
			VideoCodec::Vp8 => Route::Unsupported(VP8),
			VideoCodec::H264 => Route::Unsupported(h264_reason(probe)),
			_ => Route::Unsupported(CODEC),
		},
		Os::Mac => match codec {
			VideoCodec::Av1 if !system_decodes(codec) => Route::Owned,
			VideoCodec::H264 if probe.bit_depth > 8 => Route::Unsupported(H264_HIGH_10),
			_ if plain(probe) => Route::Owned,
			_ => Route::System,
		},
		Os::Windows | Os::Linux => {
			// Codecs the probe does not know are left to the system to accept or reject.
			if matches!(
				codec,
				VideoCodec::Other | VideoCodec::ProRes | VideoCodec::Mpeg4Part2
			) || system_decodes(codec)
			{
				return Route::System;
			}
			if owned {
				return Route::Owned;
			}
			Route::Unsupported(match (os, codec) {
				(Os::Windows, VideoCodec::Hevc) => WINDOWS_HEVC,
				(Os::Windows, VideoCodec::Vp9) => WINDOWS_VP9,
				(Os::Windows, VideoCodec::Vp8) => WINDOWS_VP8,
				(_, VideoCodec::H264) => h264_reason(probe),
				(_, VideoCodec::Hevc) => super::MISSING_HEVC,
				(_, VideoCodec::Vp9) => LINUX_VP9,
				(_, VideoCodec::Vp8) => LINUX_VP8,
				_ => super::MISSING_DECODER,
			})
		}
	}
}

/// Why the bundled H.264 decoder cannot take a stream: its depth, or else its chroma format.
fn h264_reason(probe: &Probe) -> &'static str {
	if probe.bit_depth > 8 {
		H264_HIGH_10
	} else {
		H264_CHROMA
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn probe(container: Container, video: VideoCodec) -> Probe {
		Probe {
			container,
			video,
			profile: 0,
			bit_depth: 8,
			subsampled: true,
			transfer: Transfer::Sdr,
			dolby_vision: None,
			alpha: false,
			audio: AudioCodec::None,
			width: 1920,
			height: 1080,
			duration: 1.0,
			channels: 0,
			wide_gamut: false,
			edited: false,
		}
	}

	#[test]
	fn each_system_keeps_what_it_decodes_and_hands_over_or_names_the_rest() {
		use Container::{Matroska, Mp4, Ogg, WebM};
		use VideoCodec::{Av1, H264, Hevc, Vp8, Vp9};
		let decide =
			|os, container, codec, system: bool| route(os, &probe(container, codec), |_| system);
		// macOS: plain MP4 is owned first (see the next test), AV1 stays with the system
		// unless it has no hardware decoder; WebM is owned.
		assert_eq!(decide(Os::Mac, Mp4, Av1, true), Route::System);
		assert_eq!(
			decide(Os::Mac, Mp4, VideoCodec::ProRes, true),
			Route::System
		);
		assert_eq!(decide(Os::Mac, Mp4, Av1, false), Route::Owned);
		assert_eq!(decide(Os::Mac, WebM, Vp9, false), Route::Owned);
		assert_eq!(decide(Os::Mac, Matroska, Hevc, false), Route::Owned);
		assert_eq!(decide(Os::Mac, WebM, Vp8, true), Route::Unsupported(VP8));
		assert_eq!(
			decide(Os::Mac, Matroska, VideoCodec::Other, true),
			Route::Owned
		);
		// Windows and Linux: a missing decoder sends AV1 and H.264 to the bundled decoders
		// and names what to install for the codecs Serein does not bundle.
		for os in [Os::Windows, Os::Linux] {
			assert_eq!(decide(os, Mp4, Hevc, true), Route::System);
			assert_eq!(decide(os, WebM, Av1, false), Route::Owned);
			assert_eq!(decide(os, Mp4, H264, false), Route::Owned);
		}
		assert_eq!(
			decide(Os::Windows, Mp4, Hevc, false),
			Route::Unsupported(WINDOWS_HEVC)
		);
		assert_eq!(
			decide(Os::Windows, WebM, Vp9, false),
			Route::Unsupported(WINDOWS_VP9)
		);
		assert_eq!(
			decide(Os::Linux, Mp4, Hevc, false),
			Route::Unsupported(crate::video::MISSING_HEVC)
		);
		assert_eq!(
			decide(Os::Linux, WebM, Vp9, false),
			Route::Unsupported(LINUX_VP9)
		);
		assert_eq!(
			decide(Os::Linux, Ogg, Vp9, true),
			Route::Unsupported(CONTAINER)
		);
		// 10-bit H.264 is beyond OpenH264; Dolby Vision profile 5 beyond every lane.
		let mut high10 = probe(Mp4, H264);
		high10.bit_depth = 10;
		assert_eq!(
			route(Os::Linux, &high10, |_| false),
			Route::Unsupported(H264_HIGH_10)
		);
		assert_eq!(route(Os::Linux, &high10, |_| true), Route::System);
		assert_eq!(
			route(Os::Mac, &high10, |_| true),
			Route::Unsupported(H264_HIGH_10)
		);
		let mut wide = probe(Mp4, H264);
		wide.subsampled = false;
		assert_eq!(
			route(Os::Linux, &wide, |_| false),
			Route::Unsupported(H264_CHROMA)
		);
		let mut vision = probe(Mp4, Hevc);
		vision.dolby_vision = Some(5);
		assert_eq!(
			route(Os::Mac, &vision, |_| true),
			Route::Unsupported(DOLBY_VISION_5)
		);
	}

	/// macOS plays plain MP4/MOV on the owned lane first; anything the owned lane would
	/// show wrongly, not decode, or not time correctly goes to the system player.
	#[test]
	fn mac_sends_only_plain_mp4_to_the_owned_lane_first() {
		use Container::{Mp4, QuickTime};
		use VideoCodec::{H264, Hevc};
		let mac = |probe: &Probe| route(Os::Mac, probe, |_| true);
		let stereo = |container, codec| {
			let mut plain = probe(container, codec);
			(plain.audio, plain.channels) = (AudioCodec::Aac, 2);
			plain
		};
		assert_eq!(mac(&probe(Mp4, H264)), Route::Owned);
		assert_eq!(mac(&stereo(QuickTime, Hevc)), Route::Owned);
		let changed = |change: fn(&mut Probe)| {
			let mut probe = stereo(Mp4, Hevc);
			change(&mut probe);
			mac(&probe)
		};
		// An HDR10 file whose container carries no colour box still reads as 10-bit.
		assert_eq!(changed(|probe| probe.bit_depth = 10), Route::System);
		assert_eq!(
			changed(|probe| probe.transfer = Transfer::Hlg),
			Route::System
		);
		assert_eq!(changed(|probe| probe.wide_gamut = true), Route::System);
		assert_eq!(changed(|probe| probe.dolby_vision = Some(8)), Route::System);
		assert_eq!(changed(|probe| probe.subsampled = false), Route::System);
		assert_eq!(changed(|probe| probe.edited = true), Route::System);
		assert_eq!(changed(|probe| probe.channels = 6), Route::System);
		assert_eq!(changed(|probe| probe.channels = 0), Route::System);
		assert_eq!(
			changed(|probe| probe.audio = AudioCodec::Eac3),
			Route::System
		);
		assert_eq!(
			changed(|probe| probe.audio = AudioCodec::Pcm),
			Route::System
		);
		// A fragmented file: the probe could not read its sample description.
		assert_eq!(
			changed(|probe| probe.video = VideoCodec::Other),
			Route::System
		);
		// The other systems' routes do not depend on any of this.
		let mut surround = stereo(Mp4, H264);
		surround.channels = 6;
		assert_eq!(route(Os::Linux, &surround, |_| true), Route::System);
		assert_eq!(route(Os::Windows, &surround, |_| false), Route::Owned);
	}
}
