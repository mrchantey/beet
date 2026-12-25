use crate::o11s::ReasoningEffort;
use crate::prelude::*;
use beet_core::prelude::*;

/// The wire protocol (and streamer type) a model is driven through.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Reflect)]
#[reflect(Default)]
pub enum ModelApi {
	/// The OpenResponses streaming protocol ([`O11sStreamer`]).
	#[default]
	OpenResponses,
	/// The OpenAI Chat Completions protocol ([`CompletionsStreamer`]).
	Completions,
	/// Anthropic's Messages protocol ([`MessagesStreamer`]).
	Messages,
}

/// The model provider to select a streamer for.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Reflect)]
#[reflect(Default)]
pub enum Provider {
	#[default]
	Gemini,
	OpenAi,
	Ollama,
	/// Claude, over Anthropic's own api.
	Anthropic,
}

/// A coarse capability/cost tier, mapped to a concrete model per provider.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Reflect)]
#[reflect(Default)]
pub enum ModelSize {
	Small,
	#[default]
	Medium,
	Large,
}

/// Equip an agent with a model streamer selected ergonomically from a
/// [`Provider`], [`ModelApi`], and [`ModelSize`].
///
/// A `#[template]`, so it equips an actor from markup
/// (`<ModelStreamer provider="OpenAi" size="Large"/>`) or rust
/// (`world.spawn_template(ModelStreamer { provider: Provider::OpenAi, ..default() })`).
/// It resolves the model at build time and inserts the matching
/// streamer ([`O11sStreamer`], [`CompletionsStreamer`] or
/// [`MessagesStreamer`]) onto its entity; construct the streamers directly for
/// fine control. A provider with one endpoint is driven through it whatever
/// `api` asks: completions for Gemini, messages for Claude
/// (`<ModelStreamer provider="Anthropic"/>`). `instructions`
/// (the per-agent system prompt) is forwarded to the streamer when non-empty,
/// so two agents on one model differ by markup alone. `effort` pins the
/// reasoning effort (eg `effort="None"` for the fastest response on a
/// reasoning model, which Claude, never without thinking, reads as its lowest);
/// the default leaves it to the provider. `auth` names the
/// key a request reads from the secret store when it is made, overriding the
/// provider's (`OPENAI_API_KEY`), so a scene naming a model loads with no key.
#[template]
pub fn ModelStreamer(
	#[prop(default)] provider: Provider,
	#[prop(default)] api: ModelApi,
	#[prop(default)] size: ModelSize,
	#[prop(default)] effort: Option<ReasoningEffort>,
	#[prop(default)] instructions: String,
	#[prop(default)] auth: Option<String>,
) -> impl Bundle {
	OnSpawn::new(move |entity| -> Result {
		let api = effective_api(provider, api);
		let model = ModelDef {
			provider_slug: provider_slug(provider).into(),
			model_slug: model_slug(provider, size).into(),
			url: model_url(provider, api).into(),
			auth: auth
				.map(SmolStr::from)
				.or_else(|| auth_env(provider).map(SmolStr::from))
				.map(SecretRef::new),
			auth_scheme: auth_scheme(provider),
		};
		// empty instructions (the default) leave the streamer's system prompt unset
		match api {
			ModelApi::OpenResponses => {
				let mut streamer = O11sStreamer::new(model);
				if !instructions.is_empty() {
					streamer = streamer.with_instructions(instructions);
				}
				if let Some(effort) = effort {
					streamer = streamer.with_reasoning_effort(effort);
				}
				entity.insert(streamer);
			}
			ModelApi::Completions => {
				let mut streamer = CompletionsStreamer::new(model);
				if !instructions.is_empty() {
					streamer = streamer.with_instructions(instructions);
				}
				if let Some(effort) = effort {
					streamer = streamer.with_reasoning_effort(effort);
				}
				entity.insert(streamer);
			}
			ModelApi::Messages => {
				let mut streamer = MessagesStreamer::new(model);
				if !instructions.is_empty() {
					streamer = streamer.with_instructions(instructions);
				}
				if let Some(effort) = effort {
					streamer = streamer.with_reasoning_effort(effort);
				}
				entity.insert(streamer);
			}
		};
		Ok(())
	})
}

/// The api `provider` is driven through where `api` is asked: Gemini exposes
/// only the completions endpoint and Anthropic the messages one, which no
/// other provider has.
fn effective_api(provider: Provider, api: ModelApi) -> ModelApi {
	match provider {
		Provider::Gemini => ModelApi::Completions,
		Provider::Anthropic => ModelApi::Messages,
		Provider::OpenAi | Provider::Ollama => match api {
			ModelApi::Completions => ModelApi::Completions,
			ModelApi::OpenResponses | ModelApi::Messages => {
				ModelApi::OpenResponses
			}
		},
	}
}

fn provider_slug(provider: Provider) -> &'static str {
	match provider {
		Provider::Gemini => GeminiProvider::PROVIDER_SLUG,
		Provider::OpenAi => OpenAiProvider::PROVIDER_SLUG,
		Provider::Ollama => OllamaProvider::PROVIDER_SLUG,
		Provider::Anthropic => AnthropicProvider::PROVIDER_SLUG,
	}
}

fn auth_env(provider: Provider) -> Option<&'static str> {
	match provider {
		Provider::Gemini => Some(GeminiProvider::AUTH_ENV),
		Provider::OpenAi => Some(OpenAiProvider::AUTH_ENV),
		Provider::Ollama => None,
		Provider::Anthropic => Some(AnthropicProvider::AUTH_ENV),
	}
}

fn auth_scheme(provider: Provider) -> AuthScheme {
	match provider {
		Provider::Anthropic => {
			AuthScheme::Header(AnthropicProvider::AUTH_HEADER.into())
		}
		_ => AuthScheme::Bearer,
	}
}

fn model_slug(provider: Provider, size: ModelSize) -> &'static str {
	match (provider, size) {
		(Provider::OpenAi, ModelSize::Small) => OpenAiProvider::GPT_5_4_NANO,
		(Provider::OpenAi, ModelSize::Medium) => OpenAiProvider::GPT_5_4_MINI,
		(Provider::OpenAi, ModelSize::Large) => OpenAiProvider::GPT_5_5,
		(Provider::Gemini, ModelSize::Small) => {
			GeminiProvider::GEMINI_3_1_FLASH_LITE
		}
		(Provider::Gemini, ModelSize::Medium) => {
			GeminiProvider::GEMINI_2_5_FLASH
		}
		(Provider::Gemini, ModelSize::Large) => GeminiProvider::GEMINI_2_5_PRO,
		(Provider::Ollama, ModelSize::Small) => {
			OllamaProvider::FUNCTION_GEMMA_270M_IT
		}
		(Provider::Ollama, ModelSize::Medium) => OllamaProvider::GEMMA_2B,
		(Provider::Ollama, ModelSize::Large) => OllamaProvider::QWEN_3_5_9B,
		(Provider::Anthropic, ModelSize::Small) => {
			AnthropicProvider::CLAUDE_HAIKU_5_5
		}
		(Provider::Anthropic, ModelSize::Medium) => {
			AnthropicProvider::CLAUDE_SONNET_5_6
		}
		(Provider::Anthropic, ModelSize::Large) => {
			AnthropicProvider::CLAUDE_OPUS_5_6
		}
	}
}

/// The endpoint of `provider`'s [`effective_api`].
fn model_url(provider: Provider, api: ModelApi) -> &'static str {
	match (provider, api) {
		(Provider::OpenAi, ModelApi::Completions) => {
			OpenAiProvider::COMPLETIONS_URL
		}
		(Provider::OpenAi, _) => OpenAiProvider::RESPONSES_URL,
		(Provider::Ollama, ModelApi::Completions) => {
			OllamaProvider::COMPLETIONS_URL
		}
		(Provider::Ollama, _) => OllamaProvider::RESPONSES_URL,
		// Anthropic exposes only the messages endpoint
		(Provider::Anthropic, _) => AnthropicProvider::MESSAGES_URL,
		// Gemini only exposes the completions endpoint
		(Provider::Gemini, _) => GeminiProvider::COMPLETIONS_URL,
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// Build the `ModelStreamer` template onto a fresh entity and return it.
	fn equip(
		provider: Provider,
		api: ModelApi,
		size: ModelSize,
	) -> (App, Entity) {
		let mut app = App::new();
		app.add_plugins(MinimalPlugins)
			.install_types::<ThreadPlugin>();
		let entity = app
			.world_mut()
			.spawn_template(ModelStreamer {
				provider,
				api,
				size,
				..default()
			})
			.unwrap()
			.id();
		app.world_mut().flush();
		(app, entity)
	}

	/// A markup spread can set the `instructions` string prop, so two agents on
	/// one model differ by author scene alone (the `multi_agent` litmus). Uses
	/// Ollama to avoid an auth env at build.
	#[beet_core::test]
	fn markup_streamer_carries_instructions() {
		use beet_core::prelude::*;
		use beet_scene::prelude::*;

		let mut app = App::new();
		app.add_plugins(MinimalPlugins)
			.install_types::<ThreadPlugin>();
		let source = r#"
<Thread>
	<CreateActor name="Agent" kind="Agent" {ModelStreamer{provider:Ollama, instructions:"be terse"}}/>
</div>
"#;
		BsxParser::spawn(app.world_mut(), source).unwrap();
		app.world_mut().flush();

		let streamer = app
			.world_mut()
			.query::<&O11sStreamer>()
			.single(app.world())
			.unwrap();
		streamer.instructions().xpect_eq(Some("be terse"));
	}

	#[beet_core::test]
	fn equips_openresponses_streamer() {
		// Ollama needs no auth env, so this resolves without environment setup
		let (app, entity) =
			equip(Provider::Ollama, ModelApi::OpenResponses, ModelSize::Medium);
		let streamer = app.world().get::<O11sStreamer>(entity).unwrap();
		streamer.model_slug().xpect_eq(OllamaProvider::GEMMA_2B);
		streamer
			.provider_slug()
			.xpect_eq(OllamaProvider::PROVIDER_SLUG);
	}

	#[beet_core::test]
	fn equips_completions_streamer_and_gemini_forces_completions() {
		// Ollama completions
		let (app, ollama) =
			equip(Provider::Ollama, ModelApi::Completions, ModelSize::Small);
		app.world()
			.get::<CompletionsStreamer>(ollama)
			.unwrap()
			.model_slug()
			.xpect_eq(OllamaProvider::FUNCTION_GEMMA_270M_IT);

		// Gemini falls back to completions even when OpenResponses is requested,
		// and equips with no key: a request reads it when it is made
		let (app, gemini) =
			equip(Provider::Gemini, ModelApi::OpenResponses, ModelSize::Large);
		app.world()
			.get::<CompletionsStreamer>(gemini)
			.unwrap()
			.model_slug()
			.xpect_eq(GeminiProvider::GEMINI_2_5_PRO);
		app.world().get::<O11sStreamer>(gemini).xpect_none();
	}

	/// Claude is driven through its own api whatever is asked, a provider
	/// without that api through its default.
	#[beet_core::test]
	fn anthropic_and_messages_stand_together() {
		let (app, claude) = equip(
			Provider::Anthropic,
			ModelApi::Completions,
			ModelSize::Medium,
		);
		app.world()
			.get::<MessagesStreamer>(claude)
			.unwrap()
			.model_slug()
			.xpect_eq(AnthropicProvider::CLAUDE_SONNET_5_6);

		let (app, ollama) =
			equip(Provider::Ollama, ModelApi::Messages, ModelSize::Small);
		app.world().get::<O11sStreamer>(ollama).xpect_some();
	}
}
