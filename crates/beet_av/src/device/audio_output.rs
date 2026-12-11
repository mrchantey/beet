//! [`AudioOutput`], a speaker by name, whatever backend opened it.
use crate::prelude::*;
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
		AvBackend::try_install_default()?
			.open_audio_output(name)
			.await
	}

	/// An output named `name` writing to `sink`.
	pub fn new(name: impl Into<SmolStr>, sink: impl AudioSink) -> Self {
		Self {
			name: name.into(),
			sink: Box::new(sink),
		}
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
				frame.start,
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
