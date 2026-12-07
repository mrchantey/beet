//! OpenAI's audio api as `beet_av`'s speech seam: [`OpenAiSpeechSynth`] over
//! `/v1/audio/speech` and [`OpenAiSpeechRecognizer`] over
//! `/v1/audio/transcriptions`, each by a url, a model and, for synthesis, a
//! voice, so any server speaking the api is this provider at its url, ie a
//! local Kokoro.
use crate::prelude::*;
use beet_av::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use bevy::ecs::lifecycle::HookContext;
use bevy::ecs::world::DeferredWorld;

/// Speech synthesized by OpenAI's audio api, or any server speaking it,
/// declared above whoever speaks:
///
/// ```bsx
/// <!-- OpenAI, its key the `OPENAI_API_KEY` record -->
/// <OpenAiSpeechSynth voice="alloy"/>
/// <!-- a local Kokoro, no key -->
/// <OpenAiSpeechSynth url="http://127.0.0.1:9000/v1/audio/speech" model="kokoro" voice="am_michael" key={None}/>
/// ```
///
/// It answers a clip, 24 kHz mono PCM, and speaks it through a given output,
/// having no speaker of its own. The key is read when each line is asked
/// for, through the nearest [`SecretStore`] at or above the declaration,
/// else the launch's environment.
#[derive(Debug, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_insert = OpenAiSpeechSynth::on_insert)]
pub struct OpenAiSpeechSynth {
	/// The speech endpoint.
	pub url: String,
	/// The model, ie `gpt-4o-mini-tts`, `kokoro`.
	pub model: String,
	/// The voice, ie `alloy`, `am_michael`.
	pub voice: String,
	/// The record the bearer key is read from, `None` for a server needing
	/// none.
	pub key: Option<SmolStr>,
}

/// Speech transcribed by OpenAI's audio api, or any server speaking it,
/// declared above whoever listens:
///
/// ```bsx
/// <OpenAiSpeechRecognizer/>
/// ```
///
/// It transcribes a clip, sent as a wav, and does not listen: the api
/// answers one clip at a time, and deciding where an utterance ends is not
/// its to do. The key is read as [`OpenAiSpeechSynth`]'s is.
#[derive(Debug, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_insert = OpenAiSpeechRecognizer::on_insert)]
pub struct OpenAiSpeechRecognizer {
	/// The transcriptions endpoint.
	pub url: String,
	/// The model, ie `gpt-4o-mini-transcribe`, `whisper-1`.
	pub model: String,
	/// The language spoken, as ISO 639-1, ie `en`; `None` to let the model
	/// tell.
	pub language: Option<SmolStr>,
	/// The record the bearer key is read from, `None` for a server needing
	/// none.
	pub key: Option<SmolStr>,
}

/// The synthesizer a [`OpenAiSpeechSynth`] declares, its key resolved.
#[derive(Clone)]
struct OpenAiSynth {
	declared: OpenAiSpeechSynth,
	key: Option<StoredSecret>,
}

/// The recognizer a [`OpenAiSpeechRecognizer`] declares, its key resolved.
#[derive(Clone)]
struct OpenAiRecognizer {
	declared: OpenAiSpeechRecognizer,
	key: Option<StoredSecret>,
}

/// The `pcm` format the speech endpoint answers: 24 kHz mono.
const PCM_FORMAT: AudioFormat = AudioFormat::new(24_000, 1);

impl Default for OpenAiSpeechSynth {
	fn default() -> Self {
		Self {
			url: OpenAiProvider::SPEECH_URL.into(),
			model: OpenAiProvider::GPT_4O_MINI_TTS.into(),
			voice: "alloy".into(),
			key: Some(OpenAiProvider::AUTH_ENV.into()),
		}
	}
}

impl Default for OpenAiSpeechRecognizer {
	fn default() -> Self {
		Self {
			url: OpenAiProvider::TRANSCRIPTIONS_URL.into(),
			model: OpenAiProvider::GPT_4O_MINI_TRANSCRIBE.into(),
			language: None,
			key: Some(OpenAiProvider::AUTH_ENV.into()),
		}
	}
}

impl OpenAiSpeechSynth {
	/// A local Kokoro server's speech endpoint, on its usual port.
	pub const KOKORO_URL: &str = "http://127.0.0.1:9000/v1/audio/speech";

	/// A local Kokoro server speaking as `voice`, needing no key.
	pub fn kokoro(voice: impl Into<String>) -> Self {
		Self {
			url: Self::KOKORO_URL.into(),
			model: "kokoro".into(),
			voice: voice.into(),
			key: None,
		}
	}

	/// Lands the [`SpeechSynth`], its key resolved from the declaring
	/// entity.
	fn on_insert(mut world: DeferredWorld, cx: HookContext) {
		let Some(declared) = world.get::<Self>(cx.entity).cloned() else {
			return;
		};
		let entity = cx.entity;
		world.commands().queue(move |world: &mut World| {
			let key = resolve_key(world, entity, declared.key.as_deref());
			world
				.entity_mut(entity)
				.insert(SpeechSynth::new(OpenAiSynth { declared, key }));
		});
	}
}

impl OpenAiSpeechRecognizer {
	/// Lands the [`SpeechRecognizer`], its key resolved from the declaring
	/// entity.
	fn on_insert(mut world: DeferredWorld, cx: HookContext) {
		let Some(declared) = world.get::<Self>(cx.entity).cloned() else {
			return;
		};
		let entity = cx.entity;
		world.commands().queue(move |world: &mut World| {
			let key = resolve_key(world, entity, declared.key.as_deref());
			world.entity_mut(entity).insert(SpeechRecognizer::new(
				OpenAiRecognizer { declared, key },
			));
		});
	}
}

/// The record `label` in the nearest [`SecretStore`] at or above `entity`,
/// else the launch's environment.
fn resolve_key(
	world: &mut World,
	entity: Entity,
	label: Option<&str>,
) -> Option<StoredSecret> {
	let label = label?;
	let store = world
		.with_state::<AncestorQuery<&SecretStore>, _>(|stores| {
			stores.get(entity).ok().cloned()
		})
		.unwrap_or_else(|| SecretStore::new(EnvSecretStore));
	StoredSecret::new(store, SecretRef::new(label))
		.required(format!("set the `{label}` record, ie in `secrets.toml`"))
		.xsome()
}

/// `request` with the bearer `key` holds, if any.
async fn authorize(
	request: Request,
	key: &Option<StoredSecret>,
) -> Result<Request> {
	match key {
		Some(key) => {
			let key = key.get().await?.unwrap_or_default();
			request.with_auth_bearer(&key).xok()
		}
		None => request.xok(),
	}
}

impl SpeechSynthProvider for OpenAiSynth {
	fn box_clone(&self) -> Box<dyn SpeechSynthProvider> {
		Box::new(self.clone())
	}

	fn id(&self) -> &'static str { "openai" }

	fn describe(&self) -> String {
		format!(
			"the speech api at {} ({}, {})",
			self.declared.url, self.declared.model, self.declared.voice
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
				"model": this.declared.model.as_str(),
				"input": text.as_str(),
				"voice": this.declared.voice.as_str(),
				"response_format": "pcm",
			});
			let request =
				Request::post(&this.declared.url).with_json_body(&body)?;
			let bytes = authorize(request, &this.key)
				.await?
				.send()
				.await?
				.into_result()
				.await?
				.bytes()
				.await?;
			AudioClip::from_pcm16(PCM_FORMAT, &bytes).xok()
		})
	}
}

impl SpeechRecognizerProvider for OpenAiRecognizer {
	fn box_clone(&self) -> Box<dyn SpeechRecognizerProvider> {
		Box::new(self.clone())
	}

	fn id(&self) -> &'static str { "openai" }

	fn describe(&self) -> String {
		format!(
			"the transcriptions api at {} ({})",
			self.declared.url, self.declared.model
		)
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
				.with_part(MultipartPart::field("model", &this.declared.model))
				.with_part(MultipartPart::field("response_format", "json"))
				.with_part(
					MultipartPart::new(clip.into_wav()?)
						.with_name("file")
						.with_filename("clip.wav"),
				);
			if let Some(language) = &this.declared.language {
				form.push(MultipartPart::field("language", language));
			}
			let (content_type, body) = form.encode_form();
			let request = Request::post(&this.declared.url)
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

	#[beet_core::test]
	async fn synthesizes_through_the_api() {
		let tone = signal_ext::tone(440., 24_000, Duration::from_millis(100));
		let pcm = tone
			.iter()
			.flat_map(|sample| ((sample * 32767.) as i16).to_le_bytes())
			.collect();
		let (url, request) = serve_once("audio/pcm", pcm);
		let (world, entity) = declare(OpenAiSpeechSynth {
			url,
			voice: "cedar".into(),
			key: Some("TEST_SPEECH_KEY".into()),
			..default()
		})
		.await;
		let synth = world.get::<SpeechSynth>(entity).unwrap().clone();
		synth.supports(SpeechCapability::SpeakOwn).xpect_false();
		let clip = synth.synthesize("hello").await.unwrap().into_pcm().unwrap();
		clip.format.xpect_eq(AudioFormat::new(24_000, 1));
		clip.samples.len().xpect_eq(2400);
		signal_ext::frequency(&clip.samples, 24_000)
			.xpect_close_within(440., 2.);
		request
			.recv()
			.unwrap()
			.to_ascii_lowercase()
			.xpect_contains("authorization: bearer sk-test")
			.xpect_contains(r#""input":"hello""#)
			.xpect_contains(r#""voice":"cedar""#)
			.xpect_contains(r#""response_format":"pcm""#);
	}

	#[beet_core::test]
	async fn transcribes_through_the_api() {
		let (url, request) = serve_once(
			"application/json",
			br#"{"text":" hello world "}"#.to_vec(),
		);
		let (world, entity) = declare(OpenAiSpeechRecognizer {
			url,
			key: None,
			language: Some("en".into()),
			..default()
		})
		.await;
		let recognizer = world.get::<SpeechRecognizer>(entity).unwrap().clone();
		recognizer
			.transcribe(MockSpeechSynth::clip_of("hello world"))
			.await
			.unwrap()
			.text
			.xpect_eq("hello world");
		let request = request.recv().unwrap();
		request
			.to_ascii_lowercase()
			.xnot()
			.xpect_contains("authorization:");
		request
			.xpect_contains("multipart/form-data; boundary=")
			.xpect_contains("name=\"model\"\r\n\r\ngpt-4o-mini-transcribe")
			.xpect_contains("name=\"language\"\r\n\r\nen")
			.xpect_contains("name=\"file\"; filename=\"clip.wav\"")
			.xpect_contains("RIFF");
		// one clip at a time: it does not listen
		let (input, _microphone) = AudioInput::scripted(AudioFormat::VOICE);
		recognizer.listen(Some(input)).is_err().xpect_true();
	}

	/// A line synthesized by OpenAI and transcribed back as itself, small
	/// paid calls.
	#[beet_core::test]
	#[ignore = "actually hits api"]
	async fn a_line_comes_back_as_itself() {
		let mut world = World::new();
		let entity = world
			.spawn((
				OpenAiSpeechSynth::default(),
				OpenAiSpeechRecognizer::default(),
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
