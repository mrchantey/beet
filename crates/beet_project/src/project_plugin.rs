//! [`ProjectPlugin`]: the types a project's documents declare and the spellings
//! its addresses take.
use crate::prelude::*;
use beet_ui::prelude::*;

/// Registers what a project's documents declare, an [`Issue`], how an address
/// writes a [`BoardView`], and how a card looks and is pressed
/// ([`IssueCards`]).
#[derive(Debug, Default, Clone, Copy)]
pub struct ProjectPlugin;

impl Plugin for ProjectPlugin {
	fn build(&self, app: &mut App) {
		// before anything can read an address
		LiteralParser::register::<IssueState>(IssueState::literal_parser());
		LiteralParser::register::<BoardGroup>(BoardGroup::literal_parser());
		LiteralParser::register::<BoardShow>(BoardShow::literal_parser());
		app.install_types::<CorePlugin>()
			.register_type::<Issue>()
			.register_type::<IssueCard>()
			.register_type::<IssueCardLink>()
			.add_observer(IssueCard::open_on_press);
		app.world_mut()
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules(IssueCards::rules());
	}
}
