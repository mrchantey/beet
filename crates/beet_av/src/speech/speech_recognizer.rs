//! [`SpeechRecognizer`], speech to text through whichever provider a scene
//! declares.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::exports::bevy::ecs::lifecycle::HookContext;
use beet_core::exports::bevy::ecs::world::DeferredWorld;
use beet_core::exports::futures_lite::Stream;
use core::pin::Pin;

/// A recognizer: speech to text, through the provider a scene declares
/// above whoever listens ([`SpeechQuery`]). It transcribes a clip
/// ([`Self::transcribe`]) or listens to an [`AudioInput`] or a microphone
/// of its own, transcripts landing as they are heard ([`Self::listen`]),
/// each as its provider [`supports`](Self::supports), refusing the rest.
///
/// The erased-provider pattern, as [`SpeechSynth`] is. [`Debug`] names the
/// provider.
#[derive(Clone, Component)]
pub struct SpeechRecognizer(Arc<dyn SpeechRecognizerProvider>);

/// Transcripts as a recognizer hears them: each utterance's deltas, then
/// its [`Transcript`].
pub type TranscriptStream =
	Pin<Box<dyn Stream<Item = Result<TranscriptEvent>>>>;

/// What a [`SpeechRecognizer`] is: one way of turning speech into text.
///
/// Its futures and streams are local, since a browser's speech recognition
/// is not `Send`, nor is an [`AudioInput`]. A method whose
/// [`SpeechCapability`] the provider does not support keeps its default,
/// refusing; [`SpeechRecognizer`] refuses before calling it anyway.
pub trait SpeechRecognizerProvider: 'static + Send + Sync {
	/// A boxed clone.
	fn box_clone(&self) -> Box<dyn SpeechRecognizerProvider>;
	/// Stable provider discriminator, ie `mock`, `openai`, `web-speech`.
	fn id(&self) -> &'static str;
	/// What the provider is, for logs and refusals.
	fn describe(&self) -> String { self.id().into() }
	/// Whether it can do `capability`.
	fn supports(&self, capability: SpeechCapability) -> bool;
	/// A clip to a transcript ([`SpeechCapability::Transcribe`]).
	fn transcribe(
		&self,
		clip: AudioClip,
	) -> LocalBoxedFuture<'static, Result<Transcript>> {
		let _ = clip;
		let refusal = SpeechCapability::Transcribe.refusal(&self.describe());
		Box::pin(async move { Err(refusal) })
	}
	/// Listen to `input`, or a microphone of its own given none.
	fn listen(&self, input: Option<AudioInput>) -> Result<TranscriptStream> {
		let capability = match input {
			Some(_) => SpeechCapability::ListenTo,
			None => SpeechCapability::ListenOwn,
		};
		Err(capability.refusal(&self.describe()))
	}
}

impl SpeechRecognizer {
	/// A handle over `provider`.
	pub fn new(provider: impl SpeechRecognizerProvider) -> Self {
		Self(Arc::new(provider))
	}

	/// The provider's id.
	pub fn id(&self) -> &'static str { self.0.id() }

	/// What the provider is.
	pub fn describe(&self) -> String { self.0.describe() }

	/// Whether the provider can do `capability`.
	pub fn supports(&self, capability: SpeechCapability) -> bool {
		self.0.supports(capability)
	}

	/// A clip to a transcript.
	///
	/// ## Errors
	///
	/// Errors when the provider cannot transcribe a clip, or fails to.
	pub async fn transcribe(&self, clip: AudioClip) -> Result<Transcript> {
		self.require(SpeechCapability::Transcribe)?;
		self.0.transcribe(clip).await
	}

	/// Listen to `input`, or the provider's own microphone given none,
	/// transcripts landing as they are heard.
	///
	/// ## Errors
	///
	/// Errors when the provider cannot listen that way, or fails to start.
	pub fn listen(
		&self,
		input: Option<AudioInput>,
	) -> Result<TranscriptStream> {
		self.require(match input {
			Some(_) => SpeechCapability::ListenTo,
			None => SpeechCapability::ListenOwn,
		})?;
		self.0.listen(input)
	}

	fn require(&self, capability: SpeechCapability) -> Result {
		if self.supports(capability) {
			Ok(())
		} else {
			Err(capability.refusal(&self.describe()))
		}
	}

	/// The hook landing a [`SpeechRecognizer`] over the declaration `T`, its
	/// own provider:
	/// `#[component(on_insert = SpeechRecognizer::on_insert::<Self>)]`.
	pub fn on_insert<T: Clone + Component + SpeechRecognizerProvider>(
		mut world: DeferredWorld,
		cx: HookContext,
	) {
		let Some(provider) = world.get::<T>(cx.entity).cloned() else {
			return;
		};
		world
			.commands()
			.entity(cx.entity)
			.insert(Self::new(provider));
	}
}

impl core::fmt::Debug for SpeechRecognizer {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_tuple("SpeechRecognizer")
			.field(&self.describe())
			.finish()
	}
}
