//! [`PatchPlugin`], installing a patch's reader and view.
use crate::prelude::*;
use crate::style::DrawSet;
use beet_core::prelude::*;

/// Reads a patch document and draws the view of it, styled beside every other
/// rule.
#[derive(Default)]
pub struct PatchPlugin;

impl Plugin for PatchPlugin {
	fn build(&self, app: &mut App) {
		app.install(PatchParser)
			.register_type::<Patch>()
			.add_systems(PostParseTree, draw_patches.in_set(DrawSet));
		app.world_mut()
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules(patch_rules());
	}
}
