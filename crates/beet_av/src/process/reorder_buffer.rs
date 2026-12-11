//! [`ReorderBuffer`], packets back in sequence order.
use crate::prelude::*;

/// Puts packets arriving out of order back in sequence order, holding a few
/// while one is missing and giving that one up as lost once enough have
/// passed it or it is late, so its gap is concealed rather than waited on.
/// Sequence numbers are RTP's, sixteen bits that wrap.
pub struct ReorderBuffer {
	/// how many packets may wait behind a missing one
	depth: usize,
	/// how long a packet may wait behind a missing one
	latency: Duration,
	/// the sequence number played next, once the first has arrived
	next: Option<u16>,
	held: BTreeMap<u16, (Vec<u8>, Instant)>,
}

/// What a [`ReorderBuffer`] answers next.
#[derive(Debug, Clone, PartialEq)]
pub enum Reordered {
	/// The next packet in order.
	Packet(Vec<u8>),
	/// The next packet is lost: conceal it.
	Lost,
}

/// A gap larger than this many packets is a new stream, skipped to rather
/// than concealed.
const MAX_CONCEALED: u16 = 5;

impl Default for ReorderBuffer {
	/// Three packets, or 60 ms, of voice.
	fn default() -> Self { Self::new(3, Duration::from_millis(60)) }
}

impl ReorderBuffer {
	/// A buffer holding up to `depth` packets, or `latency`, behind a
	/// missing one.
	pub fn new(depth: usize, latency: Duration) -> Self {
		Self {
			depth: depth.max(1),
			latency,
			next: None,
			held: default(),
		}
	}

	/// Take packet `seq`, arrived at `now`. One older than what has played
	/// is too late, and dropped.
	pub fn push(&mut self, seq: u16, data: Vec<u8>, now: Instant) {
		let next = *self.next.get_or_insert(seq);
		// behind the next one, by wrapping distance
		if seq.wrapping_sub(next) >= 0x8000 {
			return;
		}
		self.held.insert(seq, (data, now));
	}

	/// The next packet in order, a lost one to conceal, or `None` while
	/// waiting is still worth it at `now`.
	pub fn pop(&mut self, now: Instant) -> Option<Reordered> {
		let next = self.next?;
		if let Some((data, _)) = self.held.remove(&next) {
			self.next = Some(next.wrapping_add(1));
			return Some(Reordered::Packet(data));
		}
		let nearest =
			self.held.keys().map(|seq| seq.wrapping_sub(next)).min()?;
		if nearest > MAX_CONCEALED {
			// a new stream: start from it
			self.next = Some(next.wrapping_add(nearest));
			return self.pop(now);
		}
		let oldest = self.held.values().map(|(_, start)| *start).min()?;
		if self.held.len() >= self.depth
			|| now.saturating_duration_since(oldest) >= self.latency
		{
			self.next = Some(next.wrapping_add(1));
			return Some(Reordered::Lost);
		}
		None
	}

	/// Drop everything held and forget the sequence, so the next packet
	/// starts it again.
	pub fn clear(&mut self) {
		self.held.clear();
		self.next = None;
	}
}


#[cfg(test)]
mod test {
	use super::*;

	fn drain(buffer: &mut ReorderBuffer, now: Instant) -> Vec<Reordered> {
		core::iter::from_fn(|| buffer.pop(now)).collect()
	}

	#[beet_core::test]
	fn puts_packets_back_in_order() {
		let now = Instant::now();
		let mut buffer = ReorderBuffer::default();
		for seq in [65534u16, 0, 65535, 1] {
			buffer.push(seq, vec![seq as u8], now);
		}
		drain(&mut buffer, now).xpect_eq(vec![
			Reordered::Packet(vec![254]),
			Reordered::Packet(vec![255]),
			Reordered::Packet(vec![0]),
			Reordered::Packet(vec![1]),
		]);
	}

	#[beet_core::test]
	fn gives_up_on_a_missing_packet() {
		let now = Instant::now();
		let mut buffer = ReorderBuffer::default();
		buffer.push(0, vec![0], now);
		buffer.push(2, vec![2], now);
		// one waiting is worth waiting on
		drain(&mut buffer, now).xpect_eq(vec![Reordered::Packet(vec![0])]);
		// until it is late
		drain(&mut buffer, now + Duration::from_millis(60))
			.xpect_eq(vec![Reordered::Lost, Reordered::Packet(vec![2])]);
		// and one arriving after is dropped
		buffer.push(1, vec![1], now);
		drain(&mut buffer, now).xpect_empty();
	}
}
