//! [`MockSpeechSynth`] and [`MockSpeechRecognizer`], scripted speech for a
//! test, per instance and never a process global, so tests run in parallel.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::exports::futures_lite::stream;
use std::sync::Mutex;

/// A synthesizer answering a tone clip per line and recording each line,
/// declared on any entity above whoever speaks:
///
/// ```bsx
/// <MockSpeechSynth/>
/// ```
///
/// Each clip is a 440 Hz tone at 24 kHz mono, a tenth of a second a word,
/// so a test can hear that a line was spoken and how long it was. It
/// synthesizes clips and speaks them through a given output, having no
/// speaker of its own. Clones share their record ([`Self::said`]).
#[derive(Debug, Clone, Default, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_insert = SpeechSynth::on_insert::<Self>)]
pub struct MockSpeechSynth {
	/// Every line asked for, in order.
	#[reflect(ignore)]
	said: Arc<Mutex<Vec<String>>>,
}

/// A recognizer answering scripted transcripts and recording each clip it
/// heard, declared on any entity above whoever listens:
///
/// ```bsx
/// <MockSpeechRecognizer script={["hello", "goodbye"]}/>
/// ```
///
/// Each transcription answers the next line of its script, and listening
/// hears an input to its end as one utterance answered the same way, a
/// delta then its transcript. A spent script is an error. Clones share
/// their record and their place in the script ([`Self::heard`]).
#[derive(Debug, Clone, Default, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_insert = SpeechRecognizer::on_insert::<Self>)]
pub struct MockSpeechRecognizer {
	/// The transcripts answered, in order.
	pub script: Vec<String>,
	#[reflect(ignore)]
	state: Arc<Mutex<MockHearing>>,
}

#[derive(Debug, Default)]
struct MockHearing {
	next: usize,
	heard: Vec<AudioClip>,
}

impl MockSpeechSynth {
	/// The rate of every clip.
	pub const RATE: u32 = 24_000;
	/// The pitch of every clip.
	pub const FREQUENCY: f32 = 440.;

	/// Every line asked for, in order.
	pub fn said(&self) -> Vec<String> { self.said.lock().unwrap().clone() }

	/// The clip answered for `text`.
	pub fn clip_of(text: &str) -> AudioClip {
		let words = text.split_whitespace().count().max(1) as u64;
		AudioClip::Pcm(AudioFrame::new(
			AudioFormat::new(Self::RATE, 1),
			signal_ext::tone(
				Self::FREQUENCY,
				Self::RATE,
				Duration::from_millis(100 * words),
			),
			Instant::now(),
		))
	}
}

impl SpeechSynthProvider for MockSpeechSynth {
	fn box_clone(&self) -> Box<dyn SpeechSynthProvider> {
		Box::new(self.clone())
	}

	fn id(&self) -> &'static str { "mock" }

	fn describe(&self) -> String { "a mock synthesizer".into() }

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
		let clip = Self::clip_of(&text);
		self.said.lock().unwrap().push(text);
		Box::pin(async move { clip.xok() })
	}
}

impl MockSpeechRecognizer {
	/// A recognizer answering `script` in order.
	pub fn new(script: impl IntoIterator<Item = impl Into<String>>) -> Self {
		Self {
			script: script.into_iter().map(Into::into).collect(),
			..default()
		}
	}

	/// Every clip heard, in order, an utterance listened to as one PCM clip.
	pub fn heard(&self) -> Vec<AudioClip> {
		self.state.lock().unwrap().heard.clone()
	}

	/// Record `clip` and answer the next line of the script.
	fn hear(&self, clip: AudioClip) -> Result<Transcript> {
		let mut state = self.state.lock().unwrap();
		state.heard.push(clip);
		let line = self.script.get(state.next).cloned().ok_or_else(|| {
			bevyhow!(
				"the mock recognizer's script of {} is spent",
				self.script.len()
			)
		})?;
		state.next += 1;
		Transcript::new(line).xok()
	}
}

impl SpeechRecognizerProvider for MockSpeechRecognizer {
	fn box_clone(&self) -> Box<dyn SpeechRecognizerProvider> {
		Box::new(self.clone())
	}

	fn id(&self) -> &'static str { "mock" }

	fn describe(&self) -> String { "a mock recognizer".into() }

	fn supports(&self, capability: SpeechCapability) -> bool {
		matches!(
			capability,
			SpeechCapability::Transcribe | SpeechCapability::ListenTo
		)
	}

	fn transcribe(
		&self,
		clip: AudioClip,
	) -> LocalBoxedFuture<'static, Result<Transcript>> {
		let transcript = self.hear(clip);
		Box::pin(async move { transcript })
	}

	fn listen(&self, input: Option<AudioInput>) -> Result<TranscriptStream> {
		let Some(mut input) = input else {
			return Err(SpeechCapability::ListenOwn.refusal(&self.describe()));
		};
		let this = self.clone();
		let utterance = async move {
			// the whole input, to its end, is one utterance
			let format = input.format();
			let mut samples = Vec::new();
			while let Some(frame) = input.next().await {
				samples.extend(frame?.samples);
			}
			let clip = AudioClip::Pcm(AudioFrame::new(
				format,
				samples,
				Instant::now(),
			));
			let transcript = this.hear(clip)?;
			vec![
				Ok(TranscriptEvent::Delta(transcript.text.clone())),
				Ok(TranscriptEvent::Final(transcript)),
			]
			.xok()
		};
		let events = stream::once_future(utterance).flat_map(
			|events: Result<Vec<Result<TranscriptEvent>>>| {
				stream::iter(match events {
					Ok(events) => events,
					Err(err) => vec![Err(err)],
				})
			},
		);
		let events: TranscriptStream = Box::pin(events);
		events.xok()
	}
}


#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::exports::futures_lite::future;

	#[beet_core::test]
	async fn a_mock_synth_answers_a_tone_a_word() {
		let mock = MockSpeechSynth::default();
		let synth = SpeechSynth::new(mock.clone());
		let clip = synth.synthesize("hello there").await.unwrap();
		clip.duration()
			.unwrap()
			.xpect_eq(Duration::from_millis(200));
		let samples = clip.into_pcm().unwrap().samples;
		signal_ext::frequency(&samples, MockSpeechSynth::RATE)
			.xpect_close_within(440., 2.);
		mock.said().xpect_eq(vec!["hello there".to_string()]);
		// it has no speaker of its own
		synth
			.speak("hi", None)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("a mock synthesizer cannot speak on a speaker");
	}

	#[cfg(feature = "ring")]
	#[beet_core::test]
	async fn a_mock_synth_speaks_through_an_output() {
		let mock = MockSpeechSynth::default();
		let synth = SpeechSynth::new(mock.clone());
		// stereo, so the clip is spread to the device's channels
		let (mut output, mut speaker) =
			AudioOutput::scripted(AudioFormat::new(MockSpeechSynth::RATE, 2));
		// a tenth of a second, both channels
		let (spoken, _) = future::zip(
			synth.speak("one", Some(&mut output)),
			speaker.render_until_heard(4800),
		)
		.await;
		spoken.unwrap();
		let left = speaker.heard()[..4800]
			.iter()
			.step_by(2)
			.copied()
			.collect::<Vec<_>>();
		signal_ext::frequency(&left, MockSpeechSynth::RATE)
			.xpect_close_within(440., 4.);
		mock.said().xpect_eq(vec!["one".to_string()]);
	}

	#[cfg(feature = "ring")]
	#[beet_core::test]
	async fn a_mock_recognizer_answers_its_script() {
		let mock = MockSpeechRecognizer::new(["hello", "goodbye"]);
		let recognizer = SpeechRecognizer::new(mock.clone());
		recognizer
			.transcribe(MockSpeechSynth::clip_of("hi"))
			.await
			.unwrap()
			.text
			.xpect_eq("hello");

		let (input, mut microphone) = AudioInput::scripted(AudioFormat::VOICE);
		microphone.push(&[0.5; 480]).push(&[0.25; 480]);
		drop(microphone);
		let events = recognizer
			.listen(Some(input))
			.unwrap()
			.collect::<Vec<_>>()
			.await
			.into_iter()
			.collect::<Result<Vec<_>>>()
			.unwrap();
		events.xpect_eq(vec![
			TranscriptEvent::Delta("goodbye".into()),
			TranscriptEvent::Final(Transcript::new("goodbye")),
		]);
		let heard = mock.heard();
		heard.len().xpect_eq(2);
		heard[1]
			.clone()
			.into_pcm()
			.unwrap()
			.samples
			.len()
			.xpect_eq(960);
		// spent, and it has no microphone of its own
		recognizer
			.transcribe(MockSpeechSynth::clip_of("more"))
			.await
			.xpect_err();
		recognizer.listen(None).is_err().xpect_true();
	}

	#[beet_core::test]
	fn a_scene_declares_its_voice_and_ears() {
		let mut world = CorePlugin::world();
		let root = world
			.spawn((
				MockSpeechSynth::default(),
				MockSpeechRecognizer::default(),
			))
			.id();
		let speaker = world.spawn(ChildOf(root)).id();
		let orphan = world.spawn_empty().id();
		world.flush();
		world
			.run_system_once(move |query: SpeechQuery| {
				query.synth(speaker).unwrap().id().xpect_eq("mock");
				query.recognizer(speaker).unwrap().id().xpect_eq("mock");
				query
					.synth(orphan)
					.unwrap_err()
					.to_string()
					.xpect_contains("no speech synthesizer is declared");
			})
			.unwrap();
	}
}
