//! Asset deferral for the template substrate, behind the `bevy_asset` feature.
//!
//! An asset handle is a templated value: the template is the asset path, and
//! building it resolves the path to a [`Handle`] through the [`AssetServer`].
//! This is the canonical example of why a [`Template`] carries world context.
//!
//! [`Ready`] itself is core and fires immediately when nothing is pending
//! (see the lifecycle). What this feature adds is the deferral: an asset
//! produced anywhere in a subtree registers a pending dependency on the template
//! root, and [`drain_loaded_assets`] resolves it when the asset finishes loading,
//! firing [`Ready`] only once every tracked asset has settled.
//!
//! Removing the feature leaves a fully functional asset-free substrate: the
//! no_std core representation, walker, and value-slot serde never reference an
//! asset type.

use crate::prelude::*;
use bevy::asset::Asset;
use bevy::asset::AssetServer;
use bevy::asset::Handle;
use bevy::asset::RecursiveDependencyLoadState;
use bevy::asset::UntypedHandle;
use bevy::ecs::system::SystemParam;
use bevy::ecs::template::Template;
use bevy::ecs::template::TemplateContext;

/// A [`Template`] that resolves an asset path to a strong [`Handle`] and defers
/// [`Ready`] until the asset (and its dependencies) finish loading.
///
/// Build loads the handle, then registers a pending dependency on the template
/// root, tracked by [`PendingAssets`] and drained by [`drain_loaded_assets`].
pub struct AssetLoadTemplate<A: Asset> {
	/// The asset path to load.
	pub path: SmolStr,
	_marker: core::marker::PhantomData<fn() -> A>,
}

impl<A: Asset> AssetLoadTemplate<A> {
	/// A template that loads the asset at `path`.
	pub fn new(path: impl Into<SmolStr>) -> Self {
		Self {
			path: path.into(),
			_marker: core::marker::PhantomData,
		}
	}
}

impl<A: Asset> Template for AssetLoadTemplate<A> {
	type Output = Handle<A>;

	/// Loads the handle and registers it as a pending dependency on the root.
	fn build_template(&self, cx: &mut TemplateContext) -> Result<Handle<A>> {
		let handle = cx
			.entity
			.resource::<AssetServer>()
			.load::<A>(self.path.to_string());

		let entity_id = cx.entity.id();
		// SAFETY: only used to register the pending dependency on the root.
		let world = unsafe { cx.entity.world_mut() };
		// an asset gates readiness, not tree structure: passive. The park falls
		// back to this entity if no surrounding template build set a root.
		let guard = TemplatePending::park(
			world,
			entity_id,
			PendingKind::Passive,
			format!("asset `{}`", self.path),
		);
		// keep a strong handle alongside the guard so the load is not cancelled
		// by the handle returned here being dropped before the asset finishes.
		world
			.entity_mut(guard.root())
			.entry::<PendingAssets>()
			.or_default()
			.get_mut()
			.push(handle.clone().untyped(), guard);

		Ok(handle)
	}

	fn clone_template(&self) -> Self {
		Self {
			path: self.path.clone(),
			_marker: core::marker::PhantomData,
		}
	}
}

/// A [`SystemParam`] for loading assets from inside a `#[template(system)]`, so
/// the load defers [`Ready`] until the asset finishes loading. The
/// system-side counterpart of [`AssetLoadTemplate`].
///
/// A raw `asset_server.load(..)` inside a template mints a handle but lets
/// `Ready` fire immediately; `BuildAssets::load` parks a pending
/// dependency on the build root instead, so behaviors never run before their
/// assets exist.
#[derive(SystemParam)]
pub struct BuildAssets<'w, 's> {
	server: Res<'w, AssetServer>,
	build_root: Option<Res<'w, TemplateBuildRoot>>,
	commands: Commands<'w, 's>,
}

impl BuildAssets<'_, '_> {
	/// Load the asset at `path`, registering it as a pending dependency on the
	/// current template build root so `Ready` defers until it loads.
	///
	/// Outside a template build (no [`TemplateBuildRoot`]) it loads without
	/// deferral, like a plain `asset_server.load`.
	pub fn load<A: Asset>(&mut self, path: impl Into<String>) -> Handle<A> {
		let path = path.into();
		let label = format!("asset `{path}`");
		let handle = self.server.load::<A>(path);
		let Some(root) = self.build_root.as_deref().map(|root| **root) else {
			return handle;
		};
		// register synchronously (the queue drains in `with_state::apply`, before
		// the build's `TemplatePending::drain_dependencies`), keeping a strong handle so the
		// load is not cancelled before it settles.
		let untyped = handle.clone().untyped();
		self.commands.queue(move |world: &mut World| {
			let guard = TemplatePending::park_on(
				world,
				root,
				PendingKind::Passive,
				label,
			);
			world
				.entity_mut(root)
				.entry::<PendingAssets>()
				.or_default()
				.get_mut()
				.push(untyped, guard);
		});
		handle
	}
}

/// Tracks the outstanding asset dependencies registered on a template root: each
/// pairs a strong asset handle (kept alive so the load is not cancelled) with the
/// [`PendingGuard`] it parked on [`TemplatePending`]. Dropping the component (a
/// despawned root) resolves every guard through the sweep.
#[derive(Debug, Default, Component)]
pub struct PendingAssets(Vec<(UntypedHandle, PendingGuard)>);

impl PendingAssets {
	/// Track a strong handle against the [`PendingGuard`] it parked on the root.
	fn push(&mut self, handle: UntypedHandle, guard: PendingGuard) {
		self.0.push((handle, guard));
	}
}

/// Registers [`drain_loaded_assets`] so a deferred asset load (via
/// [`AssetLoadTemplate`] or [`BuildAssets`]) resolves once the asset finishes
/// loading. Add to any running world whose templates load assets.
#[derive(Default)]
pub struct AssetTemplatePlugin;

impl Plugin for AssetTemplatePlugin {
	fn build(&self, app: &mut App) {
		app.add_systems(Update, drain_loaded_assets);
		#[cfg(feature = "bevy_world_serialization")]
		app.add_plugins(SceneReadyPlugin);
	}
}

/// Resolves loaded (or failed) tracked assets and drains the root's pending set.
///
/// Each frame, for every root with outstanding [`PendingAssets`], an asset whose
/// recursive dependency load state is settled (loaded or failed) is resolved,
/// firing [`Ready`] once the root's whole set drains.
fn drain_loaded_assets(world: &mut World) {
	let roots = world
		.query_filtered::<Entity, With<PendingAssets>>()
		.iter(world)
		.collect::<Vec<_>>();

	for root in roots {
		// partition tracked assets into settled (to resolve) and still pending.
		let asset_server = world.resource::<AssetServer>().clone();
		let pending = core::mem::take(
			&mut world.entity_mut(root).get_mut::<PendingAssets>().unwrap().0,
		);
		let mut settled = Vec::new();
		let mut still_pending = Vec::new();
		for (handle, guard) in pending {
			match asset_server.get_recursive_dependency_load_state(handle.id())
			{
				Some(RecursiveDependencyLoadState::Loaded)
				| Some(RecursiveDependencyLoadState::Failed(_)) => {
					settled.push(guard);
				}
				_ => still_pending.push((handle, guard)),
			}
		}

		world.entity_mut(root).get_mut::<PendingAssets>().unwrap().0 =
			still_pending;
		for guard in settled {
			guard.resolve(world);
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use bevy::asset::AssetApp;
	use bevy::asset::AssetPlugin;
	use bevy::asset::io::AssetSourceBuilder;
	use bevy::asset::io::AssetSourceId;
	use bevy::asset::io::memory::Dir;
	use bevy::asset::io::memory::MemoryAssetReader;

	/// A trivial loadable asset backed by a UTF-8 source file.
	#[derive(Asset, TypePath, Debug)]
	struct TextAsset(#[allow(dead_code)] String);

	#[derive(Default, TypePath)]
	struct TextLoader;
	impl bevy::asset::AssetLoader for TextLoader {
		type Asset = TextAsset;
		type Settings = ();
		type Error = std::io::Error;
		async fn load(
			&self,
			reader: &mut dyn bevy::asset::io::Reader,
			_settings: &(),
			_load_context: &mut bevy::asset::LoadContext<'_>,
		) -> std::result::Result<TextAsset, std::io::Error> {
			let mut bytes = Vec::new();
			bevy::asset::io::Reader::read_to_end(reader, &mut bytes).await?;
			Ok(TextAsset(String::from_utf8_lossy(&bytes).into_owned()))
		}
		fn extensions(&self) -> &[&str] { &["txt"] }
	}

	/// An `App` with an in-memory asset source holding one `hello.txt`.
	fn asset_app() -> App {
		let dir = Dir::default();
		dir.insert_asset_text(std::path::Path::new("hello.txt"), "hi");

		let mut app = App::new();
		app.add_plugins((MinimalPlugins, TemplatePlugin));
		app.register_asset_source(
			AssetSourceId::Default,
			AssetSourceBuilder::new(move || {
				Box::new(MemoryAssetReader { root: dir.clone() })
			}),
		);
		app.add_plugins(AssetPlugin::default());
		app.init_asset::<TextAsset>();
		app.register_asset_loader(TextLoader);
		app.add_systems(Update, drain_loaded_assets);
		app
	}

	#[crate::test(timeout_ms = 5000)]
	async fn defers_load_until_asset_loaded() {
		let mut app = asset_app();
		let world = app.world_mut();

		let load_state = Store::new(None);
		let ls = load_state.clone();
		world.add_observer(
			move |ev: On<Ready>, errors: Query<(), With<TemplateError>>| {
				ls.set(Some(errors.contains(ev.entity)))
			},
		);

		// a template that loads the asset, deferring Ready.
		let root = world
			.spawn_template(bevy::ecs::template::template(
				|cx: &mut TemplateContext| {
					AssetLoadTemplate::<TextAsset>::new("hello.txt")
						.build_template(cx)?;
					OK
				},
			))
			.unwrap()
			.id();

		// Ready has not fired: the asset is still pending.
		load_state.get().xpect_none();
		app.world()
			.entity(root)
			.contains::<PendingAssets>()
			.xpect_true();

		// pump frames until the asset loads and the pending set drains; `update_until`
		// ticks the async runtime between frames so the in-memory IO task progresses.
		app_ext::update_until(&mut app, |_world| load_state.get().is_some())
			.await
			.xpect_true();
		// Ready fired, no error, once the asset finished loading.
		load_state.get().xpect_eq(Some(false));
	}

	/// `BuildAssets::load` (the system-side helper) parks the load as a pending
	/// dependency on the build root, so `Ready` defers. The full
	/// load-then-fire cycle is covered by [`defers_load_until_asset_loaded`];
	/// both drain through the same [`drain_loaded_assets`].
	#[crate::test]
	fn build_assets_defers_load() {
		let mut app = asset_app();
		let world = app.world_mut();

		let fired = Store::new(false);
		let f = fired.clone();
		world.add_observer(move |_: On<Ready>| f.set(true));

		// a `#[template(system)]`-style build that loads through `BuildAssets`.
		let root = world
			.spawn_template(SystemTemplate::<BuildAssets, _, _>::new(
				|_entity, mut assets: BuildAssets| {
					assets.load::<TextAsset>("hello.txt");
					Snippet::from_bundle(()).xok()
				},
			))
			.unwrap()
			.id();

		// Ready deferred: the asset is parked pending on the build root.
		fired.get().xpect_false();
		app.world()
			.entity(root)
			.contains::<PendingAssets>()
			.xpect_true();
	}
}

/// Defers a template's [`Ready`] until a [`WorldAssetRoot`] it builds has
/// spawned its entities.
///
/// A `WorldAssetRoot` (eg a glb world scene) spawns its children
/// asynchronously, so there is a window where the root exists but its
/// players, colliders etc do not. This plugin parks a pending dependency on
/// the build root when the `WorldAssetRoot` is built, and resolves it on the
/// scene's [`WorldInstanceReady`], triggering [`WorldSceneSpawned`] first so a
/// plugin readies the spawned entities before any load verb runs. Mirrors the
/// asset deferral ([`AssetLoadTemplate`]/[`drain_loaded_assets`]), gating on a
/// real signal rather than a per-frame heuristic. Added by
/// [`AssetTemplatePlugin`].
///
/// [`WorldAssetRoot`]: bevy::world_serialization::WorldAssetRoot
/// [`WorldInstanceReady`]: bevy::world_serialization::WorldInstanceReady
#[cfg(feature = "bevy_world_serialization")]
#[derive(Default)]
pub struct SceneReadyPlugin;

#[cfg(feature = "bevy_world_serialization")]
impl Plugin for SceneReadyPlugin {
	fn build(&self, app: &mut App) {
		app.add_observer(register_pending_scene)
			.add_observer(resolve_pending_scene);
	}
}

/// A built `WorldAssetRoot` spawned its entities, triggered on it before its
/// template's [`Ready`] can resolve, so an observer readies the spawned
/// entities first, ie `beet_spatial` setting up their animation players.
#[cfg(feature = "bevy_world_serialization")]
#[derive(Debug, Clone, EntityEvent)]
pub struct WorldSceneSpawned {
	/// The `WorldAssetRoot` whose entities spawned.
	pub entity: Entity,
}

/// On a `WorldAssetRoot` added during a template build, park a
/// [`PendingDependency`] on the entity (its guard on the build root), so
/// `Ready` waits for the scene to spawn; a despawned scene resolves it
/// implicitly. A `WorldAssetRoot` added outside a build gates nothing.
#[cfg(feature = "bevy_world_serialization")]
fn register_pending_scene(
	add: On<Add<bevy::world_serialization::WorldAssetRoot>>,
	build_root: Option<Res<TemplateBuildRoot>>,
	mut commands: Commands,
) {
	let Some(build_root) = build_root else {
		return;
	};
	let entity = add.entity;
	let root = **build_root;
	// register before this build's `TemplatePending::drain_dependencies`: the
	// queue drains at the next world sync, ahead of the root's synchronous drain.
	commands.queue(move |world: &mut World| {
		let guard = TemplatePending::park_on(
			world,
			root,
			PendingKind::Passive,
			format!("scene spawn on {entity}"),
		);
		let Ok(mut entity_mut) = world.get_entity_mut(entity) else {
			// scene entity gone before the command ran: the dropped guard
			// resolves through the sweep.
			return;
		};
		entity_mut.insert(PendingDependency::new(guard));
	});
}

/// On a scene's `WorldInstanceReady`, trigger [`WorldSceneSpawned`] (whose
/// observers' commands apply with the trigger) then remove the entity's
/// [`PendingDependency`], which resolves it, firing [`Ready`] once nothing
/// else is pending on the root.
#[cfg(feature = "bevy_world_serialization")]
fn resolve_pending_scene(
	ready: On<bevy::world_serialization::WorldInstanceReady>,
	pending: Query<(), With<PendingDependency>>,
	mut commands: Commands,
) {
	let entity = ready.entity;
	if !pending.contains(entity) {
		return;
	}
	commands.queue(move |world: &mut World| {
		world.trigger(WorldSceneSpawned { entity });
		world.entity_mut(entity).remove::<PendingDependency>();
	});
}

#[cfg(test)]
#[cfg(feature = "bevy_world_serialization")]
mod scene_ready_test {
	use crate::prelude::*;
	use bevy::asset::AssetPlugin;
	use bevy::asset::Assets;
	use bevy::world_serialization::WorldAsset;
	use bevy::world_serialization::WorldAssetRoot;
	use bevy::world_serialization::WorldSerializationPlugin;

	/// A template building a `WorldAssetRoot` fires `Ready` only once the
	/// scene spawned, after `WorldSceneSpawned`.
	#[crate::test]
	async fn defers_ready_until_scene_spawned() {
		let mut app = App::new();
		app.add_plugins((
			MinimalPlugins,
			AssetPlugin::default(),
			WorldSerializationPlugin,
			TemplatePlugin,
			AssetTemplatePlugin,
		));

		let order = Store::<Vec<&'static str>>::default();
		let spawned = order.clone();
		app.world_mut()
			.add_observer(move |_: On<WorldSceneSpawned>| {
				spawned.push("spawned")
			});
		let ready = order.clone();
		app.world_mut()
			.add_observer(move |_: On<Ready>| ready.push("ready"));

		// a minimal world scene asset, added directly so it is available at once
		let mut asset_world = World::new();
		asset_world.spawn_empty();
		let handle = app
			.world_mut()
			.resource_mut::<Assets<WorldAsset>>()
			.add(WorldAsset::new(asset_world));

		app.world_mut()
			.spawn_template(Snippet::from_bundle(WorldAssetRoot(handle)))
			.unwrap();
		// deferred: the scene has not spawned yet
		order.get().xpect_empty();

		// `Ready` sweeps the subtree, the scene's spawned entities included
		app_ext::update_until(&mut app, |_world| {
			order.get().contains(&"ready")
		})
		.await
		.xpect_true();
		order.get().first().copied().xpect_eq(Some("spawned"));
	}
}
