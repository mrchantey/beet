//! [`PaneEntry`], a page a pane has shown, and what is shown while there is one
//! to go back or forward to.
use super::style::*;
use super::*;
use crate::prelude::*;
use beet_core::prelude::*;

/// A page a [`Pane`] has shown, one of its [`Pane::history`].
#[derive(Debug, Default, Clone, PartialEq, Eq, Reflect)]
#[reflect(Default)]
pub struct PaneEntry {
	/// The url of the page, a route of the runtime with what the page itself
	/// keeps there.
	#[reflect(default)]
	pub page: SmolStr,
	/// What the page is called, which its pane is while it shows it.
	#[reflect(default)]
	pub title: SmolStr,
	/// The route that led to the page, which opens another of what it shows
	/// once that is gone, `None` for a page asked for itself.
	#[reflect(default)]
	pub opener: Option<SmolStr>,
}

impl PaneEntry {
	/// The url of its page, from the router's root.
	pub fn url(&self) -> Url { Url::coerce(&self.page).with_rooted(true) }

	/// Whether its page shows the [`Subject`] named `key`, which the page of one
	/// says in its path.
	pub fn shows(&self, key: &Rkey) -> bool {
		self.url()
			.path()
			.iter()
			.any(|segment| segment.as_str() == key.as_str())
	}
}

/// Shown in a [`Pane`] only while its [`Pane::history`] has a page behind the
/// one it shows, ie the control going [`PaneOp::Back`].
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default, ElementAttributes)]
#[require(
	Element = Element::new("div"),
	Classes = Classes::new([WITH_BACK]),
)]
pub struct WithBack;

impl ElementAttributes for WithBack {
	const ATTRIBUTES: &'static [&'static str] = &["class", "id"];
}

/// Shown in a [`Pane`] only while its [`Pane::history`] has a page ahead of the
/// one it shows, ie the control going [`PaneOp::Forward`].
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default, ElementAttributes)]
#[require(
	Element = Element::new("div"),
	Classes = Classes::new([WITH_FORWARD]),
)]
pub struct WithForward;

impl ElementAttributes for WithForward {
	const ATTRIBUTES: &'static [&'static str] = &["class", "id"];
}

/// On each [`Pane`]: which ways its history goes from the page it shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component)]
#[component(
	immutable,
	on_insert = Classes::mark(PaneSteps::classes),
	on_discard = Classes::unmark(PaneSteps::classes),
)]
pub(super) struct PaneSteps {
	back: bool,
	forward: bool,
}

impl PaneSteps {
	/// The classes saying so on the pane.
	fn classes(&self) -> impl Iterator<Item = ClassName> + use<> {
		[
			self.back.then_some(CAN_GO_BACK),
			self.forward.then_some(CAN_GO_FORWARD),
		]
		.into_iter()
		.flatten()
	}
}

/// System: marks each pane by the ways its history goes.
pub(super) fn mark_pane_steps(
	panes: Populated<(Entity, &Pane, Option<&PaneSteps>), Changed<Pane>>,
	mut commands: Commands,
) {
	for (entity, pane, marked) in panes.iter() {
		let steps = PaneSteps {
			back: pane.history.can_go_back(),
			forward: pane.history.can_go_forward(),
		};
		if marked != Some(&steps) {
			commands.entity(entity).try_insert(steps);
		}
	}
}
