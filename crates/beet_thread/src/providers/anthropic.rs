//! Anthropic's provider, Claude over the Messages API.
use crate::o11s::ReasoningEffort;
use crate::prelude::*;
use anthropic::types::beta::messages::BetaEffortLevel;
use anthropic::types::messages::Model;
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

/// What the Messages API takes for one model, each list as its own page gives
/// it. A model the `anthropic` crate does not know is in none, so it is sent
/// only what every model takes, and an effort as it was pinned.
#[derive(Debug, Clone)]
pub(crate) struct ClaudeModel(Model);

impl ClaudeModel {
	pub fn new(slug: &str) -> Self { Self(slug.into()) }

	/// Whether a refused request may be retried on another model
	/// ([docs](https://platform.claude.com/docs/en/build-with-claude/refusals-and-fallback/server-side-fallback)).
	pub fn falls_back(&self) -> bool {
		matches!(
			self.0,
			Model::ClaudeFable5_2
				| Model::ClaudeMythos5_2
				| Model::ClaudeFable5_1
				| Model::ClaudeMythos5_1
				| Model::ClaudeFable5
				| Model::ClaudeOpus5_6
				| Model::ClaudeOpus5_5
				| Model::ClaudeOpus5
				| Model::ClaudeSonnet5_6
				| Model::ClaudeSonnet5_5
		)
	}

	/// Whether a system message may stand between two others
	/// ([docs](https://platform.claude.com/docs/en/build-with-claude/mid-conversation-system-messages)).
	pub fn reads_system_messages(&self) -> bool {
		matches!(
			self.0,
			Model::ClaudeFable5_2
				| Model::ClaudeMythos5_2
				| Model::ClaudeFable5_1
				| Model::ClaudeMythos5_1
				| Model::ClaudeFable5
				| Model::ClaudeMythos5
				| Model::ClaudeOpus5_6
				| Model::ClaudeOpus5_5
				| Model::ClaudeOpus5
				| Model::ClaudeOpus4_8
				| Model::ClaudeSonnet5_6
				| Model::ClaudeSonnet5_5
				| Model::ClaudeHaiku5_5
		)
	}

	/// Whether it takes adaptive thinking
	/// ([docs](https://platform.claude.com/docs/en/build-with-claude/thinking/reference/configuration)).
	pub fn thinks_adaptively(&self) -> bool {
		matches!(
			self.0,
			Model::ClaudeFable5_2
				| Model::ClaudeMythos5_2
				| Model::ClaudeFable5_1
				| Model::ClaudeMythos5_1
				| Model::ClaudeFable5
				| Model::ClaudeMythos5
				| Model::ClaudeOpus5_6
				| Model::ClaudeOpus5_5
				| Model::ClaudeOpus5
				| Model::ClaudeOpus4_8
				| Model::ClaudeOpus4_7
				| Model::ClaudeOpus4_6
				| Model::ClaudeSonnet5_6
				| Model::ClaudeSonnet5_5
				| Model::ClaudeSonnet5
				| Model::ClaudeSonnet4_6
				| Model::ClaudeHaiku5_5
		)
	}

	/// Whether its thinking is bound to the conversation it was written in
	/// ([docs](https://platform.claude.com/docs/en/build-with-claude/preserved-thinking)).
	pub fn binds_thinking(&self) -> bool {
		matches!(
			self.0,
			Model::ClaudeFable5_2
				| Model::ClaudeMythos5_2
				| Model::ClaudeFable5_1
				| Model::ClaudeMythos5_1
				| Model::ClaudeOpus5_6
				| Model::ClaudeOpus5_5
				| Model::ClaudeSonnet5_6
				| Model::ClaudeSonnet5_5
				| Model::ClaudeHaiku5_5
		)
	}

	/// Whether it refuses to be made to call a tool
	/// ([docs](https://platform.claude.com/docs/en/agents-and-tools/tool-use/define-tools#forcing-tool-use)).
	pub fn refuses_forced_tools(&self) -> bool {
		matches!(
			self.0,
			Model::ClaudeFable5_2
				| Model::ClaudeMythos5_2
				| Model::ClaudeFable5_1
				| Model::ClaudeMythos5_1
				| Model::ClaudeOpus5_6
				| Model::ClaudeOpus5_5
				| Model::ClaudeSonnet5_6
				| Model::ClaudeSonnet5_5
		)
	}

	/// The api's level for `effort`, `None` where the model takes none
	/// ([docs](https://platform.claude.com/docs/en/build-with-claude/effort)).
	/// Its models cannot all stop thinking, so [`ReasoningEffort::None`] is
	/// the lowest they take, and one without the highest is sent the next.
	#[expect(deprecated, reason = "still served, and takes no xhigh")]
	pub fn effort(&self, effort: ReasoningEffort) -> Option<BetaEffortLevel> {
		match (&self.0, effort) {
			(Model::ClaudeHaiku4_5 | Model::ClaudeHaiku4_5_20251001, _) => {
				return None;
			}
			(
				Model::ClaudeOpus4_6
				| Model::ClaudeSonnet4_6
				| Model::ClaudeOpus4_5
				| Model::ClaudeOpus4_5_20251101,
				ReasoningEffort::Xhigh,
			) => BetaEffortLevel::High,
			(_, ReasoningEffort::None | ReasoningEffort::Low) => {
				BetaEffortLevel::Low
			}
			(_, ReasoningEffort::Medium) => BetaEffortLevel::Medium,
			(_, ReasoningEffort::High) => BetaEffortLevel::High,
			(_, ReasoningEffort::Xhigh) => BetaEffortLevel::XHigh,
		}
		.xsome()
	}
}
