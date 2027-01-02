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
	/// ([`ClientHears`]), one of a collection no package declares to none.
	pub(crate) fn send(
		ev: On<CollectionChange>,
		tables: Query<(), With<PackageTableStore>>,
		packages: LinkedPackageQuery,
		mut clients: Query<(Entity, &mut ClientHears)>,
		mut commands: Commands,
	) -> Result {
		if !tables.contains(ev.target()) || clients.is_empty() {
			return OK;
		}
		let change = ev.event();
		let Some(reads_publicly) = Self::declared(&packages, ev.target())?
			.get(&change.collection)
			.map(|decl| decl.grants.reads_publicly())
		else {
			return OK;
		};
		let message = ClientIoSend::new(change)?;
		for client in clients.iter_mut().filter_map(|(client, mut heard)| {
			heard.tell(change, reads_publicly).then_some(client)
		}) {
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

	/// The collections of the package of `route` anyone reads, which the object
	/// keeping its tables is told as a client joins it.
	#[cfg(all(target_arch = "wasm32", feature = "cloudflare"))]
	pub(crate) async fn read_by_anyone(
		route: &AsyncEntity,
	) -> Result<alloc::collections::BTreeSet<Nsid>> {
		route
			.with_state::<LinkedPackageQuery, _>(|route, packages| {
				Self::declared(&packages, route)
			})
			.await??
			.0
			.into_iter()
			.filter(|decl| decl.grants.reads_publicly())
			.map(|decl| decl.name)
			.collect::<alloc::collections::BTreeSet<_>>()
			.xok()
	}

	/// Let the joined `client` hear of `reach` of `collection`, what the read
	/// its user `caller` sent to the package of `route` was proved to reach,
	/// `None` where it was refused.
	pub(crate) async fn hear(
		route: &AsyncEntity,
		client: SmolStr,
		caller: Caller,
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
						store
							.hear_changes(client, caller, collection, reach)
							.await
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
										caller.clone(),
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
		let Some(url) = world
			.get_resource::<OriginRecords>()
			.and_then(Self::channel)
		else {
			return;
		};
		let joins = world.with_state::<(
			Query<(), With<ClientIoRoute>>,
			Query<(), (With<PackageTableStore>, With<DurableObjectStore>)>,
			Query<&PersistentSocket, With<CollectionConnection>>,
		), _>(|(routes, tables, connections)| {
			!routes.is_empty()
				&& !tables.is_empty()
				&& connections
					.iter()
					.all(|connection| connection.url != url.to_string())
		});
		if joins {
			world.spawn((CollectionConnection, ClientIo::connect(url)));
		}
	}

	/// The channel at which a runtime joins the changes of its `origin`,
	/// `None` where the origin is this process.
	fn channel(origin: &OriginRecords) -> Option<Url> {
		origin.origin_url().map(|origin| ClientIo::url(&origin))
	}

	/// Observer: join afresh as an account comes or goes, under a name its
	/// origin has nothing beside, so what was read by whoever left, or is
	/// being read for them still, is heard of no more.
	#[cfg(feature = "atproto")]
	pub(crate) fn join_afresh(
		_: On<UserAccountChanged>,
		origin: Option<Res<OriginRecords>>,
		connections: Query<
			(Entity, &PersistentSocket),
			With<CollectionConnection>,
		>,
		mut commands: Commands,
	) {
		let Some(origin) = origin else {
			return;
		};
		let Some(url) = Self::channel(&origin).filter(|_| origin.leave())
		else {
			return;
		};
		for (connection, _) in connections
			.iter()
			.filter(|(_, socket)| socket.url == url.to_string())
		{
			commands.entity(connection).try_despawn();
		}
		commands.queue(Self::join);
	}

	/// Observer: read every collection shown again as the client this runtime
	/// joined its origin as, the first time and after each break: for what
	/// changed since each was read, and so the server learns what it reads.
	/// Another server's channel names nothing its origin knows.
	pub(crate) fn read_as_joined(
		ev: On<JoinedChanges>,
		connections: Query<&PersistentSocket, With<CollectionConnection>>,
		origin: Option<Res<OriginRecords>>,
		mut commands: Commands,
	) {
		let Some(origin) = origin.filter(|origin| {
			Self::channel(origin).is_some_and(|url| {
				connections
					.get(ev.target())
					.is_ok_and(|socket| socket.url == url.to_string())
			})
		}) else {
			return;
		};
		origin.joined(ev.event().client.clone());
		commands.queue(FollowedCollection::read_all_again);
	}
}

/// The connection this runtime hears its origin's collections over, its own
/// whatever else joined the same channel, ie a [`ClientIoWatch`] or a thread's
/// tab. It alone is named in what its user reads, so it alone closes as an
/// account comes or goes, and those others hear on.
#[derive(Debug, Default, Clone, Component)]
#[require(ClientIoConnection)]
pub(crate) struct CollectionConnection;

#[cfg(all(test, feature = "atproto", feature = "http"))]
mod test {
	use super::*;

	/// As an account comes or goes the connection its reads were named by
	/// closes, and a package's watch over the same channel, which is never
	/// named, stays open.
	#[beet_core::test]
	fn a_watch_outlives_an_account() {
		let origin = Url::parse("http://127.0.0.1:1").unwrap();
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		world.insert_resource(OriginRecords::new(
			RecordsClient::http(origin.clone().push("xrpc").to_string())
				.unwrap(),
		));
		let is_joined =
			|world: &World| world.resource::<OriginRecords>().is_joined();
		let joined = || JoinedChanges {
			client: "ada's tab".into(),
		};
		let watch = world
			.spawn(ClientIoWatch::new(BlobStore::temp(), &origin))
			.id();
		world.entity_mut(watch).trigger_target(joined());
		world.flush();
		is_joined(&world).xpect_false();

		let own = world
			.spawn((
				CollectionConnection,
				ClientIo::connect(ClientIo::url(&origin)),
			))
			.id();
		world.entity_mut(own).trigger_target(joined());
		world.flush();
		is_joined(&world).xpect_true();

		world
			.global_mut()
			.trigger(|entity| UserAccountChanged { entity });
		world.flush();
		is_joined(&world).xpect_false();
		world.get_entity(own).is_err().xpect_true();
		world.get_entity(watch).is_ok().xpect_true();
	}
}
