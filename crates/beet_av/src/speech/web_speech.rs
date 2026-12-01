//! The browser's own speech, its Web Speech API: [`WebSpeechSynth`] over
//! `speechSynthesis` and [`WebSpeechRecognizer`] over `SpeechRecognition`.
//!
//! Each is the browser's, as its devices are: the synthesizer speaks on the
//! browser's speaker and answers no clip, and the recognizer hears the
//! browser's own microphone and takes no frames. Chrome's recognition
//! records the system's default source, never the fake device `getUserMedia`
//! answers in a test, and reaches a server unless it processes locally
//! (`process_locally`), where the host has the language downloaded. Firefox
//! has no recognition at all, and a host whose recognition reaches no server
//! fails with a `network` error naming it. Chromium on Linux speaks through
//! speech-dispatcher, so with none installed it has no voices and every
//! utterance fails.
use crate::prelude::*;
use alloc::collections::VecDeque;
use beet_core::exports::bevy::ecs::lifecycle::HookContext;
use beet_core::exports::bevy::ecs::world::DeferredWorld;
use beet_core::exports::futures_lite::Stream;
use core::pin::Pin;
use core::task::Context;
use core::task::Poll;
use wasm_bindgen::JsCast;
use wasm_bindgen::JsValue;

/// The browser's speech synthesis, declared above whoever speaks:
///
/// ```bsx
/// <WebSpeechSynth/>
/// ```
///
/// It speaks on the browser's own speaker, answering once the line has been
/// spoken, and answers no clip.
#[derive(Debug, Clone, Default, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_insert = SpeechSynth::on_insert::<Self>)]
pub struct WebSpeechSynth {
	/// The voice by name, as `speechSynthesis.getVoices()` lists it; `None`
	/// for the browser's default.
	pub voice: Option<String>,
	/// The language spoken, ie `en-US`; `None` for the page's.
	pub lang: Option<String>,
}

/// The browser's speech recognition, declared above whoever listens:
///
/// ```bsx
/// <WebSpeechRecognizer lang="en-US"/>
/// ```
///
/// It listens on the browser's own microphone, transcripts landing as they
/// are heard. A host with no recognition, ie Firefox, refuses the
/// declaration naming itself.
#[derive(Debug, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_insert = WebSpeechRecognizer::on_insert)]
pub struct WebSpeechRecognizer {
	/// The language heard, ie `en-US`.
	pub lang: String,
	/// Recognize on the device, never a server, where the host can.
	pub process_locally: bool,
}

/// One listening, its recognition stopped when dropped.
struct WebListening {
	recognition: web_sys::SpeechRecognition,
	events: HtmlEventListener<web_sys::Event>,
	pending: VecDeque<Result<TranscriptEvent>>,
	ended: bool,
}

impl Default for WebSpeechRecognizer {
	fn default() -> Self {
		Self {
			lang: "en-US".into(),
			process_locally: false,
		}
	}
}

/// The page's window, every web speech call's root.
fn window() -> Result<web_sys::Window> {
	web_sys::window().ok_or_else(|| bevyhow!("no window: not a page"))
}

/// What a refusal names the host as: its user agent.
fn host() -> String {
	window()
		.ok()
		.and_then(|window| window.navigator().user_agent().ok())
		.unwrap_or_else(|| "this host".into())
}

impl WebSpeechSynth {
	/// How often a line is checked for having finished, where its `end`
	/// never came.
	const SPEAKING_POLL: Duration = Duration::from_millis(100);
}

impl SpeechSynthProvider for WebSpeechSynth {
	fn box_clone(&self) -> Box<dyn SpeechSynthProvider> {
		Box::new(self.clone())
	}

	fn id(&self) -> &'static str { "web-speech" }

	fn describe(&self) -> String { "the browser's speech synthesis".into() }

	fn supports(&self, capability: SpeechCapability) -> bool {
		capability == SpeechCapability::SpeakOwn
	}

	fn speak<'a>(
		&'a self,
		text: String,
		output: Option<&'a mut AudioOutput>,
	) -> LocalBoxedFuture<'a, Result> {
		Box::pin(async move {
			if output.is_some() {
				return Err(
					SpeechCapability::SpeakThrough.refusal(&self.describe())
				);
			}
			let synthesis = window()?.speech_synthesis().map_jserr()?;
			let utterance =
				web_sys::SpeechSynthesisUtterance::new_with_text(&text)
					.map_jserr()?;
			if let Some(lang) = &self.lang {
				utterance.set_lang(lang);
			}
			if let Some(name) = &self.voice {
				let voice = synthesis
					.get_voices()
					.iter()
					.map(|voice| {
						voice.unchecked_into::<web_sys::SpeechSynthesisVoice>()
					})
					.find(|voice| &voice.name() == name)
					.ok_or_else(|| {
						bevyhow!("the browser has no speech voice `{name}`")
					})?;
				utterance.set_voice(Some(&voice));
			}
			let mut events =
				HtmlEventListener::<web_sys::Event>::new_with_target(
					"start",
					utterance.clone(),
				)
				.listen("end", utterance.clone())
				.listen("error", utterance.clone());
			synthesis.speak(&utterance);
			// chrome over speech-dispatcher drops an `end` now and then, so
			// an utterance that started has also ended once nothing is
			// speaking or waiting to
			let mut started = false;
			loop {
				let event = async_ext::timeout(
					Self::SPEAKING_POLL,
					events.next_event(),
				)
				.await;
				match event {
					Ok(Some(event)) => match event.type_().as_str() {
						"start" => started = true,
						"end" => break,
						_ => {
							let code = event
								.dyn_ref::<web_sys::SpeechSynthesisErrorEvent>()
								.map(|event| format!("{:?}", event.error()))
								.unwrap_or_default();
							bevybail!(
								"the browser could not speak {text:?}: {code}"
							);
						}
					},
					Ok(None) => bevybail!("the utterance ended unheard"),
					Err(_) => {
						started |= synthesis.speaking();
						if started
							&& !synthesis.speaking()
							&& !synthesis.pending()
						{
							break;
						}
					}
				}
			}
			Ok(())
		})
	}
}

impl WebSpeechRecognizer {
	/// The host's recognition constructor, prefixed in Chrome.
	fn constructor() -> Result<js_sys::Function> {
		let window = window()?;
		["SpeechRecognition", "webkitSpeechRecognition"]
			.iter()
			.find_map(|name| {
				js_sys::Reflect::get(&window, &(*name).into())
					.ok()
					.and_then(|value| value.dyn_into::<js_sys::Function>().ok())
			})
			.ok_or_else(|| bevyhow!("{} has no speech recognition", host()))
	}

	/// Lands the [`SpeechRecognizer`], or refuses the declaration where the
	/// host has no recognition.
	fn on_insert(mut world: DeferredWorld, cx: HookContext) {
		let Some(declared) = world.get::<Self>(cx.entity).cloned() else {
			return;
		};
		match Self::constructor() {
			Ok(_) => {
				world
					.commands()
					.entity(cx.entity)
					.insert(SpeechRecognizer::new(declared));
			}
			Err(err) => {
				world.commands().handle_command_error::<Self>(err);
			}
		}
	}

	fn start(&self) -> Result<WebListening> {
		let recognition = js_sys::Reflect::construct(
			&Self::constructor()?,
			&js_sys::Array::new(),
		)
		.map_jserr()?
		.unchecked_into::<web_sys::SpeechRecognition>();
		recognition.set_lang(&self.lang);
		recognition.set_continuous(true).map_jserr()?;
		recognition.set_interim_results(true);
		if self.process_locally {
			js_sys::Reflect::set(
				&recognition,
				&"processLocally".into(),
				&JsValue::TRUE,
			)
			.map_jserr()?;
		}
		let events = HtmlEventListener::queue()
			.listen("result", recognition.clone())
			.listen("error", recognition.clone())
			.listen("end", recognition.clone());
		recognition.start().map_jserr()?;
		WebListening {
			recognition,
			events,
			pending: default(),
			ended: false,
		}
		.xok()
	}
}

impl SpeechRecognizerProvider for WebSpeechRecognizer {
	fn box_clone(&self) -> Box<dyn SpeechRecognizerProvider> {
		Box::new(self.clone())
	}

	fn id(&self) -> &'static str { "web-speech" }

	fn describe(&self) -> String { "the browser's speech recognition".into() }

	fn supports(&self, capability: SpeechCapability) -> bool {
		capability == SpeechCapability::ListenOwn
	}

	fn listen(&self, input: Option<AudioInput>) -> Result<TranscriptStream> {
		if input.is_some() {
			return Err(SpeechCapability::ListenTo.refusal(&self.describe()));
		}
		let listening: TranscriptStream = Box::pin(self.start()?);
		listening.xok()
	}
}

impl WebListening {
	/// Queue what `event` says: each result past its index, an error, or the
	/// end.
	fn read(&mut self, event: web_sys::Event) {
		match event.type_().as_str() {
			"result" => {
				let Some(event) =
					event.dyn_ref::<web_sys::SpeechRecognitionEvent>()
				else {
					return;
				};
				let Some(results) = event.results() else {
					return;
				};
				let mut interim = String::new();
				for index in event.result_index()..results.length() {
					let result = results.item(index);
					let text = result.item(0).transcript();
					// chrome finishes a stretch of silence as an empty result,
					// which is no utterance
					if result.is_final() && !text.trim().is_empty() {
						self.pending.push_back(Ok(TranscriptEvent::Final(
							Transcript::new(text.trim()),
						)));
					} else if !result.is_final() {
						interim.push_str(&text);
					}
				}
				if !interim.is_empty() {
					self.pending.push_back(Ok(TranscriptEvent::Delta(
						interim.trim().into(),
					)));
				}
			}
			"error" => {
				let code = js_sys::Reflect::get(&event, &"error".into())
					.ok()
					.and_then(|code| code.as_string())
					.unwrap_or_default();
				let hint = match code.as_str() {
					"network" => format!(
						": {} reaches no recognition server, ie a Chromium \
						 built without Google's keys; try `process_locally`",
						host()
					),
					"language-not-supported" => {
						": the language is not available on this device".into()
					}
					_ => String::new(),
				};
				self.pending.push_back(Err(bevyhow!(
					"the browser's speech recognition failed: {code}{hint}"
				)));
			}
			_ => self.ended = true,
		}
	}
}

impl Stream for WebListening {
	type Item = Result<TranscriptEvent>;

	fn poll_next(
		mut self: Pin<&mut Self>,
		cx: &mut Context<'_>,
	) -> Poll<Option<Self::Item>> {
		loop {
			if let Some(next) = self.pending.pop_front() {
				return Poll::Ready(Some(next));
			}
			if self.ended {
				return Poll::Ready(None);
			}
			match Pin::new(&mut self.events).poll_next(cx) {
				Poll::Ready(Some(event)) => self.read(event),
				Poll::Ready(None) => return Poll::Ready(None),
				Poll::Pending => return Poll::Pending,
			}
		}
	}
}

impl Drop for WebListening {
	fn drop(&mut self) { self.recognition.abort(); }
}


#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[cfg(feature = "ring")]
	#[beet_core::test(browser)]
	async fn refuses_what_the_browser_cannot() {
		let synth = SpeechSynth::new(WebSpeechSynth::default());
		synth.synthesize("hi").await.xpect_err();
		let (mut output, _speaker) = AudioOutput::scripted(AudioFormat::VOICE);
		synth
			.speak("hi", Some(&mut output))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("cannot speak through a given output");
		let recognizer = SpeechRecognizer::new(WebSpeechRecognizer::default());
		recognizer
			.transcribe(MockSpeechSynth::clip_of("hi"))
			.await
			.xpect_err();
		let (input, _microphone) = AudioInput::scripted(AudioFormat::VOICE);
		recognizer.listen(Some(input)).is_err().xpect_true();
	}

	/// A line spoken on the browser's own speaker. Chromium on Linux speaks
	/// through speech-dispatcher, launched with `--enable-speech-dispatcher`,
	/// on the rig's speaker by `PULSE_SINK`: `just test-av-speech-browser`,
	/// headless.
	#[ignore = "needs speech-dispatcher, run by `just test-av-speech-browser`"]
	#[beet_core::test(browser, timeout_ms = 30_000)]
	async fn speaks_on_the_browsers_speaker() {
		SpeechSynth::new(WebSpeechSynth::default())
			.speak("hello from the browser", None)
			.await
			.unwrap();
	}

	/// A sentence played into the rig's microphone is recognized as itself.
	/// Chrome's recognition records the default source, never the fake
	/// device `getUserMedia` answers, so `just test-av-speech-browser` points
	/// it at the rig's microphone by `PULSE_SOURCE`: headless, recognized
	/// remotely, since on-device recognition (`process_locally`) answers
	/// `downloadable` here.
	#[ignore = "listens on the rig's microphone, run by `just test-av-speech-browser`"]
	#[beet_core::test(browser, timeout_ms = 30_000)]
	async fn recognizes_the_rig_microphone() {
		let mut heard = SpeechRecognizer::new(WebSpeechRecognizer::default())
			.listen(None)
			.unwrap();
		// the sentence plays on a loop, so listening may join it part way:
		// a whole one is among the first few utterances
		let mut finals = Vec::new();
		while finals.len() < 4 {
			if let TranscriptEvent::Final(transcript) =
				heard.next().await.unwrap().unwrap()
			{
				finals.push(transcript.text.to_lowercase());
				if finals.last().unwrap().contains("quick brown fox jumps") {
					return;
				}
			}
		}
		panic!("never heard the whole sentence, only {finals:?}");
	}
}
