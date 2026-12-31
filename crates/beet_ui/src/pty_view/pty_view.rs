//! [`PtyView`], and what one view of a session shows that no other does.
use super::pty_terminal::PtyUnseen;
use super::pty_terminal::cell_grid;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::PtySessionState;
use core::ops::Range;

/// A view of a [`PtySession`](beet_net::prelude::PtySession), named by its
/// [`PtySessionKey`](beet_net::prelude::PtySessionKey) through
/// [`View::subject`], see the [module docs](super).
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default, ElementAttributes)]
#[require(View, PtyViewState)]
pub struct PtyView;

impl PtyView {
	/// The state of a view its keys scroll: its program runs and leaves the
	/// history uncovered.
	pub const SCROLLS: ElementState =
		ElementState::Custom(SmolStr::new_static("scrolls"));
	/// The state of a view whose program has ended.
	pub const ENDED: ElementState =
		ElementState::Custom(SmolStr::new_static("ended"));
}

impl ElementAttributes for PtyView {
	const ATTRIBUTES: &'static [&'static str] = View::ATTRIBUTES;
}

/// What a [`PtyView`] shows that is its own: a place in the session's history
/// and a selection.
#[derive(Debug, Default, Clone, PartialEq, Component, Get)]
#[get(copy)]
pub struct PtyViewState {
	/// The number of the first row it shows
	/// ([`TerminalEmulator::kept_rows`]), `None` while it follows the
	/// present.
	pub(super) first_row: Option<u64>,
	/// The first and last cell selected, both included.
	pub(super) selection: Option<(TerminalPlace, TerminalPlace)>,
	/// The first row nobody had seen as it began to show its session, until
	/// it can say whether that is still kept.
	#[get(skip)]
	unseen: Option<u64>,
	/// The rows, and columns, its wheel turned by without yet reaching one.
	#[get(skip)]
	pub(super) turned: Vec2,
	/// What the button held on it is doing.
	#[get(skip)]
	pub(super) press: Option<PtyViewPress>,
	/// The screen its selection was made on, any other having other cells
	/// under the same numbers.
	#[get(skip)]
	selected_on: Option<SelectedScreen>,
}

/// What tells a terminal's screens apart: how wide it is, and whether it is
/// the alternate one.
type SelectedScreen = (u32, bool);

/// What a button held on a [`PtyView`] is doing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum PtyViewPress {
	/// Selecting, from where it went down.
	Selecting(TerminalPlace),
	/// The program was told of it, and is of its release.
	Reported(MouseButton),
}

/// On a [`PtyView`] its session's bounded history left behind: rows it was to
/// show next are no longer kept, either those nobody saw before it was opened
/// or those it was scrolled back to. It then showed the present. The last such
/// rows, until there are more.
#[derive(Debug, Clone, PartialEq, Eq, Component, Get)]
#[component(immutable)]
pub struct PtyRowsGone {
	/// The numbers of the rows, see [`TerminalEmulator::kept_rows`].
	rows: Range<u64>,
}

impl PtyViewState {
	/// Forgets its place and its selection.
	pub(super) fn follow(&mut self) {
		self.first_row = None;
		self.selection = None;
	}

	/// Moves down by `rows`, or up where negative, within what `emulator`
	/// keeps, reaching the present following it.
	pub(super) fn scroll(&mut self, emulator: &TerminalEmulator, rows: i64) {
		let present = emulator.screen_start();
		let oldest = emulator.kept_rows().start;
		let first = self
			.first_row
			.unwrap_or(present)
			.saturating_add_signed(rows)
			.max(oldest);
		self.first_row = (first < present).then_some(first);
	}
}

/// Observer: a place kept by a row's number is found again at another width.
/// A selection is let go of instead, being of cells ([`keep_places`]).
pub(super) fn follow_rewrapped_rows(
	ev: On<TerminalRewrapped>,
	mut views: Query<(&SubjectRef, &mut PtyViewState), With<PtyView>>,
	mut sessions: Query<&mut PtyUnseen>,
) {
	if let Ok(mut unseen) = sessions.get_mut(ev.entity) {
		**unseen = ev.rows.row(**unseen);
	}
	for (_, mut state) in views
		.iter_mut()
		.filter(|(subject, _)| subject.subject() == ev.entity)
	{
		state.first_row = state.first_row.map(|row| ev.rows.row(row));
		state.unseen = state.unseen.map(|row| ev.rows.row(row));
	}
}

/// System: keeps each view on rows its session holds, telling one which are
/// gone, and says how far it may scroll.
pub(super) fn keep_places(
	mut views: Query<
		(
			Entity,
			Ref<SubjectRef>,
			&mut PtyViewState,
			Option<&ViewScrollRoom>,
		),
		With<PtyView>,
	>,
	mut sessions: Query<(&TerminalEmulator, &TerminalScreen, &mut PtyUnseen)>,
	mut commands: Commands,
) {
	for (view, subject, mut state, history) in views.iter_mut() {
		let Ok((emulator, screen, unseen)) = sessions.get(subject.subject())
		else {
			continue;
		};
		if subject.is_added() {
			state.unseen = Some(**unseen);
		}
		let kept = emulator.kept_rows();
		let present = emulator.screen_start();
		let is_alternate =
			screen.modes.contains(TerminalModes::ALTERNATE_SCREEN);
		// a selection is of the cells it was made over
		let selected_on = (emulator.size().x, is_alternate);
		if let Some((first, _)) = state.selection
			&& (first.row < kept.start
				|| state.selected_on.is_some_and(|on| on != selected_on))
		{
			state.selection = None;
		}
		let selected_on = state.selection.map(|_| selected_on);
		if state.selected_on != selected_on {
			state.selected_on = selected_on;
		}

		// the alternate screen covers the history and moves none of it
		let mut room = ViewScrollRoom::default();
		if !is_alternate {
			let next = state.unseen.into_iter().chain(state.first_row).min();
			if state.unseen.is_some() {
				state.unseen = None;
			}
			if let Some(next) = next
				&& next < kept.start
			{
				state.follow();
				commands.entity(view).insert(PtyRowsGone {
					rows: next..kept.start,
				});
			}
			if state.first_row.is_some_and(|first| first >= present) {
				state.first_row = None;
			}
			let first = state.first_row.unwrap_or(present);
			room = ViewScrollRoom {
				above: (first - kept.start) as u32,
				below: (present - first) as u32,
			};
		}
		if history != Some(&room) {
			commands.entity(view).insert(room);
		}
	}

	// what a view following the present shows is seen, up to where the program
	// prints next
	for (_, subject, ..) in views
		.iter()
		.filter(|(_, _, state, _)| state.first_row.is_none())
	{
		if let Ok((emulator, screen, mut unseen)) =
			sessions.get_mut(subject.subject())
			&& !screen.modes.contains(TerminalModes::ALTERNATE_SCREEN)
		{
			**unseen = emulator.cursor_row() + 1;
		}
	}
}

/// System: each view says which keys are its own, [`PtyView::SCROLLS`] and
/// [`PtyView::ENDED`].
pub(super) fn show_states(
	views: Query<
		(Entity, Option<&SubjectRef>, Option<&ElementStateMap>),
		With<PtyView>,
	>,
	sessions: Query<(&PtySessionState, &TerminalScreen)>,
	mut commands: Commands,
) {
	for (view, subject, states) in views.iter() {
		let session =
			subject.and_then(|subject| sessions.get(subject.subject()).ok());
		let is_ended = session
			.is_some_and(|(running, _)| *running != PtySessionState::Running);
		let scrolls = !is_ended
			&& session.is_some_and(|(_, screen)| {
				!screen.modes.contains(TerminalModes::ALTERNATE_SCREEN)
			});
		for (state, carried) in
			[(PtyView::SCROLLS, scrolls), (PtyView::ENDED, is_ended)]
		{
			if states.is_some_and(|states| states.contains(&state)) != carried {
				ElementStateMap::queue_set(
					&mut commands.entity(view),
					state,
					carried,
				);
			}
		}
	}
}

/// System: a view showing anything but its session's present screen paints a
/// grid of its own.
pub(super) fn paint_own_grids(
	views: Query<
		(Entity, &SubjectRef, Ref<PtyViewState>, Has<CellGrid>),
		With<PtyView>,
	>,
	sessions: Query<(&TerminalEmulator, Ref<TerminalScreen>)>,
	mut commands: Commands,
) {
	for (view, subject, state, has_own) in views.iter() {
		let Ok((emulator, screen)) = sessions.get(subject.subject()) else {
			continue;
		};
		// covered by the alternate screen a place waits to be shown again
		let first_row = state.first_row.filter(|_| {
			!screen.modes.contains(TerminalModes::ALTERNATE_SCREEN)
		});
		if first_row.is_none() && state.selection.is_none() {
			if has_own {
				commands.entity(view).remove::<CellGrid>();
			}
			continue;
		}
		if has_own && !state.is_changed() && !screen.is_changed() {
			continue;
		}

		let present = emulator.screen_start();
		let first_row = first_row.unwrap_or(present);
		let size = screen.cells.size();
		let offset = (first_row as i64 - present as i64) as i32;
		let cells =
			emulator.rows(subject.subject(), offset..offset + size.y as i32);
		// where the cursor and the selection are among the rows shown
		let cursor = screen
			.cursor
			.map(|cursor| {
				cursor.position + UVec2::new(0, offset.unsigned_abs())
			})
			.filter(|position| position.y < size.y);
		let selection = state.selection.and_then(|(first, last)| {
			let shown = first_row..first_row + u64::from(size.y);
			(first.row < shown.end && last.row >= shown.start).then(|| {
				let place = |place: TerminalPlace| {
					UVec2::new(place.column, (place.row - shown.start) as u32)
				};
				(
					match first.row < shown.start {
						true => UVec2::ZERO,
						false => place(first),
					},
					match last.row >= shown.end {
						true => size - UVec2::ONE,
						false => place(last),
					},
				)
			})
		});
		commands.entity(view).insert(
			cell_grid(emulator, cells)
				.with_cursor(cursor)
				.with_selection(selection),
		);
	}
}

/// Observer: whoever is at a view's surface is told which rows are gone.
pub(super) fn tell_rows_gone(
	ev: On<Insert<PtyRowsGone>>,
	views: Query<&PtyRowsGone>,
	surfaces: SurfaceQuery,
	mut commands: Commands,
) -> Result {
	let rows = &views.get(ev.entity)?.rows;
	if let Some(surface) = surfaces.surface_of(ev.entity) {
		// numbered from one, as a person counts
		let range = match rows.end - rows.start {
			1 => format!("Row {} is", rows.end),
			_ => format!("Rows {} to {} are", rows.start + 1, rows.end),
		};
		Toast::show(&mut commands, surface, format!("{range} no longer kept"));
	}
	OK
}
