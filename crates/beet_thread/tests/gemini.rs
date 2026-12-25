use beet_thread::prelude::*;

use crate::post_streamer;

fn completions_streamer() -> CompletionsStreamer {
	GeminiProvider::gemini_2_5_flash()
}

fn completions_streamer_non_streaming() -> CompletionsStreamer {
	GeminiProvider::gemini_2_5_flash().without_streaming()
}

// === PostStreamer (Completions) tests ===

#[ignore = "requires Gemini API key"]
#[beet_core::test(timeout_ms = 15_000)]
async fn basic_text_response() {
	post_streamer::basic_text_response(completions_streamer_non_streaming())
		.await;
}

#[ignore = "requires Gemini API key"]
#[beet_core::test(timeout_ms = 15_000)]
async fn streaming_response() {
	post_streamer::streaming_response(completions_streamer()).await;
}

#[ignore = "requires Gemini API key"]
#[beet_core::test(timeout_ms = 15_000)]
async fn system_prompt() {
	post_streamer::system_prompt(completions_streamer_non_streaming()).await;
}

#[ignore = "requires Gemini API key"]
#[beet_core::test(timeout_ms = 15_000)]
async fn tool_calling() {
	post_streamer::tool_calling(completions_streamer_non_streaming()).await;
}

#[ignore = "requires Gemini API key"]
#[beet_core::test(timeout_ms = 15_000)]
async fn reads_a_tools_answer() {
	post_streamer::reads_a_tools_answer(completions_streamer_non_streaming())
		.await;
}

#[ignore = "requires Gemini API key"]
#[beet_core::test(timeout_ms = 15_000)]
async fn image_input() {
	post_streamer::image_input(completions_streamer_non_streaming()).await;
}

#[ignore = "requires Gemini API key"]
#[beet_core::test(timeout_ms = 15_000)]
async fn multi_turn_conversation() {
	post_streamer::multi_turn_conversation(
		completions_streamer_non_streaming(),
	)
	.await;
}

#[ignore = "requires Gemini API key"]
#[beet_core::test(timeout_ms = 15_000)]
async fn opens_with_a_note() {
	post_streamer::opens_with_a_note(completions_streamer_non_streaming())
		.await;
}

#[ignore = "requires Gemini API key"]
#[beet_core::test(timeout_ms = 15_000)]
async fn note_between_turns() {
	post_streamer::note_between_turns(completions_streamer_non_streaming())
		.await;
}

// === Image Roundtrip tests ===

#[ignore = "requires Gemini API key"]
#[beet_core::test(timeout_ms = 30_000)]
async fn image_roundtrip() {
	post_streamer::image_roundtrip(completions_streamer_non_streaming()).await;
}
