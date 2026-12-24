//! The audio api OpenAI introduced and other servers speak, as `beet_av`'s
//! speech seam: [`ModelSpeechSynth`] over `/v1/audio/speech` and
//! [`ModelSpeechRecognizer`] over `/v1/audio/transcriptions`.
use crate::prelude::*;
use beet_av::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use bevy::ecs::lifecycle::HookContext;
use bevy::ecs::world::DeferredWorld;

/// Speech synthesized by a [`SpeechProvider`], declared above whoever speaks,
/// so moving between providers is one word and nothing that speaks changes:
///
/// ```bsx
/// <!-- a local Kokoro, no key -->
/// <ModelSpeechSynth/>
/// <!-- hosted, its key the `OPENROUTER_API_KEY` record -->
/// <ModelSpeechSynth provider="OpenRouter"/>
/// <!-- a voice of the provider's -->
/// <ModelSpeechSynth provider="OpenRouter" model="google/gemini-3.8-flash-tts" voice="Puck"/>
/// <!-- any other server speaking the api -->
/// <ModelSpeechSynth url="http://10.0.0.2:8880/v1/audio/speech" voice="af_heart"/>
/// ```
///
/// Every field left out is the provider's own. It answers a clip and speaks it
/// through a given output, having no speaker of its own. The key is read when
/// each line is asked for, by name from the declaration
/// ([`StoredSecret::nearest`]).
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_insert = ModelSpeechSynth::on_insert)]
pub struct ModelSpeechSynth {
	/// Who synthesizes.
	pub provider: SpeechProvider,
	/// The model, ie `kokoro`; empty for the provider's default.
	pub model: SmolStr,
	/// The voice, ie `am_michael`; empty for the provider's default.
	pub voice: SmolStr,
	/// The speech endpoint; empty for the provider's.
	pub url: SmolStr,
	/// The record the bearer key is read from. `None` for the provider's at
	/// its own endpoint, and for no key at a `url` named here, so a key is
	/// only ever sent where it is meant to go.
	pub auth: Option<SmolStr>,
	/// The rate of a model answering only headerless samples, mono, ie
	/// `44100`. `None` asks for a wav, whose header says its own.
	pub pcm_rate: Option<u32>,
}

/// Who synthesizes a [`ModelSpeechSynth`]'s speech.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Reflect)]
#[reflect(Default)]
pub enum SpeechProvider {
	/// A Kokoro server on this machine ([`KokoroProvider`]).
	#[default]
	Kokoro,
	/// Many vendors' voices, hosted ([`OpenRouterProvider`]).
	OpenRouter,
}

/// Speech transcribed by OpenAI's audio api, or any server speaking it,
/// declared above whoever listens:
///
/// ```bsx
/// <ModelSpeechRecognizer/>
/// <!-- a local whisper, no key -->
/// <ModelSpeechRecognizer url="http://127.0.0.1:8000/v1/audio/transcriptions" model="whisper-large-v3"/>
/// ```
///
/// It transcribes a clip, sent as a wav, and does not listen: the api
/// answers one clip at a time, and deciding where an utterance ends is not
/// its to do. The key is read as [`ModelSpeechSynth`]'s is.
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_insert = ModelSpeechRecognizer::on_insert)]
pub struct ModelSpeechRecognizer {
	/// The model; empty for `gpt-transcribe`.
	pub model: SmolStr,
	/// The language spoken, as ISO 639-1, ie `en`; `None` to let the model
	/// tell.
	pub language: Option<SmolStr>,
	/// The transcriptions endpoint; empty for OpenAI's.
	pub url: SmolStr,
	/// The record the bearer key is read from. `None` for OpenAI's at its own
	/// endpoint, and for no key at a `url` named here.
	pub auth: Option<SmolStr>,
}

/// The synthesizer a [`ModelSpeechSynth`] declares, every default and its key
/// resolved.
#[derive(Clone)]
struct ModelSynth {
	url: SmolStr,
	model: SmolStr,
	voice: SmolStr,
	pcm_rate: Option<u32>,
	key: Option<StoredSecret>,
}

/// The recognizer a [`ModelSpeechRecognizer`] declares, every default and its
/// key resolved.
#[derive(Clone)]
struct ModelRecognizer {
	url: SmolStr,
	model: SmolStr,
	language: Option<SmolStr>,
	key: Option<StoredSecret>,
}

impl SpeechProvider {
	/// The speech endpoint.
	pub fn url(&self) -> &'static str {
		match self {
			Self::Kokoro => KokoroProvider::SPEECH_URL,
			Self::OpenRouter => OpenRouterProvider::SPEECH_URL,
		}
	}

	/// The model speaking where none is named.
	pub fn model(&self) -> &'static str {
		match self {
			Self::Kokoro => KokoroProvider::KOKORO,
			Self::OpenRouter => OpenRouterProvider::GEMINI_3_8_FLASH_LITE_TTS,
		}
	}

	/// The voice of [`Self::model`].
	pub fn voice(&self) -> &'static str {
		match self {
			Self::Kokoro => KokoroProvider::AM_MICHAEL,
			Self::OpenRouter => OpenRouterProvider::KORE,
		}
	}

	/// The record its key is read from, `None` where it needs none.
	pub fn auth(&self) -> Option<&'static str> {
		match self {
			Self::Kokoro => None,
			Self::OpenRouter => Some(OpenRouterProvider::AUTH_ENV),
		}
	}
}

/// `named`, or `default` where it is empty.
fn or_default(named: &SmolStr, default: &'static str) -> SmolStr {
	match named.is_empty() {
		true => SmolStr::new_static(default),
		false => named.clone(),
	}
}

/// The key a declaration on `entity` names, else `default` at the provider's
/// own endpoint, which a named `url` is not.
fn resolve_key(
	world: &mut World,
	entity: Entity,
	auth: &Option<SmolStr>,
	url: &SmolStr,
	default: Option<&'static str>,
) -> Option<StoredSecret> {
	auth.as_deref()
		.or(default.filter(|_| url.is_empty()))
		.map(|label| StoredSecret::nearest(world, entity, label))
}

impl ModelSpeechSynth {
	/// Speech by `provider`, in its own model and voice.
	pub fn new(provider: SpeechProvider) -> Self {
		Self {
			provider,
			..default()
		}
	}

	/// Speaking as `voice`.
	pub fn with_voice(mut self, voice: impl Into<SmolStr>) -> Self {
		self.voice = voice.into();
		self
	}

	/// Lands the [`SpeechSynth`], its key resolved from the declaring
	/// entity.
	fn on_insert(mut world: DeferredWorld, cx: HookContext) {
		let Some(declared) = world.get::<Self>(cx.entity).cloned() else {
			return;
		};
		let entity = cx.entity;
		world.commands().queue(move |world: &mut World| {
			let Self {
				provider,
				model,
				voice,
				url,
				auth,
				pcm_rate,
			} = declared;
			let key = resolve_key(world, entity, &auth, &url, provider.auth());
			world
				.entity_mut(entity)
				.insert(SpeechSynth::new(ModelSynth {
					url: or_default(&url, provider.url()),
					model: or_default(&model, provider.model()),
					voice: or_default(&voice, provider.voice()),
					pcm_rate,
					key,
				}));
		});
	}
}

impl ModelSpeechRecognizer {
	/// Lands the [`SpeechRecognizer`], its key resolved from the declaring
	/// entity.
	fn on_insert(mut world: DeferredWorld, cx: HookContext) {
		let Some(declared) = world.get::<Self>(cx.entity).cloned() else {
			return;
		};
		let entity = cx.entity;
		world.commands().queue(move |world: &mut World| {
			let Self {
				model,
				language,
				url,
				auth,
			} = declared;
			let key = resolve_key(
				world,
				entity,
				&auth,
				&url,
				Some(OpenAiProvider::AUTH_ENV),
			);
			world.entity_mut(entity).insert(SpeechRecognizer::new(
				ModelRecognizer {
					url: or_default(&url, OpenAiProvider::TRANSCRIPTIONS_URL),
					model: or_default(&model, OpenAiProvider::GPT_TRANSCRIBE),
					language,
					key,
				},
			));
		});
	}
}

/// `request` with the bearer `key` holds, if any.
async fn authorize(
	request: Request,
	key: &Option<StoredSecret>,
) -> Result<Request> {
	match key {
		Some(key) => match key.get().await? {
			Some(key) => request.with_auth_bearer(key.expose()).xok(),
			None => request.xok(),
		},
		None => request.xok(),
	}
}

impl SpeechSynthProvider for ModelSynth {
	fn box_clone(&self) -> Box<dyn SpeechSynthProvider> {
		Box::new(self.clone())
	}

	fn id(&self) -> &'static str { "audio-api" }

	fn describe(&self) -> String {
		format!(
			"the speech api at {} ({}, {})",
			self.url, self.model, self.voice
		)
	}

	fn supports(&self, capability: SpeechCapability) -> bool {
		matches!(
			capability,
			SpeechCapability::Synthesize | SpeechCapability::SpeakThrough
		)
	}

	fn synthesize(
		&self,
		text: String,
	) -> LocalBoxedFuture<'static, Result<AudioClip>> {
		let this = self.clone();
		Box::pin(async move {
			let body = value!({
				"model": this.model.as_str(),
				"input": text.as_str(),
				"voice": this.voice.as_str(),
				"response_format": match this.pcm_rate {
					Some(_) => "pcm",
					None => "wav",
				},
			});
			let request =
				Request::post(this.url.as_str()).with_json_body(&body)?;
			let bytes = authorize(request, &this.key)
				.await?
				.send()
				.await?
				.into_result()
				.await?
				.bytes()
				.await?;
			match this.pcm_rate {
				Some(rate) => {
					AudioClip::from_pcm16(AudioFormat::new(rate, 1), &bytes)
				}
				// decoded here, so a server answering another format is
				// refused as the line is asked for
				None => AudioClip::Pcm(
					AudioClip::Encoded(MediaBytes::new(
						MediaType::Wav,
						bytes.to_vec(),
					))
					.into_pcm()?,
				),
			}
			.xok()
		})
	}
}

impl SpeechRecognizerProvider for ModelRecognizer {
	fn box_clone(&self) -> Box<dyn SpeechRecognizerProvider> {
		Box::new(self.clone())
	}

	fn id(&self) -> &'static str { "audio-api" }

	fn describe(&self) -> String {
		format!("the transcriptions api at {} ({})", self.url, self.model)
	}

	fn supports(&self, capability: SpeechCapability) -> bool {
		capability == SpeechCapability::Transcribe
	}

	fn transcribe(
		&self,
		clip: AudioClip,
	) -> LocalBoxedFuture<'static, Result<Transcript>> {
		let this = self.clone();
		Box::pin(async move {
			let mut form = Multipart::default()
				.with_part(MultipartPart::field("model", &this.model))
				.with_part(MultipartPart::field("response_format", "json"))
				.with_part(
					MultipartPart::new(clip.into_wav()?)
						.with_name("file")
						.with_filename("clip.wav"),
				);
			if let Some(language) = &this.language {
				// `gpt-transcribe` takes a list of what may be spoken, every
				// other model one language, and neither takes both
				let field = match this
					.model
					.starts_with(OpenAiProvider::GPT_TRANSCRIBE)
				{
					true => "languages[]",
					false => "language",
				};
				form.push(MultipartPart::field(field, language));
			}
			let (content_type, body) = form.encode_form();
			let request = Request::post(this.url.as_str())
				.with_header_raw("content-type", &content_type)
				.with_body(body);
			let answer = authorize(request, &this.key)
				.await?
				.send()
				.await?
				.into_result()
				.await?
				.into_value()
				.await?;
			let text = answer.field("text")?.as_str()?;
			Transcript::new(text.trim()).xok()
		})
	}
}

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod test {
	use crate::prelude::*;
	use beet_av::prelude::*;
	use beet_core::prelude::*;
	use std::io::Read;
	use std::io::Write;

	/// A local server answering one request with `body` as `content_type`,
	/// handing back the request it read, head and body.
	fn serve_once(
		content_type: &'static str,
		body: Vec<u8>,
	) -> (String, std::sync::mpsc::Receiver<String>) {
		let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
		let url = format!("http://{}/v1/audio", listener.local_addr().unwrap());
		let (sent, received) = std::sync::mpsc::channel();
		std::thread::spawn(move || {
			let (mut stream, _) = listener.accept().unwrap();
			let mut request = Vec::new();
			let mut buffer = [0u8; 4096];
			// the head, then as much body as it says
			loop {
				let read = stream.read(&mut buffer).unwrap();
				request.extend_from_slice(&buffer[..read]);
				let text = String::from_utf8_lossy(&request).to_string();
				let Some(head_end) = text.find("\r\n\r\n") else {
					continue;
				};
				let length = text[..head_end]
					.lines()
					.find_map(|line| {
						line.to_ascii_lowercase()
							.strip_prefix("content-length:")
							.map(|value| value.trim().parse::<usize>().unwrap())
					})
					.unwrap_or(0);
				if request.len() >= head_end + 4 + length || read == 0 {
					break;
				}
			}
			let head = format!(
				"HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
				body.len()
			);
			stream.write_all(head.as_bytes()).unwrap();
			stream.write_all(&body).unwrap();
			sent.send(String::from_utf8_lossy(&request).to_string())
				.unwrap();
		});
		(url, received)
	}

	/// A world with `declaration` beneath a store holding the key `sk-test`
	/// as `TEST_SPEECH_KEY`, answering the declaring entity.
	async fn declare(declaration: impl Bundle) -> (World, Entity) {
		let store = SecretStore::new(MemorySecretStore::default());
		store
			.overwrite(
				&SecretRef::new("TEST_SPEECH_KEY"),
				"sk-test",
				None,
				None,
			)
			.await
			.unwrap();
		let mut world = CorePlugin::world();
		let root = world.spawn(store).id();
		let entity = world.spawn((declaration, ChildOf(root))).id();
		world.flush();
		(world, entity)
	}

	/// A 440 Hz tone at `rate`, a tenth of a second.
	fn tone(rate: u32) -> AudioClip {
		AudioClip::Pcm(AudioFrame::new(
			AudioFormat::new(rate, 1),
			signal_ext::tone(440., rate, Duration::from_millis(100)),
			Instant::now(),
		))
	}

	/// How the synthesizer `markup` declares describes itself.
	fn described(markup: &str) -> String {
		use beet_scene::prelude::*;
		let mut app = App::new();
		app.add_plugins(MinimalPlugins)
			.install_types::<ThreadPlugin>();
		BsxParser::spawn(app.world_mut(), markup).unwrap();
		app.world_mut().flush();
		app.world_mut()
			.query::<&SpeechSynth>()
			.single(app.world())
			.unwrap()
			.describe()
	}

	#[beet_core::test]
	fn the_provider_is_one_word() {
		described("<ModelSpeechSynth/>").xpect_eq(
			"the speech api at http://127.0.0.1:9000/v1/audio/speech (kokoro, am_michael)",
		);
		described(r#"<ModelSpeechSynth provider="OpenRouter"/>"#).xpect_eq(
			"the speech api at https://openrouter.ai/api/v1/audio/speech (google/gemini-3.8-flash-lite-tts, Kore)",
		);
		// anything named stands over the provider's
		described(
			r#"<ModelSpeechSynth url="http://10.0.0.2:8880/v1/audio/speech" voice="af_heart"/>"#,
		)
		.xpect_eq(
			"the speech api at http://10.0.0.2:8880/v1/audio/speech (kokoro, af_heart)",
		);
	}

	/// A provider's key goes to its own endpoint and never to a url an author
	/// names, unless they name the key too.
	#[beet_core::test]
	fn a_key_goes_only_where_it_is_meant() {
		let mut world = CorePlugin::world();
		let entity = world.spawn_empty().id();
		let mut has_key = |auth: Option<&str>, url: &str| {
			super::resolve_key(
				&mut world,
				entity,
				&auth.map(SmolStr::new),
				&url.into(),
				SpeechProvider::OpenRouter.auth(),
			)
			.is_some()
		};
		has_key(None, "").xpect_true();
		has_key(None, "http://elsewhere").xpect_false();
		has_key(Some("THEIR_KEY"), "http://elsewhere").xpect_true();
	}

	/// The wav's own header says its rate, so a model at another than Kokoro's
	/// keeps its pitch.
	#[beet_core::test]
	async fn synthesizes_through_the_api() {
		let wav = tone(44_100).into_wav().unwrap().bytes().to_vec();
		let (url, request) = serve_once("audio/wav", wav);
		let (world, entity) = declare(ModelSpeechSynth {
			url: url.into(),
			voice: "cedar".into(),
			auth: Some("TEST_SPEECH_KEY".into()),
			..default()
		})
		.await;
		let synth = world.get::<SpeechSynth>(entity).unwrap().clone();
		synth.supports(SpeechCapability::SpeakOwn).xpect_false();
		let clip = synth.synthesize("hello").await.unwrap().into_pcm().unwrap();
		clip.format.xpect_eq(AudioFormat::new(44_100, 1));
		clip.samples.len().xpect_eq(4410);
		signal_ext::frequency(&clip.samples, 44_100)
			.xpect_close_within(440., 2.);
		request
			.recv()
			.unwrap()
			.to_ascii_lowercase()
			.xpect_contains("authorization: bearer sk-test")
			.xpect_contains(r#""model":"kokoro""#)
			.xpect_contains(r#""input":"hello""#)
			.xpect_contains(r#""voice":"cedar""#)
			.xpect_contains(r#""response_format":"wav""#);
	}

	#[beet_core::test]
	async fn synthesizes_headerless_samples() {
		let pcm = tone(16_000)
			.into_pcm()
			.unwrap()
			.samples
			.iter()
			.flat_map(|sample| ((sample * 32767.) as i16).to_le_bytes())
			.collect();
		let (url, request) = serve_once("audio/pcm", pcm);
		let (world, entity) = declare(ModelSpeechSynth {
			url: url.into(),
			pcm_rate: Some(16_000),
			..default()
		})
		.await;
		let synth = world.get::<SpeechSynth>(entity).unwrap().clone();
		let clip = synth.synthesize("hello").await.unwrap().into_pcm().unwrap();
		clip.format.xpect_eq(AudioFormat::new(16_000, 1));
		signal_ext::frequency(&clip.samples, 16_000)
			.xpect_close_within(440., 2.);
		request
			.recv()
			.unwrap()
			.xpect_contains(r#""response_format":"pcm""#);
	}

	/// The request `declaration` transcribes a clip with.
	async fn transcribe(declaration: ModelSpeechRecognizer) -> String {
		let (url, request) = serve_once(
			"application/json",
			br#"{"text":" hello world "}"#.to_vec(),
		);
		let (world, entity) = declare(ModelSpeechRecognizer {
			url: url.into(),
			language: Some("en".into()),
			..declaration
		})
		.await;
		let recognizer = world.get::<SpeechRecognizer>(entity).unwrap().clone();
		recognizer
			.transcribe(MockSpeechSynth::clip_of("hello world"))
			.await
			.unwrap()
			.text
			.xpect_eq("hello world");
		// one clip at a time: it does not listen
		let (input, _microphone) = AudioInput::scripted(AudioFormat::VOICE);
		recognizer.listen(Some(input)).is_err().xpect_true();
		request.recv().unwrap()
	}

	#[beet_core::test]
	async fn transcribes_through_the_api() {
		let request = transcribe(default()).await;
		request
			.to_ascii_lowercase()
			.xnot()
			.xpect_contains("authorization:");
		request
			.xpect_contains("multipart/form-data; boundary=")
			.xpect_contains("name=\"model\"\r\n\r\ngpt-transcribe")
			.xpect_contains("name=\"languages[]\"\r\n\r\nen")
			.xpect_contains("name=\"file\"; filename=\"clip.wav\"")
			.xpect_contains("RIFF");
	}

	/// Every model but `gpt-transcribe` is told one language.
	#[beet_core::test]
	async fn tells_a_whisper_its_language() {
		transcribe(ModelSpeechRecognizer {
			model: "whisper-large-v3".into(),
			..default()
		})
		.await
		.xpect_contains("name=\"model\"\r\n\r\nwhisper-large-v3")
		.xpect_contains("name=\"language\"\r\n\r\nen")
		.xnot()
		.xpect_contains("languages[]");
	}

	/// The local Kokoro speaks a line, its streamed wav read to the end.
	#[beet_core::test]
	#[ignore = "needs a local Kokoro"]
	async fn kokoro_speaks_a_line() {
		let (world, entity) = declare(ModelSpeechSynth::default()).await;
		let synth = world.get::<SpeechSynth>(entity).unwrap().clone();
		let clip = synth
			.synthesize("The quick brown fox jumps over the lazy dog.")
			.await
			.unwrap()
			.into_pcm()
			.unwrap();
		let seconds = clip.samples.len() as f32 / clip.format.rate as f32;
		(1.0..10.).contains(&seconds).xpect_true();
		clip.samples
			.iter()
			.any(|sample| sample.abs() > 0.05)
			.xpect_true();
	}

	/// A line synthesized by the local Kokoro and transcribed back as itself
	/// by OpenAI, a small paid call.
	#[beet_core::test]
	#[ignore = "actually hits api"]
	async fn a_line_comes_back_as_itself() {
		let mut world = World::new();
		let entity = world
			.spawn((
				ModelSpeechSynth::default(),
				ModelSpeechRecognizer::default(),
			))
			.id();
		world.flush();
		let synth = world.get::<SpeechSynth>(entity).unwrap().clone();
		let recognizer = world.get::<SpeechRecognizer>(entity).unwrap().clone();
		let clip = synth.synthesize("The quick brown fox.").await.unwrap();
		recognizer
			.transcribe(clip)
			.await
			.unwrap()
			.text
			.to_lowercase()
			.xpect_contains("quick brown fox");
	}
}
