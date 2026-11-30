//! The lock-free rings between a device callback and the code reading or
//! writing its audio. A callback's side of each never allocates, locks or
//! logs: it copies samples into or out of fixed slots preallocated when the
//! ring is made, so any backend's callback can use them, a downstream one
//! included.
use crate::prelude::*;
use core::sync::atomic::AtomicBool;
use core::sync::atomic::AtomicU32;
use core::sync::atomic::Ordering;
use crossbeam_queue::ArrayQueue;

/// What a microphone's callback captured, waiting to be read: the device
/// pushes ([`Self::push`]) and the reader pops ([`Self::pop`]). A push
/// finding the ring full drops what it could not fit, so a slow reader loses
/// the newest audio rather than stalling the device.
pub struct CaptureRing {
	format: AudioFormat,
	queue: ArrayQueue<Slot>,
	meter: PeakMeter,
	/// a push found the ring full since the last read
	overrun: AtomicBool,
	/// the device failed, or its writer is gone
	closed: AtomicBool,
	failure: AtomicBool,
}

/// What a speaker's callback plays: the writer pushes ([`Self::push`]) and
/// the device renders ([`Self::render`]), keeping what it played as the
/// echo reference ([`Self::pop_rendered`]).
///
/// Every push is tagged with the ring's epoch, and [`Self::clear`] bumps it:
/// whatever is queued, and whatever the device is halfway through, is
/// dropped at once.
pub struct PlaybackRing {
	format: AudioFormat,
	queue: ArrayQueue<Slot>,
	rendered: ArrayQueue<Slot>,
	meter: PeakMeter,
	epoch: AtomicU32,
	/// samples queued and not yet played
	queued: AtomicU32,
	/// frames played from the queue since the last clear
	played: AtomicU32,
	failure: AtomicBool,
}

/// What a device callback rendering a [`PlaybackRing`] keeps between
/// callbacks: the slot it is halfway through. Owned by the callback.
#[derive(Default)]
pub struct RenderCursor {
	slot: Option<Slot>,
	offset: usize,
}

/// The largest absolute sample seen since it was last taken, shared between
/// a callback recording and a meter reading it.
#[derive(Default)]
pub struct PeakMeter(AtomicU32);

/// Samples per slot.
const SLOT: usize = 512;
/// Slots in each ring, at least 2.5 s of 48 kHz stereo even when every
/// callback is a tenth of a slot short of filling one.
const SLOTS: usize = 512;

/// One preallocated run of samples moving through a ring.
#[derive(Clone)]
struct Slot {
	samples: [f32; SLOT],
	len: usize,
	at: Instant,
	epoch: u32,
}

impl Slot {
	fn new(at: Instant, epoch: u32) -> Self {
		Self {
			samples: [0.; SLOT],
			len: 0,
			at,
			epoch,
		}
	}

	fn into_frame(self, format: AudioFormat) -> AudioFrame {
		AudioFrame::new(format, self.samples[..self.len].to_vec(), self.at)
	}
}

impl CaptureRing {
	/// An empty ring of `format` audio.
	pub fn new(format: AudioFormat) -> Self {
		Self {
			format,
			queue: ArrayQueue::new(SLOTS),
			meter: default(),
			overrun: default(),
			closed: default(),
			failure: default(),
		}
	}

	/// The format of what is pushed.
	pub fn format(&self) -> AudioFormat { self.format }

	/// Copy interleaved `samples`, the first captured at `at`, into the ring:
	/// the device callback's side, which allocates, locks and logs nothing.
	/// Answers whether all of it fit.
	pub fn push(
		&self,
		at: Instant,
		samples: impl IntoIterator<Item = f32>,
	) -> bool {
		let channels = self.format.channels.max(1) as usize;
		// whole frames per slot, so no frame straddles two
		let capacity = SLOT - SLOT % channels;
		let mut slot = Slot::new(at, 0);
		let mut pushed = 0;
		let mut fit = true;
		for sample in samples {
			self.meter.record(sample);
			slot.samples[slot.len] = sample;
			slot.len += 1;
			if slot.len == capacity {
				pushed += slot.len;
				let next = Slot::new(at + self.format.duration_of(pushed), 0);
				fit &= self
					.queue
					.push(core::mem::replace(&mut slot, next))
					.is_ok();
			}
		}
		if slot.len > 0 {
			fit &= self.queue.push(slot).is_ok();
		}
		if !fit {
			self.overrun.store(true, Ordering::Release);
		}
		fit
	}

	/// The oldest captured frame, if any.
	pub fn pop(&self) -> Option<AudioFrame> {
		self.queue.pop().map(|slot| slot.into_frame(self.format))
	}

	/// Whether a push found the ring full since this was last asked.
	pub fn take_overrun(&self) -> bool {
		self.overrun.swap(false, Ordering::AcqRel)
	}

	/// The peak level since it was last taken.
	pub fn take_level(&self) -> f32 { self.meter.take() }

	/// Mark the stream ended: a reader drains what is queued, then ends.
	pub fn close(&self) { self.closed.store(true, Ordering::Release); }

	/// Mark the device failed: a reader drains what is queued, then errors.
	pub fn fail(&self) {
		self.failure.store(true, Ordering::Release);
		self.close();
	}

	/// Whether the stream ended, and if so whether by failure.
	pub fn closed(&self) -> Option<bool> {
		self.closed
			.load(Ordering::Acquire)
			.then(|| self.failure.load(Ordering::Acquire))
	}
}

impl PlaybackRing {
	/// An empty ring of `format` audio.
	pub fn new(format: AudioFormat) -> Self {
		Self {
			format,
			queue: ArrayQueue::new(SLOTS),
			rendered: ArrayQueue::new(SLOTS),
			meter: default(),
			epoch: default(),
			queued: default(),
			played: default(),
			failure: default(),
		}
	}

	/// The format the device plays.
	pub fn format(&self) -> AudioFormat { self.format }

	/// Queue interleaved `samples` for play, answering how many fit.
	pub fn push(&self, samples: &[f32]) -> usize {
		let channels = self.format.channels.max(1) as usize;
		let capacity = SLOT - SLOT % channels;
		let epoch = self.epoch.load(Ordering::Acquire);
		let mut accepted = 0;
		for chunk in samples.chunks(capacity) {
			let mut slot = Slot::new(Instant::now(), epoch);
			slot.samples[..chunk.len()].copy_from_slice(chunk);
			slot.len = chunk.len();
			self.queued.fetch_add(chunk.len() as u32, Ordering::AcqRel);
			if self.queue.push(slot).is_err() {
				self.queued.fetch_sub(chunk.len() as u32, Ordering::AcqRel);
				break;
			}
			accepted += chunk.len();
		}
		accepted
	}

	/// How long what is queued plays for.
	pub fn queued(&self) -> Duration {
		self.format
			.duration_of(self.queued.load(Ordering::Acquire) as usize)
	}

	/// How long has played from the queue since the last clear.
	pub fn played(&self) -> Duration {
		self.format
			.frames_duration(self.played.load(Ordering::Acquire) as usize)
	}

	/// Drop everything queued and whatever the device is halfway through,
	/// answering how long had played since the last clear.
	pub fn clear(&self) -> Duration {
		self.epoch.fetch_add(1, Ordering::AcqRel);
		while let Some(slot) = self.queue.pop() {
			self.queued.fetch_sub(slot.len as u32, Ordering::AcqRel);
		}
		self.format
			.frames_duration(self.played.swap(0, Ordering::AcqRel) as usize)
	}

	/// Fill `out`, interleaved, with what is queued and silence past it,
	/// keeping the result as the echo reference: the device callback's
	/// side, which allocates, locks and logs nothing. `at` is when the first
	/// sample reaches the speaker.
	pub fn render(
		&self,
		out: &mut [f32],
		at: Instant,
		cursor: &mut RenderCursor,
	) {
		let epoch = self.epoch.load(Ordering::Acquire);
		let channels = self.format.channels.max(1) as usize;
		let mut played = 0;
		for sample in out.iter_mut() {
			*sample = self.next_sample(epoch, cursor, &mut played);
			self.meter.record(*sample);
		}
		self.played
			.fetch_add((played / channels) as u32, Ordering::AcqRel);
		// the reference, silence included, so its timing stays continuous
		let capacity = SLOT - SLOT % channels;
		let mut offset = 0;
		for chunk in out.chunks(capacity) {
			let mut slot =
				Slot::new(at + self.format.duration_of(offset), epoch);
			slot.samples[..chunk.len()].copy_from_slice(chunk);
			slot.len = chunk.len();
			offset += chunk.len();
			// a full reference means nobody reads it, so the oldest goes
			self.rendered.force_push(slot);
		}
	}

	/// What the device played, oldest first, silence included.
	pub fn pop_rendered(&self) -> Option<AudioFrame> {
		self.rendered.pop().map(|slot| slot.into_frame(self.format))
	}

	/// The peak level since it was last taken.
	pub fn take_level(&self) -> f32 { self.meter.take() }

	/// Mark the device failed.
	pub fn fail(&self) { self.failure.store(true, Ordering::Release); }

	/// Whether the device failed.
	pub fn failed(&self) -> bool { self.failure.load(Ordering::Acquire) }

	fn next_sample(
		&self,
		epoch: u32,
		cursor: &mut RenderCursor,
		played: &mut usize,
	) -> f32 {
		// a slot from before a clear, or spent, is let go
		if let Some(slot) = &cursor.slot
			&& (slot.epoch != epoch || cursor.offset == slot.len)
		{
			let left = slot.len - cursor.offset;
			if left > 0 {
				self.queued.fetch_sub(left as u32, Ordering::AcqRel);
			}
			cursor.slot = None;
		}
		while cursor.slot.is_none() {
			let Some(slot) = self.queue.pop() else {
				return 0.;
			};
			if slot.epoch == epoch && slot.len > 0 {
				cursor.slot = Some(slot);
				cursor.offset = 0;
			} else {
				self.queued.fetch_sub(slot.len as u32, Ordering::AcqRel);
			}
		}
		let Some(slot) = &cursor.slot else {
			return 0.;
		};
		let sample = slot.samples[cursor.offset];
		cursor.offset += 1;
		*played += 1;
		self.queued.fetch_sub(1, Ordering::AcqRel);
		if sample.is_finite() {
			sample.clamp(-1., 1.)
		} else {
			0.
		}
	}
}

impl PeakMeter {
	/// Record a sample: lock free, so a device callback may.
	pub fn record(&self, sample: f32) {
		// a positive finite f32's bits order as the value does
		let level = sample.abs();
		if level.is_finite() {
			self.0.fetch_max(level.min(1.).to_bits(), Ordering::Relaxed);
		}
	}

	/// The peak since it was last taken, from `0` to `1`.
	pub fn take(&self) -> f32 {
		f32::from_bits(self.0.swap(0, Ordering::AcqRel))
	}
}


#[cfg(test)]
mod test {
	use super::*;

	fn format() -> AudioFormat { AudioFormat::new(1000, 1) }

	#[beet_core::test]
	fn a_clear_empties_the_queue() {
		let ring = PlaybackRing::new(format());
		let mut cursor = RenderCursor::default();
		ring.push(&[0.5; 2000]).xpect_eq(2000);
		ring.queued().xpect_eq(Duration::from_secs(2));
		let mut out = [0.; 100];
		ring.render(&mut out, Instant::now(), &mut cursor);
		out.to_vec().xpect_eq(vec![0.5; 100]);
		ring.played().xpect_eq(Duration::from_millis(100));

		ring.clear().xpect_eq(Duration::from_millis(100));
		ring.render(&mut out, Instant::now(), &mut cursor);
		// the slot the device was halfway through went with the queue
		out.to_vec().xpect_eq(vec![0.; 100]);
		ring.queued().xpect_eq(Duration::ZERO);
		ring.played().xpect_eq(Duration::ZERO);
	}

	#[beet_core::test]
	fn keeps_what_played_as_the_reference() {
		let ring = PlaybackRing::new(format());
		let mut cursor = RenderCursor::default();
		ring.push(&[0.25; 10]);
		let mut out = [0.; 20];
		ring.render(&mut out, Instant::now(), &mut cursor);
		let rendered = ring.pop_rendered().unwrap();
		rendered.samples[..10].to_vec().xpect_eq(vec![0.25; 10]);
		rendered.samples[10..].to_vec().xpect_eq(vec![0.; 10]);
		ring.take_level().xpect_eq(0.25);
		ring.take_level().xpect_eq(0.);
	}

	#[beet_core::test]
	fn captures_whole_frames_per_slot() {
		let ring = CaptureRing::new(AudioFormat::new(1000, 3));
		let at = Instant::now();
		ring.push(at, (0..1200).map(|i| i as f32 / 1200.))
			.xpect_true();
		let first = ring.pop().unwrap();
		// 510 is the most samples of whole 3 channel frames a slot holds
		first.samples.len().xpect_eq(510);
		first.at.xpect_eq(at);
		let second = ring.pop().unwrap();
		second.at.xpect_eq(at + Duration::from_millis(170));
		ring.pop().unwrap().samples.len().xpect_eq(180);
		ring.pop().xpect_none();
	}
}
