//! [`FactoryPlugin`]: the factory's widgets and their rules.
use crate::prelude::*;
use beet_ui::prelude::*;

/// Registers the inbox's widgets, [`OpenReviews`], [`PlanNexts`] and
/// [`Runners`], and the rules laying out what they show.
#[derive(Debug, Default, Clone, Copy)]
pub struct FactoryPlugin;

/// A plan's Next section, its `Key: value` lines kept on lines of their own
/// as written, which markdown would join into one paragraph.
pub const PLAN_NEXT: ClassName = ClassName::new_static("plan-next");

impl Plugin for FactoryPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<(OpenReviews, PlanNexts, Runners)>();
		app.world_mut()
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules([Rule::new()
				.with_selector(Selector::descendant(
					Selector::class(PLAN_NEXT),
					Selector::tag("p"),
				))
				.with_canonical(style::WhiteSpace::PreWrap)]);
	}
}
