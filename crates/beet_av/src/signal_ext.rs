//! Synthetic signals and the measurements that tell audio came back as
//! itself: tones and noise to send, and their frequency, level and
//! correlation to read off what returned. Mono throughout.
use crate::prelude::*;

/// A sine tone of `frequency` Hz at half scale.
pub fn tone(frequency: f32, rate: u32, duration: Duration) -> Vec<f32> {
	let len = AudioFormat::new(rate, 1).frames_in(duration);
	(0..len)
		.map(|i| {
			0.5 * ops::sin(
				core::f32::consts::TAU * frequency * i as f32 / rate as f32,
			)
		})
		.collect()
}

/// Shapes `samples` by an envelope, so a tone starts and stops without a
/// click: rising from silence along a straight line over `attack`, and
/// falling back to silence over its last `release` along a curve easing out,
/// the square of what remains, as a struck note's tail does. An attack and a
/// release longer than the signal between them overlap, each scaling the
/// other.
pub fn envelope(
	samples: &mut [f32],
	rate: u32,
	attack: Duration,
	release: Duration,
) {
	let format = AudioFormat::new(rate, 1);
	let (attack, release) =
		(format.frames_in(attack), format.frames_in(release));
	let len = samples.len();
	for (i, sample) in samples.iter_mut().enumerate() {
		if i < attack {
			*sample *= i as f32 / attack as f32;
		}
		let remaining = len - i;
		if remaining <= release {
			let share = (remaining - 1) as f32 / release as f32;
			*sample *= share * share;
		}
	}
}

/// Deterministic white noise at half scale, the same for the same `seed`.
pub fn noise(seed: u32, len: usize) -> Vec<f32> {
	let mut state = seed.max(1);
	(0..len)
		.map(|_| {
			// xorshift32
			state ^= state << 13;
			state ^= state >> 17;
			state ^= state << 5;
			state as f32 / u32::MAX as f32 - 0.5
		})
		.collect()
}

/// The dominant frequency of a tone, by its rising zero crossings.
pub fn frequency(samples: &[f32], rate: u32) -> f32 {
	let crossings: Vec<usize> = samples
		.windows(2)
		.enumerate()
		.filter(|(_, pair)| pair[0] < 0. && pair[1] >= 0.)
		.map(|(i, _)| i)
		.collect();
	match (crossings.first(), crossings.last()) {
		(Some(first), Some(last)) if last > first => {
			(crossings.len() - 1) as f32 * rate as f32 / (last - first) as f32
		}
		_ => 0.,
	}
}

/// The root mean square level.
pub fn rms(samples: &[f32]) -> f32 {
	if samples.is_empty() {
		return 0.;
	}
	ops::sqrt(
		samples.iter().map(|sample| sample * sample).sum::<f32>()
			/ samples.len() as f32,
	)
}

/// The first sample past a tenth of the peak, where a signal begins, or
/// `None` for silence.
pub fn onset(samples: &[f32]) -> Option<usize> {
	let threshold = peak(samples) * 0.1;
	(threshold > 0.0001)
		.then(|| samples.iter().position(|sample| sample.abs() > threshold))
		.flatten()
}

/// From the onset to the last sample past the same threshold: what to
/// measure of a signal, leaving out the silence around it, where a codec's
/// whisper would read as a frequency of its own.
pub fn active(samples: &[f32]) -> &[f32] { &samples[active_range(samples)] }

/// Where [`active`] lies in `samples`, empty at the start for silence, so
/// its end is where a sound's last part fades out, ie a spoken line's last
/// word.
pub fn active_range(samples: &[f32]) -> core::ops::Range<usize> {
	let threshold = peak(samples) * 0.1;
	let Some(start) = onset(samples) else {
		return 0..0;
	};
	let end = samples
		.iter()
		.rposition(|sample| sample.abs() > threshold)
		.map_or(start, |end| end + 1);
	start..end.max(start)
}

/// The largest absolute sample.
pub fn peak(samples: &[f32]) -> f32 {
	samples
		.iter()
		.fold(0., |peak, sample| sample.abs().max(peak))
}

/// `level` relative to `reference`, in decibels.
pub fn decibels(level: f32, reference: f32) -> f32 {
	20. * ops::log10(
		level.max(f32::MIN_POSITIVE) / reference.max(f32::MIN_POSITIVE),
	)
}

/// How `delayed` follows `original`: the lag in samples, up to `max_lag`,
/// at which they correlate best, and that normalized correlation, `1` for
/// a perfect copy at any gain.
pub fn correlate(
	original: &[f32],
	delayed: &[f32],
	max_lag: usize,
) -> (usize, f32) {
	(0..=max_lag.min(delayed.len()))
		.map(|lag| {
			let pairs = original.iter().zip(&delayed[lag..]);
			let (mut dot, mut a, mut b) = (0., 0., 0.);
			for (x, y) in pairs {
				dot += x * y;
				a += x * x;
				b += y * y;
			}
			(lag, dot / ops::sqrt(a * b).max(f32::MIN_POSITIVE))
		})
		.fold(
			(0, f32::MIN),
			|best, next| if next.1 > best.1 { next } else { best },
		)
}


#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[beet_core::test]
	fn measures_its_own_signals() {
		let tone = signal_ext::tone(440., 48_000, Duration::from_secs(1));
		signal_ext::frequency(&tone, 48_000).xpect_close_within(440., 1.);
		signal_ext::rms(&tone).xpect_close_within(0.354, 0.01);
		let noise = signal_ext::noise(7, 4800);
		let mut delayed = vec![0.; 100];
		delayed.extend(noise.iter().map(|sample| sample * 0.5));
		let (lag, correlation) = signal_ext::correlate(&noise, &delayed, 200);
		lag.xpect_eq(100);
		correlation.xpect_close_within(1., 0.001);
		signal_ext::onset(&delayed).xpect_some();
		signal_ext::active(&[0., 0., 1., 0.5, 0.])
			.to_vec()
			.xpect_eq(vec![1., 0.5]);
		signal_ext::active(&[0.; 4]).len().xpect_eq(0);
	}

	#[beet_core::test]
	fn shapes_an_envelope() {
		let mut samples = vec![1.; 10];
		signal_ext::envelope(
			&mut samples,
			1000,
			Duration::from_millis(4),
			Duration::from_millis(2),
		);
		samples.xpect_eq(vec![0., 0.25, 0.5, 0.75, 1., 1., 1., 1., 0.25, 0.]);
	}
}
