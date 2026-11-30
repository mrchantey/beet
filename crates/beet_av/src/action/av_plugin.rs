//! [`AvPlugin`], registering this crate's actions.
use crate::prelude::*;

/// Registers this crate's actions, so a document declaring one resolves its
/// tag, ie `<AudioLoopback{..}/>` where this build has the native pipeline.
#[derive(Default)]
pub struct AvPlugin;

impl Plugin for AvPlugin {
	#[allow(unused_variables)]
	fn build(&self, app: &mut App) {
		#[cfg(all(
			feature = "resample",
			feature = "echo",
			feature = "opus",
			not(target_arch = "wasm32")
		))]
		app.register_type::<AudioLoopback>();
	}
}
