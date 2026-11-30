//! [`AudioOutput`], a speaker by name, whatever backend opened it.
use crate::prelude::*;
use alloc::sync::Arc;
use core::any::Any;

/// A speaker: frames written to it play in order, opened by device name
/// through the installed [`AvBackend`] ([`Self::open`]), or scripted for a
/// test with no backend at all ([`Self::scripted`]).
///
/// It keeps what actually played, silence included, as the echo reference
/// ([`Self::take_rendered`]), and [`Self::clear`] drops whatever is queued
/// at once. Dropping the handle closes the device.
pub struct AudioOutput {
	name: SmolStr,
	sink: Box<dyn AudioSink>,
}

/// What an [`AudioOutput`] writes to: a backend's live half of one speaker.
/// Never `Send`, since a browser's audio context is not.
pub trait AudioSink: 'static {
	/// The format the device plays.
	fn format(&self) -> AudioFormat;
	/// Queue interleaved samples in [`Self::format`], answering how many fit.
	fn write(&mut self, samples: &[f32]) -> Result<usize>;
	/// How long what is queued plays for.
	fn queued(&self) -> Duration;
	/// How long has played since the last clear.
	fn played(&self) -> Duration;
	/// Drop what is queued at once, answering how long had played since the
	/// last clear.
	fn clear(&mut self) -> Duration;
	/// What the device played, oldest first, silence included; `None` once
	/// nothing more has, or where the backend keeps no reference.
	fn take_rendered(&mut self) -> Option<AudioFrame>;
	/// The peak level since it was last asked, from `0` to `1`.
	fn take_level(&mut self) -> f32;
	/// This sink, so a backend can reach its own.
	fn as_any(&self) -> &dyn Any;
}

/// The test's side of a scripted [`AudioOutput`]: it renders what the
/// output queued, as a device callback would, and keeps all it heard.
pub struct ScriptedOutput {
	ring: Arc<PlaybackRing>,
	cursor: RenderCursor,
	heard: Vec<f32>,
}

/// An [`AudioSink`] over a [`PlaybackRing`] a device callback renders.
pub struct RingSink {
	ring: Arc<PlaybackRing>,
	/// whatever keeps the device open, ie its stream, dropped with this
	_device: Option<Box<dyn Any>>,
}

/// How much [`AudioOutput::play`] lets queue before it waits.
const MAX_QUEUED: Duration = Duration::from_millis(200);

impl AudioOutput {
	/// Open the speaker named `name` through the installed backend,
	/// [`DeviceInfo::DEFAULT`] for its default.
	///
	/// ## Errors
	///
	/// Errors when no backend is installed, or it has no such speaker.
	pub async fn open(name: &str) -> Result<Self> {
		AvBackend::get()?.open_audio_output(name).await
	}

	/// An output named `name` writing to `sink`.
	pub fn new(name: impl Into<SmolStr>, sink: impl AudioSink) -> Self {
		Self {
			name: name.into(),
			sink: Box::new(sink),
		}
	}

	/// A scripted output of `format` and its test side, needing no backend.
	pub fn scripted(format: AudioFormat) -> (Self, ScriptedOutput) {
		let ring = Arc::new(PlaybackRing::new(format));
		(
			Self::new("scripted", RingSink::new(ring.clone(), None)),
			ScriptedOutput {
				ring,
				cursor: default(),
				heard: default(),
			},
		)
	}

	/// The device's name.
	pub fn name(&self) -> &str { &self.name }

	/// The format the device plays.
	pub fn format(&self) -> AudioFormat { self.sink.format() }

	/// Queue `frame` without waiting, answering how many of its samples fit.
	///
	/// ## Errors
	///
	/// Errors when the frame is not in the device's format, or the device
	/// failed.
	pub fn write(&mut self, frame: &AudioFrame) -> Result<usize> {
		if frame.format != self.format() {
			bevybail!(
				"`{}` plays {:?}, not {:?}: resample first",
				self.name,
				self.format(),
				frame.format
			);
		}
		self.sink.write(&frame.samples)
	}

	/// Queue all of `frame`, waiting while more than a little is queued.
	///
	/// ## Errors
	///
	/// Errors as [`Self::write`] does.
	pub async fn play(&mut self, frame: &AudioFrame) -> Result {
		let mut offset = 0;
		while offset < frame.samples.len() {
			while self.sink.queued() > MAX_QUEUED {
				time_ext::sleep(Duration::from_millis(5)).await;
			}
			let rest = AudioFrame::new(
				frame.format,
				frame.samples[offset..].to_vec(),
				frame.at,
			);
			offset += self.write(&rest)?;
		}
		Ok(())
	}

	/// How long what is queued plays for.
	pub fn queued(&self) -> Duration { self.sink.queued() }

	/// How long has played since the last clear.
	pub fn played(&self) -> Duration { self.sink.played() }

	/// Drop what is queued at once, answering how long had played since the
	/// last clear.
	pub fn clear(&mut self) -> Duration { self.sink.clear() }

	/// What the device played, oldest first, silence included.
	pub fn take_rendered(&mut self) -> Option<AudioFrame> {
		self.sink.take_rendered()
	}

	/// The peak level since it was last asked.
	pub fn take_level(&mut self) -> f32 { self.sink.take_level() }

	/// The sink, for a backend reaching its own.
	pub fn sink(&self) -> &dyn Any { self.sink.as_any() }
}

impl core::fmt::Debug for AudioOutput {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("AudioOutput")
			.field("name", &self.name)
			.field("format", &self.format())
			.finish()
	}
}

impl ScriptedOutput {
	/// Render `frames` frames as a device callback would, answering what
	/// played.
	pub fn render(&mut self, frames: usize) -> AudioFrame {
		let format = self.ring.format();
		let mut out = vec![0.; frames * format.channels as usize];
		let at = Instant::now();
		self.ring.render(&mut out, at, &mut self.cursor);
		self.heard.extend_from_slice(&out);
		AudioFrame::new(format, out, at)
	}

	/// Render `duration` of audio, as [`Self::render`] does.
	pub fn render_for(&mut self, duration: Duration) -> AudioFrame {
		let frames = self.ring.format().frames_in(duration);
		self.render(frames)
	}

	/// Everything rendered so far, interleaved.
	pub fn heard(&self) -> &[f32] { &self.heard }
}

impl RingSink {
	/// A sink writing to `ring`, holding `device` open for as long as it
	/// lives.
	pub fn new(ring: Arc<PlaybackRing>, device: Option<Box<dyn Any>>) -> Self {
		Self {
			ring,
			_device: device,
		}
	}
}

impl AudioSink for RingSink {
	fn format(&self) -> AudioFormat { self.ring.format() }

	fn write(&mut self, samples: &[f32]) -> Result<usize> {
		if self.ring.failed() {
			bevybail!("the speaker failed");
		}
		self.ring.push(samples).xok()
	}

	fn queued(&self) -> Duration { self.ring.queued() }

	fn played(&self) -> Duration { self.ring.played() }

	fn clear(&mut self) -> Duration { self.ring.clear() }

	fn take_rendered(&mut self) -> Option<AudioFrame> {
		self.ring.pop_rendered()
	}

	fn take_level(&mut self) -> f32 { self.ring.take_level() }

	fn as_any(&self) -> &dyn Any { self }
}


#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[beet_core::test]
	async fn plays_what_was_written() {
		let format = AudioFormat::new(1000, 1);
		let (mut output, mut speaker) = AudioOutput::scripted(format);
		output
			.play(&AudioFrame::new(format, vec![0.5; 50], Instant::now()))
			.await
			.unwrap();
		output.queued().xpect_eq(Duration::from_millis(50));
		speaker.render(100).samples[..50]
			.to_vec()
			.xpect_eq(vec![0.5; 50]);
		output.take_rendered().unwrap().samples.len().xpect_eq(100);
		speaker.heard().len().xpect_eq(100);
	}

	#[beet_core::test]
	fn refuses_another_format() {
		let (mut output, _speaker) = AudioOutput::scripted(AudioFormat::VOICE);
		output
			.write(&AudioFrame::new(
				AudioFormat::new(44_100, 2),
				vec![0.; 4],
				Instant::now(),
			))
			.xpect_err();
	}
}
