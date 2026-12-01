//! [`SpeechQuery`], the voice and the ears a scene declares above an entity.
use crate::prelude::*;
use beet_core::exports::bevy::ecs::system::SystemParam;

/// Resolves the [`SpeechSynth`] and [`SpeechRecognizer`] declared at or
/// above an entity, the nearest winning, so a scene declares its voice and
/// its ears once above whoever speaks or listens. None declared is refused
/// naming what to declare, never a fallback.
#[derive(SystemParam)]
pub struct SpeechQuery<'w, 's> {
	synths: AncestorQuery<'w, 's, &'static SpeechSynth>,
	recognizers: AncestorQuery<'w, 's, &'static SpeechRecognizer>,
}

impl SpeechQuery<'_, '_> {
	/// The synthesizer declared at or above `entity`.
	///
	/// ## Errors
	///
	/// Errors when none is declared.
	pub fn synth(&self, entity: Entity) -> Result<SpeechSynth> {
		self.synths.get(entity).cloned().map_err(|_| {
			bevyhow!(
				"no speech synthesizer is declared at or above {entity}: \
				 declare one, ie `<MockSpeechSynth/>`"
			)
		})
	}

	/// The recognizer declared at or above `entity`.
	///
	/// ## Errors
	///
	/// Errors when none is declared.
	pub fn recognizer(&self, entity: Entity) -> Result<SpeechRecognizer> {
		self.recognizers.get(entity).cloned().map_err(|_| {
			bevyhow!(
				"no speech recognizer is declared at or above {entity}: \
				 declare one, ie `<MockSpeechRecognizer/>`"
			)
		})
	}
}
