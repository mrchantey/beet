//! [`PaneTabs`], what a pane is headed by.
use super::style::*;
use super::*;
use crate::prelude::*;
use beet_core::prelude::*;

/// The heading of the [`Pane`] it is in: its title, or where its column is tabs
/// one for each pane of the column, in order. Pressing one shows its pane.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(
	Element = Element::new("div"),
	Classes = Classes::new([PANE_TABS]),
	DrawnTabs,
)]
pub struct PaneTabs;

/// What a user opens panes from, its controls the document's own. `Alt+O`
/// focuses the first ([`PaneOp::Menu`]).
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default, ElementAttributes)]
#[require(
	Element = Element::new("nav"),
	Classes = Classes::new([PANE_MENU]),
)]
pub struct PaneMenu;

impl ElementAttributes for PaneMenu {
	const ATTRIBUTES: &'static [&'static str] = &["class", "id", "aria-label"];
}

/// The closed panes of its page's [`Panes`], a control showing each again, and
/// nothing while there are none.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default, ElementAttributes)]
#[require(
	Element = Element::new("nav"),
	Classes = Classes::new([PANE_MENU]),
	DrawnTabs,
)]
pub struct ClosedPanes;

impl ElementAttributes for ClosedPanes {
	const ATTRIBUTES: &'static [&'static str] = &["class", "id", "aria-label"];
}

/// The control showing the pane it names, one of a [`PaneTabs`] or of a
/// [`ClosedPanes`].
#[derive(Debug, Clone, PartialEq, Eq, Component)]
#[require(
	Element = Element::new("button"),
	Classes = Classes::new([PANE_TAB]),
	PaneOp = PaneOp::Show,
)]
pub struct PaneTab(pub Entity);

/// The tabs a heading last drew: each pane, what it is called and whether
/// it is the one shown.
#[derive(Debug, Default, Clone, PartialEq, Component)]
pub(super) struct DrawnTabs(Vec<(Entity, SmolStr, bool)>);

/// System: draws the tabs of each [`PaneTabs`] whose column moved.
pub(super) fn draw_pane_tabs(
	mut headings: Query<(Entity, &mut DrawnTabs), With<PaneTabs>>,
	panes: PaneQuery,
	mut commands: Commands,
) {
	for (heading, drawn) in headings.iter_mut() {
		let Some(pane) = panes.pane_of(heading) else {
			continue;
		};
		let columns = panes
			.container_of(pane)
			.map(|container| panes.columns(container))
			.unwrap_or_default();
		let tabs = columns
			.into_iter()
			.find(|column| column.panes.iter().any(|(held, _)| *held == pane))
			.filter(|column| column.tabbed)
			.map(|column| {
				column
					.panes
					.iter()
					.enumerate()
					.map(|(row, (tab, _))| (*tab, row == column.shown))
					.collect::<Vec<_>>()
			})
			.unwrap_or_else(|| vec![(pane, true)])
			.into_iter()
			.filter_map(|(tab, is_shown)| {
				Some((tab, panes.place(tab)?.title.clone(), is_shown))
			})
			.collect::<Vec<_>>();
		DrawnTabs::draw(drawn, heading, tabs, &mut commands);
	}
}

/// System: draws a tab for each closed pane of a [`ClosedPanes`]' page.
pub(super) fn draw_closed_panes(
	mut lists: Query<(Entity, &mut DrawnTabs), With<ClosedPanes>>,
	panes: PaneQuery,
	mut commands: Commands,
) {
	for (list, drawn) in lists.iter_mut() {
		let tabs = panes
			.container_of(list)
			.map(|container| panes.closed(container))
			.unwrap_or_default()
			.into_iter()
			.filter_map(|tab| {
				Some((tab, panes.place(tab)?.title.clone(), false))
			})
			.collect();
		DrawnTabs::draw(drawn, list, tabs, &mut commands);
	}
}

impl DrawnTabs {
	/// Draws `tabs` in `heading` where they are not those it last drew.
	fn draw(
		mut drawn: Mut<Self>,
		heading: Entity,
		tabs: Vec<(Entity, SmolStr, bool)>,
		commands: &mut Commands,
	) {
		if !drawn.set_if_neq(DrawnTabs(tabs)) {
			return;
		}
		commands.entity(heading).despawn_children();
		for (tab, title, is_shown) in drawn.0.iter().cloned() {
			let mut classes = Classes::new([PANE_TAB]);
			if is_shown {
				classes.insert_class(SHOWN_PANE_TAB);
			}
			commands.spawn((
				PaneTab(tab),
				classes,
				ChildOf(heading),
				children![Value::Str(title)],
			));
		}
	}
}
