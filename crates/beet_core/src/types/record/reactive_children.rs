use crate::prelude::*;
use bevy::ecs::query::Allow;
use bevy::platform::sync::Arc;

/// Reactive structure: one child per item of a list-typed record field,
/// reconciled whenever that list changes. `bx:for` in markup is sugar for it.
///
/// The list is [`items`](Self::items), bound like any component field,
/// `{ReactiveChildren{items:$record:entries}}` in markup and
/// [`over`](Self::over) in rust: the binding is an attribute entity of the
/// generator ([`AttributeOf`]) carrying a [`FieldRef`] and a
/// [`ReflectFieldRef`] at `items`, so the generator's own entity holds no
/// [`Value`] a renderer would read as text, and a `<Entity>` or a component
/// lists as an element does. A change to the binding's [`Value`] drives the
/// rebuild.
///
/// Each row is a clone of the item template, a [`Prefab`] child of this
/// entity, in markup its `<template>` ([`Prefab::clone_under`]), in a
/// terminating [`FieldScope`] at its item, so a binding in the template
/// reads its own item. A row cloned from a `<template>` element is its
/// content and never a `<template>` itself. Rows are [`Derived`], so a save writes the generator and its
/// template and never the rows, which the next load regenerates. With a
/// [`key`](Self::key) a change reconciles by key rather than rebuilding:
/// matching rows are reused, removed keys despawned and new keys spawned, so
/// per-row state and bindings survive an append.
///
/// A view built in rust whose rows are computed per item, rather than bound,
/// gives a builder instead of a prefab ([`from_fn`](Self::from_fn)). A builder
/// is code, which a scene cannot hold, so such a view is derived ui and never
/// saved.
#[derive(Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub struct ReactiveChildren {
	/// The field of each item a row reconciles by, ie `id` or `user.id`
	/// (`bx:key`); a non-string key compares by its debug form. Unkeyed, a
	/// change rebuilds every row.
	pub key: Option<FieldPath>,
	/// The list each row is an item of, mirrored from its binding.
	pub items: Value,
	/// Builds a row's content from its index and item, in place of the
	/// prefab.
	#[reflect(ignore)]
	build: Option<ItemBuilder>,
}

/// A row builder, see [`ReactiveChildren::from_fn`].
#[derive(Clone)]
struct ItemBuilder(Arc<dyn Fn(usize, &Value) -> OnSpawn + Send + Sync>);

/// Marker on each child spawned by a [`ReactiveChildren`] or a [`Show`], so a
/// rebuild can despawn exactly the previous generation and leave static
/// siblings alone.
#[derive(Component)]
pub struct ReactiveChild;

/// The reconciliation key of a keyed [`ReactiveChild`].
#[derive(Component)]
pub(crate) struct ReactiveChildKey(String);

impl ReactiveChildren {
	/// Rows built per item by `build_item` rather than cloned from a prefab,
	/// for a view built in rust.
	pub fn from_fn(
		build_item: impl 'static + Send + Sync + Fn(usize, &Value) -> OnSpawn,
	) -> Self {
		Self {
			build: Some(ItemBuilder(Arc::new(build_item))),
			..default()
		}
	}

	/// Reconcile rows by the item field at `key`.
	pub fn with_key(mut self, key: impl Into<FieldPath>) -> Self {
		self.key = Some(key.into());
		self
	}

	/// This generator listing the list `binding` binds, a [`FieldRef`] or a
	/// bundle holding one, spawned as an attribute entity of the generator,
	/// as markup's `{ReactiveChildren{items:$record:entries}}` lowers.
	#[cfg(feature = "serde")]
	pub fn over(self, binding: impl Bundle) -> impl Bundle {
		(
			self,
			OnSpawn::new(move |entity| -> Result {
				let generator = entity.id();
				let binding = (
					AttributeOf::new(generator),
					binding,
					Value::default(),
					ReflectFieldRef::of::<Self>(Self::ITEMS)?
						.with_target(generator)
						.as_sink(),
				);
				entity.world_scope(|world| world.spawn(binding).id());
				Ok(())
			}),
		)
	}

	/// The field a list's binding names.
	pub const ITEMS: &'static str = "items";

	/// Whether `binding` binds the list of a generator.
	#[cfg(feature = "serde")]
	fn binds_items(binding: &ReflectFieldRef) -> bool {
		binding.field == Self::ITEMS && binding.component == DefId::of::<Self>()
	}

	/// The reconciliation key of `item`: the string at [`key`](Self::key),
	/// else its debug form, empty where the item lacks it.
	fn item_key(key: &FieldPath, item: &Value) -> String {
		match item.get_path(key) {
			Some(Value::Str(key)) => key.to_string(),
			Some(other) => format!("{other:?}"),
			None => String::new(),
		}
	}

	/// Queue the spawn of one row under `parent`, carrying `row`: built by
	/// the builder, else cloned from `prefab`.
	fn spawn_row(
		&self,
		commands: &mut Commands,
		parent: Entity,
		prefab: Option<Entity>,
		index: usize,
		item: &Value,
		row: impl Bundle,
	) {
		let row = (ChildOf(parent), ReactiveChild, Derived, row);
		match (&self.build, prefab) {
			(Some(build), _) => {
				let row = (row, (build.0)(index, item));
				commands.queue(move |world: &mut World| {
					// the list may go with its own row in the same flush
					if world.get_entity(parent).is_ok() {
						world.spawn(row);
					}
				});
			}
			// a row cloned from a `<template>` is its content, never a
			// `<template>` itself
			(None, Some(prefab)) => {
				Prefab::queue_content_under::<Self>(
					commands, prefab, parent, row,
				);
			}
			(None, None) => {}
		}
	}
}

/// System that rebuilds [`ReactiveChildren`] when the [`Value`] of their
/// list's binding changes.
///
/// A moved list rebuilds too, its [`ResolvedFieldPath`] changed and its value
/// perhaps not, ie the inner list of a reordered row: each row names its item
/// absolutely.
///
/// Runs in [`RecordSyncSet::Rebuild`]: after
/// [`sync_record_to_local`](super::sync_record_to_local) writes the
/// [`Value`] and marks it `Changed`, so the rebuild reads the current list the
/// same pass (including the initial generation), and before the write-back, so
/// a vanished item's children never write into a list that has dropped them.
#[cfg(feature = "serde")]
pub(super) fn update_reactive_children(
	mut commands: Commands,
	changed: Populated<
		(
			&AttributeOf,
			&Value,
			&FieldRef,
			&ResolvedFieldPath,
			&ReflectFieldRef,
		),
		Or<(Changed<Value>, Changed<ResolvedFieldPath>)>,
	>,
	generators: Query<(&ReactiveChildren, Option<&Children>)>,
	reactive_children: Query<(), With<ReactiveChild>>,
	prefabs: Query<(), (With<Prefab>, Allow<Held>)>,
	child_keys: Query<&ReactiveChildKey>,
	child_scopes: Query<&FieldScope>,
) -> Result {
	for (attribute_of, value, field, resolved, _) in changed
		.iter()
		.filter(|(.., binding)| ReactiveChildren::binds_items(binding))
	{
		let entity = **attribute_of;
		let Ok((reactive, children)) = generators.get(entity) else {
			continue;
		};
		// the record as a row resolves it, the list's own entity being its
		// parent
		let document = match &field.record {
			RecordPath::This => RecordPath::Entity(entity),
			document => document.clone(),
		};
		// the child's fully-resolved absolute item path, terminating so an inner
		// FieldRef does not double-count outer scopes
		let scope_at = |index: usize| {
			FieldScope::item(
				resolved.field_path.with_pushed(index),
				document.clone(),
			)
		};
		let prefab = children
			.into_iter()
			.flatten()
			.copied()
			.find(|child| prefabs.contains(*child));
		let items = value.as_list().map(Vec::as_slice).unwrap_or_default();
		match &reactive.key {
			// unkeyed: despawn the previous generation and respawn it whole
			None => {
				for child in children
					.into_iter()
					.flatten()
					.filter(|child| reactive_children.contains(**child))
				{
					commands.entity(*child).try_despawn();
				}
				for (index, item) in items.iter().enumerate() {
					reactive.spawn_row(
						&mut commands,
						entity,
						prefab,
						index,
						item,
						scope_at(index),
					);
				}
			}
			// keyed: reconcile by key, reusing matching children
			Some(key_path) => {
				let existing: HashMap<String, Entity> = children
					.into_iter()
					.flatten()
					.filter_map(|child| {
						child_keys
							.get(*child)
							.ok()
							.map(|keyed| (keyed.0.clone(), *child))
					})
					.collect();
				let mut kept: HashSet<String> = HashSet::default();
				for (index, item) in items.iter().enumerate() {
					let key = ReactiveChildren::item_key(key_path, item);
					kept.insert(key.clone());
					match existing.get(&key) {
						// reuse: only touch the child if its item moved, so an
						// append never re-resolves a settled row's bindings
						Some(&child) => {
							let scope = scope_at(index);
							if child_scopes.get(child).ok() != Some(&scope) {
								commands.entity(child).try_insert(scope);
							}
						}
						None => reactive.spawn_row(
							&mut commands,
							entity,
							prefab,
							index,
							item,
							(ReactiveChildKey(key), scope_at(index)),
						),
					}
				}
				// despawn children whose key vanished
				for (_, child) in
					existing.iter().filter(|(key, _)| !kept.contains(*key))
				{
					commands.entity(*child).try_despawn();
				}
			}
		}
	}
	Ok(())
}

#[cfg(all(test, feature = "json"))]
mod test {
	use super::*;

	/// Count the `ReactiveChild` children of `entity`.
	fn child_count(world: &mut World, entity: Entity) -> usize {
		reactive_children_of(world, entity).len()
	}

	/// The `ReactiveChild` children of `entity`, in `Children` order.
	fn reactive_children_of(world: &mut World, entity: Entity) -> Vec<Entity> {
		world
			.entity(entity)
			.get::<Children>()
			.map(|children| children.iter().collect::<Vec<_>>())
			.unwrap_or_default()
			.into_iter()
			.filter(|child| world.entity(*child).contains::<ReactiveChild>())
			.collect()
	}

	/// Keyed reconciliation reuses children by key: an append keeps the existing
	/// row entities (so their state and bindings survive), and a removal despawns
	/// only the vanished key.
	#[crate::test]
	fn keyed_reuses_children_across_append_and_remove() {
		let mut world = RecordPlugin::world();
		let doc = world
			.spawn(Record::inline(value!({ "items": ["a", "b"] })))
			.id();
		let list = world
			.spawn((
				ChildOf(doc),
				(ReactiveChildren::from_fn(|_, value| {
					OnSpawn::insert(value.clone())
				})
				.with_key(FieldPath::default())
				.over(FieldRef::new("items")),),
			))
			.id();
		world.update_local();
		let generation_1 = reactive_children_of(&mut world, list);
		generation_1.len().xpect_eq(2);

		// append "c": the two existing rows are reused (same entities), in order
		world.entity_mut(doc).get_mut::<Record>().unwrap().value =
			value!({ "items": ["a", "b", "c"] });
		world.update_local();
		let generation_2 = reactive_children_of(&mut world, list);
		generation_2.len().xpect_eq(3);
		generation_2[0].xpect_eq(generation_1[0]);
		generation_2[1].xpect_eq(generation_1[1]);

		// remove "b": only its entity is despawned, "a" and "c" survive
		world.entity_mut(doc).get_mut::<Record>().unwrap().value =
			value!({ "items": ["a", "c"] });
		world.update_local();
		let generation_3 = reactive_children_of(&mut world, list);
		generation_3.len().xpect_eq(2);
		generation_3[0].xpect_eq(generation_1[0]);
		generation_3[1].xpect_eq(generation_2[2]);
		world.entities().contains(generation_1[1]).xpect_false();
	}

	#[crate::test]
	fn grows_and_shrinks() {
		let mut world = RecordPlugin::world();
		let doc = world
			.spawn(Record::inline(value!({ "items": ["a", "b"] })))
			.id();
		let list = world
			.spawn((
				ChildOf(doc),
				(ReactiveChildren::from_fn(|_, value| {
					OnSpawn::insert(value.clone())
				})
				.over(FieldRef::new("items")),),
			))
			.id();
		world.update_local();
		child_count(&mut world, list).xpect_eq(2);

		// grow
		world.entity_mut(doc).get_mut::<Record>().unwrap().value =
			value!({ "items": ["a", "b", "c"] });
		world.update_local();
		child_count(&mut world, list).xpect_eq(3);

		// shrink
		world.entity_mut(doc).get_mut::<Record>().unwrap().value =
			value!({ "items": ["a"] });
		world.update_local();
		child_count(&mut world, list).xpect_eq(1);
	}

	#[crate::test]
	fn leaves_static_siblings_untouched() {
		let mut world = RecordPlugin::world();
		let doc = world
			.spawn(Record::inline(value!({ "items": ["a", "b"] })))
			.id();
		let list = world
			.spawn((
				ChildOf(doc),
				(ReactiveChildren::from_fn(|_, value| {
					OnSpawn::insert(value.clone())
				})
				.over(FieldRef::new("items")),),
			))
			.id();
		// a static, non-ReactiveChild sibling that must never be despawned
		let static_child = world
			.spawn((ChildOf(list), Value::Str("static".into())))
			.id();
		world.update_local();
		// two reactive children, the static sibling is not counted
		child_count(&mut world, list).xpect_eq(2);

		world.entity_mut(doc).get_mut::<Record>().unwrap().value =
			value!({ "items": [] });
		world.update_local();
		// reactive children despawned, static sibling survives
		child_count(&mut world, list).xpect_eq(0);
		world.entities().contains(static_child).xpect_true();
	}

	#[crate::test]
	fn rebuilds_only_on_own_value_change() {
		let mut world = RecordPlugin::world();
		let doc = world.spawn(Record::inline(value!({ "items": ["a"] }))).id();
		let list = world
			.spawn((
				ChildOf(doc),
				(ReactiveChildren::from_fn(|_, value| {
					OnSpawn::insert(value.clone())
				})
				.over(FieldRef::new("items")),),
			))
			.id();
		world.update_local();
		child_count(&mut world, list).xpect_eq(1);
		let generation = world.entity(list).get::<Children>().unwrap()[0];

		// an unrelated record changing must not rebuild this list
		world.spawn(Record::inline(value!({ "other": 1i64 })));
		world.update_local();
		// the same child entity survives, ie no despawn-respawn churn
		world.entities().contains(generation).xpect_true();
		child_count(&mut world, list).xpect_eq(1);
	}

	/// Native events mutating a list field, no DOM and no `BlobStore`: prove the
	/// full target-agnostic loop of event then record mutation then
	/// change-detected rebuild, fully synchronously.
	#[derive(EntityTargetEvent)]
	struct PushItem;

	#[derive(EntityTargetEvent)]
	struct PopItem;

	#[crate::test]
	fn native_event_drives_list() {
		let mut world = RecordPlugin::world();
		let items = TypedFieldRef::<Vec<String>>::new("items");

		// observers mutate the field through FieldQuery, no render-target coupling
		let push = items.clone();
		world.add_observer(move |ev: On<PushItem>, mut fields: FieldQuery| {
			fields
				.update_typed(ev.target(), &push, |list| {
					list.push("row".into())
				})
				.unwrap();
		});
		let pop = items.clone();
		world.add_observer(move |ev: On<PopItem>, mut fields: FieldQuery| {
			fields
				.update_typed(ev.target(), &pop, |list| {
					list.pop();
				})
				.unwrap();
		});

		let doc = world.spawn(Record::default()).id();
		// the child resolves the field through RecordPath::Ancestor
		let list = world
			.spawn((
				ChildOf(doc),
				(ReactiveChildren::from_fn(|_, value| {
					OnSpawn::insert(value.clone())
				})
				.over(items.field()),),
			))
			.id();
		world.update_local();
		child_count(&mut world, list).xpect_eq(0);

		world.entity_mut(doc).trigger_target(PushItem).flush();
		world.entity_mut(doc).trigger_target(PushItem).flush();
		world.update_local();
		child_count(&mut world, list).xpect_eq(2);

		world.entity_mut(doc).trigger_target(PopItem).flush();
		world.update_local();
		child_count(&mut world, list).xpect_eq(1);
	}

	/// Collect the [`Value`] of each leaf entity carrying a [`FieldRef`].
	fn field_values(world: &mut World) -> Vec<Value> {
		world
			.query_once::<(&Value, &FieldRef)>()
			.iter()
			.map(|(value, _)| (*value).clone())
			.collect()
	}

	#[crate::test]
	fn child_field_resolves_to_item() {
		let mut world = RecordPlugin::world();
		let doc = world
			.spawn(Record::inline(value!({
				"items": [{ "name": "Alice" }, { "name": "Bob" }]
			})))
			.id();
		world.spawn((
			ChildOf(doc),
			(ReactiveChildren::from_fn(|_, _| {
				// each child reads its own item's "name", scoped to items[N]
				OnSpawn::insert((Value::default(), FieldRef::new("name")))
			})
			.over(FieldRef::new("items")),),
		));
		// children spawn the first pass, their FieldRef resolves and syncs the
		// next, so a second pass settles the leaf values
		world.update_local();
		world.update_local();

		let values = field_values(&mut world);
		values.contains(&Value::Str("Alice".into())).xpect_true();
		values.contains(&Value::Str("Bob".into())).xpect_true();
	}

	#[crate::test]
	fn nested_list_no_double_count() {
		let mut world = RecordPlugin::world();
		// outer list of groups, each with an inner list of items
		let doc = world
			.spawn(Record::inline(value!({
				"groups": [
					{ "items": [{ "name": "a0" }, { "name": "a1" }] },
					{ "items": [{ "name": "b0" }] }
				]
			})))
			.id();
		// the outer ReactiveChildren spawns one child per group; each group child
		// hosts an inner ReactiveChildren over its own "items"
		world.spawn((
			ChildOf(doc),
			(ReactiveChildren::from_fn(|_, _| {
				OnSpawn::insert((ReactiveChildren::from_fn(|_, _| {
					OnSpawn::insert((Value::default(), FieldRef::new("name")))
				})
				.over(FieldRef::new("items")),))
			})
			.over(FieldRef::new("groups")),),
		));
		// outer children -> outer FieldRef syncs -> inner children -> inner
		// FieldRef syncs -> leaf "name" syncs: four staged passes
		for _ in 0..4 {
			world.update_local();
		}

		// leaves resolve to groups[G].items[I].name without double-counting the
		// outer groups[G] prefix (the terminating child scope seals it)
		let values = field_values(&mut world);
		values.contains(&Value::Str("a0".into())).xpect_true();
		values.contains(&Value::Str("a1".into())).xpect_true();
		values.contains(&Value::Str("b0".into())).xpect_true();
	}

	/// A reordered row moves the list within it, whose value is unchanged: its
	/// rows follow to the new path, so an edit lands in the item it shows.
	#[crate::test]
	fn an_inner_list_follows_its_row() {
		let mut world = RecordPlugin::world();
		let groups = |ids: [&str; 2]| {
			let groups = ids
				.map(|id| value!({ "id": id, "tags": [{ "name": "same" }] }));
			value!({ "groups": (groups.to_vec()) })
		};
		let record = world.spawn(Record::inline(groups(["a", "b"]))).id();
		world.spawn((
			ChildOf(record),
			ReactiveChildren::from_fn(|_, _| {
				OnSpawn::insert((ReactiveChildren::from_fn(|_, _| {
					OnSpawn::insert((Value::default(), FieldRef::new("name")))
				})
				.with_key(FieldPath::new(["name"]))
				.over(FieldRef::new("tags")),))
			})
			.with_key(FieldPath::new(["id"]))
			.over(FieldRef::new("groups")),
		));
		for ids in [["a", "b"], ["b", "a"]] {
			world.get_mut::<Record>(record).unwrap().value = groups(ids);
			// a move reaches one level of nesting a frame
			for _ in 0..4 {
				world.update_local();
			}
			let rows = world
				.query::<(Entity, &ChildOf, &FieldRef)>()
				.iter(&world)
				.filter(|(.., field)| {
					field.field_path == FieldPath::new(["name"])
				})
				.map(|(entity, child, _)| (entity, child.parent()))
				.collect::<Vec<_>>();
			rows.len().xpect_eq(2);
			for (row, list) in rows {
				let path = |entity| {
					world
						.get::<ResolvedFieldPath>(entity)
						.unwrap()
						.field_path
						.clone()
				};
				// the list's own binding, an attribute of the generator
				let items = world.get::<Attributes>(list).unwrap()[0];
				path(row).xpect_eq(
					path(items).with_pushed(0usize).with_pushed("name"),
				);
			}
		}
	}

	/// REGRESSION: a list and the list within its row changing in one pass
	/// despawns the row before the inner list's own rows land, which raised
	/// `is no prefab` for a list nobody holds.
	#[crate::test]
	fn an_inner_list_changes_as_its_row_goes() {
		let mut world = RecordPlugin::world();
		RaisedErrors::record(&mut world);
		let groups = |tag: &str| value!({ "groups": [{ "tags": [tag] }] });
		let record = world.spawn(Record::inline(groups("old"))).id();
		let list = world
			.spawn((
				ChildOf(record),
				ReactiveChildren::from_fn(|_, _| {
					OnSpawn::insert((
						children![Prefab],
						ReactiveChildren::default().over(FieldRef::new("tags")),
					))
				})
				.over(FieldRef::new("groups")),
			))
			.id();
		for tag in ["old", "new"] {
			world.get_mut::<Record>(record).unwrap().value = groups(tag);
			for _ in 0..4 {
				world.update_local();
			}
			let row = reactive_children_of(&mut world, list)[0];
			child_count(&mut world, row).xpect_eq(1);
		}
		RaisedErrors::take().xpect_empty();
	}
}
