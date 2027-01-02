//! [`PartitionChanges`]: whoever holds a partition telling which of its
//! collections changed.
use crate::prelude::*;
use alloc::collections::BTreeMap;
use alloc::collections::BTreeSet;
use alloc::sync::Arc;
use beet_core::prelude::*;
use bevy::platform::sync::Mutex;
use bevy::platform::sync::PoisonError;
use serde::Deserialize;
use serde::Serialize;

/// A collection of a package's own changed: its name and nothing of what
/// changed, so whoever hears it reads the collection again by their own
/// grants. Who is told is [`ClientHears`]'s to say.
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
	/// Who created the records that changed, `None` the package or nobody it
	/// could name: what decides who is told ([`ClientHears`]), so it never
	/// leaves the process.
	#[serde(skip)]
	pub authors: BTreeSet<Option<Did>>,
}

impl CollectionChange {
	/// A change of `collection`, of records nobody is known to have created.
	pub fn new(collection: Nsid) -> Self {
		Self {
			collection,
			authors: default(),
		}
	}

	/// This change, of a record `author` created.
	pub fn with_author(mut self, author: Option<Did>) -> Self {
		self.authors.insert(author);
		self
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

/// Said to a client as it joins a package's changes, and to it alone: the
/// name it gives as it reads its package's records
/// ([`RecordsClient::CLIENT`]), by which the server learns what it may hear
/// ([`ClientHears`]).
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
pub struct JoinedChanges {
	/// The client's name, which nobody could guess.
	pub client: SmolStr,
}

impl JoinedChanges {
	/// This as the text frame it is sent in, see [`CollectionChange::frame`].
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

/// What one client joined to a package's changes is told, beside its socket.
///
/// A change of a collection anyone reads ([`Grants::reads_publicly`]) is
/// told to whoever joined. Any other says even by changing that somebody is
/// there, so a client hears of one only as its user last read it: every change
/// for who reads every record, those of their own for who reads their own, and
/// none for who was refused. Until they read it they hear nothing, so somebody
/// let in while they look at a page that refused them hears of it once they
/// read it again.
///
/// Being told uses up what was read: the read it has a client make proves its
/// user again, so somebody the server knows was taken out is told of one change
/// more at most, whatever their client does, and a client no longer showing the
/// collection is told no more.
///
/// A socket proves nobody, so the user is who the package's server proved as
/// it answered a read naming this client ([`RecordsClient::CLIENT`]), and is
/// several where one runtime shows it to several, ie a terminal's over ssh.
/// None is let go of by name: a runtime whose account changes joins afresh.
#[derive(
	Debug, Clone, PartialEq, Eq, Get, Serialize, Deserialize, Component,
)]
pub struct ClientHears {
	/// The client's name ([`JoinedChanges`]).
	client: SmolStr,
	/// What each of its users reads of each collection not anyone reads, none
	/// kept for one that refused them.
	reads: BTreeMap<Nsid, Vec<(Caller, ReadReach)>>,
}

impl Default for ClientHears {
	/// A client just joined, under a name of its own.
	fn default() -> Self {
		Self {
			client: Uuid::new_v4().to_string().into(),
			reads: default(),
		}
	}
}

impl ClientHears {
	/// What the client is told as it joins.
	pub fn joined(&self) -> JoinedChanges {
		JoinedChanges {
			client: self.client.clone(),
		}
	}

	/// Its user `caller` reads `reach` of `collection`, `None` nothing any
	/// more.
	pub fn read(
		&mut self,
		caller: Caller,
		collection: Nsid,
		reach: Option<ReadReach>,
	) {
		let reads = self.reads.entry(collection.clone()).or_default();
		reads.retain(|(reader, _)| *reader != caller);
		reads.extend(reach.map(|reach| (caller, reach)));
		if reads.is_empty() {
			self.reads.remove(&collection);
		}
	}

	/// Whether the client is to be told of `change`, its collection one anyone
	/// reads or not, which uses up what was read of any other.
	pub fn tell(
		&mut self,
		change: &CollectionChange,
		reads_publicly: bool,
	) -> bool {
		if reads_publicly {
			return true;
		}
		let hears = self.hears(change);
		if hears {
			self.reads.remove(&change.collection);
		}
		hears
	}

	/// Whether any of its users last read a record of `change`'s, or every one.
	fn hears(&self, change: &CollectionChange) -> bool {
		self.reads
			.get(&change.collection)
			.into_iter()
			.flatten()
			.any(|(_, reach)| match reach {
				ReadReach::Every => true,
				ReadReach::Own(_) => change
					.authors
					.iter()
					.any(|author| reach.admits(author.as_ref())),
			})
	}
}

/// The changes some writes make, each of a collection's own with the authors
/// of its records. A table no collection names, ie a partition's own
/// bookkeeping, is nobody else's to hear of.
#[derive(Debug, Default, Clone)]
#[cfg_attr(
	not(any(
		feature = "sqlite",
		all(target_arch = "wasm32", feature = "cloudflare")
	)),
	allow(dead_code)
)]
pub(crate) struct NotedChanges(BTreeMap<Nsid, BTreeSet<Option<Did>>>);

#[cfg_attr(
	not(any(
		feature = "sqlite",
		all(target_arch = "wasm32", feature = "cloudflare")
	)),
	allow(dead_code)
)]
impl NotedChanges {
	/// What `writes` change, the authors of the rows they remove still to be
	/// read ([`removals`](Self::removals)).
	pub(crate) fn of(writes: &[TableWrite]) -> Self {
		let mut noted = Self::default();
		for write in writes {
			let Some(collection) = write.table().collection() else {
				continue;
			};
			let authors = noted.0.entry(collection).or_default();
			if let TableWrite::Put { row, .. } = write {
				authors.insert(StoredRecord::author_of(row.row()));
			}
		}
		noted
	}

	/// Each row of a collection `writes` remove, whose author goes with it.
	pub(crate) fn removals(
		writes: &[TableWrite],
	) -> impl Iterator<Item = (&TableSpec, &TableKey)> {
		writes.iter().filter_map(|write| match write {
			TableWrite::Remove { table, key, .. }
				if table.collection().is_some() =>
			{
				Some((table, key))
			}
			_ => None,
		})
	}

	/// The row of `table` being removed as it was `held`, `Ok(None)` where
	/// there is none. One that cannot be read is removed all the same, its
	/// author unknown.
	pub(crate) fn remove(
		&mut self,
		table: &TableSpec,
		held: Result<Option<StoredRow>>,
	) {
		let held = held
			.inspect_err(|err| {
				warn!("a row of `{}` removed unread: {err}", table.name)
			})
			.ok()
			.flatten();
		if let (Some(collection), Some(row)) = (table.collection(), held) {
			self.0
				.entry(collection)
				.or_default()
				.insert(StoredRecord::author_of(row.row()));
		}
	}

	fn is_empty(&self) -> bool { self.0.is_empty() }

	fn extend(&mut self, other: Self) {
		for (collection, authors) in other.0 {
			self.0.entry(collection).or_default().extend(authors);
		}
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
	changed: Arc<Mutex<NotedChanges>>,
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
	/// Note `changes`, their writes having landed.
	#[cfg_attr(
		not(any(
			feature = "sqlite",
			all(target_arch = "wasm32", feature = "cloudflare")
		)),
		allow(dead_code)
	)]
	pub(crate) fn note(&self, changes: NotedChanges) {
		if changes.is_empty() {
			return;
		}
		self.changed
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.extend(changes);
		// a message already waiting is heard with these noted
		self.noted.try_send(()).ok();
	}

	/// Take every change noted since the last.
	pub(crate) fn take(&self) -> Vec<CollectionChange> {
		core::mem::take(
			&mut *self.changed.lock().unwrap_or_else(PoisonError::into_inner),
		)
		.0
		.into_iter()
		.map(|(collection, authors)| CollectionChange {
			collection,
			authors,
		})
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

#[cfg(test)]
mod heard_test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	const DIARY: Nsid = nsid!("com.example.diary");

	fn did(name: &str) -> Did {
		Did::parse(&format!("did:web:{name}.example")).unwrap()
	}

	/// A collection not anyone reads is heard of as it was read: nothing
	/// before, then one's own or everyone's, and nothing once a read is refused.
	#[beet_core::test]
	fn hears_what_it_reads() {
		let [ada, ben] = [did("ada"), did("ben")];
		let reader = || Caller::Account(did("ada"));
		let of_ada =
			CollectionChange::new(DIARY).with_author(ada.clone().xsome());
		let of_nobody = CollectionChange::new(DIARY);
		let mut heard = ClientHears::default();
		// what anyone may read says itself to all
		heard.tell(&of_ada, true).xpect_true();
		heard.tell(&of_ada, false).xpect_false();
		for (reach, expected) in [
			(Some(ReadReach::Own(ada.clone())), (true, false)),
			(Some(ReadReach::Own(ben.clone())), (false, false)),
			(Some(ReadReach::Every), (true, true)),
			(None, (false, false)),
		] {
			heard.read(reader(), DIARY, reach);
			(heard.hears(&of_ada), heard.hears(&of_nobody)).xpect_eq(expected);
		}
		// and nothing is kept of a collection that refused them
		heard.clone().xpect_eq(ClientHears {
			reads: default(),
			..heard.clone()
		});
		// one of several is enough
		heard.read(reader(), DIARY, Some(ReadReach::Own(ben.clone())));
		heard.hears(&of_ada.with_author(Some(ben))).xpect_true();
	}

	/// Being told uses up what was read, so a client is told again only as its
	/// user is proved again, while what anyone reads is told each time.
	#[beet_core::test]
	fn is_told_once_a_read() {
		let change = CollectionChange::new(DIARY);
		let mut heard = ClientHears::default();
		let read = |heard: &mut ClientHears| {
			heard.read(
				Caller::Account(did("ada")),
				DIARY,
				Some(ReadReach::Every),
			)
		};
		read(&mut heard);
		[true, false, true, false]
			.map(|reads_publicly| heard.tell(&change, reads_publicly))
			.xpect_eq([true, true, true, false]);
		read(&mut heard);
		heard.tell(&change, false).xpect_true();
	}

	/// A runtime showing a page to several hears of each one's own, whoever
	/// read last, and of one's no more once they are refused.
	#[beet_core::test]
	fn hears_for_each_reader() {
		let mut heard = ClientHears::default();
		let of = |name: &str| {
			CollectionChange::new(DIARY).with_author(did(name).xsome())
		};
		for name in ["ada", "ben"] {
			heard.read(
				Caller::Account(did(name)),
				DIARY,
				ReadReach::Own(did(name)).xsome(),
			);
		}
		heard.read(Caller::Anonymous, DIARY, None);
		["ada", "ben", "eve"]
			.map(|name| heard.hears(&of(name)))
			.xpect_eq([true, true, false]);
		heard.read(Caller::Account(did("ben")), DIARY, None);
		["ada", "ben"]
			.map(|name| heard.hears(&of(name)))
			.xpect_eq([true, false]);
	}

	/// Whose records changed is never said, and each client's name is its own.
	#[beet_core::test]
	fn says_no_author() {
		CollectionChange::new(DIARY)
			.with_author(did("ada").xsome())
			.frame()
			.unwrap()
			.xpect_eq(CollectionChange::new(DIARY).frame().unwrap())
			.as_str()
			.xnot()
			.xpect_contains("ada");
		(ClientHears::default().client() == ClientHears::default().client())
			.xpect_false();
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

	/// A change names who created what it wrote, and what it removed.
	#[beet_core::test]
	async fn a_change_knows_its_authors() {
		let dir = TempDir::new_ws().unwrap();
		let host = PartitionHost::new(dir.path().clone());
		let tables = TableStore::new(host.client().await.unwrap());
		let ada = Did::parse("did:web:ada.example").unwrap();
		let collection = nsid!("com.example.diary");
		let key = Rkey::parse("3mw72aaeuj22n").unwrap();
		let changed = || host.changes().take();
		let expected = vec![
			CollectionChange::new(collection.clone())
				.with_author(ada.clone().xsome()),
		];
		let row = StoredRecord {
			key: key.clone(),
			value: value!({ "text": "plant" }),
			author: ada.xsome(),
			labels: default(),
		}
		.into_row(&collection)
		.unwrap();
		tables
			.put(collection.as_str(), row, Precondition::Any)
			.await
			.unwrap();
		changed().xpect_eq(expected.clone());
		tables
			.remove(collection.as_str(), key.as_str(), Precondition::Any)
			.await
			.unwrap();
		changed().xpect_eq(expected);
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
