//! [`AvPlugin`], registering this crate's declarations and actions.
use crate::prelude::*;

/// Registers this crate's declarations and actions, so a document naming
/// one resolves its tag: the speech providers this build has, ie
/// `<MockSpeechSynth/>`, and `<AudioLoopback{..}/>` where this build has the
/// native pipeline and its actions (`action`).
#[derive(Default)]
pub struct AvPlugin;

impl Plugin for AvPlugin {
	#[allow(unused_variables)]
	fn build(&self, app: &mut App) {
		#[cfg(feature = "std")]
		app.register_type::<MockSpeechSynth>()
			.register_type::<MockSpeechRecognizer>();
		#[cfg(all(feature = "media_devices", target_arch = "wasm32"))]
		app.register_type::<WebSpeechSynth>()
			.register_type::<WebSpeechRecognizer>();
		#[cfg(all(
			feature = "action",
			feature = "resample",
			feature = "echo",
			feature = "opus",
			not(target_arch = "wasm32")
		))]
		app.register_type::<AudioLoopback>();
	}
}
