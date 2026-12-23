//! Small H.264 and AV1 packetizers for a single Go Live video stream.
use std::{collections::VecDeque, time::Duration};
use tokio::time::Instant;

const MTU: usize = 1200;
const RTP_HEADER: usize = 12;
// XChaCha20-Poly1305 tag plus the rtpsize nonce trailer.
const TRANSPORT_OVERHEAD: usize = 20;
// Media packets reserve the two-byte RTX original-sequence prefix.
const MAX_PAYLOAD: usize = MTU - RTP_HEADER - TRANSPORT_OVERHEAD;
const MAX_MEDIA_PAYLOAD: usize = MAX_PAYLOAD - 2;
pub(crate) const MAX_FRAGMENTS: usize = 2048;
const MAX_DAVE_FRAME: usize = 2 * 1024 * 1024 + 64 * 1024;

pub(crate) struct Packet {
	pub header: [u8; RTP_HEADER],
	pub payload: Vec<u8>,
}

/// libwebrtc's default: the pacer drains at 2.5x the encoder target, so an average frame
/// leaves in well under its frame interval while keyframes still avoid a line-rate burst.
const PACING_FACTOR: f64 = 2.5;
/// Longest sleep the pacer accounts for. A coarse OS timer (Windows' 15.6 ms default tick)
/// or a delayed task sends proportionally more on its next wake instead of losing frames.
const MAX_CATCH_UP: Duration = Duration::from_millis(100);
/// Budget a fresh access unit may send before the first pacing sleep.
const INITIAL_BURST: f64 = (4 * MTU) as f64;

/// One bounded access unit, paced by elapsed time against the encoder target.
pub(crate) struct Pacer {
	packets: std::vec::IntoIter<Packet>,
	credit: f64,
	repair_credit: f64,
	updated: Instant,
	progress: Instant,
	pub deadline: Instant,
}
impl Pacer {
	pub fn new() -> Self {
		Self {
			packets: Vec::new().into_iter(),
			credit: INITIAL_BURST,
			repair_credit: 0.0,
			updated: Instant::now(),
			progress: Instant::now(),
			deadline: Instant::now(),
		}
	}
	pub fn is_empty(&self) -> bool {
		self.packets.len() == 0
	}
	pub fn clear(&mut self) {
		self.packets = Vec::new().into_iter();
	}
	pub fn stale(&self, now: Instant) -> bool {
		!self.is_empty() && now.duration_since(self.progress) >= Duration::from_millis(500)
	}
	pub fn queue(&mut self, packets: Vec<Packet>, now: Instant) {
		// Idle time is not banked into a burst; only the small initial allowance carries over.
		self.credit = self.credit.min(INITIAL_BURST);
		self.updated = now;
		self.packets = packets.into_iter();
		self.deadline = now;
		self.progress = now;
	}
	fn refill(&mut self, now: Instant, bitrate: u32) {
		let elapsed = now
			.saturating_duration_since(self.updated)
			.min(MAX_CATCH_UP)
			.as_secs_f64();
		self.updated = now;
		let target = f64::from(bitrate) / 8.0;
		let added = elapsed * target * PACING_FACTOR;
		// Keep a 5 ms bucket on precise timers; a longer wake may spend what it accrued.
		let limit = (target * PACING_FACTOR * 0.005)
			.max(INITIAL_BURST)
			.max(added);
		self.credit = (self.credit + added).min(limit);
		self.repair_credit = (self.repair_credit + elapsed * target * 0.20).min((2 * MTU) as f64);
	}
	pub fn allow_repair(&mut self, now: Instant, bitrate: u32) -> bool {
		self.refill(now, bitrate);
		if self.credit < MTU as f64 || self.repair_credit < MTU as f64 {
			return false;
		}
		self.credit -= MTU as f64;
		self.repair_credit -= MTU as f64;
		true
	}
	pub fn next_batch(&mut self, now: Instant, bitrate: u32) -> impl Iterator<Item = Packet> + '_ {
		self.refill(now, bitrate);
		let mut count = 0;
		let mut shortfall = 0.0;
		for packet in self.packets.as_slice() {
			let bytes = (RTP_HEADER + packet.payload.len() + TRANSPORT_OVERHEAD) as f64;
			if bytes > self.credit {
				shortfall = bytes - self.credit;
				break;
			}
			self.credit -= bytes;
			count += 1;
		}
		// Sleep until the next media packet, or else a pending repair, is affordable.
		let target = f64::from(bitrate.max(1)) / 8.0;
		let wait = if count < self.packets.len() {
			shortfall / (target * PACING_FACTOR)
		} else {
			((MTU as f64 - self.repair_credit) / (target * 0.20))
				.max((MTU as f64 - self.credit) / (target * PACING_FACTOR))
				.max(0.0)
		};
		self.deadline = now + Duration::from_secs_f64(wait.min(0.1)).max(Duration::from_millis(1));
		// A large IDR at a reduced bitrate needs time to drain. Only a lack of
		// progress expires it, otherwise every replacement IDR could be cut off too.
		if count > 0 {
			self.progress = now;
		}
		self.packets.by_ref().take(count)
	}
}

/// Conservative loss-based control, with REMB as a ceiling and no growth without feedback.
pub(crate) struct Rate {
	pub target: u32,
	maximum: u32,
	at: Instant,
	last_congestion: Instant,
	loss: Option<u8>,
	limit: Option<(u32, Instant)>,
	estimate: Option<u32>,
}
impl Rate {
	pub fn new(maximum: u32, now: Instant) -> Self {
		Self {
			target: maximum,
			maximum,
			at: now,
			last_congestion: now,
			loss: None,
			limit: None,
			estimate: None,
		}
	}
	pub fn observe(&mut self, loss: Option<u8>, estimate: Option<u32>) {
		if let Some(loss) = loss {
			self.loss = Some(self.loss.map_or(loss, |old| old.max(loss)));
		}
		if let Some(estimate) = estimate {
			// REMB describes the wire rate; leave room for RTP/AEAD and bounded repairs.
			let estimate = (u64::from(estimate) * 4 / 5) as u32;
			self.estimate = Some(self.estimate.map_or(estimate, |old| old.min(estimate)));
		}
	}
	pub fn set_maximum(&mut self, maximum: u32) {
		self.maximum = maximum;
		self.target = self.target.min(maximum);
	}
	pub fn tick(&mut self, now: Instant) -> Option<u32> {
		if now.duration_since(self.at) < Duration::from_secs(1) {
			return None;
		}
		self.at = now;
		let loss = self.loss.take();
		let estimate = self.estimate.take();
		if let Some(estimate) = estimate {
			self.limit = Some((estimate, now));
		}
		let ceiling = self
			.limit
			.filter(|(_, at)| now.duration_since(*at) < Duration::from_secs(5))
			.map_or(self.maximum, |(limit, _)| limit.min(self.maximum))
			.max(250_000.min(self.maximum));
		let mut target = self.target.min(ceiling);
		// Fraction lost is /256. Reduce at >=5%, recover only below 2% for two seconds.
		if loss.is_some_and(|loss| loss >= 13) {
			target = target.saturating_mul(4) / 5;
			self.last_congestion = now;
		} else if target < self.target {
			self.last_congestion = now;
		} else if (loss.is_some_and(|loss| loss <= 5) || (loss.is_none() && estimate.is_some()))
			&& now.duration_since(self.last_congestion) >= Duration::from_secs(2)
		{
			target = target
				.saturating_add((target / 20).max(25_000))
				.min(ceiling);
		}
		target = target.clamp(250_000.min(self.maximum), self.maximum);
		if target == self.target {
			return None;
		}
		self.target = target;
		Some(target)
	}
}

const HISTORY_PACKETS: usize = 2048;
const HISTORY_BYTES: usize = 2 * 1024 * 1024;
const HISTORY_AGE: Duration = Duration::from_secs(1);
struct Sent {
	packet: Packet,
	at: Instant,
	retries: u8,
	last_retry: Option<Instant>,
}
impl Sent {
	fn bytes(&self) -> usize {
		std::mem::size_of::<Self>() + self.packet.payload.capacity()
	}
}

/// DAVE ciphertext only, cleared across every encryption transition.
#[derive(Default)]
pub(crate) struct History {
	packets: VecDeque<Sent>,
	bytes: usize,
	pending: VecDeque<u16>,
}
impl History {
	pub fn clear(&mut self) {
		self.packets.clear();
		self.pending.clear();
		self.bytes = 0;
	}
	pub fn expire(&mut self, now: Instant) {
		while self
			.packets
			.front()
			.is_some_and(|sent| now.duration_since(sent.at) >= HISTORY_AGE)
		{
			self.bytes -= self.packets.pop_front().unwrap().bytes();
		}
		if self.packets.is_empty() {
			self.pending.clear();
		}
	}
	pub fn remember(&mut self, packet: Packet, now: Instant) {
		self.expire(now);
		let sent = Sent {
			packet,
			at: now,
			retries: 0,
			last_retry: None,
		};
		let bytes = sent.bytes();
		if bytes > HISTORY_BYTES {
			return;
		}
		while self.packets.len() >= HISTORY_PACKETS || self.bytes + bytes > HISTORY_BYTES {
			self.bytes -= self.packets.pop_front().unwrap().bytes();
		}
		self.bytes += bytes;
		self.packets.push_back(sent);
	}
	/// A cache miss needs an IDR instead of resending media outside the repair window.
	pub fn request(&mut self, sequences: &[u16], now: Instant) -> bool {
		self.expire(now);
		let mut missing = false;
		for &seq in sequences.iter().take(128) {
			let Some(sent) = self
				.packets
				.iter()
				.find(|sent| sent.packet.header[2..4] == seq.to_be_bytes())
			else {
				missing = true;
				continue;
			};
			if sent.retries >= 2 {
				missing = true;
				continue;
			}
			if self.pending.len() < 128
				&& !self.pending.contains(&seq)
				&& sent
					.last_retry
					.is_none_or(|at| now.duration_since(at) >= Duration::from_millis(50))
			{
				self.pending.push_back(seq);
			}
		}
		missing
	}
	pub fn has_pending(&self) -> bool {
		!self.pending.is_empty()
	}
	pub fn repair(&mut self, ssrc: u32, sequence: &mut u16, now: Instant) -> Option<Packet> {
		self.expire(now);
		if ssrc == 0 {
			return None;
		}
		// Drain stale requests in this bounded pass, rather than charging an MTU
		// of repair budget for each one and blocking newer useful retransmissions.
		while let Some(seq) = self.pending.pop_front() {
			let Some(sent) = self
				.packets
				.iter_mut()
				.find(|sent| sent.packet.header[2..4] == seq.to_be_bytes())
			else {
				continue;
			};
			if sent.retries >= 2 {
				continue;
			}
			let payload_type = match sent.packet.header[1] & 0x7f {
				101 => crate::video_codec::Codec::H264.rtx_payload(),
				103 => crate::video_codec::Codec::H265.rtx_payload(),
				105 => crate::video_codec::Codec::Av1.rtx_payload(),
				_ => continue,
			};
			sent.retries += 1;
			sent.last_retry = Some(now);
			let mut header = sent.packet.header;
			header[1] = (header[1] & 0x80) | payload_type;
			header[2..4].copy_from_slice(&sequence.to_be_bytes());
			header[8..12].copy_from_slice(&ssrc.to_be_bytes());
			*sequence = sequence.wrapping_add(1);
			let mut payload = Vec::with_capacity(sent.packet.payload.len() + 2);
			payload.extend_from_slice(&seq.to_be_bytes());
			payload.extend_from_slice(&sent.packet.payload);
			return Some(Packet { header, payload });
		}
		None
	}
}

/// Packetize an already DAVE-encrypted Annex-B H.264 frame as RFC 6184 NAL/FU-A RTP.
pub(crate) fn packetize(
	frame: &[u8],
	sequence: &mut u16,
	timestamp: u32,
	ssrc: u32,
) -> Result<Vec<Packet>, &'static str> {
	if frame.len() > MAX_DAVE_FRAME {
		return Err("DAVE H264 frame exceeds the sharing limit");
	}
	let nalus = nalus(frame)?;
	let mut packets = Vec::new();
	for (index, nalu) in nalus.iter().enumerate() {
		if nalu.is_empty() {
			continue;
		}
		let last_nalu = index + 1 == nalus.len();
		if nalu.len() <= MAX_MEDIA_PAYLOAD {
			push(
				&mut packets,
				sequence,
				timestamp,
				ssrc,
				101,
				nalu.to_vec(),
				last_nalu,
			)?;
			continue;
		}
		if nalu.len() < 2 {
			return Err("Invalid H264 NAL unit");
		}
		let indicator = (nalu[0] & 0xe0) | 28;
		let kind = nalu[0] & 0x1f;
		let mut offset = 1;
		while offset < nalu.len() {
			let take = (nalu.len() - offset).min(MAX_MEDIA_PAYLOAD - 2);
			let mut payload = Vec::with_capacity(take + 2);
			payload.push(indicator);
			payload.push(
				kind | if offset == 1 { 0x80 } else { 0 }
					| if offset + take == nalu.len() { 0x40 } else { 0 },
			);
			payload.extend_from_slice(&nalu[offset..offset + take]);
			let last = last_nalu && offset + take == nalu.len();
			push(&mut packets, sequence, timestamp, ssrc, 101, payload, last)?;
			offset += take;
		}
	}
	if packets.is_empty() {
		return Err("H264 frame has no NAL units");
	}
	Ok(packets)
}

/// Packetize a DAVE-encrypted AV1 temporal unit using AOM RTP v1.0 aggregation.
pub(crate) fn packetize_av1(
	frame: &[u8],
	keyframe: bool,
	sequence: &mut u16,
	timestamp: u32,
	ssrc: u32,
	payload_type: u8,
) -> Result<Vec<Packet>, &'static str> {
	if frame.len() > MAX_DAVE_FRAME {
		return Err("DAVE AV1 frame exceeds the sharing limit");
	}
	if payload_type > 127 {
		return Err("Invalid AV1 RTP payload type");
	}
	let elements =
		crate::video_av1::send_elements(frame).ok_or("Malformed or oversized AV1 temporal unit")?;
	let mut packets = Vec::new();
	let mut next_sequence = *sequence;
	let mut start = 0;
	while start < elements.len() {
		let first = &elements[start];
		if first.byte_len() + 1 > MAX_MEDIA_PAYLOAD {
			let chunk_size = MAX_MEDIA_PAYLOAD - 1;
			let mut offset = 0;
			while offset < first.byte_len() {
				let end = (offset + chunk_size).min(first.byte_len());
				let first_fragment = offset == 0;
				let last_fragment = end == first.byte_len();
				let n = packets.is_empty() && first_fragment && keyframe && first.kind == 1;
				let mut payload = Vec::with_capacity(1 + end - offset);
				payload.push(
					(u8::from(!first_fragment) << 7)
						| (u8::from(!last_fragment) << 6)
						| 0x10
						| (u8::from(n) << 3),
				);
				append_element_range(first, offset, end, &mut payload);
				push(
					&mut packets,
					&mut next_sequence,
					timestamp,
					ssrc,
					payload_type,
					payload,
					last_fragment && start + 1 == elements.len(),
				)?;
				offset = end;
			}
			start += 1;
			continue;
		}

		let mut end = start;
		let mut element_bytes = 0;
		let mut length_bytes = 0;
		let mut packet_size = 0;
		while end < elements.len() && end - start < 64 {
			let element = &elements[end];
			let count = end - start + 1;
			let prefix_bytes = if count <= 3 {
				length_bytes
			} else {
				length_bytes + leb_len(element.byte_len())
			};
			let candidate = 1 + element_bytes + element.byte_len() + prefix_bytes;
			if candidate > MAX_MEDIA_PAYLOAD {
				break;
			}
			element_bytes += element.byte_len();
			length_bytes += leb_len(element.byte_len());
			packet_size = candidate;
			end += 1;
		}
		let count = end - start;
		let w = if count <= 3 { count as u8 } else { 0 };
		let first_packet = packets.is_empty();
		let n = first_packet && keyframe && first.kind == 1;
		let mut payload = Vec::with_capacity(packet_size);
		payload.push((w << 4) | (u8::from(n) << 3));
		for (index, element) in elements[start..end].iter().enumerate() {
			if w == 0 || index + 1 < count {
				append_leb(element.byte_len(), &mut payload);
			}
			append_element_range(element, 0, element.byte_len(), &mut payload);
		}
		push(
			&mut packets,
			&mut next_sequence,
			timestamp,
			ssrc,
			payload_type,
			payload,
			end == elements.len(),
		)?;
		start = end;
	}
	*sequence = next_sequence;
	Ok(packets)
}

fn append_element_range(
	element: &crate::video_av1::Element<'_>,
	start: usize,
	end: usize,
	out: &mut Vec<u8>,
) {
	if start == 0 {
		out.push(element.header);
	}
	if let Some(extension) = element.extension
		&& start <= 1
		&& end > 1
	{
		out.push(extension);
	}
	let prefix = 1 + usize::from(element.extension.is_some());
	let payload_start = start.saturating_sub(prefix);
	let payload_end = end.saturating_sub(prefix).min(element.payload.len());
	if payload_start < payload_end {
		out.extend_from_slice(&element.payload[payload_start..payload_end]);
	}
}

fn leb_len(mut value: usize) -> usize {
	let mut length = 1;
	while value >= 128 {
		length += 1;
		value >>= 7;
	}
	length
}

fn append_leb(mut value: usize, out: &mut Vec<u8>) {
	while value >= 128 {
		out.push((value as u8 & 127) | 128);
		value >>= 7;
	}
	out.push(value as u8);
}

pub(crate) fn validate_source(frame: &[u8]) -> Result<(), &'static str> {
	if frame.len() > 2 * 1024 * 1024 {
		return Err("H264 frame exceeds the sharing limit");
	}
	nalus(frame).map(|_| ())
}

fn push(
	packets: &mut Vec<Packet>,
	sequence: &mut u16,
	timestamp: u32,
	ssrc: u32,
	payload_type: u8,
	payload: Vec<u8>,
	marker: bool,
) -> Result<(), &'static str> {
	if packets.len() == MAX_FRAGMENTS {
		return Err("Video frame exceeds fragment limit");
	}
	if payload.len() > MAX_PAYLOAD {
		return Err("Video RTP payload exceeds packet limit");
	}
	let mut header = [0; RTP_HEADER];
	header[0] = 0x80;
	header[1] = payload_type | u8::from(marker) << 7;
	header[2..4].copy_from_slice(&sequence.to_be_bytes());
	header[4..8].copy_from_slice(&timestamp.to_be_bytes());
	header[8..12].copy_from_slice(&ssrc.to_be_bytes());
	*sequence = sequence.wrapping_add(1);
	packets.push(Packet { header, payload });
	Ok(())
}

fn nalus(frame: &[u8]) -> Result<Vec<&[u8]>, &'static str> {
	let mut starts = Vec::new();
	let mut at = 0;
	while at + 3 <= frame.len() {
		let size = if frame[at..].starts_with(&[0, 0, 0, 1]) {
			4
		} else if frame[at..].starts_with(&[0, 0, 1]) {
			3
		} else {
			at += 1;
			continue;
		};
		if starts.len() == MAX_FRAGMENTS {
			return Err("H264 frame exceeds fragment limit");
		}
		starts.push((at, size));
		at += size;
	}
	if starts.is_empty() || starts[0].0 != 0 {
		return Err("H264 frame is not Annex-B");
	}
	let mut out = Vec::with_capacity(starts.len());
	for (index, (start, size)) in starts.iter().enumerate() {
		let end = starts.get(index + 1).map_or(frame.len(), |next| next.0);
		if start + size >= end {
			return Err("H264 frame contains an empty NAL unit");
		}
		out.push(&frame[start + size..end]);
	}
	Ok(out)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::{crypto::Dave, test_mls::Delivery};

	fn depacketize(packets: &[Packet]) -> Vec<u8> {
		let mut frame = Vec::new();
		let mut fragmented = false;
		for packet in packets {
			if packet.payload[0] & 0x1f == 28 {
				if packet.payload[1] & 0x80 != 0 {
					assert!(!fragmented);
					frame.extend([0, 0, 0, 1]);
					frame.push((packet.payload[0] & 0xe0) | (packet.payload[1] & 0x1f));
					fragmented = true;
				} else {
					assert!(fragmented);
				}
				frame.extend_from_slice(&packet.payload[2..]);
				if packet.payload[1] & 0x40 != 0 {
					fragmented = false;
				}
			} else {
				assert!(!fragmented);
				frame.extend([0, 0, 0, 1]);
				frame.extend_from_slice(&packet.payload);
			}
		}
		assert!(!fragmented);
		frame
	}
	#[test]
	fn fragments_annex_b_h264_with_a_final_marker() {
		assert!(validate_source(&[0, 0, 0, 1, 0x65, 1, 0, 0, 1]).is_err());
		let mut frame = vec![0, 0, 0, 1, 0x65];
		frame.resize(frame.len() + MAX_PAYLOAD * 2, 7);
		frame.extend([0, 0, 1, 0x41, 9]);
		let mut sequence = 7;
		let packets = packetize(&frame, &mut sequence, 90_000, 11).unwrap();
		assert!(packets.len() > 2 && packets.len() <= MAX_FRAGMENTS);
		assert!(
			packets[..packets.len() - 1]
				.iter()
				.all(|packet| packet.header[1] & 0x80 == 0)
		);
		assert_eq!(packets.last().unwrap().header[1], 101 | 0x80);
		assert!(
			packets
				.iter()
				.all(
					|packet| packet.header.len() + packet.payload.len() + TRANSPORT_OVERHEAD <= MTU
				)
		);
		assert_eq!(packets[0].payload[0] & 0x1f, 28);
		assert_ne!(packets[0].payload[1] & 0x80, 0);
		let mut rebuilt = Vec::new();
		for packet in packets
			.iter()
			.take_while(|packet| packet.payload[0] & 0x1f == 28)
		{
			if packet.payload[1] & 0x80 != 0 {
				rebuilt.push((packet.payload[0] & 0xe0) | (packet.payload[1] & 0x1f));
			}
			rebuilt.extend_from_slice(&packet.payload[2..]);
		}
		assert_eq!(rebuilt, frame[4..5 + MAX_PAYLOAD * 2]);
	}
	#[test]
	fn dave_h264_ciphertext_packetizes_without_extra_start_codes() {
		let server = Delivery::new();
		let mut alice = Dave::new(1, Some(2), 3).unwrap();
		let mut bob = Dave::new(2, Some(1), 3).unwrap();
		alice.session.set_external_sender(&server.external).unwrap();
		bob.session.set_external_sender(&server.external).unwrap();
		let (commit, welcome) = server.add(&mut alice, &bob.key_package().unwrap());
		let mut committed = vec![0, 5];
		committed.extend(commit);
		let mut welcomed = vec![0, 5];
		welcomed.extend(welcome);
		assert_eq!(alice.group_changed(29, &committed).unwrap(), Some(5));
		assert_eq!(bob.group_changed(30, &welcomed).unwrap(), Some(5));
		alice.execute(5).unwrap();
		bob.execute(5).unwrap();

		let mut original = vec![0, 0, 0, 1, 0x67, 0x64, 0, 0x1f, 0xac, 0xd9, 0x40];
		original.extend([0, 0, 0, 1, 0x65, 0x88]);
		original.resize(original.len() + MAX_PAYLOAD * 2, 7);
		let encrypted = alice
			.session
			.encrypt(davey::MediaType::VIDEO, davey::Codec::H264, &original)
			.unwrap()
			.into_owned();
		assert_eq!(nalus(&encrypted).unwrap().len(), 2);
		let mut sequence = 0;
		let packets = packetize(&encrypted, &mut sequence, 90_000, 11).unwrap();
		let restored = depacketize(&packets);
		assert_eq!(restored, encrypted);
		assert_eq!(
			bob.session
				.decrypt(1, davey::MediaType::VIDEO, &restored)
				.unwrap(),
			original
		);
	}
	fn append_av1_obu(frame: &mut Vec<u8>, kind: u8, payload: &[u8]) {
		frame.push((kind << 3) | 2);
		append_leb(payload.len(), frame);
		frame.extend_from_slice(payload);
	}

	fn reassemble_av1(packets: &[Packet]) -> Vec<u8> {
		let mut fragments = crate::video_av1::Fragments::default();
		let mut frame = Vec::new();
		for packet in packets {
			fragments
				.append(&packet.payload, packet.header[1] & 0x80 != 0, &mut frame)
				.unwrap();
		}
		assert!(!fragments.pending());
		frame
	}

	fn av1_obu_types(mut data: &[u8]) -> Vec<u8> {
		let mut kinds = Vec::new();
		while !data.is_empty() {
			let header = data[0];
			let header_len = 1 + usize::from(header & 4 != 0);
			let (len, leb_len) = if header & 2 != 0 {
				crate::video_av1::leb(&data[header_len..]).unwrap()
			} else {
				(data.len() - header_len, 0)
			};
			let end = header_len + leb_len + len;
			assert!(end <= data.len());
			kinds.push((header >> 3) & 15);
			data = &data[end..];
		}
		kinds
	}

	#[test]
	fn dave_av1_roundtrip_aggregates_filtered_obus() {
		let server = Delivery::new();
		let mut alice = Dave::new(1, Some(2), 3).unwrap();
		let mut bob = Dave::new(2, Some(1), 3).unwrap();
		alice.session.set_external_sender(&server.external).unwrap();
		bob.session.set_external_sender(&server.external).unwrap();
		let (commit, welcome) = server.add(&mut alice, &bob.key_package().unwrap());
		let mut committed = vec![0, 5];
		committed.extend(commit);
		let mut welcomed = vec![0, 5];
		welcomed.extend(welcome);
		assert_eq!(alice.group_changed(29, &committed).unwrap(), Some(5));
		assert_eq!(bob.group_changed(30, &welcomed).unwrap(), Some(5));
		alice.execute(5).unwrap();
		bob.execute(5).unwrap();

		let mut original = Vec::new();
		append_av1_obu(&mut original, 2, &[]);
		append_av1_obu(&mut original, 8, &[0x44]);
		append_av1_obu(&mut original, 15, &[0]);
		append_av1_obu(&mut original, 1, &[0x81]);
		append_av1_obu(&mut original, 6, &[0x10, 0x22]);
		let filtered = crate::video_av1::strip_dave_obus(&original).unwrap();
		assert_eq!(av1_obu_types(&filtered), vec![1, 6]);
		let reference = alice
			.session
			.encrypt(davey::MediaType::VIDEO, davey::Codec::AV1, &filtered)
			.unwrap()
			.into_owned();
		let encrypted = alice
			.session
			.encrypt(davey::MediaType::VIDEO, davey::Codec::AV1, &filtered)
			.unwrap()
			.into_owned();
		assert_eq!((encrypted[0] >> 3) & 15, 1);
		assert_eq!(av1_obu_types(&encrypted), vec![1, 6]);
		let direct = bob
			.session
			.decrypt(1, davey::MediaType::VIDEO, &reference)
			.unwrap();

		let mut sequence = 7;
		let packets = packetize_av1(&encrypted, true, &mut sequence, 90_000, 11, 105).unwrap();
		assert_eq!(packets.len(), 1);
		assert_eq!(packets[0].header[1] & 0x7f, 105);
		assert_eq!(packets[0].payload[0] & 0x30, 0x20);
		assert_eq!(packets[0].payload[0] & 8, 8);
		let (_, length_bytes) = crate::video_av1::leb(&packets[0].payload[1..]).unwrap();
		assert_eq!(packets[0].payload[1 + length_bytes] & 2, 0);
		assert_ne!(packets[0].header[1] & 0x80, 0);
		let restored = reassemble_av1(&packets);
		let decrypted = bob
			.session
			.decrypt(1, davey::MediaType::VIDEO, &restored)
			.unwrap();
		assert_eq!(decrypted, direct);
	}

	#[test]
	fn av1_dave_padding_filter_preserves_final_obu_authentication() {
		let server = Delivery::new();
		let mut alice = Dave::new(1, Some(2), 3).unwrap();
		let mut bob = Dave::new(2, Some(1), 3).unwrap();
		alice.session.set_external_sender(&server.external).unwrap();
		bob.session.set_external_sender(&server.external).unwrap();
		let (commit, welcome) = server.add(&mut alice, &bob.key_package().unwrap());
		let mut committed = vec![0, 5];
		committed.extend(commit);
		let mut welcomed = vec![0, 5];
		welcomed.extend(welcome);
		assert_eq!(alice.group_changed(29, &committed).unwrap(), Some(5));
		assert_eq!(bob.group_changed(30, &welcomed).unwrap(), Some(5));
		alice.execute(5).unwrap();
		bob.execute(5).unwrap();

		let mut frame_obu = Vec::new();
		append_av1_obu(&mut frame_obu, 6, &[0x10, 0x22]);
		let mut original = Vec::new();
		append_av1_obu(&mut original, 2, &[]);
		append_av1_obu(&mut original, 8, &[0x44]);
		original.extend_from_slice(&frame_obu);
		append_av1_obu(&mut original, 15, &[0]);
		let filtered = crate::video_av1::strip_dave_obus(&original).unwrap();
		assert_eq!(filtered, frame_obu);
		let filtered_types = av1_obu_types(&filtered);
		assert_eq!(filtered_types.last().copied(), Some(6));
		let mut misplaced_delimiter = frame_obu.clone();
		append_av1_obu(&mut misplaced_delimiter, 2, &[]);
		assert!(crate::video_av1::strip_dave_obus(&[0x32, 2, 0x55]).is_none());
		assert!(crate::video_av1::strip_dave_obus(&misplaced_delimiter).is_none());

		let reference = alice
			.session
			.encrypt(davey::MediaType::VIDEO, davey::Codec::AV1, &filtered)
			.unwrap()
			.into_owned();
		let direct = bob
			.session
			.decrypt(1, davey::MediaType::VIDEO, &reference)
			.unwrap();
		let encrypted = alice
			.session
			.encrypt(davey::MediaType::VIDEO, davey::Codec::AV1, &filtered)
			.unwrap()
			.into_owned();
		assert_eq!(encrypted[0] & 2, 0);
		let mut sequence = 0;
		let packets = packetize_av1(&encrypted, false, &mut sequence, 90_000, 11, 105).unwrap();
		let restored = reassemble_av1(&packets);
		assert_eq!(restored, encrypted);
		let decrypted = bob
			.session
			.decrypt(1, davey::MediaType::VIDEO, &restored)
			.unwrap();
		assert_eq!(decrypted, direct);
	}

	#[test]
	fn av1_packetizer_drops_temporal_delimiter_tile_list_and_padding() {
		let mut frame = Vec::new();
		append_av1_obu(&mut frame, 2, &[]);
		append_av1_obu(&mut frame, 8, &[0x55]);
		append_av1_obu(&mut frame, 15, &[0]);
		append_av1_obu(&mut frame, 1, &[0x80]);
		append_av1_obu(&mut frame, 6, &[0x10]);
		let mut sequence = 0;
		let packets = packetize_av1(&frame, false, &mut sequence, 90_000, 11, 105).unwrap();
		let restored = reassemble_av1(&packets);
		assert_eq!(av1_obu_types(&restored), vec![1, 6]);
	}

	#[test]
	fn av1_packetizer_fragments_large_obus_and_limits_the_n_bit() {
		let large = vec![0x55; MAX_PAYLOAD * 2];
		let mut frame = Vec::new();
		append_av1_obu(&mut frame, 1, &[0x81]);
		append_av1_obu(&mut frame, 6, &large);
		let mut sequence = 0;
		let packets = packetize_av1(&frame, true, &mut sequence, 90_000, 11, 105).unwrap();
		assert!(packets.len() >= 3);
		assert_eq!(packets[0].payload[0] & 8, 8);
		assert!(packets[1..].iter().all(|packet| packet.payload[0] & 8 == 0));
		assert_eq!(packets[1].payload[0] & 0xc0, 0x40);
		for (index, packet) in packets.iter().enumerate() {
			assert!(packet.payload.len() <= MAX_MEDIA_PAYLOAD);
			assert!(packet.header.len() + packet.payload.len() + TRANSPORT_OVERHEAD <= MTU);
			if index >= 2 {
				assert_ne!(packet.payload[0] & 0x80, 0);
			} else {
				assert_eq!(packet.payload[0] & 0x80, 0);
			}
			assert_eq!(packet.header[1] & 0x80 != 0, index + 1 == packets.len());
		}
		let restored = reassemble_av1(&packets);
		assert_eq!(av1_obu_types(&restored), vec![1, 6]);

		let mut sequence = 0;
		let packets = packetize_av1(&frame, false, &mut sequence, 90_000, 11, 105).unwrap();
		assert!(packets.iter().all(|packet| packet.payload[0] & 8 == 0));
		let mut frame_without_sequence = Vec::new();
		append_av1_obu(&mut frame_without_sequence, 6, &[0x10]);
		let packets = packetize_av1(
			&frame_without_sequence,
			true,
			&mut sequence,
			90_000,
			11,
			105,
		)
		.unwrap();
		assert!(packets.iter().all(|packet| packet.payload[0] & 8 == 0));
		let mut sequence_not_first = Vec::new();
		append_av1_obu(&mut sequence_not_first, 6, &[0x10]);
		append_av1_obu(&mut sequence_not_first, 1, &[0x81]);
		let packets =
			packetize_av1(&sequence_not_first, true, &mut sequence, 90_000, 11, 105).unwrap();
		assert!(packets.iter().all(|packet| packet.payload[0] & 8 == 0));
	}

	#[test]
	fn av1_packetizer_uses_w_zero_for_more_than_three_elements() {
		let mut frame = Vec::new();
		for kind in [1, 3, 4, 5, 6] {
			append_av1_obu(&mut frame, kind, &[kind]);
		}
		let mut sequence = 0;
		let packets = packetize_av1(&frame, false, &mut sequence, 90_000, 11, 105).unwrap();
		assert_eq!(packets.len(), 1);
		assert_eq!(packets[0].payload[0] & 0x30, 0);
		assert_eq!(
			av1_obu_types(&reassemble_av1(&packets)),
			vec![1, 3, 4, 5, 6]
		);
	}

	#[test]
	fn av1_packetizer_rejects_malformed_and_unbounded_units_without_partial_packets() {
		let mut malformed = Vec::new();
		append_av1_obu(&mut malformed, 6, &[0x10]);
		malformed.extend([0x32, 2, 0x55]);
		let mut sequence = 19;
		assert!(packetize_av1(&malformed, false, &mut sequence, 0, 1, 105).is_err());
		assert_eq!(sequence, 19);
		assert!(crate::video_av1::send_elements(&[0xb2, 0]).is_none());
		assert!(crate::video_av1::send_elements(&[0x01]).is_none());
		assert!(crate::video_av1::send_elements(&[0x0e]).is_none());
		assert!(crate::video_av1::send_elements(&[0x0e, 1, 0]).is_none());

		let mut too_many = Vec::new();
		for _ in 0..257 {
			append_av1_obu(&mut too_many, 6, &[0]);
		}
		assert!(crate::video_av1::send_elements(&too_many).is_none());
		assert!(crate::video_av1::send_elements(&vec![0; MAX_DAVE_FRAME + 1]).is_none());
	}

	#[test]
	fn av1_history_repair_uses_payload_type_106() {
		let large = vec![0x10; MAX_PAYLOAD * 2];
		let mut frame = Vec::new();
		append_av1_obu(&mut frame, 6, &large);
		let mut media_sequence = 42;
		let packets = packetize_av1(&frame, false, &mut media_sequence, 90_000, 11, 105).unwrap();
		let packet = packets.into_iter().next().unwrap();
		let original_sequence = u16::from_be_bytes([packet.header[2], packet.header[3]]);
		let original_payload = packet.payload.clone();
		assert!(original_payload.len() <= MAX_MEDIA_PAYLOAD);
		let now = Instant::now();
		let mut history = History::default();
		history.remember(packet, now);
		assert!(!history.request(&[original_sequence], now));
		let mut rtx_sequence = 7;
		let repair = history.repair(99, &mut rtx_sequence, now).unwrap();
		assert!(repair.payload.len() <= MAX_PAYLOAD);
		assert_eq!(repair.header[1], 106);
		assert_eq!(&repair.payload[..2], &original_sequence.to_be_bytes());
		assert_eq!(&repair.payload[2..], original_payload.as_slice());
	}
}
