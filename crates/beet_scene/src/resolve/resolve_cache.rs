//! [`ResolveCache`]: a resolved scene kept under the content ids of its
//! inputs.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use bevy::ecs::reflect::AppTypeRegistry;

/// The [`ResolvedScene`]s this world was last asked for, each under its
/// scene's cid and the cids of the patches laid over it (design item 134), so
/// nothing in use is resolved again until the scene or one of its patches
/// moves. A cid names its content, so an entry never goes stale, it only stops
/// being asked for: the one asked for longest ago is let go past
/// [`MAX`](Self::MAX), and resolved again should it be asked for.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_scene::prelude::*;
/// let body = SceneBody::root(EntityBody::default());
/// let scene = Cid::raw(b"the scene's body");
/// let mut cache = ResolveCache::default();
/// cache.resolve(&scene, &body, &[], default());
/// cache.resolve(&scene, &body, &[], default());
/// (cache.resolves(), cache.hits()).xpect_eq((1, 1));
/// ```
#[derive(Debug, Default, Resource, Get)]
pub struct ResolveCache {
	/// Each resolve by its [`shown`](Self::shown) cid, the last asked for last.
	#[get(skip)]
	resolved: Vec<(Cid, Arc<ResolvedScene>)>,
	/// How many resolves ran.
	#[get(copy)]
	resolves: usize,
	/// How many asks were answered from the cache.
	#[get(copy)]
	hits: usize,
}

impl ResolveCache {
	/// How many resolves are held, each a whole scene: what a page being
	/// edited goes back and forth between, never every step it took.
	pub const MAX: usize = 32;

	/// The content id of `scene` with `layers` laid over it, a function of
	/// the scene's cid and each patch's: `scene` itself where no layer holds
	/// a patch, so an unpatched scene is named by its body as it always
	/// was, and what an instance shows moves exactly when an input does.
	pub fn shown(scene: &Cid, layers: &[Vec<ScenePatch>]) -> Cid {
		if layers.iter().all(Vec::is_empty) {
			return scene.clone();
		}
		let patches = layers
			.iter()
			.map(|patches| {
				patches
					.iter()
					.map(|patch| Value::str(patch.cid().to_string()))
					.collect::<Vec<_>>()
					.xmap(Value::from)
			})
			.collect::<Vec<_>>();
		value!({ "scene": scene.to_string(), "patches": Value::from(patches) })
			.dag_cbor_cid()
			.unwrap_or_else(|_| scene.clone())
	}

	/// [`resolve`](Self::resolve) through `world`'s cache, each patch's
	/// schema read from its type registry and schemas.
	pub fn resolve_in(
		world: &mut World,
		scene: &Cid,
		body: &SceneBody,
		layers: &[Vec<ScenePatch>],
	) -> Arc<ResolvedScene> {
		world.init_resource::<Self>();
		world.init_resource::<SchemaRegistry>();
		world.resource_scope::<Self, _>(|world, mut cache| {
			let types = world.resource::<AppTypeRegistry>().read();
			let schemas = world.resource::<SchemaRegistry>();
			cache.resolve(
				scene,
				body,
				layers,
				SchemaResolver::new(schemas, &types),
			)
		})
	}

	/// `body`, the scene `scene` names, with `layers` laid over it
	/// ([`ResolvedScene::resolve`]), resolved only when this cache holds no
	/// resolve of those inputs.
	pub fn resolve(
		&mut self,
		scene: &Cid,
		body: &SceneBody,
		layers: &[Vec<ScenePatch>],
		resolver: SchemaResolver,
	) -> Arc<ResolvedScene> {
		let key = Self::shown(scene, layers);
		let held = self.resolved.iter().position(|(held, _)| held == &key);
		let resolved = match held {
			Some(index) => {
				self.hits += 1;
				self.resolved.remove(index).1
			}
			None => {
				self.resolves += 1;
				if self.resolved.len() == Self::MAX {
					self.resolved.remove(0);
				}
				Arc::new(ResolvedScene::resolve(body.clone(), layers, resolver))
			}
		};
		self.resolved.push((key, resolved.clone()));
		resolved
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	fn hue(hue: u32) -> ScenePatch {
		ScenePatch::parse(
			"main.bsx#org.beet.ui#theme",
			PatchOp::Set(value!({ "hue": hue })),
		)
		.unwrap()
	}

	#[beet_core::test]
	fn resolves_again_only_when_an_input_moves() {
		let body = SceneBody::root(default());
		let scene = Cid::raw(b"one");
		let mut cache = ResolveCache::default();
		let mut ask = |scene: &Cid, layers: &[Vec<ScenePatch>]| {
			cache.resolve(scene, &body, layers, default());
			(cache.resolves(), cache.hits())
		};
		ask(&scene, &[vec![hue(1)]]).xpect_eq((1, 0));
		ask(&scene, &[vec![hue(1)]]).xpect_eq((1, 1));
		// a patch moved
		ask(&scene, &[vec![hue(2)]]).xpect_eq((2, 1));
		// the scene moved
		ask(&Cid::raw(b"two"), &[vec![hue(2)]]).xpect_eq((3, 1));
		// a patch in a layer of its own is another input
		ask(&scene, &[vec![], vec![hue(2)]]).xpect_eq((4, 1));
		ask(&scene, &[vec![hue(2)]]).xpect_eq((4, 2));
	}

	/// A scene edited all day is held as the few versions last asked for, and
	/// one asked for throughout is never let go.
	#[beet_core::test]
	fn holds_the_last_asked_for() {
		let body = SceneBody::root(default());
		let scene = Cid::raw(b"one");
		let mut cache = ResolveCache::default();
		let mut ask = |index: u32| {
			cache.resolve(&scene, &body, &[vec![hue(index)]], default());
			(cache.resolved.len(), cache.resolves())
		};
		for index in 1..=200 {
			ask(index);
			ask(0);
		}
		ask(0).xpect_eq((ResolveCache::MAX, 201));
		// let go long since, so resolved again
		ask(1).xpect_eq((ResolveCache::MAX, 202));
	}
}
