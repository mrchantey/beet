//! beet_thread's integration tests, one binary: the providers' shared cases,
//! each ignored without its provider.
beet_core::test_main!();

mod anthropic;
mod control_flow;
mod fs_tool_call;
mod gemini;
mod ollama;
mod openai;
#[path = "utils/post_streamer.rs"]
mod post_streamer;
