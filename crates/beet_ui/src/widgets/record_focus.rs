//! [`RecordFocusPlugin`]: the focus goes to a row its user adds, and back to one
//! they undo removing.
use crate::input::AwaitsRow;
use crate::input::FocusArrival;
use crate::input::FocusPlace;
use crate::input::FocusPlaceQuery;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_scene::prelude::*;

/// Moves the focus to the first field of a row a user adds by a press of their
/// own, as they go there next and hear that it was added by getting there, and
/// back to the control they had of a row whose removal they undo. A row added by
/// a form leaves it there, for the next, and one that somebody else or a script
/// made moves nothing. Turned off by [`FocusMoves`] on the list.
#[derive(Default)]
pub(crate) struct RecordFocusPlugin;

impl Plugin for RecordFocusPlugin {
	fn build(&self, app: &mut App) {
		app.add_observer(await_created)
			.add_observer(RemovedFocus::remember)
			.add_observer(RemovedFocus::await_restored)
			.add_systems(PostParseTree, take_row.before(FocusPlace::follow));
	}
}

/// On a surface, where its focus was in the row last removed from under it.
#[derive(Debug, Clone, Component)]
pub(super) struct RemovedFocus {
	collection: Nsid,
	key: Rkey,
	/// Which control of the row had it.
	control: usize,
}

impl RemovedFocus {
	/// Whether the row was the record `key` of `collection`'s.
	pub(super) fn is_of(&self, collection: &Nsid, key: &Rkey) -> bool {
		self.key == *key && self.collection == *collection
	}

	/// Observer: remember which control of a row removed has the focus, as the
	/// row is there until its list is read again.
	fn remember(
		ev: On<RecordDeleted>,
		rows: AncestorQuery<(Entity, &RecordRow)>,
		query: FocusPlaceQuery,
		mut commands: Commands,
	) {
		let RecordDeleted {
			entity,
			collection,
			key,
			..
		} = ev.event();
		let Some(surface) = query.surface_of(*entity) else {
			return;
		};
		let control = query.focused_on(surface).and_then(|focused| {
			let (row, _) = rows.get(focused).ok().filter(|(_, row)| {
				row.entry == RowEntry::Record(key.clone())
			})?;
			query
				.controls(row)
				.iter()
				.position(|control| *control == focused)
		});
		let mut surface = commands.entity(surface);
		match control {
			Some(control) => surface.try_insert(Self {
				collection: collection.clone(),
				key: key.clone(),
				control,
			}),
			None => surface.try_remove::<Self>(),
		};
	}

	/// Observer: a row put back has the focus again where it had it, unless its
	/// user has gone elsewhere on the page since.
	fn await_restored(
		ev: On<RecordRestored>,
		removed: Query<&Self>,
		query: FocusPlaceQuery,
		mut commands: Commands,
	) {
		let RestoreRecord {
			entity,
			collection,
			key,
			..
		} = &ev.restore;
		let Some(surface) = query.surface_of(*entity) else {
			return;
		};
		let Ok(removed) = removed.get(surface) else {
			return;
		};
		if !removed.is_of(collection, key) {
			return;
		}
		commands.entity(surface).try_remove::<Self>();
		if query.is_unmoved(surface) {
			commands.entity(surface).try_insert(AwaitsRow {
				collection: collection.clone(),
				key: key.clone(),
				control: removed.control.xsome(),
				asked_by: query.focused_on(surface),
				asked: Instant::now(),
			});
		}
	}
}

/// Observer: what a user adds a row to a list by is remembered, and the focus
/// waits for the row where it is on that, ie a button pressed.
fn await_created(
	ev: On<RecordCreated>,
	lists: Query<(Entity, &RecordRows), Without<ContentRows>>,
	query: FocusPlaceQuery,
	mut commands: Commands,
) {
	let RecordCreated {
		entity,
		collection,
		key,
	} = ev.event();
	let Some(surface) = query.surface_of(*entity) else {
		return;
	};
	let Some((list, _)) = lists.iter().find(|(list, rows)| {
		rows.collection.as_ref() == Some(collection)
			&& query.surface_of(*list) == Some(surface)
	}) else {
		return;
	};
	commands.entity(*entity).try_insert(AddsRowsTo(list));
	if query.focused_on(surface) == Some(*entity) {
		commands.entity(surface).try_insert(AwaitsRow {
			collection: collection.clone(),
			key: key.clone(),
			control: None,
			asked_by: Some(*entity),
			asked: Instant::now(),
		});
	}
}

/// System: a row a surface waits for takes its focus as it is listed, unless its
/// user has moved on since.
fn take_row(
	surfaces: Populated<(Entity, &AwaitsRow)>,
	rows: Query<(Entity, &RecordRow, &ChildOf)>,
	lists: Query<&RecordRows, Without<ContentRows>>,
	query: FocusPlaceQuery,
	moves: AncestorQuery<&FocusMoves>,
	mut frames: MessageWriter<RequestFrame>,
	mut commands: Commands,
) {
	for (surface, awaited) in surfaces.iter() {
		let focused = query.focused_on(surface);
		let is_moved_on = focused.is_some() && focused != awaited.asked_by;
		let row = rows
			.iter()
			.filter(|(_, row, list)| {
				row.entry == RowEntry::Record(awaited.key.clone())
					&& lists.get(list.parent()).is_ok_and(|rows| {
						rows.collection.as_ref() == Some(&awaited.collection)
					})
			})
			.filter(|(row, ..)| query.surface_of(*row) == Some(surface))
			.map(|(row, ..)| (row, query.controls(row)))
			.find(|(_, controls)| !controls.is_empty());
		if !is_moved_on
			&& row.is_none()
			&& awaited.asked.elapsed() < AwaitsRow::PATIENCE
		{
			continue;
		}
		commands.entity(surface).try_remove::<AwaitsRow>();
		let Some((row, controls)) = row.filter(|_| !is_moved_on) else {
			continue;
		};
		if awaited.control.is_none()
			&& moves.get(row).is_ok_and(|moves| !moves.created)
		{
			continue;
		}
		let next = match awaited.control {
			Some(control) => controls.get(control),
			None => controls.iter().find(|control| query.is_text(**control)),
		}
		.or(controls.first());
		if let Some(next) = next {
			FocusArrival::send(&mut commands, *next);
			frames.write(RequestFrame);
		}
	}
}
