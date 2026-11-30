//! The events of a realtime conversation, client to provider and provider to
//! client, as the OpenAI Realtime API spells them ([client events], [server
//! events]): the set a connection, its pump and its mock speak, every other
//! server event read as [`RealtimeServerEvent::Other`].
//!
//! [client events]: https://platform.openai.com/docs/api-reference/realtime-client-events
//! [server events]: https://platform.openai.com/docs/api-reference/realtime-server-events
use beet_core::prelude::*;

/// An event a client sends a realtime conversation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum RealtimeClientEvent {
	/// Update the session's settings, its instructions and tools among them.
	#[serde(rename = "session.update")]
	SessionUpdate {
		/// The settings, in the provider's session shape.
		session: Value,
	},
	/// Add an item to the conversation, ie a typed post or a call's output.
	#[serde(rename = "conversation.item.create")]
	ItemCreate {
		/// The item added.
		item: RealtimeItem,
	},
	/// Ask the provider for one response.
	#[serde(rename = "response.create")]
	ResponseCreate,
	/// Cancel the response in progress.
	#[serde(rename = "response.cancel")]
	ResponseCancel,
	/// Drop the audio the provider has queued for the speaker, a WebRTC
	/// connection's, sent after a cancel.
	#[serde(rename = "output_audio_buffer.clear")]
	OutputAudioClear,
	/// Cut an item's audio to what was heard, so the conversation holds only
	/// that.
	#[serde(rename = "conversation.item.truncate")]
	ItemTruncate {
		/// The assistant item cut.
		item_id: SmolStr,
		/// The content part cut, its audio.
		content_index: u32,
		/// How much of its audio was heard.
		audio_end_ms: u32,
	},
}

/// An item of a realtime conversation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum RealtimeItem {
	/// Something said, by its role.
	#[serde(rename = "message")]
	Message {
		/// Who said it to the model.
		role: RealtimeRole,
		/// What was said.
		content: Vec<RealtimeContent>,
	},
	/// A tool the model called.
	#[serde(rename = "function_call")]
	FunctionCall {
		/// The call's id, paired with its output.
		call_id: SmolStr,
		/// The tool's encoded name.
		name: SmolStr,
		/// The call's arguments, a JSON object as text.
		arguments: String,
	},
	/// What a tool answered.
	#[serde(rename = "function_call_output")]
	FunctionCallOutput {
		/// The id of the call it answers.
		call_id: SmolStr,
		/// The answer as text.
		output: String,
	},
	/// Any item the pump reads nothing of.
	#[serde(other)]
	Other,
}

impl RealtimeItem {
	/// A message of `text` in `role`, its content typed as that role's.
	pub fn message(role: RealtimeRole, text: impl Into<String>) -> Self {
		let text = text.into();
		let content = match role {
			RealtimeRole::Assistant => RealtimeContent::OutputText { text },
			_ => RealtimeContent::InputText { text },
		};
		Self::Message {
			role,
			content: vec![content],
		}
	}

	/// The text of a message's parts, joined.
	pub fn text(&self) -> Option<String> {
		match self {
			Self::Message { content, .. } => content
				.iter()
				.map(RealtimeContent::text)
				.collect::<String>()
				.xsome(),
			_ => None,
		}
	}
}

/// The role an item has to the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RealtimeRole {
	/// Instructions beside the session's own.
	System,
	/// Anyone but the model.
	User,
	/// The model itself.
	Assistant,
}

/// One part of a message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum RealtimeContent {
	/// Text read by the model.
	#[serde(rename = "input_text")]
	InputText {
		/// The text.
		text: String,
	},
	/// Text the model wrote.
	#[serde(rename = "output_text")]
	OutputText {
		/// The text.
		text: String,
	},
	/// Any other part, ie audio, whose transcript arrives as its own events.
	#[serde(other)]
	Other,
}

impl RealtimeContent {
	/// The part's text.
	pub fn text(&self) -> &str {
		match self {
			Self::InputText { text } | Self::OutputText { text } => text,
			Self::Other => "",
		}
	}
}

/// An event a realtime conversation sends its client.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum RealtimeServerEvent {
	/// The session opened.
	#[serde(rename = "session.created")]
	SessionCreated,
	/// The session's settings changed.
	#[serde(rename = "session.updated")]
	SessionUpdated,
	/// The provider's voice detection heard speech begin.
	#[serde(rename = "input_audio_buffer.speech_started")]
	SpeechStarted {
		/// The item the speech will be.
		item_id: SmolStr,
	},
	/// The provider's voice detection heard speech end.
	#[serde(rename = "input_audio_buffer.speech_stopped")]
	SpeechStopped {
		/// The item the speech is.
		item_id: SmolStr,
	},
	/// More of the transcript of what the person said.
	#[serde(rename = "conversation.item.input_audio_transcription.delta")]
	InputTranscriptDelta {
		/// The person's item.
		item_id: SmolStr,
		/// The transcript's next text.
		delta: String,
	},
	/// The whole transcript of what the person said.
	#[serde(rename = "conversation.item.input_audio_transcription.completed")]
	InputTranscriptDone {
		/// The person's item.
		item_id: SmolStr,
		/// The transcript.
		transcript: String,
	},
	/// A response began.
	#[serde(rename = "response.created")]
	ResponseCreated {
		/// The response.
		response: RealtimeResponseRef,
	},
	/// More of the transcript of what the model is saying.
	#[serde(rename = "response.output_audio_transcript.delta")]
	OutputTranscriptDelta {
		/// The response saying it.
		response_id: SmolStr,
		/// The model's item.
		item_id: SmolStr,
		/// The transcript's next text.
		delta: String,
	},
	/// The whole transcript of what the model said.
	#[serde(rename = "response.output_audio_transcript.done")]
	OutputTranscriptDone {
		/// The response that said it.
		response_id: SmolStr,
		/// The model's item.
		item_id: SmolStr,
		/// The transcript.
		transcript: String,
	},
	/// An item of a response is complete, ie a function call the model
	/// made.
	#[serde(rename = "response.output_item.done")]
	ResponseItemDone {
		/// The response it is part of.
		response_id: SmolStr,
		/// The item.
		item: RealtimeItem,
	},
	/// The speaker began playing a response's audio, a WebRTC connection's.
	#[serde(rename = "output_audio_buffer.started")]
	OutputAudioStarted,
	/// The speaker stopped playing, done or cleared, a WebRTC connection's.
	#[serde(
		rename = "output_audio_buffer.stopped",
		alias = "output_audio_buffer.cleared"
	)]
	OutputAudioStopped,
	/// A response ended, completed, cancelled or failed.
	#[serde(rename = "response.done")]
	ResponseDone {
		/// The response, with its status.
		response: RealtimeResponseRef,
	},
	/// The provider refused something the client sent.
	#[serde(rename = "error")]
	Error {
		/// What went wrong.
		error: RealtimeError,
	},
	/// Any event the pump reads nothing of.
	#[serde(other)]
	Other,
}

/// The response an event is about.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RealtimeResponseRef {
	/// The response's id.
	pub id: SmolStr,
	/// How it stands, ie `in_progress`, `completed` or `cancelled`.
	#[serde(default)]
	pub status: SmolStr,
}

impl RealtimeResponseRef {
	/// A response `id` standing at `status`.
	pub fn new(id: impl Into<SmolStr>, status: impl Into<SmolStr>) -> Self {
		Self {
			id: id.into(),
			status: status.into(),
		}
	}

	/// Whether the response ended by a cancel, the provider's or the
	/// client's.
	pub fn is_cancelled(&self) -> bool { self.status == "cancelled" }
}

/// An error the provider sent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RealtimeError {
	/// The error's message.
	#[serde(default)]
	pub message: String,
}

impl RealtimeClientEvent {
	/// The event as the JSON text a transport carries.
	///
	/// ## Errors
	///
	/// Errors only if the event fails to serialize.
	pub fn to_json(&self) -> Result<String> { json_ext::to_string(self) }
}

impl RealtimeServerEvent {
	/// The event a transport's JSON text carries.
	///
	/// ## Errors
	///
	/// Errors when the text is no event.
	pub fn parse_json(text: &str) -> Result<Self> { json_ext::from_str(text) }
}

#[cfg(test)]
mod test {
	use super::*;

	#[beet_core::test]
	fn reads_and_writes_the_wire() {
		RealtimeServerEvent::parse_json(
			r#"{"type":"response.output_audio_transcript.delta","event_id":"e1","response_id":"r1","item_id":"i1","output_index":0,"content_index":0,"delta":"hi"}"#,
		)
		.unwrap()
		.xpect_eq(RealtimeServerEvent::OutputTranscriptDelta {
			response_id: "r1".into(),
			item_id: "i1".into(),
			delta: "hi".into(),
		});
		RealtimeServerEvent::parse_json(r#"{"type":"rate_limits.updated"}"#)
			.unwrap()
			.xpect_eq(RealtimeServerEvent::Other);
		RealtimeClientEvent::ItemCreate {
			item: RealtimeItem::message(RealtimeRole::Assistant, "hello"),
		}
		.to_json()
		.unwrap()
		.xpect_eq(
			r#"{"type":"conversation.item.create","item":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"hello"}]}}"#,
		);
		RealtimeClientEvent::ResponseCreate
			.to_json()
			.unwrap()
			.xpect_eq(r#"{"type":"response.create"}"#);
		// a function call is read off its response's item, and an audio
		// message's part is read as nothing
		RealtimeServerEvent::parse_json(
			r#"{"type":"response.output_item.done","response_id":"r1","output_index":0,"item":{"id":"i2","type":"function_call","status":"completed","call_id":"c1","name":"read-blob","arguments":"{}"}}"#,
		)
		.unwrap()
		.xpect_eq(RealtimeServerEvent::ResponseItemDone {
			response_id: "r1".into(),
			item: RealtimeItem::FunctionCall {
				call_id: "c1".into(),
				name: "read-blob".into(),
				arguments: "{}".into(),
			},
		});
		RealtimeServerEvent::parse_json(
			r#"{"type":"response.output_item.done","response_id":"r1","item":{"type":"message","role":"assistant","content":[{"type":"output_audio","transcript":"hi"}]}}"#,
		)
		.unwrap()
		.xpect_eq(RealtimeServerEvent::ResponseItemDone {
			response_id: "r1".into(),
			item: RealtimeItem::Message {
				role: RealtimeRole::Assistant,
				content: vec![RealtimeContent::Other],
			},
		});
		RealtimeServerEvent::parse_json(
			r#"{"type":"output_audio_buffer.cleared","response_id":"r1"}"#,
		)
		.unwrap()
		.xpect_eq(RealtimeServerEvent::OutputAudioStopped);
	}
}
