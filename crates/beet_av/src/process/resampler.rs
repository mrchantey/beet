//! [`Resampler`], streaming mono audio from one rate to another.
use crate::prelude::*;
use alloc::collections::VecDeque;
use rubato::Resampler as _;
use rubato::audioadapter_buffers::direct::InterleavedSlice;

/// Streams mono audio from one rate to another, ie a device's to the 48 kHz
/// voice is processed at. Samples go in as they arrive and come out as
/// whole chunks resample, so the output trails the input by
/// [`Self::delay`]. Between equal rates it passes audio through untouched.
pub struct Resampler {
	from: u32,
	to: u32,
	/// `None` between equal rates
	inner: Option<rubato::Async<f32>>,
	input: VecDeque<f32>,
	scratch: Vec<f32>,
}

impl Resampler {
	/// A resampler from `from` to `to` frames per second.
	///
	/// ## Errors
	///
	/// Errors when either rate is zero.
	pub fn new(from: u32, to: u32) -> Result<Self> {
		if from == 0 || to == 0 {
			bevybail!("cannot resample from {from} Hz to {to} Hz");
		}
		let inner = (from != to)
			.then(|| {
				rubato::Async::new_sinc(
					to as f64 / from as f64,
					1.0,
					&rubato::SincInterpolationParameters::default(),
					// 10 ms of input per chunk
					from.div_ceil(100) as usize,
					1,
					rubato::FixedAsync::Input,
				)
			})
			.transpose()?;
		let scratch = vec![
			0.;
			inner
				.as_ref()
				.map(|inner| inner.output_frames_max())
				.unwrap_or(0)
		];
		Ok(Self {
			from,
			to,
			inner,
			input: default(),
			scratch,
		})
	}

	/// The rate audio comes in at.
	pub fn from_rate(&self) -> u32 { self.from }

	/// The rate audio goes out at.
	pub fn to_rate(&self) -> u32 { self.to }

	/// Resample `samples`, answering whatever whole chunks are ready.
	///
	/// ## Errors
	///
	/// Errors when resampling fails.
	pub fn process(&mut self, samples: &[f32]) -> Result<Vec<f32>> {
		let Some(inner) = &mut self.inner else {
			return samples.to_vec().xok();
		};
		self.input.extend(samples);
		let mut output = Vec::new();
		while self.input.len() >= inner.input_frames_next() {
			let samples = self.input.make_contiguous();
			let input = InterleavedSlice::new(samples, 1, samples.len())?;
			let capacity = self.scratch.len();
			let mut out =
				InterleavedSlice::new_mut(&mut self.scratch, 1, capacity)?;
			let (consumed, produced) =
				inner.process_into_buffer(&input, &mut out, None)?;
			self.input.drain(..consumed);
			output.extend_from_slice(&self.scratch[..produced]);
		}
		Ok(output)
	}

	/// Resample all of `samples` as one clip: flushed through the filter and
	/// aligned past its delay, so the output is the input's length at the new
	/// rate, sample for sample in time. Drops whatever was held before.
	///
	/// ## Errors
	///
	/// Errors when resampling fails.
	pub fn process_whole(&mut self, samples: &[f32]) -> Result<Vec<f32>> {
		self.reset();
		let Some(inner) = &self.inner else {
			return samples.to_vec().xok();
		};
		let skip = inner.output_delay();
		let expected = (samples.len() as u64 * self.to as u64)
			.div_ceil(self.from as u64) as usize;
		let flush = vec![0.; inner.input_frames_max()];
		let mut output = self.process(samples)?;
		while output.len() < skip + expected {
			output.extend(self.process(&flush)?);
		}
		self.reset();
		output[skip..skip + expected].to_vec().xok()
	}

	/// Resample `frame` to mono at [`Self::to_rate`], answering whatever is
	/// ready, timed by when its first sample was captured.
	///
	/// ## Errors
	///
	/// Errors when the frame is not at [`Self::from_rate`], or resampling
	/// fails.
	pub fn process_frame(&mut self, frame: AudioFrame) -> Result<AudioFrame> {
		if frame.format.rate != self.from {
			bevybail!(
				"resampling from {} Hz, not {} Hz",
				self.from,
				frame.format.rate
			);
		}
		let end = frame.end();
		let samples = self.process(&frame.into_mono().samples)?;
		let format = AudioFormat::new(self.to, 1);
		// what is out is the newest input less what is still held
		let held = self.delay() + format.frames_duration(samples.len());
		let start = end.checked_sub(held).unwrap_or(end);
		AudioFrame::new(format, samples, start).xok()
	}

	/// How far the output trails the input: what is held for the next
	/// chunk and the filter's own delay.
	pub fn delay(&self) -> Duration {
		let Some(inner) = &self.inner else {
			return Duration::ZERO;
		};
		Duration::from_secs_f64(
			self.input.len() as f64 / self.from as f64
				+ inner.output_delay() as f64 / self.to as f64,
		)
	}

	/// Drop what is held, as after a gap in the input.
	pub fn reset(&mut self) {
		self.input.clear();
		if let Some(inner) = &mut self.inner {
			inner.reset();
		}
	}
}


#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[beet_core::test]
	fn keeps_a_tones_frequency() {
		let tone = signal_ext::tone(440., 44_100, Duration::from_secs(1));
		let mut resampler = Resampler::new(44_100, 48_000).unwrap();
		let out = resampler.process(&tone).unwrap();
		// all but what is still held
		(out.len() as f32).xpect_greater_than(47_000.);
		signal_ext::frequency(&out[4800..], 48_000)
			.xpect_close_within(440., 2.);
	}

	#[beet_core::test]
	fn resamples_a_whole_clip_in_time() {
		// a burst a tenth of a second in, so its timing shows
		let mut clip = vec![0.; 2400];
		clip.extend(signal_ext::tone(440., 24_000, Duration::from_millis(200)));
		let out = Resampler::new(24_000, 48_000)
			.unwrap()
			.process_whole(&clip)
			.unwrap();
		out.len().xpect_eq(clip.len() * 2);
		(signal_ext::onset(&out).unwrap() as f32)
			.xpect_close_within(4800., 48.);
	}

	#[beet_core::test]
	fn passes_through_equal_rates() {
		let mut resampler = Resampler::new(48_000, 48_000).unwrap();
		resampler
			.process(&[0.5; 10])
			.unwrap()
			.xpect_eq(vec![0.5; 10]);
		resampler.delay().xpect_eq(Duration::ZERO);
	}
}
