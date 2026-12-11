//! The handles over the seam's rings: a [`RingSource`] reading a
//! [`CaptureRing`] a device callback pushes into, a [`RingSink`] writing a
//! [`PlaybackRing`] a callback renders, and the scripted devices, whose test
//! side stands in for the callback.
use crate::prelude::*;
use alloc::sync::Arc;
use core::any::Any;
use core::pin::Pin;
use core::task::Context;
use core::task::Poll;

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

/// How often a [`RingSource`] looks for what its callback pushed.
const SERVICE_INTERVAL: Duration = Duration::from_millis(5);

impl AudioInput {
	/// A scripted input of `format` and its test side, needing no backend.
	pub fn scripted(format: AudioFormat) -> (Self, ScriptedInput) {
		let ring = Arc::new(CaptureRing::new(format));
		(
			Self::new("scripted", RingSource::new(ring.clone(), None)),
			ScriptedInput { ring, next: None },
		)
	}
}

impl AudioOutput {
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
}

impl ScriptedInput {
	/// Push interleaved `samples` as one capture, timed to follow the last.
	pub fn push(&mut self, samples: &[f32]) -> &mut Self {
		let start = self.next.unwrap_or_else(Instant::now);
		self.ring.push(start, samples.iter().copied());
		self.next = Some(start + self.ring.format().duration_of(samples.len()));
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


impl ScriptedOutput {
	/// Render `frames` frames as a device callback would, answering what
	/// played.
	pub fn render(&mut self, frames: usize) -> AudioFrame {
		let format = self.ring.format();
		let mut out = vec![0.; frames * format.channels as usize];
		let start = Instant::now();
		self.ring.render(&mut out, start, &mut self.cursor);
		self.heard.extend_from_slice(&out);
		AudioFrame::new(format, out, start)
	}

	/// Render `duration` of audio, as [`Self::render`] does.
	pub fn render_for(&mut self, duration: Duration) -> AudioFrame {
		let frames = self.ring.format().frames_in(duration);
		self.render(frames)
	}

	/// Everything rendered so far, interleaved.
	pub fn heard(&self) -> &[f32] { &self.heard }

	/// Render as a device callback would, a few milliseconds at a time,
	/// until `samples` interleaved samples have been heard: the device side
	/// of a test awaiting what plays.
	pub async fn render_until_heard(&mut self, samples: usize) {
		let frames = self.ring.format().frames_in(Duration::from_millis(5));
		while self.heard.len() < samples {
			self.render(frames.max(1));
			time_ext::sleep(Duration::from_millis(1)).await;
		}
	}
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
