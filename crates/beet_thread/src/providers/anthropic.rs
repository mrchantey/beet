//! Anthropic's provider, Claude over the Messages API.
use crate::prelude::*;
use beet_core::prelude::*;

/// Claude, over Anthropic's own [Messages API][docs] ([`MessagesStreamer`]).
///
/// The key is the `ANTHROPIC_API_KEY` record, sent as `x-api-key`.
///
/// A page calls the api directly, Anthropic's header allowing it sent on
/// wasm, so the key it was given is readable by whoever opens it: a page
/// anyone but the key's owner opens calls a server holding the key instead.
///
/// [docs]: https://platform.claude.com/docs/en/api/messages/create
pub struct AnthropicProvider;

impl AnthropicProvider {
	/// The record the API key is read from.
	pub const AUTH_ENV: &str = "ANTHROPIC_API_KEY";
	/// The header the API key is sent in.
	pub const AUTH_HEADER: &str = "x-api-key";
	/// Provider slug for Anthropic.
	pub const PROVIDER_SLUG: &str = "anthropic";

	/// Claude Haiku 5.5 - the smallest and fastest.
	pub const CLAUDE_HAIKU_5_5: &str = "claude-haiku-5-5";
	/// Claude Sonnet 5.6 - balanced speed and capability.
	pub const CLAUDE_SONNET_5_6: &str = "claude-sonnet-5-6";
	/// Claude Opus 5.6 - the most capable of the three.
	pub const CLAUDE_OPUS_5_6: &str = "claude-opus-5-6";

	/// The Messages API URL.
	pub const MESSAGES_URL: &str = "https://api.anthropic.com/v1/messages";

	/// Returns a [`MessagesStreamer`] configured for Claude Haiku 5.5.
	pub fn claude_haiku_5_5() -> MessagesStreamer {
		Self::streamer(Self::CLAUDE_HAIKU_5_5)
	}

	/// Returns a [`MessagesStreamer`] configured for Claude Sonnet 5.6.
	pub fn claude_sonnet_5_6() -> MessagesStreamer {
		Self::streamer(Self::CLAUDE_SONNET_5_6)
	}

	/// Returns a [`MessagesStreamer`] configured for Claude Opus 5.6.
	pub fn claude_opus_5_6() -> MessagesStreamer {
		Self::streamer(Self::CLAUDE_OPUS_5_6)
	}

	fn streamer(model_slug: &str) -> MessagesStreamer {
		MessagesStreamer::new(ModelDef {
			provider_slug: Self::PROVIDER_SLUG.into(),
			model_slug: model_slug.into(),
			url: Self::MESSAGES_URL.into(),
			auth: Some(SecretRef::new(Self::AUTH_ENV)),
			auth_scheme: AuthScheme::Header(Self::AUTH_HEADER.into()),
		})
	}
}

/// What the Messages API takes for one model, each list as its docs give it.
/// A model in none is sent only what every model takes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ClaudeModel<'a>(pub &'a str);

impl ClaudeModel<'_> {
	/// Whether a refused request may be retried on another model
	/// ([docs](https://platform.claude.com/docs/en/build-with-claude/refusals-and-fallback/server-side-fallback)).
	pub fn falls_back(&self) -> bool {
		matches!(
			self.0,
			"claude-fable-5-2"
				| "claude-mythos-5-2"
				| "claude-fable-5-1"
				| "claude-mythos-5-1"
				| "claude-fable-5"
				| "claude-opus-5-6"
				| "claude-opus-5-5"
				| "claude-opus-5"
				| "claude-sonnet-5-6"
				| "claude-sonnet-5-5"
		)
	}

	/// Whether a system message may stand between turns
	/// ([docs](https://platform.claude.com/docs/en/build-with-claude/mid-conversation-system-messages)).
	pub fn reads_system_messages(&self) -> bool {
		self.falls_back()
			|| matches!(
				self.0,
				"claude-mythos-5" | "claude-haiku-5-5" | "claude-opus-4-8"
			)
	}

	/// Whether it takes adaptive thinking
	/// ([docs](https://platform.claude.com/docs/en/build-with-claude/adaptive-thinking)).
	pub fn thinks_adaptively(&self) -> bool { self.reads_system_messages() }

	/// Whether its thinking is bound to the conversation it was written in
	/// ([docs](https://platform.claude.com/docs/en/build-with-claude/preserved-thinking)).
	pub fn binds_thinking(&self) -> bool {
		self.0 == "claude-haiku-5-5" || !self.takes_forced_tools()
	}

	/// Whether it can be made to call a tool
	/// ([docs](https://platform.claude.com/docs/en/agents-and-tools/tool-use/define-tools#forcing-tool-use)).
	pub fn takes_forced_tools(&self) -> bool {
		!matches!(
			self.0,
			"claude-fable-5-2"
				| "claude-mythos-5-2"
				| "claude-fable-5-1"
				| "claude-mythos-5-1"
				| "claude-opus-5-6"
				| "claude-opus-5-5"
				| "claude-sonnet-5-6"
				| "claude-sonnet-5-5"
		)
	}
}
