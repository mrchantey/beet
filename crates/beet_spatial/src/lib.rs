#![cfg_attr(not(feature = "std"), no_std)]
#![deny(missing_docs)]
#![doc = include_str!("../README.md")]

extern crate alloc;

beet_core::test_main!();

#[cfg(feature = "bevy_default")]
pub mod animation;
pub mod inverse_kinematics;
pub mod movement;
#[cfg(feature = "robotics")]
pub mod robotics;
#[cfg(feature = "bevy_default")]
pub mod scene;
pub mod steer;
pub mod steer_actions;

/// Re-exports of the most commonly used types and functions in `beet_spatial`.
pub mod prelude {
	pub use super::BeetSpatialPlugins;
	pub use super::PostTickSet;
	pub use super::PreTickSet;
	pub use super::TickSet;
	#[cfg(feature = "bevy_default")]
	pub use crate::animation::*;
	pub use crate::inverse_kinematics::*;
	pub use crate::movement::*;
	#[cfg(feature = "robotics")]
	pub use crate::robotics::*;
	#[cfg(feature = "bevy_default")]
	pub use crate::scene::*;
	pub use crate::steer::*;
	pub use crate::steer_actions::*;
}
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::app::PluginGroupBuilder;

/// Runs before [`TickSet`], for systems that prepare state for the tick
/// (ie spawning or repositioning what steers).
#[derive(Debug, Clone, PartialEq, Eq, Hash, SystemSet)]
pub struct PreTickSet;

/// Per-frame steering and movement behavior systems run in this set,
/// applying [`Impulse`] and [`Force`] contributions before integration.
#[derive(Debug, Clone, PartialEq, Eq, Hash, SystemSet)]
pub struct TickSet;

/// Force integration runs in this set, after all [`TickSet`]
/// contributions have been applied.
#[derive(Debug, Clone, PartialEq, Eq, Hash, SystemSet)]
pub struct PostTickSet;

/// The spatial action plugins, added by a runtime that moves things.
#[derive(Default, Clone)]
pub struct BeetSpatialPlugins;

impl PluginGroup for BeetSpatialPlugins {
	fn build(self) -> PluginGroupBuilder {
		#[allow(unused_mut)]
		let mut builder = PluginGroupBuilder::start::<Self>()
			.add(spatial_set_plugin)
			.add(movement_plugin)
			.add(steer_plugin)
			.add(ik_plugin)
		/*-*/;

		#[cfg(feature = "bevy_default")]
		(builder = builder
			.add(crate::prelude::AnimationFlowPlugin)
			.add(crate::scene::scene_plugin));
		builder
	}
}

/// Orders [`PreTickSet`] → [`TickSet`] → [`PostTickSet`] in [`Update`], and
/// installs [`CorePlugin`], whose global entity every
/// [`ActionOfQuery`](beet_action::prelude::ActionOfQuery) walks.
fn spatial_set_plugin(app: &mut App) {
	app.install_types::<CorePlugin>()
		.configure_sets(Update, TickSet.after(PreTickSet))
		.configure_sets(Update, PostTickSet.after(TickSet));
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_action::prelude::*;
	use beet_core::prelude::*;

	/// Every type this crate's plugins register is named by a def id of its
	/// own.
	#[beet_core::test]
	fn names_every_stored_type_apart() {
		test_ext::def_ids_apart((
			MinimalPlugins,
			AsyncPlugin,
			ActionPlugin,
			BeetSpatialPlugins,
		))
		.unwrap();
	}
}
