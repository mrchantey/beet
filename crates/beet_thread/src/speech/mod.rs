//! Speech through a model provider's http api, as `beet_av`'s speech seam:
//! text to speech and speech to text, each one request a clip, nothing like
//! a conversation, so sharing only the providers' urls and keys, ie
//! [`KokoroProvider`](crate::prelude::KokoroProvider). A realtime
//! conversation's transcription is its provider's own and never goes
//! through here.
mod model_speech;
pub use model_speech::*;
