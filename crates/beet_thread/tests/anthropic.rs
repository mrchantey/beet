//! Claude's own cases, `just test-anthropic-live`.
use beet_thread::prelude::*;

use crate::post_streamer;

fn streamer() -> MessagesStreamer { AnthropicProvider::claude_haiku_5_5() }

fn streamer_non_streaming() -> MessagesStreamer {
	AnthropicProvider::claude_haiku_5_5().without_streaming()
}

/// The size a [`ModelStreamer`] picks unasked, whose thinking stands only
/// behind the context it was written in.
fn thinking_streamer() -> MessagesStreamer {
	AnthropicProvider::claude_sonnet_5_6()
}

#[ignore = "requires Anthropic API key"]
#[beet_core::test(timeout_ms = 30_000)]
async fn basic_text_response() {
	post_streamer::basic_text_response(streamer_non_streaming()).await;
}

#[ignore = "requires Anthropic API key"]
#[beet_core::test(timeout_ms = 30_000)]
async fn streaming_response() {
	post_streamer::streaming_response(streamer()).await;
}

#[ignore = "requires Anthropic API key"]
#[beet_core::test(timeout_ms = 30_000)]
async fn system_prompt() {
	post_streamer::system_prompt(streamer_non_streaming()).await;
}

#[ignore = "requires Anthropic API key"]
#[beet_core::test(timeout_ms = 30_000)]
async fn tool_calling() {
	post_streamer::tool_calling(streamer_non_streaming()).await;
}

#[ignore = "requires Anthropic API key"]
#[beet_core::test(timeout_ms = 30_000)]
async fn image_input() {
	post_streamer::image_input(streamer_non_streaming()).await;
}

#[ignore = "requires Anthropic API key"]
#[beet_core::test(timeout_ms = 30_000)]
async fn multi_turn_conversation() {
	post_streamer::multi_turn_conversation(streamer_non_streaming()).await;
}

#[ignore = "requires Anthropic API key"]
#[beet_core::test(timeout_ms = 30_000)]
async fn opens_with_a_note() {
	post_streamer::opens_with_a_note(streamer_non_streaming()).await;
}

#[ignore = "requires Anthropic API key"]
#[beet_core::test(timeout_ms = 30_000)]
async fn note_between_turns() {
	post_streamer::note_between_turns(streamer_non_streaming()).await;
}

#[ignore = "requires Anthropic API key"]
#[beet_core::test(timeout_ms = 30_000)]
async fn image_roundtrip() {
	post_streamer::image_roundtrip(streamer_non_streaming()).await;
}

#[ignore = "requires Anthropic API key"]
#[beet_core::test(timeout_ms = 60_000)]
async fn edited_thread() {
	post_streamer::edited_thread(thinking_streamer()).await;
}

#[ignore = "requires Anthropic API key"]
#[beet_core::test(timeout_ms = 60_000)]
async fn reads_from_cache() {
	post_streamer::reads_from_cache(thinking_streamer()).await;
}
