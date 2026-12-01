//! Wires the wasm browser head into the `beet` binary.
use super::*;
use beet_core::prelude::*;

/// Registers the browser head: the `<WebHead>` client-root template, and the ECS ->
/// `<img>` face observer, so a head program `.bsx` the wasm binary runs resolves
/// `<WebHead url="ws://.."/>`. Its capabilities are registered by
/// [`PerceiveActCorePlugin`].
pub struct PerceiveActWebPlugin;

impl Plugin for PerceiveActWebPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<PerceiveActCorePlugin>()
			.install_types::<WebHead>()
			// `ShowImage` is registered by `PerceiveActCorePlugin` (shared with the
			// native mock); this observer renders its recorded url into the `<img>`.
			.add_observer(render_face);
	}
}
