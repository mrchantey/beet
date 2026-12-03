//! `SpeakText`: the `speak-text` capability, `In = SpeakTextInput`, `Out = ()`, the
//! agent's spoken voice through the `beet_av` synthesizer declared above it, shared
//! by every head.
use super::*;
use beet_av::prelude::*;
use beet_core::prelude::*;

/// Say something out loud, in character. This is your spoken voice, heard by whoever
/// is nearby, distinct from your private train of thought.
///
/// Spoken through the [`SpeechSynth`] declared above the action ([`SpeechQuery`]), ie
/// Kokoro through `OpenAiSpeechSynth` natively or the browser's `WebSpeechSynth`,
/// answering once the line has been heard. It plays on the speaker named by
/// `speaker`, else the synthesizer's own, else the default. Speech is best effort: a
/// missing or failing synthesizer is logged, never failing the loop.
#[action(route = "speak-text")]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn SpeakText(
	/// The speaker's device name, ie a PipeWire node; `None` for the synthesizer's
	/// own speaker, else the default.
	#[field]
	speaker: Option<SmolStr>,
	cx: ActionContext<SpeakTextInput>,
) -> Result<()> {
	let line = cx.input.text;
	info!("speak: \"{line}\"");
	// the synthesizer's futures are local, so they run in a local task
	let spoken =
		cx.caller
			.run_async_local_then(async move |caller: AsyncEntity| {
				caller
					.with_state::<SpeechQuery, _>(|entity, query| {
						query.synth(entity)
					})
					.await??
					.speak_on(line.as_str(), speaker.as_deref())
					.await
			});
	if let Err(err) = spoken.await {
		warn!("could not speak: {err}");
	}
	Ok(())
}


#[cfg(test)]
mod test {
	use super::*;
	use beet_action::prelude::*;
	use beet_av::prelude::AudioSink;
	use core::any::Any;

	/// A backend whose one speaker plays whatever it is given at once, so a line is
	/// heard with no device and no waiting.
	struct InstantBackend;

	struct InstantSpeaker;

	impl AvBackendProvider for InstantBackend {
		fn describe(&self) -> String { "an instant speaker".into() }

		fn devices(
			&self,
			_kind: DeviceKind,
		) -> LocalBoxedFuture<'static, Result<Vec<DeviceInfo>>> {
			Box::pin(async { Ok(Vec::new()) })
		}

		fn open_audio_input(
			&self,
			name: &str,
		) -> LocalBoxedFuture<'static, Result<AudioInput>> {
			let name = name.to_string();
			Box::pin(async move { bevybail!("no microphone `{name}`") })
		}

		fn open_audio_output(
			&self,
			name: &str,
		) -> LocalBoxedFuture<'static, Result<AudioOutput>> {
			let output = AudioOutput::new(name.to_string(), InstantSpeaker);
			Box::pin(async move { output.xok() })
		}
	}

	impl AudioSink for InstantSpeaker {
		fn format(&self) -> AudioFormat { AudioFormat::new(24_000, 1) }
		fn write(&mut self, samples: &[f32]) -> Result<usize> {
			Ok(samples.len())
		}
		fn queued(&self) -> Duration { Duration::ZERO }
		fn played(&self) -> Duration { Duration::ZERO }
		fn clear(&mut self) -> Duration { Duration::ZERO }
		fn take_rendered(&mut self) -> Option<AudioFrame> { None }
		fn take_level(&mut self) -> f32 { 0. }
		fn as_any(&self) -> &dyn Any { self }
	}

	/// A line reaches the synthesizer declared above, and with none declared the
	/// line is skipped, never an error.
	#[beet_core::test]
	async fn speaks_through_the_declared_synth() {
		// the only test in this process opening a device
		AvBackend::install(InstantBackend).unwrap();
		let mut world = AsyncPlugin::world();
		let synth = MockSpeechSynth::default();
		let root = world.spawn(synth.clone()).id();
		let speaker = world
			.spawn((
				SpeakText {
					speaker: Some("instant".into()),
				},
				ChildOf(root),
			))
			.id();
		world.flush();
		world
			.entity_mut(speaker)
			.call::<SpeakTextInput, ()>(SpeakTextInput {
				text: "hello there".into(),
			})
			.await
			.unwrap();
		synth.said().xpect_eq(vec!["hello there".to_string()]);

		world
			.spawn(SpeakText::default())
			.call::<SpeakTextInput, ()>(SpeakTextInput { text: "hi".into() })
			.await
			.unwrap();
	}
}
