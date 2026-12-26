//! What a pane shows by whether the [`Subject`] it shows is here.
use super::style::*;
use super::*;
use crate::prelude::*;
use beet_core::prelude::*;

/// Shown in a [`Pane`] only while the [`Subject`] the pane shows is here, ie the
/// control ending it.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default, ElementAttributes)]
#[require(
	Element = Element::new("div"),
	Classes = Classes::new([WITH_SUBJECT]),
)]
pub struct WithSubject;

impl ElementAttributes for WithSubject {
	const ATTRIBUTES: &'static [&'static str] = &["class", "id"];
}

/// Shown in a [`Pane`] only while the [`Subject`] the pane shows is not here:
/// what its document says of it, and the controls opening another or closing
/// the pane.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default, ElementAttributes)]
#[require(
	Element = Element::new("div"),
	Classes = Classes::new([WITHOUT_SUBJECT]),
)]
pub struct WithoutSubject;

impl ElementAttributes for WithoutSubject {
	const ATTRIBUTES: &'static [&'static str] = &["class", "id"];
}

/// On each pane holding a [`View`]: whether the subject of any it holds is here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component)]
#[component(
	immutable,
	on_insert = Classes::mark(PaneSubject::classes),
	on_discard = Classes::unmark(PaneSubject::classes),
)]
pub enum PaneSubject {
	/// It is, as its [`WithSubject`] is.
	Here,
	/// It never was, or went, and its [`WithoutSubject`] says so.
	Missing,
}

impl PaneSubject {
	/// The class saying so on the pane.
	fn classes(&self) -> [ClassName; 1] {
		match self {
			Self::Here => [SUBJECT_HERE],
			Self::Missing => [SUBJECT_MISSING],
		}
	}
}

/// System: marks each pane holding a view by whether its subject is here.
pub(super) fn mark_pane_subjects(
	views: Query<(Entity, Has<SubjectRef>), With<View>>,
	marked: Query<(Entity, &PaneSubject)>,
	panes: PaneQuery,
	mut commands: Commands,
) {
	let mut subjects = HashMap::<Entity, PaneSubject>::default();
	for (view, is_here) in views.iter() {
		let Some(pane) = panes.pane_of(view) else {
			continue;
		};
		let subject = subjects.entry(pane).or_insert(PaneSubject::Missing);
		if is_here {
			*subject = PaneSubject::Here;
		}
	}
	for (pane, _) in marked
		.iter()
		.filter(|(pane, _)| !subjects.contains_key(pane))
	{
		commands.entity(pane).try_remove::<PaneSubject>();
	}
	for (pane, subject) in subjects {
		if marked.get(pane).ok().map(|(_, marked)| *marked) != Some(subject) {
			commands.entity(pane).try_insert(subject);
		}
	}
}
