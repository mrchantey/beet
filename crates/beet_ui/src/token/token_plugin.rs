use crate::prelude::*;
use beet_core::prelude::*;

/// Gives the global entity ([`World::global`]) its [`RuleSet`], the layer every plugin's rules
/// land in and every tree resolves through.
#[derive(Default)]
pub struct TokenPlugin;

impl Plugin for TokenPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<CorePlugin>()
			.world_mut()
			.global_mut()
			.get_or_init::<RuleSet>();
	}
}
