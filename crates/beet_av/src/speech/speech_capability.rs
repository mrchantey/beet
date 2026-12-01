//! [`SpeechCapability`], what a speech provider can do.
use crate::prelude::*;

/// One thing a speech provider can do, asked with `supports` on a
/// [`SpeechSynth`] or a [`SpeechRecognizer`], as a table store's are. A call
/// a provider cannot answer is refused naming the provider and what it
/// lacks, never emulated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SpeechCapability {
	/// [`SpeechSynth::synthesize`]: text to a clip.
	Synthesize,
	/// [`SpeechSynth::speak`] through an [`AudioOutput`] it is given.
	SpeakThrough,
	/// [`SpeechSynth::speak`] on its own speaker, given none, ie the
	/// browser's.
	SpeakOwn,
	/// [`SpeechRecognizer::transcribe`]: a clip to a transcript.
	Transcribe,
	/// [`SpeechRecognizer::listen`] to an [`AudioInput`] it is given.
	ListenTo,
	/// [`SpeechRecognizer::listen`] on its own microphone, given none, ie
	/// the browser's.
	ListenOwn,
}

impl SpeechCapability {
	/// Every capability, for a provider listing what it supports.
	pub const ALL: [Self; 6] = [
		Self::Synthesize,
		Self::SpeakThrough,
		Self::SpeakOwn,
		Self::Transcribe,
		Self::ListenTo,
		Self::ListenOwn,
	];

	/// The refusal of a provider described as `provider` lacking this.
	pub fn refusal(self, provider: &str) -> BevyError {
		bevyhow!("{provider} cannot {self}")
	}
}

impl core::fmt::Display for SpeechCapability {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Self::Synthesize => write!(f, "synthesize a clip"),
			Self::SpeakThrough => write!(f, "speak through a given output"),
			Self::SpeakOwn => write!(f, "speak on a speaker of its own"),
			Self::Transcribe => write!(f, "transcribe a clip"),
			Self::ListenTo => write!(f, "listen to a given input"),
			Self::ListenOwn => write!(f, "listen on a microphone of its own"),
		}
	}
}
