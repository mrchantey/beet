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
	/// declaration, to every client of every [`ClientIo`].
	pub(crate) fn send(
		ev: On<CollectionChange>,
		tables: Query<(), With<PackageTableStore>>,
		channels: Query<Entity, With<ClientIo>>,
		mut commands: Commands,
	) -> Result {
		if !tables.contains(ev.target()) || channels.is_empty() {
			return OK;
		}
		let message = ClientIoSend::new(ev.event())?;
		for channel in &channels {
			commands.entity(channel).trigger_target(message.clone());
		}
		OK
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

	/// Observer: read every collection shown again as the channel opens, for
	/// what changed since each was read, the first time and after each break.
	pub(crate) fn read_as_joined(
		ev: On<SocketReady>,
		connections: Query<(), With<ClientIoConnection>>,
		mut commands: Commands,
	) {
		if connections.contains(ev.target()) {
			commands.queue(FollowedCollection::read_all_again);
		}
	}
}
