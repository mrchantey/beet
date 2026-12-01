//! [`ReloadCheck`]: whether a document leaves the world as it found it once
//! its use is despawned.
use crate::prelude::*;
use alloc::collections::BTreeMap;
use alloc::collections::BTreeSet;
use beet_core::prelude::*;

/// A world as two loads compare it: how many entities hold each set of
/// components, and which resources it holds.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct WorldRecord {
	/// Entity count per archetype, each named by its components' short type
	/// paths, sorted.
	archetypes: BTreeMap<Vec<SmolStr>, usize>,
	/// Every resource, by its short type path.
	resources: BTreeSet<SmolStr>,
}

impl WorldRecord {
	/// The record of `world` as it stands.
	pub fn of(world: &World) -> Self {
		let name = |id| {
			world
				.components()
				.get_info(id)
				.map(|info| TypeName::new(info.name().to_string()).short())
				.unwrap_or_else(|| SmolStr::from(format!("{id:?}")))
		};
		let mut archetypes = BTreeMap::<Vec<SmolStr>, usize>::new();
		for archetype in world
			.archetypes()
			.iter()
			.filter(|archetype| !archetype.is_empty())
		{
			let mut components = archetype
				.components()
				.iter()
				.map(|id| name(*id))
				.collect::<Vec<_>>();
			components.sort();
			*archetypes.entry(components).or_default() +=
				archetype.len() as usize;
		}
		let resources =
			world.iter_resources().map(|(id, _, _)| name(id)).collect();
		Self {
			archetypes,
			resources,
		}
	}

	/// What `self` holds beyond `earlier`, one line each: more entities of an
	/// archetype, or a resource `earlier` lacked. Empty when nothing
	/// accumulated.
	pub fn accumulated(&self, earlier: &Self) -> Vec<String> {
		let entities =
			self.archetypes.iter().filter_map(|(components, count)| {
				let before =
					earlier.archetypes.get(components).copied().unwrap_or(0);
				(*count > before).then(|| {
					format!(
						"{} more {} holding ({})",
						count - before,
						if count - before == 1 {
							"entity"
						} else {
							"entities"
						},
						components.join(", ")
					)
				})
			});
		let resources = self
			.resources
			.difference(&earlier.resources)
			.map(|resource| format!("the resource {resource}"));
		entities.chain(resources).collect()
	}
}

/// Whether a document stays inside its subtree: load it and despawn it, twice,
/// and compare the world after each. Setup that happens once passes, and
/// anything that accumulates, an entity spawned outside the use, an observer
/// left behind, a resource written, is what grew.
///
/// A validation step of its own, run by `beet check` over every document of a
/// package in a runtime that can run them, after a compile and never as part
/// of a load: each document loaded as the runtime loads it, a live use
/// reloaded in place ([`reload_use`](Self::reload_use)) and a page rendered
/// through its route.
pub struct ReloadCheck;

impl ReloadCheck {
	/// Run `cycle`, one load of a document and its despawn, twice, answering
	/// what the second left beyond the first ([`WorldRecord::accumulated`]),
	/// empty for a document that stays inside its subtree.
	///
	/// ## Errors
	/// Errors when a cycle does.
	pub async fn run<Fut>(
		world: &AsyncWorld,
		mut cycle: impl FnMut() -> Fut,
	) -> Result<Vec<String>>
	where
		Fut: Future<Output = Result>,
	{
		let mut records = Vec::new();
		for _ in 0..2 {
			cycle().await?;
			TemplatePending::settle(world).await;
			let record = world
				.with(|world: &mut World| {
					world.flush();
					WorldRecord::of(world)
				})
				.await;
			records.push(record);
		}
		records[1].accumulated(&records[0]).xok()
	}

	/// [`run`](Self::run) over the live use at `site`, reloaded in place on
	/// the scene it shows, as an edit to its document reloads it.
	///
	/// ## Errors
	/// Errors when `site` records no activation or its scene does not build.
	pub async fn reload_use(
		world: &AsyncWorld,
		site: Entity,
	) -> Result<Vec<String>> {
		Self::run(world, || async move {
			world
				.with(move |world: &mut World| -> Result {
					let activation =
						world.get::<Activation>(site).ok_or_else(|| {
							bevyhow!("{site} records no activation")
						})?;
					let prefab = world
						.resource::<PrefabCache>()
						.get(&activation.path, &activation.cid)
						.ok_or_else(|| {
							bevyhow!("`{}` is not held", activation.path)
						})?;
					Activation::reload(world, site, prefab).map(|_| ())
				})
				.await
		})
		.await
	}

	/// Every live use at or below `root` but the entry, which a reload stands
	/// up afresh rather than in place: its use site and document.
	pub fn live_uses(
		world: &mut World,
		root: Entity,
	) -> Vec<(Entity, FwdPath)> {
		world
			.entity_mut(root)
			.iter_descendants_inclusive()
			.into_iter()
			.filter_map(|entity| {
				let activation = world.get::<Activation>(entity)?;
				(activation.root != entity)
					.then(|| (entity, activation.path.clone()))
			})
			.collect()
	}
}

#[cfg(all(test, feature = "compile", feature = "bsx"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// Spawns a stray entity at the world's root each time it is built.
	#[derive(Debug, Default, Clone, Component, Reflect)]
	#[reflect(Component, Default)]
	#[component(on_add = hook_ext::entity_hook(|entity| {
		entity.commands().spawn(Stray);
	}))]
	struct Leaky;

	/// What [`Leaky`] leaves behind.
	#[derive(Debug, Default, Component)]
	struct Stray;

	/// A clean use leaves nothing when reloaded, and one whose builder spawns
	/// outside its subtree is named with what it left.
	#[beet_core::test]
	async fn names_a_use_reaching_outside_its_subtree() {
		let mut world =
			(AsyncPlugin, DocumentPlugin, SceneStorePlugin).into_world();
		world
			.resource::<AppTypeRegistry>()
			.write()
			.register::<Leaky>();
		let store = BlobStore::temp();
		for (path, text) in [
			(
				"Clean.bsx",
				r#"<section {Document({count: 0})}><p>clean</p></section>"#,
			),
			("Leaks.bsx", "<section {Leaky}/>"),
			(
				"main.bsx",
				r#"<main><Instance document="./Clean"/><Instance document="./Leaks"/></main>"#,
			),
		] {
			store
				.insert(&FwdPath::new(path).unwrap(), text)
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
		AsyncRunner::settle_async_tasks(&mut world).await;
		let uses = ReloadCheck::live_uses(&mut world, root);
		uses.len().xpect_eq(2);
		let mut found = HashMap::<String, Vec<String>>::default();
		for (site, path) in uses {
			let accumulated = world
				.run_async_local_then(async move |world| {
					ReloadCheck::reload_use(&world, site).await
				})
				.await
				.unwrap();
			found.insert(path.to_string(), accumulated);
		}
		found["Clean.bsx"].clone().xpect_empty();
		found["Leaks.bsx"]
			.clone()
			.xpect_eq(vec!["1 more entity holding (Stray)".to_string()]);
	}
}
