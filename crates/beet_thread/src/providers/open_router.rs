//! OpenRouter, many vendors' models behind one api and one key.

/// [OpenRouter](https://openrouter.ai/docs/guides/overview/multimodal/tts),
/// whose speech endpoint takes OpenAI's request for every vendor it routes to.
///
/// Its API key is the `OPENROUTER_API_KEY` record.
pub struct OpenRouterProvider;

impl OpenRouterProvider {
	/// The record the API key is read from.
	pub const AUTH_ENV: &str = "OPENROUTER_API_KEY";
	/// The speech endpoint, text to speech.
	pub const SPEECH_URL: &str = "https://openrouter.ai/api/v1/audio/speech";
	/// Gemini 3.8 Flash Lite TTS - text to speech, answering a wav.
	pub const GEMINI_3_8_FLASH_LITE_TTS: &str =
		"google/gemini-3.8-flash-lite-tts";
	/// One of Gemini's voices.
	pub const KORE: &str = "Kore";
}
