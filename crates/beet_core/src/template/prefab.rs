//! [`Prefab`]: a subtree held as a template, cloned per use.
use crate::prelude::*;
use bevy::ecs::component::ComponentId;
use bevy::ecs::entity::EntityCloner;
use bevy::ecs::entity::EntityHashMap;

/// The root of a prefab: a subtree held as a template and cloned under each
/// instance with Bevy's entity cloning ([`clone_under`](Self::clone_under)),
/// never built again. Each instance has its own entities, state and input target.
/// In markup a prefab is HTML's `<template>`.
///
/// The whole subtree is [`Held`] ([`hold`](Self::hold)), so nothing of it
/// shows or runs where it is held: no render walks it and no system binds
/// it. The marker holds its subtree once the spawn adding it settles, a
/// builder that spawns the subtree in steps holds it when done, and a body
/// load holds every prefab it spawned. A prefab that is content, the
/// `<template>` of a [`ReactiveChildren`], saves as this marker and its
/// subtree, and an authored [`Disabled`] within it saves and clones as the
/// content it is.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
#[require(Held)]
#[component(on_add = hook_ext::entity_hook(|entity| {
	entity.queue(|entity: EntityWorldMut| {
		let prefab = entity.id();
		Prefab::hold(entity.into_world_mut(), prefab);
	});
}))]
pub struct Prefab;

/// Holds an entity under a [`Prefab`]: a disabling component beside Bevy's
/// [`Disabled`], so a query skips a held entity unless it names `Held`.
/// Installed by type, `app.install_types::<Held>()`, by every plugin a prefab
/// may appear under, before any query is built. Never reflected, so never
/// saved: a load holds each prefab it spawns again, and a clone never carries
/// it.
///
/// Distinct from [`Disabled`], which is content an author writes and a save
/// keeps, so `Held` never brings `Disabled` with it.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component)]
pub struct Held;

/// Registers `Held` as a disabling component, idempotently.
impl TypeInstaller for Held {
	fn install(app: &mut App) {
		app.world_mut().register_disabling_component::<Self>();
	}
}

/// On a clone [`Prefab::clone_under`] made: the held entity it was cloned
/// from, which is how what a row shows finds the `<template>` entity of the
/// scene that holds it, ie for an editor opening it. Runtime bookkeeping,
/// never saved and never cloned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component)]
pub struct PrefabSource(pub Entity);

/// What [`Prefab::clone_under`] spawned.
#[derive(Debug, Clone)]
pub struct PrefabClone {
	/// The clone of the prefab's root.
	pub root: Entity,
	/// The clone's entities by key: the keys the prefab was loaded with where
	/// it retains a [`TemplateEntityMap`], else minted in tree order.
	pub keys: TemplateEntityMap,
}

impl Prefab {
	/// Clone the prefab rooted at `prefab` under `target`, its root the
	/// clone's root and every entity reference within it remapped to the
	/// clone, so two clones share nothing. The clone carries neither
	/// [`Prefab`] nor [`Held`], save a prefab within it, which stays one, and
	/// lands after `target`'s existing children.
	///
	/// `root_bundle` is inserted on the clone's root before anything is cloned,
	/// so every hook the clone runs already sees it, ie a row's
	/// [`FieldScope`]. Derived state ([`ReflectDerived`]) is never cloned,
	/// since a clone recomputes its own, and a [`Derived`] entity under the
	/// prefab (the rows a nested [`ReactiveChildren`] generated) is left out,
	/// since the clone generates its own.
	pub fn clone_under(
		world: &mut World,
		prefab: Entity,
		target: Entity,
		root_bundle: impl Bundle,
	) -> Result<PrefabClone> {
		if !world
			.get_entity(prefab)
			.is_ok_and(|entity| entity.contains::<Self>())
		{
			bevybail!("{prefab} is no prefab");
		}
		let sources = Self::subtree(world, prefab);
		// every clone is allocated first, so a reference anywhere in the
		// subtree maps to its clone whichever order the entities clone in
		let mut map = EntityHashMap::<Entity>::default();
		for source in &sources {
			map.insert(*source, world.spawn_empty().id());
		}
		// the root's own parent stands for the instance
		let root = map[&prefab];
		match world.get::<ChildOf>(prefab).map(ChildOf::parent) {
			Some(parent) => {
				map.insert(parent, target);
				world.entity_mut(root).insert(root_bundle);
			}
			None => {
				world
					.entity_mut(root)
					.insert((ChildOf(target), root_bundle));
			}
		}
		let derived = Self::derived_components(world);
		let mut cloner = |nested: bool| {
			let mut builder = EntityCloner::build_opt_out(world);
			// the hierarchy and the attributes rebuild from each clone's own
			// `ChildOf` or `AttributeOf`, in tree order
			builder
				.deny::<(Children, Attributes, TemplateEntityMap, PrefabSource)>(
				)
				// a component requiring a derived one is cloned all the same
				.without_required_by_components(|builder| {
					builder.deny_by_ids(derived.iter().copied());
				});
			if !nested {
				builder.deny::<(Self, Held)>();
			}
			builder.finish()
		};
		let (mut content, mut held) = (cloner(false), cloner(true));
		// a prefab within this one, the item of a list in a row, is content of
		// the clone and held there in turn
		let mut nested = HashSet::<Entity>::default();
		for source in &sources {
			let under_nested = ElementTraverseQuery::element_parent(
				world.get::<ChildOf>(*source),
				world.get::<AttributeOf>(*source),
			)
			.is_some_and(|parent| nested.contains(&parent));
			let is_prefab =
				*source != prefab && world.get::<Self>(*source).is_some();
			if under_nested || is_prefab {
				nested.insert(*source);
				held.clone_entity_mapped(world, *source, &mut map);
			} else {
				content.clone_entity_mapped(world, *source, &mut map);
			}
		}
		for source in &sources {
			if let Ok(mut clone) = world.get_entity_mut(map[source]) {
				clone.insert(PrefabSource(*source));
			}
		}
		let keys = match world.get::<TemplateEntityMap>(prefab) {
			Some(loaded) => TemplateEntityMap::from_pairs(
				sources.iter().filter_map(|source| {
					loaded
						.get_file_key(*source)
						.map(|key| (key.clone(), map[source]))
				}),
			),
			None => TemplateEntityMap::from_pairs(
				sources.iter().enumerate().map(|(index, source)| {
					(EntityKey::minted(index as u32), map[source])
				}),
			),
		};
		// the root's own mark routed the prefab into its holder's slot, which
		// a held prefab never left, while its clone sits where it is cloned
		world.entity_mut(root).remove::<SlotChild>();
		// an instance of a document builds as it is cloned, its slot children after
		// it: what the row slots fills what the instance built
		if map
			.values()
			.any(|clone| world.get::<SlotChild>(*clone).is_some())
		{
			world.flush();
			SlotTarget::resolve_all(world, root)?;
		}
		PrefabClone { root, keys }.xok()
	}

	/// [`clone_under`](Self::clone_under), the clone being the prefab's
	/// content as cloning HTML's `template.content` is: a `<template>` root
	/// loses its [`Element`], so it renders as its children alone. The root
	/// bundle lands once the content is in place, so what it marks, ie a
	/// row's class ([`Classes::mark`]), finds the elements it renders as.
	pub fn clone_content_under(
		world: &mut World,
		prefab: Entity,
		target: Entity,
		root_bundle: impl Bundle,
	) -> Result<PrefabClone> {
		let clone = Self::clone_under(world, prefab, target, ())?;
		let mut root = world.entity_mut(clone.root);
		if root
			.get::<Element>()
			.is_some_and(|element| element.tag() == "template")
		{
			root.remove::<Element>();
		}
		root.insert(root_bundle);
		clone.xok()
	}

	/// Queue [`clone_content_under`](Self::clone_content_under) for the
	/// generator `T` on `target`, its error raised as `T`'s.
	///
	/// A `target` gone by then clones nothing: a generator within another's
	/// clone is despawned with it, in the same flush where both change.
	#[cfg(feature = "serde")]
	pub(crate) fn queue_content_under<T>(
		commands: &mut Commands,
		prefab: Entity,
		target: Entity,
		root_bundle: impl Bundle,
	) {
		commands.queue(move |world: &mut World| {
			if world.get_entity(target).is_err() {
				return;
			}
			if let Err(err) =
				Self::clone_content_under(world, prefab, target, root_bundle)
			{
				world.handle_command_error::<T>(err);
			}
		});
	}

	/// Every component whose type is marked [`ReflectDerived`].
	fn derived_components(world: &World) -> Vec<ComponentId> {
		let Some(registry) = world.get_resource::<AppTypeRegistry>() else {
			return default();
		};
		registry
			.read()
			.iter_with_data::<ReflectDerived>()
			.filter_map(|(registration, _)| {
				world.components().get_id(registration.type_id())
			})
			.collect()
	}

	/// Whether `entity` is of a prefab's subtree, built as the template it
	/// holds rather than cloned from it: it or an ancestor is a [`Prefab`],
	/// whether or not the subtree is [`Held`] yet.
	pub fn holds(world: &mut World, entity: Entity) -> bool {
		world.with_state::<(
			Query<&ChildOf, Allow<Held>>,
			Query<(), (With<Self>, Allow<Held>)>,
		), _>(|(parents, prefabs)| {
			parents
				.iter_ancestors_inclusive(entity)
				.any(|ancestor| prefabs.contains(ancestor))
		})
	}

	/// Hold every entity under the prefab [`Held`] beside its root, once its
	/// subtree is built, so no system binds or renders the template.
	pub fn hold(world: &mut World, prefab: Entity) {
		for entity in Self::subtree(world, prefab) {
			world.entity_mut(entity).insert(Held);
		}
	}

	/// `root` and its descendants in tree order, each element's attributes
	/// before its children and each [`Derived`] subtree left out.
	fn subtree(world: &World, root: Entity) -> Vec<Entity> {
		let mut found = Vec::new();
		let mut stack = vec![root];
		while let Some(entity) = stack.pop() {
			found.push(entity);
			let children = world
				.get::<Children>(entity)
				.into_iter()
				.flat_map(|children| children.iter().rev());
			let attributes = world
				.get::<Attributes>(entity)
				.into_iter()
				.flat_map(|attributes| attributes.iter().rev());
			stack.extend(
				children
					.chain(attributes)
					.filter(|owned| world.get::<Derived>(*owned).is_none()),
			);
		}
		found
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// A component naming another entity, which a clone remaps.
	#[derive(Debug, Clone, PartialEq, Component, Reflect, MapEntities)]
	#[reflect(Component, MapEntities)]
	struct Points(#[entities] Entity);

	/// A prefab whose child points at its sibling, under a holder.
	fn prefab(world: &mut World) -> Entity {
		let holder = world.spawn_empty().id();
		let prefab = world.spawn((Prefab, ChildOf(holder))).id();
		let sibling = world.spawn((Name::new("b"), ChildOf(prefab))).id();
		world.spawn((Name::new("a"), Points(sibling), ChildOf(prefab)));
		prefab
	}

	#[crate::test]
	fn clones_are_independent_and_remapped() {
		let mut world = TemplatePlugin::world();
		let prefab = prefab(&mut world);
		Prefab::hold(&mut world, prefab);
		let (first, second) =
			(world.spawn_empty().id(), world.spawn_empty().id());
		let clones = [first, second].map(|target| {
			Prefab::clone_under(&mut world, prefab, target, ()).unwrap()
		});
		for (clone, target) in clones.iter().zip([first, second]) {
			let root = world.entity(clone.root);
			root.get::<ChildOf>().unwrap().parent().xpect_eq(target);
			root.contains::<Held>().xpect_false();
			root.contains::<Prefab>().xpect_false();
			let children = root.get::<Children>().unwrap().to_vec();
			children.len().xpect_eq(2);
			world.entity(children[0]).contains::<Held>().xpect_false();
			// the reference lands on this clone's sibling, not the prefab's
			world
				.get::<Points>(children[1])
				.unwrap()
				.0
				.xpect_eq(children[0]);
			clone.keys.world(0).unwrap().xpect_eq(clone.root);
			clone.keys.world(1).unwrap().xpect_eq(children[0]);
		}
		(clones[0].root == clones[1].root).xpect_false();
		// the prefab itself is untouched and still held
		world.entity(prefab).contains::<Held>().xpect_true();
	}

	/// A component requiring a derived one is cloned with a derived one of its
	/// own, never left out with it.
	#[crate::test]
	fn what_requires_derived_state_is_cloned() {
		#[derive(Default, Clone, Component, Reflect)]
		#[reflect(Component, Default)]
		struct Counted(u32);
		#[derive(Clone, Component)]
		#[require(Counted)]
		struct Counter;

		let mut world = TemplatePlugin::world();
		world.register_component::<Counter>();
		{
			let registry = world.resource::<AppTypeRegistry>();
			let mut registry = registry.write();
			registry.register::<Counted>();
			registry.register_type_data::<Counted, ReflectDerived>();
		}
		let prefab = world.spawn((Prefab, Counter, Counted(3))).id();
		let target = world.spawn_empty().id();
		let clone =
			Prefab::clone_under(&mut world, prefab, target, ()).unwrap();
		let root = world.entity(clone.root);
		root.contains::<Counter>().xpect_true();
		root.get::<Counted>().unwrap().0.xpect_eq(0);
	}

	/// A prefab's subtree is of it before and after it is held, and a clone
	/// is not.
	#[crate::test]
	fn holds_its_subtree_and_no_clone() {
		let mut world = TemplatePlugin::world();
		let prefab = prefab(&mut world);
		let child = world.get::<Children>(prefab).unwrap()[0];
		Prefab::holds(&mut world, child).xpect_true();
		Prefab::hold(&mut world, prefab);
		Prefab::holds(&mut world, child).xpect_true();
		let target = world.spawn_empty().id();
		let clone =
			Prefab::clone_under(&mut world, prefab, target, ()).unwrap();
		let cloned = world.get::<Children>(clone.root).unwrap()[0];
		Prefab::holds(&mut world, cloned).xpect_false();
	}

	/// An authored `Disabled` is content: a held query skips it as it skips
	/// the held subtree, and a clone keeps it where the clone drops `Held`.
	#[crate::test]
	fn held_is_not_disabled() {
		let mut world = TemplatePlugin::world();
		let prefab = world.spawn(Prefab).id();
		let off = world
			.spawn((Name::new("off"), Disabled, ChildOf(prefab)))
			.id();
		Prefab::hold(&mut world, prefab);
		world.entity(prefab).contains::<Disabled>().xpect_false();
		world.query::<&Name>().iter(&world).count().xpect_eq(0);
		world.entity(off).contains::<Held>().xpect_true();
		let target = world.spawn_empty().id();
		let clone =
			Prefab::clone_under(&mut world, prefab, target, ()).unwrap();
		let child = world.entity(clone.root).get::<Children>().unwrap()[0];
		world.entity(child).contains::<Disabled>().xpect_true();
		world.entity(child).contains::<Held>().xpect_false();
	}

	/// An element's attributes are its own entities, outside the hierarchy:
	/// each is held and cloned with the element it is of, a bound one bound
	/// to its clone alone.
	#[crate::test]
	fn attributes_are_cloned() {
		let mut world = TemplatePlugin::world();
		let prefab = world.spawn((Prefab, Element::new("li"))).id();
		let attribute = world
			.spawn((
				AttributeOf::new(prefab),
				Attribute::new("class"),
				Value::Str("row".into()),
			))
			.id();
		Prefab::hold(&mut world, prefab);
		world.entity(attribute).contains::<Held>().xpect_true();
		let target = world.spawn_empty().id();
		let clones = [(); 2].map(|_| {
			Prefab::clone_under(&mut world, prefab, target, ())
				.unwrap()
				.root
		});
		for clone in clones {
			let attributes =
				world.entity(clone).get::<Attributes>().unwrap().to_vec();
			attributes.len().xpect_eq(1);
			(attributes[0] == attribute).xpect_false();
			let attribute = world.entity(attributes[0]);
			attribute.contains::<Held>().xpect_false();
			attribute
				.get::<Value>()
				.unwrap()
				.clone()
				.xpect_eq(Value::Str("row".into()));
		}
		// the prefab keeps its own
		world
			.entity(prefab)
			.get::<Attributes>()
			.unwrap()
			.len()
			.xpect_eq(1);
	}

	/// A prefab that filled its holder's slot, a `<template>` authored as a
	/// child of a template's tag, clones where it is cloned, never slotted
	/// again.
	#[crate::test]
	fn a_slotted_prefab_clones_unslotted() {
		let mut world = TemplatePlugin::world();
		let prefab = world.spawn((Prefab, SlotChild::default())).id();
		world.spawn((Name::new("a"), ChildOf(prefab)));
		Prefab::hold(&mut world, prefab);
		let target = world.spawn_empty().id();
		let clone =
			Prefab::clone_under(&mut world, prefab, target, ()).unwrap();
		world
			.entity(clone.root)
			.contains::<SlotChild>()
			.xpect_false();
	}

	/// A row a nested generator made under the prefab is not cloned.
	#[crate::test]
	fn derived_rows_are_left_out() {
		let mut world = World::new();
		let prefab = world.spawn(Prefab).id();
		world.spawn((Name::new("row"), Derived, ChildOf(prefab)));
		let target = world.spawn_empty().id();
		let clone =
			Prefab::clone_under(&mut world, prefab, target, ()).unwrap();
		world.entity(clone.root).get::<Children>().xpect_none();
	}
}
