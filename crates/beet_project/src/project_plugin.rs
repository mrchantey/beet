//! [`ProjectPlugin`]: the types a project's documents declare and the spellings
//! its addresses take.
use crate::prelude::*;

/// Registers what a project's documents declare, an [`Issue`], and how an
/// address writes a [`BoardView`].
#[derive(Debug, Default, Clone, Copy)]
pub struct ProjectPlugin;

impl Plugin for ProjectPlugin {
	fn build(&self, app: &mut App) {
		// before anything can read an address
		LiteralParser::register::<IssueState>(IssueState::literal_parser());
		LiteralParser::register::<BoardGroup>(BoardGroup::literal_parser());
		LiteralParser::register::<BoardShow>(BoardShow::literal_parser());
		app.register_type::<Issue>();
	}
}
