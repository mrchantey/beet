//! [`AudioInput`], a microphone by name, whatever backend opened it.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::exports::futures_lite::Stream;
use core::any::Any;
use core::pin::Pin;
use core::task::Context;
use core::task::Poll;

/// A microphone: a stream of [`AudioFrame`] in its device's format, opened
/// by device name through the installed [`AvBackend`] ([`Self::open`]), or
/// scripted for a test with no backend at all ([`Self::scripted`]).
///
/// The stream ends when the device does and errors when it fails. Dropping
/// the handle closes the device.
pub struct AudioInput {
	name: SmolStr,
	source: Box<dyn AudioSource>,
}

/// What an [`AudioInput`] reads from: a backend's live half of one
/// microphone. Never `Send`, since a browser's media stream is not.
pub trait AudioSource: 'static {
	/// The format every frame arrives in.
	fn format(&self) -> AudioFormat;
	/// The next captured frame, `None` once the device ends.
	fn poll_frame(
		&mut self,
		cx: &mut Context<'_>,
	) -> Poll<Option<Result<AudioFrame>>>;
	/// The peak level since it was last asked, from `0` to `1`.
	fn take_level(&mut self) -> f32;
	/// This source, so a backend can reach its own, ie a browser's track.
	fn as_any(&self) -> &dyn Any;
}

/// The test's side of a scripted [`AudioInput`]: what it pushes the input
/// reads, as a device callback's capture would be. Dropping it ends the
/// input's stream once what was pushed is read.
pub struct ScriptedInput {
	ring: Arc<CaptureRing>,
	next: Option<Instant>,
}

/// An [`AudioSource`] over a [`CaptureRing`] a device callback pushes into,
/// read every few milliseconds since the callback wakes nothing.
pub struct RingSource {
	ring: Arc<CaptureRing>,
	wait: Option<Pin<Box<dyn Future<Output = ()>>>>,
	/// whatever keeps the device open, ie its stream, dropped with this
	_device: Option<Box<dyn Any>>,
}

/// How often a [`RingSource`] looks for what its callback pushed.
const SERVICE_INTERVAL: Duration = Duration::from_millis(5);

impl AudioInput {
	/// Open the microphone named `name` through the installed backend,
	/// [`DeviceInfo::DEFAULT`] for its default.
	///
	/// ## Errors
	///
	/// Errors when no backend is installed, or it has no such microphone.
	pub async fn open(name: &str) -> Result<Self> {
		AvBackend::get()?.open_audio_input(name).await
	}

	/// An input named `name` reading `source`.
	pub fn new(name: impl Into<SmolStr>, source: impl AudioSource) -> Self {
		Self {
			name: name.into(),
			source: Box::new(source),
		}
	}

	/// A scripted input of `format` and its test side, needing no backend.
	pub fn scripted(format: AudioFormat) -> (Self, ScriptedInput) {
		let ring = Arc::new(CaptureRing::new(format));
		(
			Self::new("scripted", RingSource::new(ring.clone(), None)),
			ScriptedInput { ring, next: None },
		)
	}

	/// The device's name.
	pub fn name(&self) -> &str { &self.name }

	/// The format every frame arrives in.
	pub fn format(&self) -> AudioFormat { self.source.format() }

	/// The peak level since it was last asked.
	pub fn take_level(&mut self) -> f32 { self.source.take_level() }

	/// The source, for a backend reaching its own.
	pub fn source(&self) -> &dyn Any { self.source.as_any() }

	/// A frame already captured, without waiting for one.
	pub fn try_frame(&mut self) -> Option<Result<AudioFrame>> {
		let mut cx = Context::from_waker(core::task::Waker::noop());
		match self.source.poll_frame(&mut cx) {
			Poll::Ready(frame) => frame,
			Poll::Pending => None,
		}
	}
}

impl Stream for AudioInput {
	type Item = Result<AudioFrame>;

	fn poll_next(
		mut self: Pin<&mut Self>,
		cx: &mut Context<'_>,
	) -> Poll<Option<Self::Item>> {
		self.source.poll_frame(cx)
	}
}

impl core::fmt::Debug for AudioInput {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("AudioInput")
			.field("name", &self.name)
			.field("format", &self.format())
			.finish()
	}
}

impl ScriptedInput {
	/// Push interleaved `samples` as one capture, timed to follow the last.
	pub fn push(&mut self, samples: &[f32]) -> &mut Self {
		let at = self.next.unwrap_or_else(Instant::now);
		self.ring.push(at, samples.iter().copied());
		self.next = Some(at + self.ring.format().duration_of(samples.len()));
		self
	}

	/// Fail the device: the input errors once what was pushed is read.
	pub fn fail(&self) { self.ring.fail(); }
}

impl Drop for ScriptedInput {
	fn drop(&mut self) { self.ring.close(); }
}

impl RingSource {
	/// A source reading `ring`, holding `device` open for as long as it
	/// lives.
	pub fn new(ring: Arc<CaptureRing>, device: Option<Box<dyn Any>>) -> Self {
		Self {
			ring,
			wait: None,
			_device: device,
		}
	}
}

impl AudioSource for RingSource {
	fn format(&self) -> AudioFormat { self.ring.format() }

	fn poll_frame(
		&mut self,
		cx: &mut Context<'_>,
	) -> Poll<Option<Result<AudioFrame>>> {
		loop {
			if let Some(frame) = self.ring.pop() {
				self.wait = None;
				return Poll::Ready(Some(Ok(frame)));
			}
			match self.ring.closed() {
				Some(true) => {
					return Poll::Ready(Some(Err(bevyhow!(
						"the microphone failed"
					))));
				}
				Some(false) => return Poll::Ready(None),
				None => {}
			}
			let wait = self.wait.get_or_insert_with(|| {
				Box::pin(time_ext::sleep(SERVICE_INTERVAL))
			});
			match wait.as_mut().poll(cx) {
				Poll::Ready(()) => self.wait = None,
				Poll::Pending => return Poll::Pending,
			}
		}
	}

	fn take_level(&mut self) -> f32 { self.ring.take_level() }

	fn as_any(&self) -> &dyn Any { self }
}


#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[beet_core::test]
	async fn scripted_input_reads_what_was_pushed() {
		let (mut input, mut script) = AudioInput::scripted(AudioFormat::VOICE);
		script.push(&[0.5; 100]).push(&[0.25; 100]);
		drop(script);
		input
			.try_frame()
			.unwrap()
			.unwrap()
			.samples
			.xpect_eq(vec![0.5; 100]);
		input
			.next()
			.await
			.unwrap()
			.unwrap()
			.samples
			.xpect_eq(vec![0.25; 100]);
		input.next().await.xpect_none();
	}

	#[beet_core::test]
	async fn a_failed_device_errors() {
		let (mut input, script) = AudioInput::scripted(AudioFormat::VOICE);
		script.fail();
		input.next().await.unwrap().xpect_err();
	}
}
