//! Speech through a model provider's http api, as `beet_av`'s speech seam:
//! text to speech and speech to text, each one request a clip, nothing like
//! a conversation, so sharing only the providers' urls and keys
//! ([`OpenAiProvider`](crate::prelude::OpenAiProvider)). A realtime
//! conversation's transcription is its provider's own and never goes
//! through here.
mod openai_speech;
pub use openai_speech::*;
