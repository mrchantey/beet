//! Kokoro, text to speech on this machine.

/// A local [Kokoro](https://github.com/remsky/Kokoro-FastAPI) server, speaking
/// OpenAI's audio api with no key and sending no text anywhere.
pub struct KokoroProvider;

impl KokoroProvider {
	/// The speech endpoint, on port 9000.
	pub const SPEECH_URL: &str = "http://127.0.0.1:9000/v1/audio/speech";
	/// Kokoro 82M - the one model it serves.
	pub const KOKORO: &str = "kokoro";
	/// An American man, the voice beet's own scenes speak in.
	pub const AM_MICHAEL: &str = "am_michael";
}
