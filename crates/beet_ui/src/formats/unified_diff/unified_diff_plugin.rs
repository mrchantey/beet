//! [`UnifiedDiffPlugin`], installing a patch's reader and view.
use crate::prelude::*;
use crate::style::DrawSet;
use beet_core::prelude::*;

/// Reads a patch document and draws the view of it, styled beside every other
/// rule.
#[derive(Default)]
pub struct UnifiedDiffPlugin;

impl Plugin for UnifiedDiffPlugin {
	fn build(&self, app: &mut App) {
		app.install(UnifiedDiffParser)
			.register_type::<UnifiedDiff>()
			.add_systems(PostParseTree, draw_unified_diffs.in_set(DrawSet));
		app.world_mut()
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules(unified_diff_rules());
	}
}
