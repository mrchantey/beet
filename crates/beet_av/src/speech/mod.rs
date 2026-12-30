//! The speech seam: text to speech through a [`SpeechSynth`], speech to
//! text through a [`SpeechRecognizer`], each over whichever provider a scene
//! declares above whoever speaks or listens ([`SpeechQuery`]). To a caller
//! each is a device it speaks through or listens from, so the seam is this
//! crate's; a provider reaching a network implements it downstream, ie
//! `beet_thread`'s `ModelSpeechSynth`, and the browser's speech is the
//! browser's, as its devices are.
mod audio_clip;
#[cfg(feature = "std")]
mod mock_speech;
#[cfg(all(feature = "opus", not(target_arch = "wasm32")))]
mod ogg_opus;
mod speech_capability;
mod speech_query;
mod speech_recognizer;
mod speech_synth;
#[cfg(any(
	all(feature = "media_devices", target_arch = "wasm32"),
	all(feature = "std", not(target_arch = "wasm32"))
))]
mod web_speech;
#[cfg(all(feature = "media_devices", target_arch = "wasm32"))]
mod web_speech_backend;
pub use audio_clip::*;
#[cfg(feature = "std")]
pub use mock_speech::*;
#[cfg(all(feature = "opus", not(target_arch = "wasm32")))]
pub(crate) use ogg_opus::*;
pub use speech_capability::*;
pub use speech_query::*;
pub use speech_recognizer::*;
pub use speech_synth::*;
#[cfg(any(
	all(feature = "media_devices", target_arch = "wasm32"),
	all(feature = "std", not(target_arch = "wasm32"))
))]
pub use web_speech::*;
