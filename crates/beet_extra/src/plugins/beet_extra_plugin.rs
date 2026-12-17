#[allow(unused_imports)]
use beet_core::prelude::*;

/// The canonical example [`Plugin`], composed alongside [`BeetPlugins`](beet): it
/// adds the example capabilities, each inferred from a feature flag, and leaves the
/// runner and window to `BeetPlugins`. So `(BeetPlugins, BeetExtraPlugin)` is the one
/// combination every example uses, windowed or headless decided by the `winit` flag
/// on `BeetPlugins`, not by a separate example plugin. The facade adds this
/// automatically under its `extra` feature, so a `beet-cli` build only opts into the
/// sub-features.
///
/// A regular `Plugin` (not a `PluginGroup`) so the facade's `BeetPlugins` group can
/// nest it; idempotent inner plugins (`install_types`) keep a double-add safe.
#[derive(Default, Clone)]
pub struct BeetExtraPlugin;

impl Plugin for BeetExtraPlugin {
	#[allow(unused_variables)]
	fn build(&self, app: &mut App) {
		// the headless action examples (`examples/action/*.bsx`): example actions,
		// components and templates. Only beet_action/beet_core, so always added.
		app.add_plugins(crate::prelude::ActionExamplesPlugin);
		// the spatial/steering/animation demo scenes and their 2d/3d systems.
		#[cfg(feature = "bevy_default")]
		app.add_plugins(crate::prelude::beet_extra_bevy_default_plugin);
		// the ml example plugins (bert + frozen-lake), which need the render scenes.
		#[cfg(all(feature = "bevy_default", feature = "ml"))]
		app.add_plugins(crate::prelude::beet_extra_ml_plugin);
		// the agent-thread runtime + chat UI + example tools, so a `<Thread>` `.bsx`
		// runs through the one binary (headless-friendly, no render needed), plus the
		// headless behavior-tree example and the agent calculator toolset.
		#[cfg(feature = "thread")]
		app.add_plugins((
			crate::prelude::ThreadExamplesPlugin,
			crate::prelude::AgentExamplesPlugin,
			crate::prelude::PerceiveActPlugin,
		));
		// the wasm browser head (v3): the `<WebHead>` socket client + its webcam /
		// speech / face handlers, so a head program `.bsx` served to a browser tab
		// resolves. Wasm-only (web_sys), inert when the feature rides a native
		// `--all-features` build.
		#[cfg(all(feature = "perceive_act_web", target_arch = "wasm32"))]
		app.add_plugins(crate::prelude::PerceiveActWebPlugin);
		// the cloudflare/aws deploy example types + templates, so an
		// `examples/infra/*.bsx` deploy entry runs through the one binary
		// (headless).
		#[cfg(all(feature = "infra", not(target_arch = "wasm32")))]
		app.add_plugins(crate::prelude::InfraExamplesPlugin);
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// Every type this crate's plugins register is named by a def id of its
	/// own. The asset plugin is there for the ml plugins' assets, so the
	/// case needs bevy's.
	#[cfg(feature = "bevy_default")]
	#[beet_core::test]
	fn names_every_stored_type_apart() {
		test_ext::def_ids_apart((
			MinimalPlugins,
			bevy::asset::AssetPlugin::default(),
			AsyncPlugin,
			BeetExtraPlugin,
		))
		.unwrap();
	}
}
