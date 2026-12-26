//! [`PaneGone`], what a pane shows once its subject is gone.
use super::style::*;
use super::*;
use crate::prelude::*;
use beet_core::prelude::*;

/// Shown in a [`Pane`] only while the [`Subject`] the pane shows is gone: what
/// its document says of it, and the controls opening another or closing the
/// pane.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default, ElementAttributes)]
#[require(
	Element = Element::new("div"),
	Classes = Classes::new([PANE_GONE]),
)]
pub struct PaneGone;

impl ElementAttributes for PaneGone {
	const ATTRIBUTES: &'static [&'static str] = &["class", "id"];
}

/// On each pane holding a [`View`] whose subject is gone, and no other view.
#[derive(Debug, Default, Clone, Copy, Component)]
#[component(
	on_insert = Classes::mark(|_: &GonePane| [GONE_PANE]),
	on_discard = Classes::unmark(|_: &GonePane| [GONE_PANE]),
)]
pub struct GonePane;

/// System: marks each pane whose subject went, and unmarks it once it shows one
/// again.
pub(super) fn mark_gone_panes(
	views: Query<(Entity, Has<SubjectRef>), With<View>>,
	marked: Query<Entity, With<GonePane>>,
	panes: PaneQuery,
	mut commands: Commands,
) {
	let mut shows = HashMap::<Entity, bool>::default();
	for (view, is_here) in views.iter() {
		if let Some(pane) = panes.pane_of(view) {
			*shows.entry(pane).or_default() |= is_here;
		}
	}
	for pane in marked
		.iter()
		.filter(|pane| shows.get(pane) != Some(&false))
	{
		commands.entity(pane).try_remove::<GonePane>();
	}
	for (pane, _) in shows
		.into_iter()
		.filter(|(pane, is_here)| !is_here && !marked.contains(*pane))
	{
		commands.entity(pane).try_insert(GonePane);
	}
}
