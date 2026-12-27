//! Discord DM and guild voice media. No bot manager, relay, recording, or key persistence.
mod activity;
pub mod audio;
pub mod camera;
mod capture;
mod crypto;
mod diagnostics;
mod jitter;
mod limiter;
mod microphone;
mod mixer;
mod playback_queue;
mod presentation;
pub mod screen;
mod stream_audio_receive;
mod stream_playout;
mod stream_sync;
mod teardown;
mod timer;
mod transport;
mod transport_feedback;
mod video;
mod video_av1;
mod video_codec;
// Linux has no shared hardware encoder, but the camera's GStreamer encoder still takes the
// same configuration, so the facade is compiled on every supported platform.
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
mod video_encode;
mod video_feedback;
mod video_hevc;
mod video_playout;
mod video_receive;
mod video_sps;
pub use crypto::Identity;
pub use teardown::wait_for_media_threads;
pub use transport::{DISCONNECTED_BY_DISCORD, run, run_stream, run_with_identity, watch_stream};
pub use video_receive::{RemoteFrame, VideoSink};
pub mod camera_video;

pub use playback_queue::{PlaybackReceiver, PlaybackSender, playback_channel};
pub use presentation::{PlaybackFrame, Presentation};

pub type Frame = [f32; 960];
#[derive(Clone, Copy)]
pub struct Controls {
	/// Local-only monitor opt-in generation; zero disables silent device ticks.
	pub monitor_generation: u64,
	pub muted: bool,
	/// Speaking detection threshold for the local ring and the outgoing notification;
	/// independent of received participants.
	pub activity_threshold_db: i16,
	/// Held Push to Talk: an unmuted microphone announces speaking while its frames keep
	/// arriving, even in silence, as the official client does while the key is held.
	pub push_to_talk: bool,
	/// Zero means off; a new value invalidates frames from the previous camera instance.
	pub camera: u64,
	pub camera_rate: model::voice_settings::CameraFrameRate,
	pub deafened: bool,
	/// Session-only playback percentages (0–200); zero user IDs are unused.
	pub user_volumes: [(u64, u16); 64],
	/// Watch request and playback percentage. Empty slots have no owner.
	pub stream_gains: [Option<(u64, u16)>; client_core::voice::MAX_WATCHED_STREAMS],
	/// Speaker volume percentage (0–200) for call and stream audio, applied before the limiter.
	pub output_volume: u16,
	/// Microphone encoding; may change during the call.
	pub microphone: model::voice_settings::MicrophoneQuality,
	/// The call channel's bitrate in bits per second; None for DMs or when unknown.
	pub channel_bitrate: Option<u32>,
}
impl Default for Controls {
	fn default() -> Self {
		Self {
			monitor_generation: 0,
			muted: false,
			activity_threshold_db: -45,
			push_to_talk: false,
			camera: 0,
			camera_rate: model::voice_settings::CameraFrameRate::default(),
			deafened: false,
			user_volumes: [(0, 100); 64],
			stream_gains: [None; client_core::voice::MAX_WATCHED_STREAMS],
			output_volume: 100,
			microphone: Default::default(),
			channel_bitrate: None,
		}
	}
}
pub enum Status {
	Connecting,
	Discovering,
	TransportReady,
	CameraAvailable(bool),
	Securing,
	WaitingForPeer,
	Ready {
		/// `None` when a guild Stage channel uses transport encryption without DAVE E2EE.
		privacy_code: Option<String>,
	},
	RemoteAudio,
	/// Round trip on the call's signaling socket. Cleared when the socket is replaced.
	Latency(Option<std::time::Duration>),
	/// Latest active user IDs, zero-padded: this account and every decoded voice.
	Speaking(Box<[u64; 64]>),
}

#[cfg(test)]
mod test_mls;

// Exercise the exact vendored SHAKE adapter, without enabling unused HPKE backends.
#[cfg(test)]
#[path = "../../../vendor/hpke-rs/src/serein_sha3.rs"]
mod hpke_sha3;
