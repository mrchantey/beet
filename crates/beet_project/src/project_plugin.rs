//! [`ProjectPlugin`]: the types a project's documents declare.
use crate::prelude::*;

/// Registers what a project's documents declare, an [`Issue`].
#[derive(Debug, Default, Clone, Copy)]
pub struct ProjectPlugin;

impl Plugin for ProjectPlugin {
	fn build(&self, app: &mut App) { app.register_type::<Issue>(); }
}
