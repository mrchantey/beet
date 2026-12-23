use crate::prelude::*;
use bevy::ecs::query::Allow;

/// A conditional: its branch while [`when`](Self::when) is truthy
/// ([`Value::is_truthy`]), else its fallback. `bx:if` in markup is sugar for
/// one with no fallback.
///
/// A [`ReactiveChildren`] over zero or one rows: the branch is a [`Prefab`]
/// child, in markup its `<template>`, and the fallback one routed to the
/// `fallback` slot, `<template slot="fallback">`, so neither builds until it
/// shows. The one showing is cloned under the show as its content
/// ([`Prefab::clone_content_under`]), [`Derived`] so a save writes the show
/// and its templates and never what it showed, and swapped only when the
/// condition's truthiness changes, so a value arriving late shows and one
/// changing within its truthiness rebuilds nothing. Unlike a row, the clone
/// takes no [`FieldScope`]: a binding in either branch reads as one beside the
/// show does.
///
/// ```text
/// <Show when=$prop:image_url>
/// 	<template><img src=$prop:image_url/></template>
/// 	<template slot="fallback"><p>No picture yet</p></template>
/// </Show>
/// ```
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct Show {
	/// The condition, usually a binding, ie `when=$record:name`.
	pub when: Value,
}

impl Show {
	/// The slot routing a [`Prefab`] child to the fallback.
	pub const FALLBACK: &'static str = "fallback";

	/// A show whose condition is `when`.
	pub fn new(when: impl Into<Value>) -> Self { Self { when: when.into() } }
}

/// The branch a [`Show`] last cloned, `true` its branch and `false` its
/// fallback. Runtime bookkeeping, never saved or cloned.
#[derive(Debug, Component)]
pub(super) struct Shown(bool);

/// Swap what each changed [`Show`] shows when its condition's truthiness
/// changes, in [`RecordSyncSet::Rebuild`] beside the list rebuild, so the
/// condition the read path just wrote shows the same pass.
pub(super) fn update_shows(
	mut commands: Commands,
	changed: Populated<
		(Entity, &Show, Option<&Shown>, Option<&Children>),
		Changed<Show>,
	>,
	shown_children: Query<(), With<ReactiveChild>>,
	prefabs: Query<Option<&SlotChild>, (With<Prefab>, Allow<Held>)>,
) {
	for (entity, show, shown, children) in changed.iter() {
		let truthy = show.when.is_truthy();
		if shown.is_some_and(|shown| shown.0 == truthy) {
			continue;
		}
		let children = children.into_iter().flatten().copied();
		for child in children
			.clone()
			.filter(|child| shown_children.contains(*child))
		{
			commands.entity(child).try_despawn();
		}
		commands.entity(entity).try_insert(Shown(truthy));
		// the branch routes to no slot, the fallback to its own
		let slot = (!truthy).then_some(Show::FALLBACK);
		let Some(prefab) = children.clone().find(|child| {
			prefabs.get(*child).is_ok_and(|routed| {
				routed.and_then(|routed| routed.name.as_deref()) == slot
			})
		}) else {
			continue;
		};
		Prefab::queue_content_under::<Show>(
			&mut commands,
			prefab,
			entity,
			(ReactiveChild, Derived),
		);
	}
}

#[cfg(all(test, feature = "serde"))]
mod test {
	use super::*;

	/// A show under a record holding `name`, its branch and fallback each a
	/// prefab holding one text node.
	fn show_world(record: Value) -> (World, Entity, Entity) {
		let mut world = RecordPlugin::world();
		let record = world.spawn(Record::inline(record)).id();
		let show = world
			.spawn((ChildOf(record), Show::default(), children![
				(Prefab, children![Value::str("branch")]),
				(Prefab, SlotChild::named(Show::FALLBACK), children![
					Value::str("fallback")
				]),
			]))
			.id();
		let binding = world
			.spawn((
				AttributeOf::new(show),
				FieldRef::new("name"),
				ReflectFieldRef::of::<Show>("when")
					.unwrap()
					.with_target(show),
			))
			.id();
		(world, record, binding)
	}

	/// The text each shown child holds, in order.
	fn shown(world: &mut World, record: Entity) -> Vec<Value> {
		let show = world.entity(record).get::<Children>().unwrap()[0];
		world
			.entity(show)
			.get::<Children>()
			.unwrap()
			.iter()
			.filter(|child| world.entity(*child).contains::<ReactiveChild>())
			.flat_map(|row| {
				world
					.entity(row)
					.get::<Children>()
					.map(|children| children.to_vec())
					.unwrap_or_default()
			})
			.filter_map(|text| world.entity(text).get::<Value>().cloned())
			.collect()
	}

	#[crate::test]
	fn shows_when_truthy() {
		let (mut world, record, _) = show_world(value!({ "name": "Ada" }));
		world.update_local();
		shown(&mut world, record).xpect_eq(vec![Value::str("branch")]);
	}

	#[crate::test]
	fn shows_the_fallback_when_falsy() {
		for falsy in [value!(null), value!(false), value!(""), value!([])] {
			let (mut world, record, _) = show_world(value!({ "name": falsy }));
			world.update_local();
			shown(&mut world, record).xpect_eq(vec![Value::str("fallback")]);
		}
	}

	#[crate::test]
	fn shows_a_value_arriving_late() {
		let (mut world, record, _) = show_world(value!({}));
		world.update_local();
		shown(&mut world, record).xpect_eq(vec![Value::str("fallback")]);
		world.get_mut::<Record>(record).unwrap().value =
			value!({ "name": "Ada" });
		world.update_local();
		shown(&mut world, record).xpect_eq(vec![Value::str("branch")]);
	}

	/// A value changing within its truthiness keeps what shows.
	#[crate::test]
	fn keeps_its_branch_while_truthy() {
		let (mut world, record, _) = show_world(value!({ "name": "Ada" }));
		world.update_local();
		let show = world.entity(record).get::<Children>().unwrap()[0];
		let row =
			|world: &World| {
				world.entity(show).get::<Children>().unwrap().iter().find(
					|child| world.entity(*child).contains::<ReactiveChild>(),
				)
			};
		let before = row(&world);
		world.get_mut::<Record>(record).unwrap().value =
			value!({ "name": "Grace" });
		world.update_local();
		row(&world).xpect_eq(before);
	}

	/// A show in another's branch, its own branch binding, shows within the
	/// outer's clone: the inner branch's binding is cloned held, and binds
	/// only as the inner show clones it in turn.
	#[crate::test]
	fn nests_in_a_branch() {
		let mut world = RecordPlugin::world();
		let record =
			world.spawn(Record::inline(value!({ "name": "Ada" }))).id();
		let outer = world.spawn((ChildOf(record), Show::default())).id();
		let branch = world.spawn((ChildOf(outer), Prefab)).id();
		let inner = world.spawn((ChildOf(branch), Show::default())).id();
		let inner_branch = world.spawn((ChildOf(inner), Prefab)).id();
		world.spawn((ChildOf(inner_branch), FieldRef::new("name")));
		for show in [outer, inner] {
			world.spawn((
				AttributeOf::new(show),
				FieldRef::new("name"),
				ReflectFieldRef::of::<Show>("when")
					.unwrap()
					.with_target(show),
			));
		}
		// built in steps, so held when done
		Prefab::hold(&mut world, branch);
		for _ in 0..3 {
			world.update_local();
		}
		world
			.query_filtered::<&Value, (With<FieldRef>, Without<AttributeOf>)>()
			.iter(&world)
			.cloned()
			.collect::<Vec<_>>()
			.xpect_eq(vec![Value::str("Ada")]);
	}

	/// A show whose condition changes in the pass the row holding it is
	/// replaced goes with the row, showing nothing under it.
	#[cfg(feature = "json")]
	#[crate::test]
	fn a_replaced_row_drops_its_changed_show() {
		let mut world = RecordPlugin::world();
		let record =
			world.spawn(Record::inline(value!({ "items": [""] }))).id();
		world.spawn((
			ChildOf(record),
			ReactiveChildren::from_fn(|_, _| {
				OnSpawn::new(|row| -> Result {
					let show = row.id();
					row.insert((Show::default(), children![(
						Prefab,
						children![Value::str("branch")]
					)]));
					let when =
						ReflectFieldRef::of::<Show>("when")?.with_target(show);
					row.world_scope(|world| {
						world.spawn((
							AttributeOf::new(show),
							FieldRef::default(),
							when,
						));
					});
					Ok(())
				})
			})
			.over(FieldRef::new("items")),
		));
		for _ in 0..3 {
			world.update_local();
		}
		world.get_mut::<Record>(record).unwrap().value =
			value!({ "items": ["Ada"] });
		for _ in 0..3 {
			world.update_local();
		}
		// the new row and the branch its show clones
		world
			.query_filtered::<(), With<ReactiveChild>>()
			.iter(&world)
			.count()
			.xpect_eq(2);
	}
}
