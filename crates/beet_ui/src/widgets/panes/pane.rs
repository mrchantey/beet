//! [`Panes`] and [`Pane`], a box and the children dividing it.
use super::style::*;
use crate::prelude::*;
use beet_core::prelude::*;

/// A box divided between its [`Pane`] children, a row of columns, see the
/// [module docs](super). A child that is no element is stepped through, so a
/// list's rows each hold one. It fills what holds it, which gives it a height.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default, ElementAttributes, NeedsRuntime)]
#[require(
	Element = Element::new("div"),
	Classes = Classes::new([PANES]),
	ContentRows,
	KeepsClaims,
)]
pub struct Panes;

impl ElementAttributes for Panes {
	const ATTRIBUTES: &'static [&'static str] = &["class", "id", "aria-label"];
}

/// A page holding one boots its runtime at once, which arranges it as its user
/// asks.
impl NeedsRuntime for Panes {}

/// One pane of a [`Panes`]: what it is called, what it shows and where it sits.
///
/// Columns and rows are ranks, left to right and top to bottom, so a pane gone
/// leaves no hole. What a column has one of, its width and whether it is tabs,
/// each of its panes says and the first is heard.
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default, ElementAttributes)]
#[require(
	Element = Element::new("section"),
	Classes = Classes::new([PANE]),
	Focusable,
	NoTextEntry,
)]
pub struct Pane {
	/// What one showing the children its document wrote is called. A page it
	/// shows is called by its own entry, see [`Pane::title`].
	#[reflect(default)]
	pub own_title: SmolStr,
	/// The pages it has shown and which it is on, each [`PaneOp::Back`] and
	/// [`PaneOp::Forward`] stepping through them.
	#[reflect(default)]
	pub history: History<PaneEntry>,
	/// The column it is in.
	#[reflect(default)]
	pub column: u32,
	/// Where it is in its column.
	#[reflect(default)]
	pub row: u32,
	/// Its column's share of the width, beside the other columns' shares.
	#[reflect(default = "Pane::share")]
	pub width: f32,
	/// Its share of its column's height, beside the other panes' shares.
	#[reflect(default = "Pane::share")]
	pub height: f32,
	/// Whether its column is tabs rather than a stack.
	#[reflect(default)]
	pub tabbed: bool,
	/// Whether it is the tab its column shows, the first where none is.
	#[reflect(default)]
	pub shown: bool,
	/// Whether it is closed: it sits nowhere and keeps its place.
	#[reflect(default)]
	pub closed: bool,
}

impl ElementAttributes for Pane {
	const ATTRIBUTES: &'static [&'static str] = &["class", "id"];
}

impl Default for Pane {
	fn default() -> Self {
		Self {
			own_title: default(),
			history: default(),
			column: 0,
			row: 0,
			width: Self::share(),
			height: Self::share(),
			tabbed: false,
			shown: false,
			closed: false,
		}
	}
}

impl Pane {
	/// The least of its row or its column a pane is resized to.
	pub const MIN_FRACTION: f32 = 0.1;

	/// What it is called: the page it shows, else its
	/// [`own_title`](Self::own_title).
	pub fn title(&self) -> &SmolStr {
		self.history
			.current()
			.map(|entry| &entry.title)
			.unwrap_or(&self.own_title)
	}

	/// The url of the page it shows, `None` for one showing the children its
	/// document wrote.
	pub fn page(&self) -> Option<&SmolStr> {
		self.history.current().map(|entry| &entry.page)
	}

	/// The route that led to the page it shows, see [`PaneEntry::opener`].
	pub fn opener(&self) -> Option<&SmolStr> {
		self.history.current()?.opener.as_ref()
	}

	/// The share a pane takes until it is resized.
	fn share() -> f32 { 1. }
}

/// What a [`Pane`] holds under its heading, filling the rest of it and scrolling
/// within it. A [`View`] directly in it fills it, so a subject is offered
/// the whole of it.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default, ElementAttributes)]
#[require(
	Element = Element::new("div"),
	Classes = Classes::new([PANE_BODY]),
)]
pub struct PaneBody;

impl ElementAttributes for PaneBody {
	const ATTRIBUTES: &'static [&'static str] = &["class", "id"];
}

/// On the pane of a [`Panes`] its user last focused, the one an operation asked
/// from outside every pane acts on.
#[derive(Debug, Default, Clone, Copy, Component)]
#[component(
	on_insert = Classes::mark(|_: &CurrentPane| [CURRENT_PANE]),
	on_discard = Classes::unmark(|_: &CurrentPane| [CURRENT_PANE]),
)]
pub struct CurrentPane;

/// Focuses the pane it is on once what it shows has arrived, then is gone: a
/// view in it, taking its subject's lease where nobody holds it, else the first
/// line of the page it shows, else the pane.
///
/// Its user may go elsewhere first: of the panes of one [`Panes`] only the last
/// asked for has it, and none once something else of the page is focused.
#[derive(Debug, Default, Clone, Copy, Component)]
#[component(storage = "SparseSet")]
pub struct FocusPane;

/// System: focuses each pane asked to be whose content has arrived.
pub(super) fn focus_panes(
	asked: Populated<Entity, With<FocusPane>>,
	loading: Query<(), With<Loading>>,
	free: Query<
		(),
		(With<Subject>, Without<LeaseHolder>, Without<LeaseElsewhere>),
	>,
	views: Query<Option<&SubjectRef>, With<View>>,
	panes: Query<&Pane>,
	pages: Query<&ShownEntry>,
	tree: RenderTreeQuery,
	mut leases: LeaseQuery,
	mut commands: Commands,
) -> Result {
	for pane in asked.iter() {
		let content = tree.iter_descendants_inclusive(pane).collect::<Vec<_>>();
		let page = content
			.iter()
			.find_map(|entity| Some((*entity, pages.get(*entity).ok()?.0)));
		// it may still show the page its history has left
		let entry =
			panes.get(pane).ok().and_then(|pane| pane.history.current());
		let is_left = match (page, entry) {
			(Some((_, shown)), Some(entry)) => shown != entry.id,
			_ => false,
		};
		if is_left || content.iter().any(|entity| loading.contains(*entity)) {
			continue;
		}
		let page = page.map(|(page, _)| page);
		commands.entity(pane).try_remove::<FocusPane>();
		let view = content.into_iter().find(|entity| views.contains(*entity));
		commands.trigger(RequestFocus {
			entity: view.or(page).unwrap_or(pane),
		});
		let Some(view) = view else {
			continue;
		};
		let is_free = views
			.get(view)?
			.is_some_and(|subject| free.contains(subject.subject()));
		let caller = leases.caller(view);
		if is_free && leases.admits(view, &caller) {
			leases.take(view, &caller)?;
		}
	}
	OK
}

/// Observer: a pane asked to be focused is the only one.
pub(super) fn ask_once(
	ev: On<Insert<FocusPane>>,
	panes: PaneQuery,
	mut commands: Commands,
) {
	for pane in panes.asked_beside(ev.entity) {
		commands.entity(pane).try_remove::<FocusPane>();
	}
}

/// Observer: the pane around what is focused is its [`Panes`]' current one, and
/// one still to be focused is no longer.
pub(super) fn follow_focus(
	ev: On<Insert<Focus>>,
	panes: PaneQuery,
	current: Query<(), With<CurrentPane>>,
	mut commands: Commands,
) {
	for pane in panes.asked_beside(ev.entity) {
		commands.entity(pane).try_remove::<FocusPane>();
	}
	let Some(pane) = panes.pane_of(ev.entity) else {
		return;
	};
	if current.contains(pane) {
		return;
	}
	if let Some(container) = panes.container_of(pane) {
		for (other, _) in panes
			.panes(container)
			.filter(|(other, _)| current.contains(*other))
		{
			commands.entity(other).try_remove::<CurrentPane>();
		}
	}
	commands.entity(pane).try_insert(CurrentPane);
}
