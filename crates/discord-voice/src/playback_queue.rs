//! Bounded worker-to-worker playback queue. Local monitor ticks may occupy
//! spare space, but cannot force an incoming remote PCM frame to be dropped.
//! This lock never runs in a device callback.
use crate::PlaybackFrame;
use std::{
	collections::VecDeque,
	sync::{Arc, Mutex, mpsc::TryRecvError},
};

const CAPACITY: usize = 8;
type Queue = Arc<Mutex<VecDeque<PlaybackFrame>>>;

pub struct PlaybackSender(Queue);
pub struct PlaybackReceiver(Queue);

pub fn playback_channel() -> (PlaybackSender, PlaybackReceiver) {
	let queue = Arc::new(Mutex::new(VecDeque::with_capacity(CAPACITY)));
	(PlaybackSender(queue.clone()), PlaybackReceiver(queue))
}

impl PlaybackSender {
	/// Preserve remote order. If all slots are occupied, remote speech may
	/// evict a local-only tick, but never an older remote frame.
	pub(crate) fn try_send(&self, frame: PlaybackFrame) -> Result<(), ()> {
		let mut queue = self.0.lock().unwrap_or_else(|p| p.into_inner());
		if Arc::strong_count(&self.0) == 1 {
			return Err(());
		}
		if queue.len() == CAPACITY {
			if frame.monitor_tick.is_some() {
				return Err(());
			}
			let Some(index) = queue.iter().position(|frame| frame.monitor_tick.is_some()) else {
				return Err(());
			};
			queue.remove(index);
		}
		queue.push_back(frame);
		Ok(())
	}
}
impl PlaybackReceiver {
	pub(crate) fn try_recv(&self) -> Result<PlaybackFrame, TryRecvError> {
		let mut queue = self.0.lock().unwrap_or_else(|p| p.into_inner());
		queue.pop_front().ok_or_else(|| {
			if Arc::strong_count(&self.0) == 1 {
				TryRecvError::Disconnected
			} else {
				TryRecvError::Empty
			}
		})
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn canceled_monitor_backlog_cannot_displace_remote_speech() {
		let (send, receive) = playback_channel();
		for _ in 0..CAPACITY {
			send.try_send(PlaybackFrame::monitor_tick(1)).unwrap();
		}
		for n in 0..CAPACITY {
			send.try_send(PlaybackFrame::from([n as f32; 960])).unwrap();
		}
		assert!(send.try_send(PlaybackFrame::monitor_tick(3)).is_err());
		assert!(send.try_send(PlaybackFrame::from([99.0; 960])).is_err());
		for n in 0..CAPACITY {
			let frame = receive.try_recv().unwrap();
			assert!(frame.monitor_tick.is_none());
			assert_eq!(frame.samples[0], n as f32);
		}
		assert!(matches!(receive.try_recv(), Err(TryRecvError::Empty)));
	}
}
