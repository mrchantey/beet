//! Claude's own cases, `just test-anthropic-live`, on the smallest model,
//! whose thinking is bound to its conversation as the larger ones' is.
use beet_core::prelude::*;
use beet_thread::o11s::ReasoningEffort;
use beet_thread::prelude::*;

use crate::post_streamer;

fn streamer() -> MessagesStreamer { AnthropicProvider::claude_haiku_5_5() }

fn streamer_non_streaming() -> MessagesStreamer {
	AnthropicProvider::claude_haiku_5_5().without_streaming()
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
#[beet_core::test(timeout_ms = 60_000)]
async fn reads_a_tools_answer() {
	post_streamer::reads_a_tools_answer(streamer()).await;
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
	// it thought, or no thinking was sent back
	post_streamer::edited_thread(
		streamer().with_reasoning_effort(ReasoningEffort::High),
	)
	.await
	.iter()
	.any(|post| post.kind() == &PostKind::Reasoning && post.replay().is_some())
	.xpect_true();
}

#[ignore = "requires Anthropic API key"]
#[beet_core::test(timeout_ms = 60_000)]
async fn reads_from_cache() {
	post_streamer::reads_from_cache(streamer()).await;
}
