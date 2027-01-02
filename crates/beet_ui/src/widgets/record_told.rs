//! [`RecordToldPlugin`]: a page says what somebody else did to the row its user
//! is in.
use super::record_focus::RemovedFocus;
use crate::input::FocusPlaceQuery;
use crate::prelude::*;
use beet_core::prelude::*;

/// Says what somebody else did to the row the focus is in, as it is changed or
/// removed under its user's hands: `Somebody changed this to Book a room`. Any
/// other row is found by reading, as somebody looking elsewhere on the page
/// finds it, a part that should say more being an author's own `aria-live`.
/// A record does not say who last changed it, so they are somebody.
#[derive(Default)]
pub(crate) struct RecordToldPlugin;

impl Plugin for RecordToldPlugin {
	fn build(&self, app: &mut App) {
		app.add_observer(FollowedRow::remember)
			.add_observer(RenamedRow::remember)
			.add_observer(tell_removed)
			.add_systems(PostParseTree, FollowedRow::tell);
	}
}

/// On a surface, the row its focus is in as it was read before somebody else's
/// change to it is shown.
#[derive(Debug, Clone, Component)]
struct FollowedRow {
	row: Entity,
	/// What it is called.
	name: Option<String>,
	/// Each thing of the record it shows.
	shown: Vec<Value>,
	/// How many more times to look for the change, one that shows nothing
	/// being nothing to say.
	looks: u8,
}

impl FollowedRow {
	/// How often a page is drawn before a change it shows is shown.
	const LOOKS: u8 = 4;

	/// Observer: remember how the row the focus is in reads, as its bindings
	/// show the change only once they sync.
	fn remember(
		ev: On<RecordFollowed>,
		query: FocusPlaceQuery,
		names: RowName,
		mut commands: Commands,
	) {
		let Some((surface, row)) = held_row(ev.entity, &query, &names) else {
			return;
		};
		commands.entity(surface).try_insert_if_new(Self {
			row,
			name: names.of(row),
			shown: names.shown(row),
			looks: Self::LOOKS,
		});
	}

	/// System: say how a row changed once it reads otherwise, by its new name,
	/// or by its name where something else of it did.
	fn tell(
		mut surfaces: Populated<(Entity, &mut Self)>,
		names: RowName,
		mut commands: Commands,
	) {
		for (surface, mut followed) in surfaces.iter_mut() {
			let is_shown = names.shown(followed.row) != followed.shown;
			followed.looks = followed.looks.saturating_sub(1);
			if is_shown || followed.looks == 0 {
				commands.entity(surface).try_remove::<Self>();
			}
			if !is_shown {
				continue;
			}
			let message = match names.of(followed.row) {
				Some(name) if followed.name.as_ref() != Some(&name) => {
					format!("Somebody changed this to {name}")
				}
				Some(name) => format!("Somebody changed {name}"),
				None => "Somebody changed this".into(),
			};
			Toast::tell(&mut commands, surface, message);
		}
	}
}

/// On a surface, the row its user is renaming from within it, which goes for one
/// under its new key.
#[derive(Debug, Clone, Component)]
struct RenamedRow(Entity);

impl RenamedRow {
	/// Observer: remember the row renamed.
	fn remember(
		ev: On<RenameRecord>,
		query: FocusPlaceQuery,
		names: RowName,
		mut commands: Commands,
	) {
		if let Some(row) = names.row_of(ev.entity)
			&& let Some(surface) = query.surface_of(row)
		{
			commands.entity(surface).try_insert(Self(row));
		}
	}
}

/// Observer: say that the row the focus is in was removed by somebody else, its
/// user's own removal being told with its undo.
fn tell_removed(
	ev: On<RecordUnlisted>,
	removed: Query<&RemovedFocus>,
	renamed: Query<&RenamedRow>,
	query: FocusPlaceQuery,
	names: RowName,
	mut commands: Commands,
) {
	let Some((surface, row)) = held_row(ev.entity, &query, &names) else {
		return;
	};
	if removed
		.get(surface)
		.is_ok_and(|removed| removed.is_of(&ev.collection, &ev.key))
		|| renamed.get(surface).is_ok_and(|renamed| renamed.0 == row)
	{
		return;
	}
	let message = match names.of(row) {
		Some(name) => format!("Somebody removed {name}"),
		None => "Somebody removed this".into(),
	};
	Toast::tell(&mut commands, surface, message);
}

/// The surface whose focus is in the row `entity` is, and that row.
fn held_row(
	entity: Entity,
	query: &FocusPlaceQuery,
	names: &RowName,
) -> Option<(Entity, Entity)> {
	let surface = query.surface_of(entity)?;
	let row = names.row_of(query.focused_on(surface)?)?;
	(row == entity).then_some((surface, row))
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::input::FocusPlugin;
	use beet_scene::prelude::*;

	/// A page listing one todo, its field and its tick, and the surface, the
	/// row, the field and the tick.
	fn page(title: &str) -> (World, [Entity; 4]) {
		let mut world = (
			TemplatePlugin,
			RecordPlugin,
			FocusPlugin,
			ToastPlugin,
			RecordToldPlugin,
		)
			.into_world();
		let surface = world.spawn_empty().id();
		let page = world
			.spawn((Element::new("main"), SurfaceRef(surface)))
			.id();
		let mut rows = RecordRows::default();
		rows.collection = Some(nsid!("com.example.todo"));
		let list = world.spawn((Element::new("ul"), ChildOf(page), rows)).id();
		let key = Rkey::parse("3lf2a7kq3xc2a").unwrap();
		let row = world
			.spawn((Element::new("li"), ChildOf(list), RecordRow {
				name: key.as_str().into(),
				entry: RowEntry::Record(key),
			}))
			.id();
		let [field, tick] =
			[Value::str(title), Value::Bool(false)].map(|value| {
				world
					.spawn((
						Element::new("input"),
						Focusable,
						ChildOf(row),
						FieldRef::new("title"),
						value,
					))
					.id()
			});
		world.flush();
		(world, [surface, row, field, tick])
	}

	/// Each thing said, in order.
	fn said(world: &mut World) -> Vec<String> {
		let Some(toast) =
			world.query_filtered_once::<Entity, With<Toast>>().pop()
		else {
			return Vec::new();
		};
		world.with_state::<(Query<&Children>, Query<&Value>), _>(
			|(children, texts)| {
				children
					.iter_descendants(toast)
					.filter_map(|child| texts.get(child).ok())
					.map(ToString::to_string)
					.collect()
			},
		)
	}

	/// Somebody else's change of `row`, which shows `value` on `shown` only once
	/// the page is drawn again.
	fn change(world: &mut World, row: Entity, shown: Entity, value: Value) {
		world.entity_mut(row).trigger(|entity| RecordFollowed {
			entity,
			before: Value::Null,
		});
		world.flush();
		world.run_schedule(PostParseTree);
		world.entity_mut(shown).insert(value);
		world.run_schedule(PostParseTree);
		world.flush();
	}

	/// Take the row away as somebody else removed it.
	fn unlist(world: &mut World, row: Entity) {
		world.entity_mut(row).trigger(|entity| RecordUnlisted {
			entity,
			collection: nsid!("com.example.todo"),
			key: Rkey::parse("3lf2a7kq3xc2a").unwrap(),
		});
		world.entity_mut(row).despawn();
		world.flush();
	}

	#[beet_core::test]
	fn says_what_became_of_the_row_it_is_in() {
		let (mut world, [_, row, field, tick]) = page("Order paper");
		world.trigger(RequestFocus { entity: field });
		world.flush();
		change(&mut world, row, field, Value::str("Book a room"));
		change(&mut world, row, tick, Value::Bool(true));
		unlist(&mut world, row);
		said(&mut world).xpect_eq(
			[
				"Somebody changed this to Book a room",
				"Somebody changed Book a room",
				"Somebody removed Book a room",
			]
			.map(String::from)
			.to_vec(),
		);
	}

	/// A change to a row its user is not in is left to be read, as is one that
	/// shows nothing.
	#[beet_core::test]
	fn says_nothing_of_another_row() {
		let (mut world, [_, row, field, _]) = page("Order paper");
		change(&mut world, row, field, Value::str("Book a room"));
		world.trigger(RequestFocus { entity: field });
		world.flush();
		change(&mut world, row, field, Value::str("Book a room"));
		said(&mut world).xpect_empty();
		world.entity_mut(field).remove::<Focus>();
		unlist(&mut world, row);
		said(&mut world).xpect_empty();
	}

	/// What its user removes or renames themselves is no one else's doing.
	#[beet_core::test]
	fn says_nothing_of_a_row_renamed_here() {
		let (mut world, [_, row, field, _]) = page("Order paper");
		world.trigger(RequestFocus { entity: field });
		world
			.entity_mut(row)
			.trigger(|entity| RenameRecord { entity, key: None });
		world.flush();
		unlist(&mut world, row);
		said(&mut world).xpect_empty();
	}
}
