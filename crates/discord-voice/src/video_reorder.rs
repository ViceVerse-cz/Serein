//! Bounded RTP ordering before video reassembly. Only encrypted payloads are retained.
use std::{
	collections::{BTreeMap, VecDeque},
	time::{Duration, Instant},
};

const MAX_PACKETS: u64 = 512;
const MAX_BYTES: usize = 512 * 1024;
const MAX_PAYLOAD: usize = 4096;
const REPAIR_AGE: Duration = Duration::from_millis(120);
const MAX_REPAIR_AGE: Duration = Duration::from_millis(400);
const REPAIR_HEADROOM: Duration = Duration::from_millis(40);
const HISTORY_AGE: Duration = Duration::from_secs(1);
const REORDER_GRACE: Duration = Duration::from_millis(10);
const RETRY: Duration = Duration::from_millis(40);
const FEEDBACK_INTERVAL: Duration = Duration::from_millis(20);
const MAX_REQUESTS: usize = 64;
const MAX_TURNS: usize = 8;

pub(super) struct Packet {
	pub sequence: u16,
	pub timestamp: u32,
	pub marker: bool,
	/// The packet's CVO turn, or one a reset dropped at or before it, applied only once the
	/// window releases it in order.
	pub rotation: Option<u16>,
	pub payload: Vec<u8>,
}

struct Missing {
	since: Instant,
	first_sent: Option<Instant>,
	last_sent: Option<Instant>,
	attempts: u8,
}

#[derive(Default)]
pub(super) struct Window {
	next: Option<u64>,
	packets: BTreeMap<u64, Packet>,
	missing: BTreeMap<u64, Missing>,
	// Metadata only, so late authenticated repairs can inform subsequent holes without
	// resurrecting discarded pictures. Both item count and lifetime are bounded.
	expired: VecDeque<(u64, Missing)>,
	/// CVO turn changes from packets a reset dropped, by position, until output passes them.
	turns: BTreeMap<u64, u16>,
	repair_age: Option<Duration>,
	bytes: usize,
	next_feedback: Option<Instant>,
	pub repaired: u64,
	pub expired_packets: u64,
	pub late_packets: u64,
	pub response_ms: u64,
}

impl Window {
	pub fn budget_ms(&self) -> u64 {
		self.repair_age.unwrap_or(REPAIR_AGE).as_millis() as u64
	}
	fn prune_history(&mut self, now: Instant) {
		self.expired
			.retain(|(_, missing)| now.saturating_duration_since(missing.since) < HISTORY_AGE);
	}
	fn observe_repair(&mut self, missing: &Missing, now: Instant) {
		let Some(requested) = missing.first_sent else {
			return;
		};
		// This is an observed response to a requested hole, not a proven network RTT:
		// natural reordering and retransmission retries can also fill that hole.
		self.response_ms = self
			.response_ms
			.max(now.saturating_duration_since(requested).as_millis() as u64);
		let budget = (now.saturating_duration_since(missing.since) + REPAIR_HEADROOM)
			.clamp(REPAIR_AGE, MAX_REPAIR_AGE);
		self.repair_age = Some(self.repair_age.unwrap_or(REPAIR_AGE).max(budget));
	}
	/// The newest CVO turn among queued packets and dropped turn changes, which a codec
	/// switch discards with the window.
	pub fn latest_rotation(&self) -> Option<u16> {
		let queued = self
			.packets
			.iter()
			.rev()
			.find_map(|(position, packet)| Some((*position, packet.rotation?)));
		// `max_by_key` keeps the last maximum: at a shared position the queued packet's own
		// tag wins, as it does on ordered release.
		self.turns
			.last_key_value()
			.map(|(position, turn)| (*position, *turn))
			.into_iter()
			.chain(queued)
			.max_by_key(|(position, _)| *position)
			.map(|(_, turn)| turn)
	}
	/// Keeps each turn change among packets a reset drops, so output that later reaches
	/// their positions still turns there. Only the newest changes are kept. A repeated tag
	/// is redundant only within a gapless run with no turn kept from an earlier reset and
	/// no untagged frame end between: a missing packet, that kept turn, or a resent frame end
	/// whose original carries CVO can still change it. libwebrtc tags only frame ends, so
	/// untagged mid-frame packets cannot.
	fn keep_turns(&mut self) {
		let (mut previous, mut kept) = (None, None::<(u64, u16)>);
		for (&position, packet) in &self.packets {
			if previous.is_some_and(|previous| position != previous + 1) {
				kept = None;
			}
			previous = Some(position);
			let Some(turn) = packet.rotation else {
				if packet.marker {
					kept = None;
				}
				continue;
			};
			let redundant = kept.is_some_and(|(at, kept)| {
				kept == turn && self.turns.range(at + 1..position).next().is_none()
			});
			if !redundant {
				self.turns.insert(position, turn);
				kept = Some((position, turn));
			}
		}
		while self.turns.len() > MAX_TURNS {
			self.turns.pop_first();
		}
	}
	#[cfg(test)]
	pub fn push(
		&mut self,
		sequence: u16,
		timestamp: u32,
		marker: bool,
		payload: &[u8],
		now: Instant,
	) -> bool {
		self.push_rotated(sequence, timestamp, marker, None, payload, now)
	}
	/// Returns true when a resource/discontinuity bound forces reference-chain recovery.
	pub fn push_rotated(
		&mut self,
		sequence: u16,
		timestamp: u32,
		marker: bool,
		rotation: Option<u16>,
		payload: &[u8],
		now: Instant,
	) -> bool {
		self.prune_history(now);
		let next = *self.next.get_or_insert(u64::from(sequence));
		let distance = sequence.wrapping_sub(next as u16);
		if distance >= 32768 {
			let behind = u64::from((next as u16).wrapping_sub(sequence));
			if let Some(old) = next.checked_sub(behind)
				&& let Some(index) = self.expired.iter().position(|(known, _)| *known == old)
			{
				let (_, missing) = self.expired.remove(index).expect("known expired hole");
				self.late_packets += 1;
				self.observe_repair(&missing, now);
			}
			return false;
		} // Old or duplicate, including expired RTX.
		let extended = next + u64::from(distance);
		if self.packets.contains_key(&extended) {
			return false;
		}
		if self.missing.get(&extended).is_some_and(|missing| {
			now.saturating_duration_since(missing.since) >= self.repair_age.unwrap_or(REPAIR_AGE)
		}) {
			return false;
		}
		let reset = u64::from(distance) >= MAX_PACKETS
			|| self.bytes + payload.len() > MAX_BYTES
			|| payload.len() > MAX_PAYLOAD;
		if reset {
			self.keep_turns();
			self.packets.clear();
			self.missing.clear();
			self.expired.clear();
			self.bytes = 0;
			self.next = Some(extended);
			self.next_feedback = None;
		}
		if payload.len() > MAX_PAYLOAD {
			self.next = Some(extended + 1);
			return true;
		}
		for missing in self.next.unwrap()..extended {
			if !self.packets.contains_key(&missing) {
				self.missing.entry(missing).or_insert(Missing {
					since: now,
					first_sent: None,
					last_sent: None,
					attempts: 0,
				});
			}
		}
		if let Some(missing) = self.missing.remove(&extended) {
			self.repaired += 1;
			self.observe_repair(&missing, now);
		}
		self.bytes += payload.len();
		self.packets.insert(
			extended,
			Packet {
				sequence,
				timestamp,
				marker,
				rotation,
				payload: payload.to_vec(),
			},
		);
		reset
	}

	/// Ordered packets have no added delay. Holes start with 120 ms and learn from
	/// requested repairs up to 400 ms. Expiry advances even without new RTP.
	pub fn pop(&mut self, now: Instant) -> (Option<Packet>, bool) {
		self.prune_history(now);
		let Some(mut next) = self.next else {
			return (None, false);
		};
		let mut lost = false;
		if !self.packets.contains_key(&next) {
			let expired = self.missing.get(&next).is_some_and(|missing| {
				now.saturating_duration_since(missing.since)
					>= self.repair_age.unwrap_or(REPAIR_AGE)
			});
			if !expired {
				return (None, false);
			}
			let Some((&first, _)) = self.packets.first_key_value() else {
				return (None, false);
			};
			next = first;
			while self
				.missing
				.first_key_value()
				.is_some_and(|(sequence, _)| *sequence < next)
			{
				let hole = self.missing.pop_first().expect("expired hole exists");
				self.expired_packets += 1;
				if self.expired.len() == MAX_PACKETS as usize {
					self.expired.pop_front();
				}
				self.expired.push_back(hole);
			}
			lost = true;
		}
		let mut packet = self.packets.remove(&next).expect("ordered packet exists");
		self.bytes -= packet.payload.len();
		let mut passed = None;
		while let Some(entry) = self.turns.first_entry()
			&& *entry.key() <= next
		{
			passed = Some(entry.remove());
		}
		// The packet's own tag is at least as new as the newest dropped change before it.
		packet.rotation = packet.rotation.or(passed);
		self.next = Some(next + 1);
		(Some(packet), lost)
	}

	/// RFC 4585 Generic NACK (FMT=1/PT=205). Ask only for observed holes, never
	/// advertise bandwidth. Three attempts per hole; at most 64 numbers per 20 ms.
	pub fn nack(&mut self, sender: u32, media: u32, now: Instant) -> Option<([u8; 8], Vec<u8>)> {
		if self.next_feedback.is_some_and(|at| now < at) {
			return None;
		}
		let mut requests = Vec::new();
		for (&sequence, missing) in &mut self.missing {
			let age = now.saturating_duration_since(missing.since);
			if age < REORDER_GRACE
				|| age >= self.repair_age.unwrap_or(REPAIR_AGE)
				|| missing.attempts >= 3
				|| missing
					.last_sent
					.is_some_and(|at| now.saturating_duration_since(at) < RETRY)
			{
				continue;
			}
			requests.push(sequence as u16);
			missing.first_sent.get_or_insert(now);
			missing.last_sent = Some(now);
			missing.attempts += 1;
			if requests.len() == MAX_REQUESTS {
				break;
			}
		}
		if requests.is_empty() {
			return None;
		}
		self.next_feedback = Some(now + FEEDBACK_INTERVAL);
		let mut body = media.to_be_bytes().to_vec();
		let mut at = 0;
		while at < requests.len() {
			let pid = requests[at];
			at += 1;
			let mut mask = 0u16;
			while at < requests.len() {
				let distance = requests[at].wrapping_sub(pid);
				if distance > 16 {
					break;
				}
				mask |= 1 << (distance - 1);
				at += 1;
			}
			body.extend_from_slice(&pid.to_be_bytes());
			body.extend_from_slice(&mask.to_be_bytes());
		}
		let mut header = [0x81, 205, 0, 0, 0, 0, 0, 0];
		header[2..4].copy_from_slice(&((body.len() / 4 + 1) as u16).to_be_bytes());
		header[4..].copy_from_slice(&sender.to_be_bytes());
		Some((header, body))
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn late_requested_repair_teaches_subsequent_holes_without_replaying_old_pictures() {
		let start = Instant::now();
		let at = |ms| start + Duration::from_millis(ms);
		let mut window = Window::default();
		window.push(65534, 1, true, &[1], at(0));
		window.pop(at(0));
		window.push(0, 3, true, &[3], at(10));
		assert!(window.nack(7, 9, at(20)).is_some());
		assert!(window.pop(at(130)).1);
		assert_eq!(window.expired_packets, 1);
		window.push(65535, 2, true, &[2], at(190));
		assert!(window.pop(at(190)).0.is_none());
		assert_eq!(
			(window.late_packets, window.response_ms, window.budget_ms()),
			(1, 170, 220)
		);
		window.push(65535, 2, true, &[2], at(191)); // Duplicate late RTX cannot train twice.
		assert_eq!(window.late_packets, 1);
		window.push(1, 4, true, &[4], at(200));
		assert_eq!(window.pop(at(200)).0.unwrap().sequence, 1); // Intact packets never wait.
		window.push(3, 6, true, &[6], at(210));
		assert!(window.nack(7, 9, at(230)).is_some());
		assert!(window.pop(at(350)).0.is_none());
		window.push(2, 5, true, &[5], at(390));
		for sequence in [2, 3] {
			let (packet, lost) = window.pop(at(390));
			assert_eq!(packet.unwrap().sequence, sequence);
			assert!(!lost);
		}
		assert_eq!(window.repaired, 1);
	}
	#[test]
	fn repair_learning_requires_a_request_and_retains_bounded_expiring_metadata() {
		let start = Instant::now();
		let at = |ms| start + Duration::from_millis(ms);
		let mut window = Window::default();
		window.push(1, 1, true, &[1], at(0));
		window.pop(at(0));
		window.push(3, 3, true, &[3], at(0));
		window.pop(at(120));
		window.push(2, 2, true, &[2], at(500)); // No NACK was sent for this hole.
		assert_eq!(window.budget_ms(), 120);
		window.push(5, 5, true, &[5], at(500));
		window.nack(7, 9, at(520)).unwrap();
		window.pop(at(620));
		window.push(4, 4, true, &[4], at(1100));
		assert_eq!((window.response_ms, window.budget_ms()), (580, 400));
		// Even an observed longer response cannot make unrecoverable holes wait forever.
		for n in 0..3u16 {
			let now = at(1200 + u64::from(n) * 401);
			let first = 6 + n * 511;
			window.push(first + 510, 6, true, &[6], now);
			window.nack(7, 9, now + REORDER_GRACE).unwrap();
			assert!(
				window
					.pop(now + MAX_REPAIR_AGE - Duration::from_millis(1))
					.0
					.is_none()
			);
			assert!(window.pop(now + MAX_REPAIR_AGE).1);
			assert!(window.expired.len() <= MAX_PACKETS as usize);
			assert_eq!(window.bytes, 0);
		}
		window.pop(at(4000));
		assert!(window.expired.is_empty());
		window.push(10, 1, true, &[1], at(4000));
		assert_eq!(window.budget_ms(), 400);
	}
	#[test]
	fn ordering_crosses_timestamps_and_sequence_wrap_without_delaying_intact_packets() {
		let now = Instant::now();
		let mut window = Window::default();
		assert!(!window.push(65534, 1, true, &[1], now));
		assert_eq!(window.pop(now).0.unwrap().sequence, 65534);
		window.push(1, 3, true, &[4], now);
		window.push(0, 2, true, &[3], now);
		assert!(window.pop(now).0.is_none());
		assert!(window.nack(7, 9, now).is_none());
		let (header, body) = window.nack(7, 9, now + REORDER_GRACE).unwrap();
		assert_eq!(header, [0x81, 205, 0, 3, 0, 0, 0, 7]);
		assert_eq!(body, [0, 0, 0, 9, 255, 255, 0, 0]);
		window.push(65535, 1, true, &[2], now + RETRY);
		for sequence in [65535, 0, 1] {
			let (packet, lost) = window.pop(now + RETRY);
			assert_eq!(packet.unwrap().sequence, sequence);
			assert!(!lost);
		}
		assert_eq!(window.repaired, 2);
		assert!(window.nack(7, 9, now + RETRY).is_none());
		assert!(!window.push(65535, 1, true, &[9], now + RETRY));
		assert!(window.pop(now + RETRY).0.is_none());
	}
	#[test]
	fn timer_expires_unrepairable_holes_and_retries_stop() {
		let now = Instant::now();
		let mut window = Window::default();
		window.push(1, 1, true, &[1], now);
		window.pop(now);
		window.push(4, 2, true, &[4], now);
		for ms in [10, 50, 90] {
			let (header, body) = window.nack(7, 9, now + Duration::from_millis(ms)).unwrap();
			assert_eq!(&header[..4], &[0x81, 205, 0, 3]);
			assert_eq!(body, [0, 0, 0, 9, 0, 2, 0, 1]); // PID 2, BLP requests 3.
			assert!(
				window
					.nack(7, 9, now + Duration::from_millis(ms + 1))
					.is_none()
			);
		}
		assert!(
			window
				.pop(now + REPAIR_AGE - Duration::from_millis(1))
				.0
				.is_none()
		);
		let (packet, lost) = window.pop(now + REPAIR_AGE);
		assert!(lost);
		assert_eq!(packet.unwrap().sequence, 4);
		assert!(window.nack(7, 9, now + REPAIR_AGE).is_none());
		window.push(2, 1, true, &[2], now + REPAIR_AGE);
		assert!(window.pop(now + REPAIR_AGE).0.is_none());
	}
	#[test]
	fn memory_discontinuity_and_feedback_are_bounded() {
		let now = Instant::now();
		let mut window = Window::default();
		window.push(0, 1, false, &[1], now);
		window.pop(now);
		let payload = vec![1; MAX_PAYLOAD];
		for sequence in 2..=129 {
			assert!(!window.push(sequence, 1, false, &payload, now));
		}
		assert_eq!(window.bytes, MAX_BYTES);
		assert!(window.push(130, 1, true, &payload, now));
		assert_eq!(window.bytes, MAX_PAYLOAD);
		assert_eq!(window.pop(now).0.unwrap().sequence, 130);
		assert!(window.push(900, 2, true, &[1], now));
		window.pop(now);
		window.push(1412, 3, true, &[1], now);
		let (_, body) = window.nack(7, 9, now + REORDER_GRACE).unwrap();
		assert!(body.len() <= 4 + MAX_REQUESTS * 4);
		assert!(window.missing.len() < MAX_PACKETS as usize);
		assert!(window.push(1413, 3, true, &vec![1; MAX_PAYLOAD + 1], now));
		assert_eq!(window.bytes, 0);
		assert!(window.missing.is_empty());
	}
	#[test]
	fn reset_turns_keep_every_change_output_can_still_reach() {
		let now = Instant::now();
		let later = now + MAX_REPAIR_AGE;
		let mut window = Window::default();
		window.push(1, 1, true, &[1], now);
		window.pop(now);
		let payload = vec![1; MAX_PAYLOAD];
		let fill = |window: &mut Window, turns: &[(u16, u16)]| {
			for sequence in 4..=131 {
				let turn = turns
					.iter()
					.find(|(at, _)| *at == sequence)
					.map(|(_, turn)| *turn);
				assert!(!window.push_rotated(sequence, 2, true, turn, &payload, now));
			}
		};
		// Each byte-limit reset releases a withheld older packet and keeps the dropped turns.
		fill(&mut window, &[(4, 90), (5, 270)]);
		assert!(window.push(2, 2, true, &[1], now));
		assert_eq!(window.pop(now).0.unwrap().rotation, None);
		// A resend without CVO cannot hide the kept 270 between two equal tags.
		fill(&mut window, &[(4, 90), (6, 90)]);
		assert!(window.push(3, 2, true, &[1], now));
		assert_eq!(window.pop(now).0.unwrap().rotation, None);
		window.push(7, 3, true, &[1], now);
		let (packet, lost) = window.pop(later);
		assert!(lost);
		assert_eq!(packet.unwrap().rotation, Some(90));
		// A resent frame end without CVO splits equal tags; untagged mid-frame packets do
		// not, so a rotated sender's run of equal frame-end tags still fits the bound.
		let mut window = Window::default();
		window.push(1, 1, true, &[1], now);
		window.pop(now);
		for sequence in 4..=131 {
			let (marker, turn) = match sequence {
				4 | 6 => (true, Some(90)),
				5 => (true, None),
				_ if sequence % 4 == 2 => (true, Some(90)),
				_ => (false, None),
			};
			assert!(!window.push_rotated(sequence, 2, marker, turn, &payload, now));
		}
		assert!(window.push(2, 2, true, &[1], now));
		window.pop(now);
		window.push_rotated(5, 2, true, Some(270), &[1], now);
		assert_eq!(window.pop(later).0.unwrap().rotation, Some(270));
		window.push(7, 3, true, &[1], now);
		assert_eq!(window.pop(later).0.unwrap().rotation, Some(90));
		// A codec switch takes a queued packet's own tag over a kept turn at its position.
		let mut window = Window::default();
		window.push(1, 1, true, &[1], now);
		window.pop(now);
		for sequence in 4..=131 {
			let turn = (sequence == 5).then_some(90);
			assert!(!window.push_rotated(sequence, 2, true, turn, &payload, now));
		}
		assert!(window.push(2, 2, true, &[1], now));
		window.pop(now);
		window.push_rotated(5, 2, true, Some(0), &[1], now);
		assert_eq!(window.latest_rotation(), Some(0));
	}
}
