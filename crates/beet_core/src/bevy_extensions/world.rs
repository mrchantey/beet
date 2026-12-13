//! Extension methods for Bevy's [`World`].

use crate::prelude::*;
use bevy::ecs::change_detection::MaybeLocation;
use bevy::ecs::component::ComponentInfo;
use bevy::ecs::error::ErrorContext;
use bevy::ecs::message::MessageCursor;
use bevy::ecs::query::IterQueryData;
use bevy::ecs::query::QueryData;
use bevy::ecs::query::QueryFilter;
#[cfg(feature = "bevy_multithreaded")]
use bevy::ecs::schedule::SingleThreadedExecutor;
use bevy::ecs::system::IntoObserverSystem;
use bevy::ecs::system::SystemParamValidationError;
use bevy::ecs::system::SystemState;
use bevy::prelude::*;
use core::marker::PhantomData;
use core::panic::Location;
use extend::ext;

/// System that logs component names for an entity.
pub fn log_component_names(entity: In<Entity>, world: &mut World) {
	world.log_component_names(*entity);
}

/// Extension trait adding utility methods to [`World`].
#[ext(name=WorldExt)]
pub impl World {
	/// Inserts a resource and returns self for chaining.
	fn with_resource<T: Resource>(&mut self, resource: T) -> &mut Self {
		self.insert_resource(resource);
		self
	}

	/// Runs the world's main schedule in a loop until an [`AppExit`] is triggered.
	fn run_local(&mut self) -> AppExit {
		loop {
			self.update_local();
			if let Some(exit) = self.should_exit() {
				return exit;
			}
		}
	}

	/// The global entity, the world's default of every component resolved by
	/// ancestry, see [`GlobalEntity`].
	///
	/// # Panics
	///
	/// Panics where the world has none, ie lacks [`CorePlugin`].
	#[track_caller]
	fn global(&self) -> EntityRef<'_> { self.entity(IsGlobal::expect(self)) }

	/// The global entity, mutably, see [`World::global`].
	///
	/// # Panics
	///
	/// Panics where the world has none, ie lacks [`CorePlugin`].
	#[track_caller]
	fn global_mut(&mut self) -> EntityWorldMut<'_> {
		let global = IsGlobal::expect(self);
		self.entity_mut(global)
	}

	/// Creates a new [`SystemState`] for the given system parameter type.
	fn state<T: SystemParam>(&mut self) -> SystemState<T> {
		SystemState::new(self)
	}

	/// Runs a function with access to a system parameter state.
	///
	/// # Panics
	///
	/// Panics if the system parameter fails validation, ie a required resource
	/// is missing. Use [`Self::try_with_state`] to propagate the error instead.
	fn with_state<T: 'static + SystemParam, O>(
		&mut self,
		func: impl FnOnce(T::Item<'_, '_>) -> O,
	) -> O {
		self.try_with_state::<T, O>(func).unwrap()
	}

	/// Like [`Self::with_state`], but propagates a [`SystemParamValidationError`]
	/// instead of panicking.
	fn try_with_state<T: 'static + SystemParam, O>(
		&mut self,
		func: impl FnOnce(T::Item<'_, '_>) -> O,
	) -> Result<O, SystemParamValidationError> {
		let mut state = self.state::<T>();
		let item = state.get_mut(self)?;
		let result = func(item);
		state.apply(self);
		Ok(result)
	}

	/// Runs a function with access to a query.
	///
	/// # Panics
	///
	/// Panics if the query fails validation. Use [`Self::try_with_query`] to
	/// propagate the error instead.
	fn with_query<D: 'static + QueryData, O>(
		&mut self,
		func: impl FnOnce(Query<D>) -> O,
	) -> O {
		self.try_with_query::<D, O>(func).unwrap()
	}

	/// Like [`Self::with_query`], but propagates a [`SystemParamValidationError`]
	/// instead of panicking.
	fn try_with_query<D: 'static + QueryData, O>(
		&mut self,
		func: impl FnOnce(Query<D>) -> O,
	) -> Result<O, SystemParamValidationError> {
		let mut state = self.state::<Query<D>>();
		let query = state.get_mut(self)?;
		let result = func(query);
		state.apply(self);
		Ok(result)
	}

	/// Raises `err` through the world's configured error handler, attributed to
	/// the call site.
	///
	/// This is how code outside a system raises: a component hook, a command, an
	/// async task, never `panic!`, `debug_assert!` or a bare `error!`.
	#[track_caller]
	fn handle_command_error<F>(&self, err: BevyError) {
		self.handle_command_error_with_location::<F>(err, Location::caller());
	}

	/// Like [`handle_command_error`](Self::handle_command_error), but attributed
	/// to an explicit `location`, for a raise deferred past its call site (a
	/// queued command, a spawned task) where `Location::caller` would name the
	/// runner rather than the origin.
	fn handle_command_error_with_location<F>(
		&self,
		err: BevyError,
		location: &'static Location<'static>,
	) {
		let name = format!("{}\nat {:?}", TypeName::of::<F>(), location);
		// under the test runner an error the default handler only logs fails
		// the test that raised it; a panicking one the hook records, a caught
		// task's panic its catch did, and a world with a handler of its own
		// has handled it
		#[cfg(feature = "testing")]
		if matches!(err.severity(), bevy::ecs::error::Severity::Error)
			&& !err.is::<PanicBody>()
			&& !self
				.contains_resource::<bevy::ecs::error::FallbackErrorHandler>()
		{
			PanicContext::record_escaped(FaultBody::new(
				&err,
				TypeName::of::<F>().to_string(),
				Some(FileSpan::new_from_location(location)),
			));
		}
		self.fallback_error_handler()(err.into(), ErrorContext::Command {
			name: name.into(),
		});
	}

	/// The world equivalent of [`App::update`].
	///
	/// In bevy_multithreaded mode, this temporarily sets all schedules to use
	/// single-threaded execution to avoid deadlocks when called from within
	/// async tasks on IoTaskPool.
	fn update_local(&mut self) {
		cfg_if! {
			if #[cfg(feature = "bevy_multithreaded")] {
				// Temporarily force single-threaded execution for all schedules
				// to avoid deadlock when called from within a spawn_local task.
				self.force_single_threaded_schedules();
				self.run_schedule(Main);
				self.clear_trackers();
			} else {
				self.run_schedule(Main);
				self.clear_trackers();
			}
		}
	}

	/// Forces all schedules in the world to use single-threaded execution,
	/// none where it holds no schedules yet.
	///
	/// This is necessary when running schedules from within async tasks
	/// to avoid deadlocks with bevy's parallel schedule executor.
	#[cfg(feature = "bevy_multithreaded")]
	fn force_single_threaded_schedules(&mut self) {
		if let Some(mut schedules) = self.get_resource_mut::<Schedules>() {
			for (_label, schedule) in schedules.iter_mut() {
				schedule.set_executor(SingleThreadedExecutor::new());
			}
		}
	}

	/// The world equivalent of [`App::should_exit`].
	fn should_exit(&self) -> Option<AppExit> {
		let mut reader = MessageCursor::default();

		let events = self.get_resource::<Messages<AppExit>>()?;
		let mut events = reader.read(events);

		if events.len() != 0 {
			return Some(
				events
					.find(|exit| exit.is_error())
					.cloned()
					.unwrap_or(AppExit::Success),
			);
		}

		None
	}
}

/// A collected query result that owns its data.
///
/// This is useful for one-off queries where caching the [`QueryState`] is not needed.
/// For repeated queries, prefer using [`World::query`] directly.
pub struct QueryOnce<D: QueryData, F: QueryFilter = ()> {
	items: Vec<D::Item<'static, 'static>>,
	_phantom: PhantomData<F>,
}

impl<D: QueryData, F: QueryFilter> core::ops::Deref for QueryOnce<D, F> {
	type Target = Vec<D::Item<'static, 'static>>;
	fn deref(&self) -> &<Self as core::ops::Deref>::Target { &self.items }
}

impl<D: QueryData, F: QueryFilter> core::ops::DerefMut for QueryOnce<D, F> {
	fn deref_mut(&mut self) -> &mut <Self as core::ops::Deref>::Target {
		&mut self.items
	}
}

impl<D: IterQueryData, F: QueryFilter> QueryOnce<D, F> {
	/// Creates a new [`QueryOnce`] by running a query and collecting the results.
	pub fn new(world: &mut World) -> Self {
		let mut query = world.query_filtered::<D, F>();
		let items = query.iter_mut(world).collect::<Vec<_>>();
		// SAFETY: We're extending the lifetime to 'static because we own the data
		// The query items are collected into owned data structures
		let items = unsafe { core::mem::transmute(items) };
		Self {
			items,
			_phantom: PhantomData,
		}
	}
}

impl<D: QueryData, F: QueryFilter> IntoIterator for QueryOnce<D, F> {
	type Item = D::Item<'static, 'static>;
	type IntoIter = alloc::vec::IntoIter<Self::Item>;

	fn into_iter(self) -> Self::IntoIter { self.items.into_iter() }
}

impl<'a, D: QueryData, F: QueryFilter> IntoIterator for &'a QueryOnce<D, F> {
	type Item = &'a D::Item<'static, 'static>;
	type IntoIter = core::slice::Iter<'a, D::Item<'static, 'static>>;

	fn into_iter(self) -> Self::IntoIter { self.items.iter() }
}

impl<'a, D: QueryData, F: QueryFilter> IntoIterator
	for &'a mut QueryOnce<D, F>
{
	type Item = &'a mut D::Item<'static, 'static>;
	type IntoIter = core::slice::IterMut<'a, D::Item<'static, 'static>>;

	fn into_iter(self) -> Self::IntoIter { self.items.iter_mut() }
}

/// Extension trait adding entity inspection and query utilities to [`World`].
#[ext(name=WorldMutExt)]
pub impl World {
	/// Returns the names of all components on the given entity.
	fn component_names(&self, entity: Entity) -> Vec<String> {
		self.inspect_entity(entity)
			.map(|ent| {
				ent.map(|(_, comp)| self.pretty_name(comp))
					.collect::<Vec<_>>()
			})
			.unwrap_or_default()
	}

	/// Returns the component names for all direct relations of the given entity.
	fn direct_component_names_related<R: RelationshipTarget>(
		&self,
		entity: Entity,
	) -> Vec<Vec<String>> {
		self.entity(entity)
			.get::<R>()
			.map(|related| {
				related
					.iter()
					.filter_map(|entity| self.inspect_entity(entity).ok())
					.map(|component_iter| {
						component_iter
							.map(|(_, component)| self.pretty_name(component))
							.collect::<Vec<_>>()
					})
					.collect::<Vec<_>>()
			})
			.unwrap_or_default()
	}

	/// Returns the short name of a component if available, otherwise the full name.
	fn pretty_name(&self, component: &ComponentInfo) -> String {
		let id = component.type_id();
		if let Some(id) = id {
			if let Some(type_registry) = self.get_resource::<AppTypeRegistry>()
			{
				if let Some(info) = type_registry.read().get_type_info(id) {
					return info.ty().short_path().to_string();
				}
			}
		}
		component.name().to_string()
	}

	/// Logs the component names for an entity and its descendants.
	fn log_component_names(&self, entity: Entity) {
		let names = self.component_names_related::<Children>(entity);
		let str = names.iter_to_string_indented();
		crate::cross_log!("Component names for {entity}: \n{str}");
	}

	/// Returns the component names for an entity and all its descendants as a tree.
	fn component_names_related<R: RelationshipTarget>(
		&self,
		entity: Entity,
	) -> Tree<Vec<String>> {
		fn recurse<'a, R: RelationshipTarget>(
			world: &'a World,
			entity: Entity,
			visited: &mut HashSet<Entity>,
		) -> Tree<Vec<String>> {
			if !visited.insert(entity) {
				return Tree::default(); // Prevent cycles
			}
			let value = world
				.inspect_entity(entity)
				.map(|component_iter| {
					component_iter
						.map(|(_, component)| world.pretty_name(component))
						.collect::<Vec<_>>()
				})
				.unwrap_or_default();
			let children = world
				.entity(entity)
				.get::<R>()
				.map(|related| {
					related
						.iter()
						.map(|related_entity| {
							recurse::<R>(world, related_entity, visited)
						})
						.collect::<Vec<_>>()
				})
				.unwrap_or_default();
			Tree::new_with_children(value, children)
		}
		recurse::<R>(self, entity, &mut default())
	}

	/// Creates a query and immediately collects results into a [`QueryOnce`].
	///
	/// Less efficient than caching [`QueryState`], so prefer [`World::query`]
	/// for repeated queries.
	fn query_once<D: IterQueryData>(&mut self) -> QueryOnce<D, ()> {
		QueryOnce::new(self)
	}

	/// Creates a filtered query and immediately collects results into a [`QueryOnce`].
	///
	/// Less efficient than caching [`QueryState`], so prefer [`World::query_filtered`]
	/// for repeated queries.
	fn query_filtered_once<D: IterQueryData, F: QueryFilter>(
		&mut self,
	) -> QueryOnce<D, F> {
		QueryOnce::new(self)
	}

	/// Returns all entities in the world.
	fn all_entities(&mut self) -> Vec<Entity> {
		self.query::<Entity>().iter(self).collect()
	}

	/// Returns the topmost ancestor of `entity` by walking [`ChildOf`], or
	/// `entity` itself when it has no parent.
	///
	/// Runs through [`run_system_cached_with`](World::run_system_cached_with) so
	/// the traversal query is cached for the scheduler rather than rebuilt each
	/// call.
	fn root_ancestor(&mut self, entity: Entity) -> Entity {
		self.run_system_cached_with(
			|entity: In<Entity>, ancestors: Query<&ChildOf>| {
				ancestors.root_ancestor(*entity)
			},
			entity,
		)
		.unwrap()
	}

	/// Removes all components of the given type from all entities
	/// and returns their values.
	fn take_all<C: Component>(&mut self) -> Vec<C> {
		self.query_filtered::<Entity, With<C>>()
			.iter(self)
			.collect::<Vec<_>>()
			.into_iter()
			.filter_map(|entity| self.entity_mut(entity).take::<C>())
			.collect()
	}

	/// Triggers an event with a reference, using the given caller location.
	// a public version of bevy's inbuilt one
	#[track_caller]
	fn trigger_ref_with_caller_pub<'a, E: Event>(
		&mut self,
		event: &mut E,
		trigger: &mut E::Trigger<'a>,
		caller: MaybeLocation,
	) {
		let event_key = self.register_event_key::<E>();
		// SAFETY: event_key was just registered and matches `event`
		unsafe {
			DeferredWorld::from(self as &mut World)
				.trigger_raw(event_key, event, trigger, caller);
		}
	}
}

/// Extension trait adding observer helpers to [`World`].
#[ext(name=CoreWorldExt)]
pub impl World {
	/// Returns self with an observer spawned.
	fn with_observer<E: EventPattern, M>(
		mut self,
		system: impl IntoObserverSystem<E, M>,
	) -> Self {
		self.spawn(Observer::new(system));
		self
	}

	/// Spawns an observer and returns self for chaining.
	fn observing<E: EventPattern, M>(
		&mut self,
		system: impl IntoObserverSystem<E, M>,
	) -> &mut Self {
		self.spawn(Observer::new(system));
		self
	}
}

/// Extension trait adding hierarchy helpers to [`EntityWorldMut`].
#[extend::ext]
pub impl<'w> EntityWorldMut<'w> {
	/// Removes the component of the given type from the entity and all its descendants
	/// and returns their values, in depth-first pre-order.
	fn take_recursive<C: Component>(&mut self) -> Vec<C> {
		let subtree = self.iter_descendants_dfs_inclusive();
		self.world_scope(|world| {
			subtree
				.into_iter()
				.filter_map(|entity| world.entity_mut(entity).take::<C>())
				.collect()
		})
	}
}
