//! [`RealtimeSession`], the provider's session settings a connection opens
//! with, in the OpenAI Realtime API's shape ([reference]).
//!
//! [reference]: https://platform.openai.com/docs/api-reference/realtime-sessions
use beet_core::prelude::*;

/// The provider's session settings a realtime connection opens with:
/// instructions, voice, transcription, voice detection and tools. The
/// provider's word, never a thread model session, which is an actor's join.
///
/// A WebRTC connection negotiates its audio's format in its sdp, so neither
/// direction names one here.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename = "realtime")]
pub struct RealtimeSession {
	/// The model, ie `gpt-realtime-2.1`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub model: Option<SmolStr>,
	/// What the model is told before anything is said.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub instructions: Option<String>,
	/// Both directions of the conversation's audio.
	#[serde(default)]
	pub audio: RealtimeAudio,
	/// The tools the model may call.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub tools: Vec<RealtimeTool>,
	/// How the model chooses a tool, ie `auto`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub tool_choice: Option<SmolStr>,
}

/// Both directions of a session's audio.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RealtimeAudio {
	/// What the person says.
	#[serde(default)]
	pub input: RealtimeAudioInput,
	/// What the model says.
	#[serde(default)]
	pub output: RealtimeAudioOutput,
}

/// How a session hears the person.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RealtimeAudioInput {
	/// The person's speech transcribed, its transcript arriving as events;
	/// `None` for none.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub transcription: Option<RealtimeTranscription>,
	/// Noise reduction before voice detection and the model hear it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub noise_reduction: Option<RealtimeNoiseReduction>,
	/// The provider's voice detection; `None` for the provider's default.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub turn_detection: Option<RealtimeTurnDetection>,
}

/// How a session speaks.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RealtimeAudioOutput {
	/// The voice, one of [`RealtimeSession::VOICES`]; `None` for the
	/// provider's default.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub voice: Option<SmolStr>,
}

/// The model transcribing the person's speech.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RealtimeTranscription {
	/// The transcription model, ie `gpt-transcribe`.
	pub model: SmolStr,
}

/// Noise reduction tuned for where the microphone is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RealtimeNoiseReduction {
	/// A headset's microphone, close to the mouth.
	NearField,
	/// A laptop's or a room's microphone.
	FarField,
}

/// The provider's voice detection: when it hears speech start and stop, and
/// what it does then.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RealtimeTurnDetection {
	/// How speech is detected.
	pub r#type: RealtimeVad,
	/// Whether the provider creates a response when speech stops.
	pub create_response: bool,
	/// Whether the provider cancels the response in progress when speech
	/// starts.
	pub interrupt_response: bool,
	/// How long a silence ends speech, `server_vad`'s alone; `None` for
	/// the provider's default.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub silence_duration_ms: Option<u32>,
}

/// How a provider detects speech.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RealtimeVad {
	/// By the audio's level, speech ending after a short silence.
	ServerVad,
	/// By what is said, speech ending once the model judges the person done.
	SemanticVad,
}

/// A function the model may call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename = "function")]
pub struct RealtimeTool {
	/// The function's name, as the model calls it.
	pub name: SmolStr,
	/// What it does, for the model.
	pub description: String,
	/// Its arguments, a JSON schema.
	pub parameters: Value,
}

impl RealtimeSession {
	/// The model a session runs when none is named.
	pub const MODEL: &str = "gpt-realtime-2.1";
	/// The provider's own voices.
	pub const VOICES: &[&str] = &[
		"alloy", "ash", "ballad", "coral", "echo", "sage", "shimmer", "verse",
		"marin", "cedar",
	];
	/// The model transcribing the person, each turn as voice detection ends
	/// it. `gpt-live-transcribe` transcribes as they speak, and turns voice
	/// detection off.
	pub const TRANSCRIPTION_MODEL: &str = "gpt-transcribe";
	/// How long a silence ends the person's speech. A shorter one, ie 200 ms,
	/// ends it at a pause within a sentence, ie between "Stop." and what
	/// follows.
	pub const SILENCE_DURATION: Duration = Duration::from_millis(500);
}

#[cfg(test)]
mod test {
	use super::*;

	#[beet_core::test]
	fn writes_the_provider_shape() {
		json_ext::to_string(&RealtimeSession {
			model: Some(RealtimeSession::MODEL.into()),
			audio: RealtimeAudio {
				input: RealtimeAudioInput {
					transcription: Some(RealtimeTranscription {
						model: RealtimeSession::TRANSCRIPTION_MODEL.into(),
					}),
					noise_reduction: Some(RealtimeNoiseReduction::NearField),
					turn_detection: Some(RealtimeTurnDetection {
						r#type: RealtimeVad::ServerVad,
						create_response: false,
						interrupt_response: false,
						silence_duration_ms: Some(500),
					}),
				},
				output: RealtimeAudioOutput {
					voice: Some("marin".into()),
				},
			},
			tools: vec![RealtimeTool {
				name: "silence".into(),
				description: "say nothing".into(),
				parameters: value!({"type": "object"}),
			}],
			tool_choice: Some("auto".into()),
			..default()
		})
		.unwrap()
		.xpect_eq(
			r#"{"type":"realtime","model":"gpt-realtime-2.1","audio":{"input":{"transcription":{"model":"gpt-transcribe"},"noise_reduction":{"type":"near_field"},"turn_detection":{"type":"server_vad","create_response":false,"interrupt_response":false,"silence_duration_ms":500}},"output":{"voice":"marin"}},"tools":[{"type":"function","name":"silence","description":"say nothing","parameters":{"type":"object"}}],"tool_choice":"auto"}"#,
		);
	}
}
