//! [`SpeechSynth`], text to speech through whichever provider a scene
//! declares.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::exports::bevy::ecs::lifecycle::HookContext;
use beet_core::exports::bevy::ecs::world::DeferredWorld;

/// A synthesizer: text to speech, through the provider a scene declares
/// above whoever speaks ([`SpeechQuery`]). It answers a clip
/// ([`Self::synthesize`]) or speaks a line through an [`AudioOutput`] or on
/// a speaker of its own ([`Self::speak`]), each as its provider
/// [`supports`](Self::supports), refusing the rest.
///
/// The erased-provider pattern, as a `BlobStore` is: an `Arc` over a
/// [`SpeechSynthProvider`], landed on the declaring entity by its
/// declaration's hook ([`Self::on_insert`]). [`Debug`] names the provider.
#[derive(Clone, Component)]
pub struct SpeechSynth(Arc<dyn SpeechSynthProvider>);

/// The voice of the [`SpeechSynth`] beside it: its provider's description,
/// ie `the speech api at http://127.0.0.1:9000/v1/audio/speech (kokoro,
/// am_michael)`, landed with it by its declaration's hook. A synthesizer is
/// a handle no world can read, so this is what a derived clip's provenance
/// names as its voice, read from the declaring scope as any resource is
/// (`beet_net`'s `Derivation::with_resource_type`), so changing the voice
/// regenerates every line spoken in it.
#[derive(Debug, Default, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct SpeechVoice(pub String);

/// What a [`SpeechSynth`] is: one way of turning text into speech.
///
/// Its futures are local, since a browser's speech synthesis is not `Send`
/// and speaking holds an [`AudioOutput`], which is not either. A method
/// whose [`SpeechCapability`] the provider does not support keeps its
/// default, refusing; [`SpeechSynth`] refuses before calling it anyway.
pub trait SpeechSynthProvider: 'static + Send + Sync {
	/// A boxed clone.
	fn box_clone(&self) -> Box<dyn SpeechSynthProvider>;
	/// Stable provider discriminator, ie `mock`, `openai`, `web-speech`.
	fn id(&self) -> &'static str;
	/// What the provider is, for logs and refusals.
	fn describe(&self) -> String { self.id().into() }
	/// Whether it can do `capability`.
	fn supports(&self, capability: SpeechCapability) -> bool;
	/// Text to a clip ([`SpeechCapability::Synthesize`]).
	fn synthesize(
		&self,
		text: String,
	) -> LocalBoxedFuture<'static, Result<AudioClip>> {
		let _ = text;
		let refusal = SpeechCapability::Synthesize.refusal(&self.describe());
		Box::pin(async move { Err(refusal) })
	}
	/// Speak `text` through `output`, or on its own speaker given none,
	/// answering once it has been heard. By default the line is synthesized
	/// and played through `output` ([`AudioClip::play`]).
	fn speak<'a>(
		&'a self,
		text: String,
		output: Option<&'a mut AudioOutput>,
	) -> LocalBoxedFuture<'a, Result> {
		Box::pin(async move {
			let Some(output) = output else {
				return Err(
					SpeechCapability::SpeakOwn.refusal(&self.describe())
				);
			};
			self.synthesize(text).await?.play(output).await
		})
	}
}

impl SpeechSynth {
	/// A handle over `provider`.
	pub fn new(provider: impl SpeechSynthProvider) -> Self {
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

	/// Text to a clip.
	///
	/// ## Errors
	///
	/// Errors when the provider cannot synthesize a clip, or fails to.
	pub async fn synthesize(
		&self,
		text: impl Into<String>,
	) -> Result<AudioClip> {
		self.require(SpeechCapability::Synthesize)?;
		self.0.synthesize(text.into()).await
	}

	/// Speak `text` through `output`, or on the provider's own speaker given
	/// none, answering once it has been heard.
	///
	/// ## Errors
	///
	/// Errors when the provider cannot speak that way, or fails to.
	pub async fn speak(
		&self,
		text: impl Into<String>,
		output: Option<&mut AudioOutput>,
	) -> Result {
		self.require(match output {
			Some(_) => SpeechCapability::SpeakThrough,
			None => SpeechCapability::SpeakOwn,
		})?;
		self.0.speak(text.into(), output).await
	}

	/// Speak `text` on the speaker named `speaker`, opened for the line, or
	/// where none is named, the provider's own speaker if it has one, else
	/// the backend's default ([`DeviceInfo::DEFAULT`]).
	///
	/// ## Errors
	///
	/// Errors when the speaker will not open, or as [`Self::speak`] does.
	pub async fn speak_on(
		&self,
		text: impl Into<String>,
		speaker: Option<&str>,
	) -> Result {
		if speaker.is_none() && self.supports(SpeechCapability::SpeakOwn) {
			return self.speak(text, None).await;
		}
		let mut output =
			AudioOutput::open(speaker.unwrap_or(DeviceInfo::DEFAULT)).await?;
		self.speak(text, Some(&mut output)).await
	}

	fn require(&self, capability: SpeechCapability) -> Result {
		if self.supports(capability) {
			Ok(())
		} else {
			Err(capability.refusal(&self.describe()))
		}
	}

	/// The hook landing a [`SpeechSynth`] over the declaration `T`, its own
	/// provider, and its [`SpeechVoice`]:
	/// `#[component(on_insert = SpeechSynth::on_insert::<Self>)]`.
	pub fn on_insert<T: Clone + Component + SpeechSynthProvider>(
		mut world: DeferredWorld,
		cx: HookContext,
	) {
		let Some(provider) = world.get::<T>(cx.entity).cloned() else {
			return;
		};
		let voice = SpeechVoice(provider.describe());
		world
			.commands()
			.entity(cx.entity)
			.insert((Self::new(provider), voice));
	}
}

impl core::fmt::Debug for SpeechSynth {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_tuple("SpeechSynth")
			.field(&self.describe())
			.finish()
	}
}
