use crate::prelude::*;
use beet_core::prelude::*;

/// Gives the [`GlobalScope`] its [`RuleSet`], the layer every plugin's rules
/// land in and every tree resolves through.
#[derive(Default)]
pub struct TokenPlugin;

impl Plugin for TokenPlugin {
	fn build(&self, app: &mut App) {
		GlobalScope::get_or_init::<RuleSet>(app.world_mut());
	}
}
