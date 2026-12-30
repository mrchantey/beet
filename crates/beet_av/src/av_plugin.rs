//! [`AvPlugin`], registering this crate's declarations and actions.
use crate::prelude::*;

/// Registers this crate's declarations and actions, so a document naming
/// one resolves its tag: the speech providers this build has, ie
/// `<MockSpeechSynth/>`, and the [`SpeechVoice`] each lands, a
/// [`Speaker`] (`std`), and `<AudioLoopback{..}/>` where this build has the
/// native pipeline and its actions (`action`).
#[derive(Default)]
pub struct AvPlugin;

impl Plugin for AvPlugin {
	#[allow(unused_variables)]
	fn build(&self, app: &mut App) {
		app.register_type::<SpeechVoice>();
		#[cfg(feature = "std")]
		app.register_type::<Speaker>()
			.register_type::<MockSpeechSynth>()
			.register_type::<MockSpeechRecognizer>();
		// the browser's speech, natively a declaration alone
		#[cfg(any(
			all(feature = "media_devices", target_arch = "wasm32"),
			all(feature = "std", not(target_arch = "wasm32"))
		))]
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

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// Every type this crate's plugins register is named by a def id of its
	/// own.
	#[beet_core::test]
	fn names_every_stored_type_apart() {
		test_ext::def_ids_apart((MinimalPlugins, AsyncPlugin, AvPlugin))
			.unwrap();
	}
}
