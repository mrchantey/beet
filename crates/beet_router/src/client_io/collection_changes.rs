//! What others change of a package's own collections, over the channel: a
//! server tells its clients each collection that changed, and a page showing
//! one joins to hear it.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_net::sockets::*;
use beet_scene::prelude::*;

/// Carries each [`CollectionChange`] from the server holding the package's
/// tables to the runtimes showing them, see the
/// [module docs](super#what-others-change).
pub(crate) struct CollectionChanges;

impl CollectionChanges {
	/// Observer: send a change of the package's own tables, triggered on their
	/// declaration, to every client of every [`ClientIo`] that hears of it
	/// ([`ClientHears`]).
	pub(crate) fn send(
		ev: On<CollectionChange>,
		tables: Query<(), With<PackageTableStore>>,
		packages: LinkedPackageQuery,
		clients: Query<(Entity, &ClientHears)>,
		mut commands: Commands,
	) -> Result {
		if !tables.contains(ev.target()) || clients.is_empty() {
			return OK;
		}
		let change = ev.event();
		let is_partly_read = Self::declared(&packages, ev.target())?
			.get(&change.collection)
			.is_some_and(|decl| decl.grants.is_partly_read());
		let message = ClientIoSend::new(change)?;
		for (client, _) in clients
			.iter()
			.filter(|(_, heard)| heard.hears(change, is_partly_read))
		{
			commands.entity(client).trigger_target(message.clone());
		}
		OK
	}

	/// The collections the package of `entity` declares, none where no package
	/// is linked above it.
	fn declared(
		packages: &LinkedPackageQuery,
		entity: Entity,
	) -> Result<Collections> {
		match packages.get(entity) {
			Ok(linked) => linked
				.package()
				.body()
				.try_get::<Collections>()?
				.unwrap_or_default()
				.xok(),
			Err(_) => Collections::default().xok(),
		}
	}

	/// The collections of the package of `route` some read only in part, which
	/// the object keeping its tables is told as a client joins it.
	#[cfg(all(target_arch = "wasm32", feature = "cloudflare"))]
	pub(crate) async fn partly_read(
		route: &AsyncEntity,
	) -> Result<alloc::collections::BTreeSet<Nsid>> {
		route
			.with_state::<LinkedPackageQuery, _>(|route, packages| {
				Self::declared(&packages, route)
			})
			.await??
			.0
			.into_iter()
			.filter(|decl| decl.grants.is_partly_read())
			.map(|decl| decl.name)
			.collect::<alloc::collections::BTreeSet<_>>()
			.xok()
	}

	/// Let the joined `client` hear of `reach` of `collection`, what the read
	/// it sent to the package of `route` was proved to reach, `None` where it
	/// was refused.
	pub(crate) async fn hear(
		route: &AsyncEntity,
		client: SmolStr,
		collection: Nsid,
		reach: Option<ReadReach>,
	) -> Result {
		cfg_if! {
			if #[cfg(all(target_arch = "wasm32", feature = "cloudflare"))] {
				let store = route
					.with_state::<(
						PackageTableStoreQuery,
						Query<&DurableObjectStore>,
					), _>(|route, (tables, stores)| {
						tables
							.declaration(route)
							.ok()
							.and_then(|tables| stores.get(tables).ok())
							.cloned()
					})
					.await?;
				match store {
					Some(store) => {
						store.hear_changes(client, collection, reach).await
					}
					None => OK,
				}
			} else {
				route
					.world()
					.with(move |world: &mut World| {
						world.with_state::<Query<&mut ClientHears>, _>(
							|mut clients| {
								for mut heard in clients
									.iter_mut()
									.filter(|heard| *heard.client() == client)
								{
									heard.read(
										collection.clone(),
										reach.clone(),
									);
								}
							},
						);
					})
					.await;
				OK
			}
		}
	}

	/// Observer: join the channel of the origin that served this runtime's
	/// package as it shows a collection it reads through that origin,
	/// where the package declares a [`ClientIoRoute`] to join at and tables
	/// somebody holds ([`DurableObjectStore`]).
	pub(crate) fn join_as_shown(
		ev: On<Insert<FollowedCollection>>,
		shown: Query<&FollowedCollection>,
		mut commands: Commands,
	) -> Result {
		if shown.get(ev.event_target())?.through_origin() {
			// two shown at once join one channel
			commands.queue(Self::join);
		}
		OK
	}

	fn join(world: &mut World) {
		let Some(origin) = world
			.get_resource::<OriginRecords>()
			.and_then(OriginRecords::origin_url)
		else {
			return;
		};
		let url = ClientIo::url(&origin);
		let joins = world.with_state::<(
			Query<(), With<ClientIoRoute>>,
			Query<(), (With<PackageTableStore>, With<DurableObjectStore>)>,
			Query<&PersistentSocket, With<ClientIoConnection>>,
		), _>(|(routes, tables, connections)| {
			!routes.is_empty()
				&& !tables.is_empty()
				&& connections
					.iter()
					.all(|connection| connection.url != url.to_string())
		});
		if joins {
			world.spawn(ClientIo::connect(url));
		}
	}

	/// Observer: read every collection shown again as the client this runtime
	/// joined its origin as, the first time and after each break: for what
	/// changed since each was read, and so the server learns what it reads.
	pub(crate) fn read_as_joined(
		ev: On<JoinedChanges>,
		connections: Query<(), With<ClientIoConnection>>,
		origin: Option<Res<OriginRecords>>,
		mut commands: Commands,
	) {
		if !connections.contains(ev.target()) {
			return;
		}
		if let Some(origin) = origin {
			origin.joined(ev.event().client.clone());
		}
		commands.queue(FollowedCollection::read_all_again);
	}
}
