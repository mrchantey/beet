//! [`BuildScope`]: the ambient state a build runs in, captured as a deferred
//! build parks so it resumes inside it.
use crate::prelude::*;
use alloc::sync::Arc;

/// The ambient state a build runs in, ie a router's request context, a
/// resource set only for the synchronous length of the build that reads it.
///
/// A build deferred past an async load, ie an [`Instance`] whose document
/// is read, resumes long after that resource is gone, so it captures the
/// scope as it parks ([`Self::capture`]) and builds inside it
/// ([`Self::enter`]): what it builds reads what the build it was parked by
/// read. A crate whose builds read such state installs a
/// [`BuildScopeLayer`] for it, `app.install(BuildScope::layer::<RequestScope>())`.
#[derive(Clone, Default)]
pub struct BuildScope(Vec<Arc<dyn ErasedLayer>>);

impl core::fmt::Debug for BuildScope {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_tuple("BuildScope").field(&self.0.len()).finish()
	}
}

/// One kind of ambient state a [`BuildScope`] captures and restores.
pub trait BuildScopeLayer: 'static + Send + Sync + Sized {
	/// The state `world` holds for the build running now, `None` for none.
	fn capture(world: &World) -> Option<Self>;
	/// Restore the state for a resumed build.
	fn enter(&self, world: &mut World);
	/// Undo [`Self::enter`] once the resumed build ends.
	fn exit(&self, world: &mut World);
}

impl BuildScope {
	/// Capture every installed layer's state in `world`, for a build parking
	/// now to resume in.
	pub fn capture(world: &World) -> Self {
		world
			.get_resource::<BuildScopeLayers>()
			.into_iter()
			.flat_map(|layers| layers.0.iter())
			.filter_map(|capture| capture(world))
			.collect::<Vec<_>>()
			.xmap(Self)
	}

	/// Run `func` with the captured state restored, undoing it after.
	pub fn enter<O>(
		&self,
		world: &mut World,
		func: impl FnOnce(&mut World) -> O,
	) -> O {
		for layer in &self.0 {
			layer.enter(world);
		}
		let out = func(world);
		for layer in self.0.iter().rev() {
			layer.exit(world);
		}
		out
	}

	/// Install `T`, so every scope captured from then on captures it.
	pub fn layer<T: BuildScopeLayer>() -> impl Installer {
		|app: &mut App| {
			app.world_mut()
				.get_resource_or_init::<BuildScopeLayers>()
				.0
				.push(|world| {
					T::capture(world)
						.map(|layer| Arc::new(layer) as Arc<dyn ErasedLayer>)
				});
		}
	}
}

/// How each installed [`BuildScopeLayer`] is captured.
#[derive(Default, Resource)]
struct BuildScopeLayers(Vec<fn(&World) -> Option<Arc<dyn ErasedLayer>>>);

/// A [`BuildScopeLayer`] behind a trait object.
trait ErasedLayer: 'static + Send + Sync {
	fn enter(&self, world: &mut World);
	fn exit(&self, world: &mut World);
}

impl<T: BuildScopeLayer> ErasedLayer for T {
	fn enter(&self, world: &mut World) { BuildScopeLayer::enter(self, world) }
	fn exit(&self, world: &mut World) { BuildScopeLayer::exit(self, world) }
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// A resource set only while a build runs.
	#[derive(Debug, Clone, PartialEq, Resource)]
	struct Ambient(u32);

	impl BuildScopeLayer for Ambient {
		fn capture(world: &World) -> Option<Self> {
			world.get_resource::<Self>().cloned()
		}
		fn enter(&self, world: &mut World) {
			world.insert_resource(self.clone());
		}
		fn exit(&self, world: &mut World) { world.remove_resource::<Self>(); }
	}

	#[crate::test]
	fn resumes_in_what_it_captured() {
		let mut app = App::new();
		app.install(BuildScope::layer::<Ambient>());
		let world = app.world_mut();
		world.insert_resource(Ambient(7));
		let scope = BuildScope::capture(world);
		world.remove_resource::<Ambient>();
		scope
			.enter(world, |world| world.get_resource::<Ambient>().cloned())
			.xpect_eq(Some(Ambient(7)));
		world.get_resource::<Ambient>().xpect_none();
		BuildScope::capture(world)
			.enter(world, |world| world.get_resource::<Ambient>().cloned())
			.xpect_none();
	}
}
