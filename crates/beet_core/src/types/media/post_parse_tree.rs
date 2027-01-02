//! [`PostParseTree`], the schedule a parsed tree finishes in.
use crate::prelude::*;
use bevy::ecs::schedule::ScheduleLabel;

/// The schedule run once a document has been parsed into a world (or, with
/// `beet_ui`'s `RealtimeParsePlugin`, after every [`Update`]).
///
/// Hosts style resolution, syntax highlighting, charcell decorations and the
/// layout and paint pipeline, ordered by their system sets.
#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash, Default)]
pub struct PostParseTree;

/// On the root of a tree that is read and never shown, ie a page `beet check`
/// looks for mistakes in: what only draws, ie coloring a code block or laying
/// out a diagram, passes the tree over, still saying what its source gets
/// wrong.
///
/// A request carries one for the page that answers it.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component)]
pub struct Undrawn;
