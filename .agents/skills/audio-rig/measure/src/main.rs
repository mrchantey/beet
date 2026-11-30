//! Measures a probe recording (`rig.sh record`): a stereo wav whose left is
//! what the virtual microphone heard and whose right is what the virtual
//! speaker played. Reports each side's level, frequency and onset, and the
//! delay from one to the other, by onset and by correlation. A tone's
//! correlation repeats every period, so its delay is the onset's.
//!
//! `rig-measure <probe.wav>`
use beet_av::prelude::*;

fn main() {
	let path = std::env::args().nth(1).expect("usage: rig-measure <probe.wav>");
	let bytes = std::fs::read(&path).expect("reads the recording");
	let (rate, channels, samples) = parse_wav(&bytes);
	assert_eq!(channels, 2, "a probe recording is stereo: microphone, speaker");
	let mic: Vec<f32> = samples.iter().step_by(2).copied().collect();
	let speaker: Vec<f32> = samples.iter().skip(1).step_by(2).copied().collect();
	let mic_onset = report("microphone", &mic, rate);
	let speaker_onset = report("speaker", &speaker, rate);
	let (Some(mic_onset), Some(speaker_onset)) = (mic_onset, speaker_onset) else {
		println!("delay: no signal on one side");
		return;
	};
	println!(
		"delay by onset: {:.1} ms",
		(speaker_onset as f64 - mic_onset as f64) * 1000. / rate as f64
	);
	// a second from the microphone's onset against the speaker's from then
	let window = &mic[mic_onset..(mic_onset + rate as usize).min(mic.len())];
	let (lag, correlation) =
		signal_ext::correlate(window, &speaker[mic_onset..], rate as usize / 2);
	println!(
		"delay by correlation: {:.1} ms (correlation {correlation:.3})",
		lag as f64 * 1000. / rate as f64
	);
}

/// Prints one side's measurements, answering its onset sample.
fn report(name: &str, samples: &[f32], rate: u32) -> Option<usize> {
	let peak = samples.iter().fold(0f32, |peak, sample| peak.max(sample.abs()));
	// the first sample past a tenth of the peak
	let onset = (peak > 0.001)
		.then(|| samples.iter().position(|sample| sample.abs() > peak * 0.1))
		.flatten();
	// from the onset to the last sample past the same threshold, so the
	// codec's whisper in the silence after is not measured
	let end = samples
		.iter()
		.rposition(|sample| sample.abs() > peak * 0.1)
		.map(|end| end + 1)
		.unwrap_or(0);
	let active = onset
		.filter(|onset| *onset < end)
		.map(|onset| &samples[onset..end])
		.unwrap_or(&[]);
	println!(
		"{name}: peak {peak:.3}, rms {:.1} dBFS, frequency {:.1} Hz, onset {}",
		signal_ext::decibels(signal_ext::rms(active), 1.),
		signal_ext::frequency(active, rate),
		onset
			.map(|onset| format!(
				"{:.3} s",
				AudioFormat::new(rate, 1).frames_duration(onset).as_secs_f64()
			))
			.unwrap_or_else(|| "none".into()),
	);
	onset
}

/// A wav's rate, channels and interleaved samples, from 16 bit PCM or 32 bit
/// float.
fn parse_wav(bytes: &[u8]) -> (u32, u16, Vec<f32>) {
	assert_eq!(&bytes[0..4], b"RIFF");
	assert_eq!(&bytes[8..12], b"WAVE");
	let u16_at = |i: usize| u16::from_le_bytes([bytes[i], bytes[i + 1]]);
	let u32_at =
		|i: usize| u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
	let (mut format, mut channels, mut rate, mut bits) = (0, 0, 0, 0);
	let mut offset = 12;
	while offset + 8 <= bytes.len() {
		let id = &bytes[offset..offset + 4];
		let len = u32_at(offset + 4) as usize;
		let body = offset + 8;
		match id {
			b"fmt " => {
				format = u16_at(body);
				channels = u16_at(body + 2);
				rate = u32_at(body + 4);
				bits = u16_at(body + 14);
				// extensible: the sub format's first two bytes
				if format == 0xFFFE {
					format = u16_at(body + 24);
				}
			}
			b"data" => {
				let len = len.min(bytes.len() - body);
				let data = &bytes[body..body + len];
				let samples = match (format, bits) {
					(1, 16) => data
						.chunks_exact(2)
						.map(|pair| i16::from_le_bytes([pair[0], pair[1]]) as f32 / 32768.)
						.collect(),
					(3, 32) => data
						.chunks_exact(4)
						.map(|quad| f32::from_le_bytes([quad[0], quad[1], quad[2], quad[3]]))
						.collect(),
					other => panic!("unsupported wav format {other:?}"),
				};
				return (rate, channels, samples);
			}
			_ => {}
		}
		offset = body + len + len % 2;
	}
	panic!("no data chunk");
}
