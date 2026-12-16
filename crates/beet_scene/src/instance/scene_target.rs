//! [`SceneTarget`]: the scene that built an entity, and its key there.
use crate::prelude::*;
use beet_core::prelude::*;

/// A scene with an entity in it: what an editor is opened on.
#[derive(Debug, Clone, PartialEq, Eq, Component)]
pub struct SceneTarget {
	/// The document whose scene it is.
	pub document: FwdPath,
	/// The entity selected in it, `None` for the scene as a whole.
	pub entity: Option<EntityKey>,
}

impl SceneTarget {
	/// The scene of `document`, nothing selected.
	pub fn document(document: impl Into<FwdPath>) -> Self {
		Self {
			document: document.into(),
			entity: None,
		}
	}

	/// The scene that built `entity`, read from the activations: the one whose
	/// key map holds it, never the nearest ancestor rooting a scene, so a slot
	/// child sitting under a layout's clone is its page's. A row a list
	/// generated is the `<template>` entity it was cloned from, in the scene
	/// holding the list, or its own scene where the template holds an instance.
	///
	/// ## Errors
	/// Errors when no scene built `entity`, naming the snapshot that would
	/// make it one.
	pub fn of(world: &World, entity: Entity) -> Result<Self> {
		let mut next = Some(entity);
		while let Some(current) = next {
			if let Some(found) = Self::keyed(world, current) {
				return found.xok();
			}
			next = world.get::<PrefabSource>(current).map(|source| source.0);
		}
		bevybail!(
			"no scene built {entity}: a snapshot of it (`TemplateSaver`) is a \
			 scene of its own, which is how it is edited"
		)
	}

	/// The activation whose key map holds `entity`.
	fn keyed(world: &World, entity: Entity) -> Option<Self> {
		world
			.try_query::<&Activation>()?
			.iter(world)
			.find_map(|activation| {
				activation.keys.get_file_key(entity).map(|key| Self {
					document: activation.path.clone(),
					entity: Some(key.clone()),
				})
			})
	}

	/// The place of `entity`, a scoped address with no component: the scene
	/// a launch or a route activated (the entry, a layout, a page), then the
	/// chain of keys down to `entity`, each after the first entering the
	/// document an instance shows. A slot child is placed in the scene that
	/// wrote it, never through the instance it sits under, and a list's row
	/// has no place, its rows cloning one template.
	///
	/// ```text
	/// routes/index.md#0/Instance.0>0
	/// ```
	///
	/// ## Errors
	/// Errors when no scene built `entity`.
	pub fn place(world: &World, entity: Entity) -> Result<SceneAddress> {
		let Some(mut scene) = BuiltScene::holding(world, entity) else {
			bevybail!("no scene built {entity}, so it has no place");
		};
		let mut steps = vec![scene.key];
		while let Some(author) = scene.author {
			let Some(next) = BuiltScene::of_site(world, author, scene.site)
			else {
				bevybail!(
					"{} was built in `{}` under {author}, which records no \
					 scene keying it",
					scene.site,
					scene.path
				);
			};
			steps.insert(0, next.key.clone());
			scene = next;
		}
		SceneAddress::of_place(steps)
			.with_scene(DocPath::from(scene.path))
			.xok()
	}

	/// The place of `entity` within the scene activated at `site`, unscoped:
	/// its key there, or the chain of keys down to it through the instances
	/// that scene holds, as [`AddressTarget::resolve`] reads one back.
	///
	/// ## Errors
	/// Errors when no scene built `entity`, or the scene that did is not
	/// `site`'s nor one within it.
	pub fn place_within(
		world: &World,
		site: Entity,
		entity: Entity,
	) -> Result<SceneAddress> {
		let Some(mut scene) = BuiltScene::holding(world, entity) else {
			bevybail!("no scene built {entity}, so it has no place");
		};
		let mut steps = vec![scene.key.clone()];
		while scene.site != site {
			let Some(next) = scene.author.and_then(|author| {
				BuiltScene::of_site(world, author, scene.site)
			}) else {
				bevybail!(
					"{entity} was built in `{}`, which is not the scene \
					 activated at {site} nor one within it",
					scene.path
				);
			};
			steps.insert(0, next.key.clone());
			scene = next;
		}
		SceneAddress::of_place(steps).xok()
	}
}

impl SceneTarget {
	/// The site of the scene that built `entity`, the entity holding its
	/// [`Activation`] or [`TransientScene`], and its key there, `None` where
	/// no scene keys it.
	pub fn keyed_at(
		world: &World,
		entity: Entity,
	) -> Option<(Entity, EntityKey)> {
		BuiltScene::holding(world, entity).map(|scene| (scene.site, scene.key))
	}

	/// Keys `entity` as `key` in the scene built at `site`, so it has a place
	/// there as an entity its document wrote has, ie one a run spawned.
	///
	/// ## Errors
	/// Errors where `site` is gone or built no scene.
	pub fn insert_key(
		world: &mut World,
		site: Entity,
		key: &EntityKey,
		entity: Entity,
	) -> Result {
		let mut site_mut = world.get_entity_mut(site)?;
		if let Some(mut activation) = site_mut.get_mut::<Activation>() {
			activation.keys.insert(key, entity);
		} else if let Some(mut scene) = site_mut.get_mut::<TransientScene>() {
			scene.keys.insert(key, entity);
		} else {
			bevybail!("{site} built no scene to key `{key}` in");
		}
		Ok(())
	}

	/// The instances the scene built at `site` sits in, outermost first:
	/// each scene's document and the key of the instance in it entering the
	/// next, the last the instance `site` is, in the scene that authored it.
	/// Empty for a scene a launch or a route activated, the entry, a layout
	/// or a page. What a patch entering an instance is matched against: one
	/// rooted at the `i`th document whose place starts with the keys from
	/// the `i`th on reaches the scene built at `site`.
	pub fn chain(world: &World, site: Entity) -> Vec<(FwdPath, EntityKey)> {
		let mut chain = Vec::new();
		let mut next = world
			.get::<Activation>(site)
			.and_then(|activation| activation.author)
			.map(|author| (author, site));
		while let Some((author, entity)) = next {
			let Some(scene) = BuiltScene::of_site(world, author, entity) else {
				break;
			};
			next = scene.author.map(|above| (above, author));
			chain.insert(0, (scene.path, scene.key));
		}
		chain
	}
}

/// What the scenes running now say of a place, the inverse of
/// [`SceneTarget::place`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlaceState {
	/// A scene running has it.
	Present,
	/// The scene it starts in runs, and has it no longer.
	Missing,
	/// No scene running answers: the one it starts in is not, or an instance
	/// on the way has yet to load the document it shows.
	Unknown,
}

impl PlaceState {
	/// The state of the place `steps` reach from the scene of `document`,
	/// present where any copy running of it has it.
	pub fn of(world: &World, document: &DocPath, steps: &[EntityKey]) -> Self {
		let activated = world.try_query::<&Activation>().into_iter().flat_map(
			|mut query| {
				query
					.iter(world)
					.filter(|activation| activation.author.is_none())
					.map(|activation| (&activation.path, &activation.keys))
					.collect::<Vec<_>>()
			},
		);
		let pages = world.try_query::<&TransientScene>().into_iter().flat_map(
			|mut query| {
				query
					.iter(world)
					.map(|scene| (&scene.path, &scene.keys))
					.collect::<Vec<_>>()
			},
		);
		let states = activated
			.chain(pages)
			.filter(|(path, _)| DocPath::from(*path) == *document)
			.map(|(_, keys)| Self::within(world, keys, steps))
			.collect::<Vec<_>>();
		match states.as_slice() {
			[] => Self::Unknown,
			states if states.contains(&Self::Present) => Self::Present,
			states if states.contains(&Self::Unknown) => Self::Unknown,
			_ => Self::Missing,
		}
	}

	/// The state of `steps` from the scene keyed by `keys`
	/// ([`SceneKeys::reach`]).
	fn within(
		world: &World,
		keys: &TemplateEntityMap,
		steps: &[EntityKey],
	) -> Self {
		match steps {
			[] => Self::Present,
			steps => SceneKeys::reach(world, keys, steps)
				.map_or_else(|state| state, |_| Self::Present),
		}
	}
}

/// One step of a place: a scene, the entity it keys and the instance it was
/// activated at.
struct BuiltScene {
	/// The document whose scene it is.
	path: FwdPath,
	/// The entity's key in it.
	key: EntityKey,
	/// Where the scene was activated, its [`Activation`] or
	/// [`TransientScene`] on it.
	site: Entity,
	/// The instance of the document that authored this one, `None` for a
	/// scene a launch or a route activated.
	author: Option<Entity>,
}

impl BuiltScene {
	/// The scene whose key map holds `entity`, an activation's or a page's.
	fn holding(world: &World, entity: Entity) -> Option<Self> {
		let activated =
			world
				.try_query::<(Entity, &Activation)>()
				.and_then(|mut query| {
					query.iter(world).find_map(|(site, activation)| {
						Self::of_activation(site, activation, entity)
					})
				});
		activated.or_else(|| {
			world
				.try_query::<(Entity, &TransientScene)>()?
				.iter(world)
				.find_map(|(site, scene)| {
					scene.keys.get_file_key(entity).map(|key| Self {
						path: scene.path.clone(),
						key: key.clone(),
						site,
						author: None,
					})
				})
		})
	}

	/// The scene activated at `site`, keying `entity`.
	fn of_site(world: &World, site: Entity, entity: Entity) -> Option<Self> {
		let site_ref = world.get_entity(site).ok()?;
		if let Some(activation) = site_ref.get::<Activation>() {
			return Self::of_activation(site, activation, entity);
		}
		let scene = site_ref.get::<TransientScene>()?;
		Self {
			path: scene.path.clone(),
			key: scene.keys.get_file_key(entity)?.clone(),
			site,
			author: None,
		}
		.xsome()
	}

	fn of_activation(
		site: Entity,
		activation: &Activation,
		entity: Entity,
	) -> Option<Self> {
		Self {
			path: activation.path.clone(),
			key: activation.keys.get_file_key(entity)?.clone(),
			site,
			author: activation.author,
		}
		.xsome()
	}
}

#[cfg(all(test, feature = "compile", feature = "bsx"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	async fn load(documents: &[(&str, &str)]) -> (World, Entity) {
		let mut world =
			(AsyncPlugin, RecordPlugin, SceneStorePlugin).into_world();
		let store = BlobStore::temp();
		for (path, text) in documents {
			store
				.insert(&FwdPath::new(*path).unwrap(), text.to_string())
				.await
				.unwrap();
		}
		let root = world.spawn_empty().id();
		world
			.run_async_local_then(async move |world| {
				LinkedPackage::compile(
					&world,
					&store,
					&fwd_path!("main.bsx"),
					BlobCache::new(BlobStore::temp()),
				)
				.await?
				.build_entry(&world, root)
				.await
			})
			.await
			.unwrap();
		for _ in 0..3 {
			AsyncRunner::settle_async_tasks(&mut world).await;
			world.update_local();
		}
		(world, root)
	}

	fn element(world: &mut World, tag: &str) -> Vec<Entity> {
		world
			.query::<(Entity, &Element)>()
			.iter(world)
			.filter(|(_, element)| element.tag() == tag)
			.map(|(entity, _)| entity)
			.collect()
	}

	/// The scene that built an entity, a slot child its page's though it sits
	/// under the layout, and a generated row the `<template>` entity it was
	/// cloned from; an entity no scene built is refused naming the snapshot.
	#[beet_core::test]
	async fn resolves_the_scene_that_built_an_entity() {
		let (mut world, _) = load(&[
			("Layout.bsx", "<article><nav/><slot/></article>"),
			(
				"main.bsx",
				r#"<main><Instance document="./Layout"><p>page</p></Instance><ul {Record{value: {items: [1, 2]}}} bx:for="items"><li/></ul></main>"#,
			),
		])
		.await;
		let nav = element(&mut world, "nav")[0];
		SceneTarget::of(&world, nav)
			.unwrap()
			.document
			.as_str()
			.xpect_eq("Layout.bsx");
		let page = element(&mut world, "p")[0];
		SceneTarget::of(&world, page)
			.unwrap()
			.document
			.as_str()
			.xpect_eq("main.bsx");
		let rows = element(&mut world, "li");
		rows.len().xpect_greater_or_equal_to(2);
		let targets = rows
			.iter()
			.map(|row| SceneTarget::of(&world, *row).unwrap())
			.collect::<Vec<_>>();
		targets[0].document.as_str().xpect_eq("main.bsx");
		targets
			.iter()
			.all(|target| *target == targets[0])
			.xpect_true();
		let stray = world.spawn_empty().id();
		SceneTarget::of(&world, stray)
			.unwrap_err()
			.to_string()
			.xpect_contains("snapshot");
	}
}
