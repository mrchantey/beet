//! [`AudioInput`], a microphone by name, whatever backend opened it.
use crate::prelude::*;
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

impl AudioInput {
	/// Open the microphone named `name` through the installed backend,
	/// [`DeviceInfo::DEFAULT`] for its default.
	///
	/// ## Errors
	///
	/// Errors when no backend is installed, or it has no such microphone.
	pub async fn open(name: &str) -> Result<Self> {
		AvBackend::try_install_default()?
			.open_audio_input(name)
			.await
	}

	/// An input named `name` reading `source`.
	pub fn new(name: impl Into<SmolStr>, source: impl AudioSource) -> Self {
		Self {
			name: name.into(),
			source: Box::new(source),
		}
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
