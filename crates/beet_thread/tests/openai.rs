use beet_thread::prelude::*;

use crate::post_streamer;

fn streamer() -> O11sStreamer { OpenAiProvider::gpt_5_4_mini() }

fn streamer_non_streaming() -> O11sStreamer {
	OpenAiProvider::gpt_5_4_mini().without_streaming()
}

fn completions_streamer() -> CompletionsStreamer {
	OpenAiProvider::gpt_5_4_mini_completions()
}

fn completions_streamer_non_streaming() -> CompletionsStreamer {
	OpenAiProvider::gpt_5_4_mini_completions().without_streaming()
}

// === PostStreamer (O11s) tests ===

#[ignore = "requires OpenAI API key"]
#[beet_core::test(timeout_ms = 15_000)]
async fn basic_text_response() {
	post_streamer::basic_text_response(streamer_non_streaming()).await;
}

#[ignore = "requires OpenAI API key"]
#[beet_core::test(timeout_ms = 15_000)]
async fn streaming_response() {
	post_streamer::streaming_response(streamer()).await;
}

#[ignore = "requires OpenAI API key"]
#[beet_core::test(timeout_ms = 15_000)]
async fn system_prompt() {
	post_streamer::system_prompt(streamer_non_streaming()).await;
}

#[ignore = "requires OpenAI API key"]
#[beet_core::test(timeout_ms = 15_000)]
async fn tool_calling() {
	post_streamer::tool_calling(streamer_non_streaming()).await;
}

#[ignore = "requires OpenAI API key"]
#[beet_core::test(timeout_ms = 15_000)]
async fn reads_a_tools_answer() {
	post_streamer::reads_a_tools_answer(streamer_non_streaming()).await;
}

#[ignore = "requires OpenAI API key"]
#[beet_core::test(timeout_ms = 15_000)]
async fn image_input() {
	post_streamer::image_input(streamer_non_streaming()).await;
}

#[ignore = "requires OpenAI API key"]
#[beet_core::test(timeout_ms = 15_000)]
async fn multi_turn_conversation() {
	post_streamer::multi_turn_conversation(streamer_non_streaming()).await;
}

#[ignore = "requires OpenAI API key"]
#[beet_core::test(timeout_ms = 15_000)]
async fn opens_with_a_note() {
	post_streamer::opens_with_a_note(streamer_non_streaming()).await;
}

#[ignore = "requires OpenAI API key"]
#[beet_core::test(timeout_ms = 15_000)]
async fn note_between_turns() {
	post_streamer::note_between_turns(streamer_non_streaming()).await;
}

// === PostStreamer (Completions) tests ===

#[ignore = "requires OpenAI API key"]
#[beet_core::test(timeout_ms = 15_000)]
async fn cs_basic_text_response() {
	post_streamer::basic_text_response(completions_streamer_non_streaming())
		.await;
}

#[ignore = "requires OpenAI API key"]
#[beet_core::test(timeout_ms = 15_000)]
async fn cs_streaming_response() {
	post_streamer::streaming_response(completions_streamer()).await;
}

#[ignore = "requires OpenAI API key"]
#[beet_core::test(timeout_ms = 15_000)]
async fn cs_system_prompt() {
	post_streamer::system_prompt(completions_streamer_non_streaming()).await;
}

#[ignore = "requires OpenAI API key"]
#[beet_core::test(timeout_ms = 15_000)]
async fn cs_tool_calling() {
	post_streamer::tool_calling(completions_streamer_non_streaming()).await;
}

#[ignore = "requires OpenAI API key"]
#[beet_core::test(timeout_ms = 15_000)]
async fn cs_reads_a_tools_answer() {
	post_streamer::reads_a_tools_answer(completions_streamer_non_streaming())
		.await;
}

#[ignore = "requires OpenAI API key"]
#[beet_core::test(timeout_ms = 15_000)]
async fn cs_image_input() {
	post_streamer::image_input(completions_streamer_non_streaming()).await;
}

#[ignore = "requires OpenAI API key"]
#[beet_core::test(timeout_ms = 15_000)]
async fn cs_multi_turn_conversation() {
	post_streamer::multi_turn_conversation(
		completions_streamer_non_streaming(),
	)
	.await;
}

#[ignore = "requires OpenAI API key"]
#[beet_core::test(timeout_ms = 15_000)]
async fn cs_opens_with_a_note() {
	post_streamer::opens_with_a_note(completions_streamer_non_streaming())
		.await;
}

#[ignore = "requires OpenAI API key"]
#[beet_core::test(timeout_ms = 15_000)]
async fn cs_note_between_turns() {
	post_streamer::note_between_turns(completions_streamer_non_streaming())
		.await;
}

// === Image Roundtrip tests ===

#[ignore = "requires OpenAI API key"]
#[beet_core::test(timeout_ms = 30_000)]
async fn image_roundtrip() {
	post_streamer::image_roundtrip(streamer_non_streaming()).await;
}

#[ignore = "requires OpenAI API key"]
#[beet_core::test(timeout_ms = 30_000)]
async fn cs_image_roundtrip() {
	post_streamer::image_roundtrip(completions_streamer_non_streaming()).await;
}
