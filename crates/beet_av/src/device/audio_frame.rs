//! [`AudioFrame`], a run of plain PCM, and the [`AudioFormat`] it carries.
use crate::prelude::*;

/// A run of PCM samples: interleaved `f32` in `-1..=1`, with its format and
/// the instant its first sample was captured, or played.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioFrame {
	/// The rate and channels of [`Self::samples`].
	pub format: AudioFormat,
	/// The samples, interleaved by channel.
	pub samples: Vec<f32>,
	/// When the first sample was captured, for an input, or played, for an
	/// output's rendered reference.
	pub at: Instant,
}

/// A sample rate and a channel count.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AudioFormat {
	/// Frames per second.
	pub rate: u32,
	/// Samples per frame.
	pub channels: u16,
}

impl AudioFormat {
	/// 48 kHz mono, what voice is processed and encoded at.
	pub const VOICE: Self = Self::new(48_000, 1);

	/// A format of `rate` frames per second and `channels` samples per frame.
	pub const fn new(rate: u32, channels: u16) -> Self {
		Self { rate, channels }
	}

	/// This format with one channel.
	pub const fn mono(self) -> Self { Self::new(self.rate, 1) }

	/// How long `samples` interleaved samples play for.
	pub fn duration_of(&self, samples: usize) -> Duration {
		self.frames_duration(samples / self.channels.max(1) as usize)
	}

	/// How long `frames` frames play for.
	pub fn frames_duration(&self, frames: usize) -> Duration {
		Duration::from_secs_f64(frames as f64 / self.rate.max(1) as f64)
	}

	/// How many frames play for `duration`, rounded down.
	pub fn frames_in(&self, duration: Duration) -> usize {
		(duration.as_secs_f64() * self.rate as f64) as usize
	}
}

impl AudioFrame {
	/// A frame of `samples` in `format`, its first sample at `at`.
	pub fn new(format: AudioFormat, samples: Vec<f32>, at: Instant) -> Self {
		Self {
			format,
			samples,
			at,
		}
	}

	/// How many frames, one sample per channel, this holds.
	pub fn frames(&self) -> usize {
		self.samples.len() / self.format.channels.max(1) as usize
	}

	/// How long this plays for.
	pub fn duration(&self) -> Duration {
		self.format.frames_duration(self.frames())
	}

	/// The instant just past the last sample.
	pub fn end(&self) -> Instant { self.at + self.duration() }

	/// The largest absolute sample.
	pub fn peak(&self) -> f32 {
		self.samples
			.iter()
			.fold(0., |peak, sample| sample.abs().max(peak))
	}

	/// This frame with its channels averaged into one.
	pub fn into_mono(self) -> Self {
		let channels = self.format.channels.max(1) as usize;
		if channels == 1 {
			return self;
		}
		let samples = self
			.samples
			.chunks_exact(channels)
			.map(|frame| frame.iter().sum::<f32>() / channels as f32)
			.collect();
		Self::new(self.format.mono(), samples, self.at)
	}

	/// A mono frame spread to `channels`, each channel the same sample.
	pub fn into_channels(self, channels: u16) -> Self {
		if self.format.channels == channels {
			return self;
		}
		let mono = self.into_mono();
		let samples = mono
			.samples
			.iter()
			.flat_map(|sample| core::iter::repeat_n(*sample, channels as usize))
			.collect();
		Self::new(
			AudioFormat::new(mono.format.rate, channels),
			samples,
			mono.at,
		)
	}
}


#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[beet_core::test]
	fn mixes_channels() {
		let now = Instant::now();
		let stereo = AudioFrame::new(
			AudioFormat::new(48_000, 2),
			vec![1., 0., 0.5, 0.5],
			now,
		);
		stereo.frames().xpect_eq(2);
		stereo.clone().into_mono().samples.xpect_eq(vec![0.5, 0.5]);
		stereo
			.into_mono()
			.into_channels(2)
			.samples
			.xpect_eq(vec![0.5, 0.5, 0.5, 0.5]);
	}
}
