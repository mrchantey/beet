//! [`BootWatch`]: an [`HttpServer`] nothing boots says so.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;

/// Watches every [`HttpServer`] boot, warning once of each still unbooted
/// [`BOOT_GRACE`](Self::BOOT_GRACE) after it spawned: a server only listens
/// once its entity is called, by [`CallOnReady`] or a load's root, and
/// one spawned with neither otherwise stays silent forever. A server in an
/// [`Inert`] tree is never booted by design, so is never warned of, and a
/// world with no [`Time<Real>`], ie one built from its plugins alone, has no
/// grace to time, so is never watched.
#[derive(Debug, Default, Resource)]
pub(crate) struct BootWatch {
	/// When each server not yet booted was first seen, in real time.
	waiting: HashMap<Entity, Duration>,
	/// Servers booted, never watched again.
	booted: HashSet<Entity>,
	/// Servers warned of.
	warned: HashSet<Entity>,
}

impl BootWatch {
	/// How long a server may stand unbooted before it is warned of.
	pub const BOOT_GRACE: Duration = Duration::from_secs(5);

	/// Note each server's boot, warning of those past their grace.
	pub(crate) fn watch(
		time: Res<Time<Real>>,
		mut watch: ResMut<Self>,
		servers: Populated<(Entity, Has<Running<Response>>), With<HttpServer>>,
		inert: AncestorQuery<(), With<Inert>>,
	) {
		let now = time.elapsed();
		for (entity, running) in servers.iter() {
			if watch.booted.contains(&entity) || watch.warned.contains(&entity)
			{
				continue;
			}
			if running || inert.contains(entity) {
				watch.waiting.remove(&entity);
				watch.booted.insert(entity);
				continue;
			}
			let since = *watch.waiting.entry(entity).or_insert(now);
			if now.saturating_sub(since) >= Self::BOOT_GRACE {
				warn!(
					"HttpServer {entity} has not booted {}s after it spawned: \
					 nothing called it. Spawn it with `CallOnReady::on_spawn()`, \
					 or call its entity",
					Self::BOOT_GRACE.as_secs()
				);
				watch.waiting.remove(&entity);
				watch.warned.insert(entity);
			}
		}
		// a despawned server is forgotten
		watch.waiting.retain(|entity, _| servers.contains(*entity));
	}

	/// Whether `entity` was warned of.
	#[cfg(test)]
	pub(crate) fn was_warned(&self, entity: Entity) -> bool {
		self.warned.contains(&entity)
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::server::http_server::tests::call_and_park;
	use crate::server::http_server::tests::stub_server;
	use bevy::time::TimeUpdateStrategy;

	/// An app stepping a second of real time per update.
	fn app() -> App {
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, ServerPlugin))
			.insert_resource(TimeUpdateStrategy::ManualDuration(
				Duration::from_secs(1),
			));
		app
	}

	fn warned(app: &App, entity: Entity) -> bool {
		app.world().resource::<BootWatch>().was_warned(entity)
	}

	#[beet_core::test]
	fn warns_of_a_server_nothing_boots() {
		let mut app = app();
		let log = Store::default();
		let entity = app.world_mut().spawn(stub_server(0, log)).id();
		for _ in 0..4 {
			app.update();
		}
		warned(&app, entity).xpect_false();
		for _ in 0..4 {
			app.update();
		}
		warned(&app, entity).xpect_true();
	}

	#[beet_core::test]
	async fn booted_server_is_never_warned_of() {
		let mut app = app();
		let log = Store::default();
		let entity = app.world_mut().spawn(stub_server(0, log.clone())).id();
		call_and_park(&mut app, entity, Request::get("/"));
		app_ext::update_until(&mut app, |_| log.len() >= 1)
			.await
			.xpect_true();
		for _ in 0..8 {
			app.update();
		}
		warned(&app, entity).xpect_false();
	}

	#[beet_core::test]
	fn inert_server_is_never_warned_of() {
		let mut app = app();
		let log = Store::default();
		let entity = app
			.world_mut()
			.spawn((Inert, children![stub_server(0, log)]))
			.id();
		for _ in 0..8 {
			app.update();
		}
		let server = app.world().entity(entity).get::<Children>().unwrap()[0];
		warned(&app, server).xpect_false();
	}

	/// REGRESSION: the watch required a clock, so every world built from
	/// its plugins alone, ie a test's, errored each frame a server stood.
	#[beet_core::test]
	fn stands_down_without_a_clock() {
		let mut world = (AsyncPlugin, ServerPlugin).into_world();
		let entity = world.spawn(stub_server(0, Store::default())).id();
		world.update_local();
		world.contains_resource::<Time<Real>>().xpect_false();
		world
			.resource::<BootWatch>()
			.was_warned(entity)
			.xpect_false();
	}
}
