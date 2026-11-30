//! [`PeakMeter`], a level shared between a device callback and a meter.
use core::sync::atomic::AtomicU32;
use core::sync::atomic::Ordering;

/// The largest absolute sample seen since it was last taken, shared between
/// a callback recording and a meter reading it.
#[derive(Default)]
pub struct PeakMeter(AtomicU32);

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
