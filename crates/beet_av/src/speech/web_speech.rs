//! The browser's own speech, declared: [`WebSpeechSynth`] and
//! [`WebSpeechRecognizer`], registered natively too, so an entry loads and is
//! checked anywhere, each landing its provider in a browser alone.
#[cfg(any(doc, target_arch = "wasm32"))]
use crate::prelude::*;
use beet_core::prelude::*;

/// The browser's speech synthesis, declared above whoever speaks:
///
/// ```bsx
/// <WebSpeechSynth/>
/// ```
///
/// It speaks on the browser's own speaker, answering once the line has been
/// spoken, and answers no clip.
#[derive(Debug, Clone, Default, Component, Reflect)]
#[reflect(Component, Default)]
#[cfg_attr(
	target_arch = "wasm32",
	component(on_insert = SpeechSynth::on_insert::<Self>)
)]
pub struct WebSpeechSynth {
	/// The voice by name, as `speechSynthesis.getVoices()` lists it; `None`
	/// for the browser's default.
	pub voice: Option<String>,
	/// The language spoken, ie `en-US`; `None` for the page's.
	pub lang: Option<String>,
}

/// The browser's speech recognition, declared above whoever listens:
///
/// ```bsx
/// <WebSpeechRecognizer lang="en-US"/>
/// ```
///
/// It listens on the browser's own microphone, transcripts landing as they
/// are heard. A host with no recognition, ie Firefox, refuses the
/// declaration naming itself.
#[derive(Debug, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[cfg_attr(
	target_arch = "wasm32",
	component(on_insert = WebSpeechRecognizer::on_insert)
)]
pub struct WebSpeechRecognizer {
	/// The language heard, ie `en-US`.
	pub lang: String,
	/// Recognize on the device, never a server, where the host can.
	pub process_locally: bool,
}

impl Default for WebSpeechRecognizer {
	fn default() -> Self {
		Self {
			lang: "en-US".into(),
			process_locally: false,
		}
	}
}
