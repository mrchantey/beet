//! [`PartitionChanges`]: whoever holds a partition telling which of its
//! collections changed.
use crate::prelude::*;
use alloc::collections::BTreeSet;
use alloc::sync::Arc;
use beet_core::prelude::*;
use bevy::platform::sync::Mutex;
use bevy::platform::sync::PoisonError;
use serde::Deserialize;
use serde::Serialize;

/// A collection of a package's own changed: its name and nothing of what
/// changed, so whoever hears it reads the collection again by their own
/// grants, and one who may not read it learns only that it moved.
///
/// Triggered on the declaration of the package's tables where this process
/// hosts them ([`PartitionChanges`]), and sent as data to the runtimes that
/// joined a server's `ClientIo` channel, there an event on the channel it
/// arrived through.
#[derive(
	Debug,
	Clone,
	PartialEq,
	Eq,
	Serialize,
	Deserialize,
	LexiconDef,
	EntityTargetEvent,
)]
pub struct CollectionChange {
	/// The collection that changed.
	pub collection: Nsid,
}

impl CollectionChange {
	/// The collections `writes` change, each once: a table no collection
	/// names, ie a partition's own bookkeeping, is nobody else's to hear of.
	#[cfg_attr(
		not(any(
			feature = "sqlite",
			all(target_arch = "wasm32", feature = "cloudflare")
		)),
		allow(dead_code)
	)]
	pub(crate) fn of(writes: &[TableWrite]) -> BTreeSet<Nsid> {
		writes
			.iter()
			.filter_map(|write| write.table().collection())
			.collect()
	}

	/// This change as the text frame it is sent to a runtime in, the `$type`
	/// tagged json a `ClientIo` message travels as.
	#[cfg_attr(
		not(all(target_arch = "wasm32", feature = "cloudflare")),
		allow(dead_code)
	)]
	pub(crate) fn frame(&self) -> Result<String> {
		OpenUnion::from_serde(Self::DEF, self)?
			.xmap(Value::from)
			.to_json_string()
			.xok()
	}
}

/// The collections a partition's writes changed since they were last taken,
/// noted by whatever holds the partition as each write lands: natively a
/// [`PartitionHost`], landing this beside the [`TableStore`] it hosts, where
/// each is triggered as a [`CollectionChange`], and in a Worker the
/// partition's Durable Object, which sends them to the runtimes joined to it.
///
/// A burst of writes to one collection is one change until it is taken, so
/// what nobody hears never grows.
#[derive(Debug, Clone, Component)]
pub struct PartitionChanges {
	changed: Arc<Mutex<BTreeSet<Nsid>>>,
	/// Told as something is noted, holding one message at most.
	noted: async_channel::Sender<()>,
	heard: async_channel::Receiver<()>,
}

impl Default for PartitionChanges {
	fn default() -> Self {
		let (noted, heard) = async_channel::bounded(1);
		Self {
			changed: default(),
			noted,
			heard,
		}
	}
}

impl PartitionChanges {
	/// Note that `collections` changed, their writes having landed.
	#[cfg_attr(
		not(any(
			feature = "sqlite",
			all(target_arch = "wasm32", feature = "cloudflare")
		)),
		allow(dead_code)
	)]
	pub(crate) fn note(&self, collections: BTreeSet<Nsid>) {
		if collections.is_empty() {
			return;
		}
		self.changed
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.extend(collections);
		// a message already waiting is heard with these noted
		self.noted.try_send(()).ok();
	}

	/// Take every change noted since the last.
	pub(crate) fn take(&self) -> Vec<CollectionChange> {
		core::mem::take(
			&mut *self.changed.lock().unwrap_or_else(PoisonError::into_inner),
		)
		.into_iter()
		.map(|collection| CollectionChange { collection })
		.collect()
	}

	/// Whether `other` is this one, or a clone of it.
	fn is(&self, other: &Self) -> bool {
		Arc::ptr_eq(&self.changed, &other.changed)
	}

	/// Observer: trigger each change on the declaration it lands on, until
	/// that is gone or is given another's changes.
	pub(crate) fn tell(
		ev: On<Insert<Self>>,
		declared: Query<&Self>,
		mut commands: Commands,
	) -> Result {
		let changes = declared.get(ev.event_target())?.clone();
		commands.entity(ev.event_target()).queue_async_local(
			async move |declared: AsyncEntity| -> Result {
				// parked on the next write, so a settle reads it idle
				while AsyncSpawner::idle(changes.heard.recv()).await.is_ok() {
					let held = changes.clone();
					let is_held = declared
						.with(move |mut declared| {
							let is_held = declared
								.get::<Self>()
								.is_some_and(|current| current.is(&held));
							if is_held {
								for change in held.take() {
									declared.trigger_target(change);
								}
							}
							is_held
						})
						.await
						.unwrap_or(false);
					if !is_held {
						break;
					}
				}
				OK
			},
		);
		OK
	}
}

#[cfg(all(test, feature = "sqlite", not(target_arch = "wasm32")))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// A world hosting a package's tables under `dir`, the tables, and the
	/// collections it is told changed.
	fn host(dir: &TempDir) -> (World, TableStore, Store<Vec<String>>) {
		let mut world = (AsyncPlugin, StorePlugin).into_world();
		let heard = Store::<Vec<String>>::default();
		let captor = heard.clone();
		let declared = world
			.spawn(
				DurableObjectStore::new("TABLES").with_dir(dir.path().clone()),
			)
			.observe_any(move |ev: On<CollectionChange>| {
				captor.push(ev.event().collection.to_string());
			})
			.id();
		world.flush();
		let tables = world.get::<TableStore>(declared).unwrap().clone();
		(world, tables, heard)
	}

	/// Write a row of `table`, the one record it holds.
	async fn write(
		tables: &TableStore,
		table: &str,
		precondition: Precondition,
	) -> Result {
		let row = value!({ "$type": table, "text": "plant" });
		tables
			.put(
				table,
				StoredRow::new(
					"3mw72aaeuj22n",
					row.as_map().unwrap().clone().into(),
				)
				.unwrap(),
				precondition,
			)
			.await?;
		OK
	}

	/// Each collection written is told once however many writes it took, and
	/// neither a table no collection names nor another partition's is.
	#[beet_core::test]
	async fn tells_each_collection_that_changed() {
		let dir = TempDir::new_ws().unwrap();
		let (mut world, tables, heard) = host(&dir);
		write(&tables, "com.example.task", Precondition::Any)
			.await
			.unwrap();
		write(&tables, "com.example.task", Precondition::Any)
			.await
			.unwrap();
		write(&tables, "com.example.note", Precondition::Any)
			.await
			.unwrap();
		write(&tables, "bookkeeping", Precondition::Any)
			.await
			.unwrap();
		write(
			&tables.partition("lobby").unwrap(),
			"com.example.other",
			Precondition::Any,
		)
		.await
		.unwrap();
		AsyncRunner::settle_async_tasks(&mut world).await;
		heard.get().xpect_eq::<Vec<String>>(vec![
			"com.example.note".into(),
			"com.example.task".into(),
		]);
	}

	/// A refused write changed nothing, so nothing is told.
	#[beet_core::test]
	async fn a_refused_write_tells_nothing() {
		let dir = TempDir::new_ws().unwrap();
		let (mut world, tables, heard) = host(&dir);
		write(&tables, "com.example.task", Precondition::Any)
			.await
			.unwrap();
		AsyncRunner::settle_async_tasks(&mut world).await;
		write(&tables, "com.example.task", Precondition::Absent)
			.await
			.unwrap_err();
		AsyncRunner::settle_async_tasks(&mut world).await;
		heard.get().len().xpect_eq(1);
	}
}
