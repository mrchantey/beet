//! The audio examples (`examples/av/*.bsx`): a microphone played back on a
//! speaker through the whole voice pipeline.
use crate::beet::prelude::*;
use beet_av::prelude::*;
use beet_core::prelude::*;

/// Plays the microphone `input` on the speaker `output` through everything
/// voice goes through but a network ([`Loopback`]): resampled, processed,
/// Opus encoded, reordered, decoded and played. Both devices are named, so
/// nothing opens a microphone by default. Logs each second's peak levels
/// and passes after `seconds`.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component, Default)]
pub async fn AudioLoopback(
	/// The microphone, by device name.
	#[field(required)]
	input: String,
	/// The speaker, by device name.
	#[field(required)]
	output: String,
	/// How long to run, in seconds.
	#[field(default = 5.0_f32)]
	seconds: f32,
	/// Run noise suppression and gain control beside echo cancellation.
	#[field(default = true)]
	process: bool,
	cx: ActionContext,
) -> Result<Outcome> {
	let _ = cx;
	let input = AudioInput::open(&input).await?;
	let output = AudioOutput::open(&output).await?;
	info!(
		"looping {} ({:?}) back to {} ({:?})",
		input.name(),
		input.format(),
		output.name(),
		output.format()
	);
	let config = if process {
		EchoConfig::default()
	} else {
		EchoConfig::ECHO_ONLY
	};
	let mut loopback = Loopback::new(input, output, config)?;
	let end = Instant::now() + Duration::from_secs_f32(seconds.max(0.));
	while Instant::now() < end {
		let second = end
			.saturating_duration_since(Instant::now())
			.min(Duration::from_secs(1));
		loopback.run(second).await?;
		let (microphone, speaker) = loopback.levels();
		info!("peak microphone {microphone:.3} speaker {speaker:.3}");
	}
	Outcome::PASS.xok()
}

/// Registers the audio examples, so a `main.bsx` declaring
/// `<AudioLoopback{..}/>` resolves.
pub struct AvExamplesPlugin;

impl Plugin for AvExamplesPlugin {
	fn build(&self, app: &mut App) { app.register_type::<AudioLoopback>(); }
}
