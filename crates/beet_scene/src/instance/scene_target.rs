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
}

#[cfg(all(test, feature = "compile", feature = "bsx"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	async fn load(documents: &[(&str, &str)]) -> (World, Entity) {
		let mut world =
			(AsyncPlugin, DocumentPlugin, SceneStorePlugin).into_world();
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
				r#"<main><Instance document="./Layout"><p>page</p></Instance><ul {Document({items: [1, 2]})} bx:for="items"><li/></ul></main>"#,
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
