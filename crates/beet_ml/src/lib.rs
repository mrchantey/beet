#![doc = include_str!("../README.md")]
// proving the shared wgpu setup `Send` walks deeper than the default 128
#![recursion_limit = "256"]

beet_core::test_main!();

#[cfg(feature = "bevy_default")]
pub mod frozen_lake;
pub mod language;
pub mod plugins;
#[cfg(feature = "bevy_default")]
pub mod rl;
#[cfg(feature = "bevy_default")]
pub mod rl_realtime;
mod store_asset;
#[cfg(test)]
pub mod test_utils;

/// Re-exports of the most commonly used types and functions in `beet_ml`.
/// Its systems run in `beet_spatial`'s tick sets.
pub mod prelude {
	pub use super::BeetMlPlugins;
	#[cfg(feature = "bevy_default")]
	pub use crate::frozen_lake::*;
	pub use crate::language::*;
	pub use crate::plugins::*;
	#[cfg(feature = "bevy_default")]
	pub use crate::rl::*;
	#[cfg(feature = "bevy_default")]
	pub use crate::rl_realtime::*;
	pub use crate::store_asset::*;
	#[cfg(test)]
	pub use crate::test_utils::*;
}

use beet_core::prelude::*;
use bevy::app::PluginGroupBuilder;

/// The ml action plugins, added by a runtime that embeds or learns.
#[derive(Default, Clone)]
pub struct BeetMlPlugins;

impl PluginGroup for BeetMlPlugins {
	fn build(self) -> PluginGroupBuilder {
		#[allow(unused_mut)]
		let mut builder = PluginGroupBuilder::start::<Self>()
			.add(ml_set_plugin)
			// shares Bevy's WGPU device with Burn when both render (`bevy_default`)
			// and the wgpu backend (`wgpu`) are present; a no-op otherwise, so it is
			// always safe to add. Must follow Bevy's render plugins in the final `App`
			// so its `finish` sees the RenderApp.
			.add(crate::prelude::SharedBurnWgpuPlugin);

		#[cfg(feature = "bevy_default")]
		(builder = builder
			.add(crate::prelude::language_plugin)
			.add(crate::prelude::RlPlugin));
		builder
	}
}

/// Orders `beet_spatial`'s tick sets in [`Update`], as `BeetSpatialPlugins`
/// does, so the ml systems run in order without it.
fn ml_set_plugin(app: &mut App) {
	use beet_spatial::prelude::*;
	app.configure_sets(Update, TickSet.after(PreTickSet))
		.configure_sets(Update, PostTickSet.after(TickSet));
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_action::prelude::*;
	use beet_core::prelude::*;

	/// Every type this crate's plugins register is named by a def id of its
	/// own. The asset plugin is there for the language models' assets.
	#[beet_core::test]
	fn names_every_stored_type_apart() {
		test_ext::def_ids_apart((
			MinimalPlugins,
			bevy::asset::AssetPlugin::default(),
			AsyncPlugin,
			ActionPlugin,
			BeetMlPlugins,
		))
		.unwrap();
	}
}
