use crate::prelude::*;
use beet_core::prelude::*;

/// A change to a single object in a [`BlobStore`], mirroring the filesystem.
///
/// Emitted by a provider's watcher (fs notify, in-memory broadcast,
/// localStorage `storage`) or by a local write/remove action, drained into a
/// global [`On<BlobEvent>`] and fanned out by [`propagate_blob_store_changes`]
/// / [`propagate_blob_changes`] which mark matching [`BlobStore`] / [`Blob`]
/// components `Changed`.
#[derive(Clone, Event)]
pub struct BlobEvent {
	/// Path of the object relative to [`store`](Self::store), ie usable as
	/// `store.get(&path)`.
	pub path: FwdPath,
	/// Handle to the originating store, so a subscriber can fetch bytes and so
	/// routing can read its [`root_key`](BlobProvider::root_key) /
	/// [`subfolder`](BlobProvider::subfolder).
	pub store: BlobStore,
	/// What happened to the object.
	pub kind: BlobEventKind,
	/// Whether something other than this process made the change, ie an
	/// editor or a `git pull`, where a directory's watcher heard of it. A
	/// store with no watcher to tell says nothing of who did.
	pub outside: bool,
}

/// The kind of change a [`BlobEvent`] describes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "lowercase"))]
pub enum BlobEventKind {
	/// The object was created.
	Created,
	/// The object's bytes changed.
	Changed,
	/// The object was removed.
	Removed,
}

impl BlobEvent {
	/// Create a new [`BlobEvent`].
	pub fn new(store: BlobStore, path: FwdPath, kind: BlobEventKind) -> Self {
		Self {
			path,
			store,
			kind,
			outside: false,
		}
	}

	/// Set whether something other than this process made the change
	/// ([`outside`](Self::outside)).
	pub fn with_outside(mut self, outside: bool) -> Self {
		self.outside = outside;
		self
	}

	/// The event's location relative to its `root_key`, ie
	/// `store.subfolder().join(&path)`. This is the routing key compared against a
	/// store's [`subfolder`](BlobProvider::subfolder).
	pub fn root_relative_path(&self) -> FwdPath {
		self.store.subfolder().join(&self.path)
	}
}

/// A [`BlobEvent`] as data, without the live store it was emitted by: how a
/// change crosses a process, ie a server telling a browser over its
/// `ClientIo` channel that its package store changed, which the receiver
/// turns back into a [`BlobEvent`] on the store it reads the same files
/// through ([`into_event`](Self::into_event)). An event on the channel it
/// arrived through.
#[cfg(feature = "serde")]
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
pub struct StoreChange {
	/// The changed object's path within its store.
	pub path: FwdPath,
	/// What happened to it.
	pub kind: BlobEventKind,
}

#[cfg(feature = "serde")]
impl StoreChange {
	/// `event` as data, its path within the store it was emitted by.
	pub fn of(event: &BlobEvent) -> Self {
		Self {
			path: event.path.clone(),
			kind: event.kind,
		}
	}

	/// The change as a [`BlobEvent`] on `store`, the receiver's view of the
	/// same files.
	pub fn into_event(self, store: BlobStore) -> BlobEvent {
		BlobEvent::new(store, self.path, self.kind)
	}
}

/// Separator-aware prefix test: `true` if `key` is `scope` or a child of it.
///
/// An empty `scope` covers all keys. `a/b` never matches `a/bc`.
pub(crate) fn key_covers(scope: &FwdPath, key: &FwdPath) -> bool {
	scope.is_empty()
		|| key.as_str() == scope.as_str()
		|| key
			.as_str()
			.strip_prefix(scope.as_str())
			.is_some_and(|rest| rest.starts_with('/'))
}

/// Resource wrapping the global [`BlobEvent`] channel.
///
/// Providers send into the [`Sender`](async_channel::Sender); [`drain_blob_events`]
/// receives and triggers each event each [`PreUpdate`].
#[cfg(feature = "std")]
#[derive(Resource, Clone)]
pub(crate) struct BlobEventBus {
	/// Send half handed to provider watchers and write actions.
	pub sender: async_channel::Sender<BlobEvent>,
	receiver: async_channel::Receiver<BlobEvent>,
}

#[cfg(feature = "std")]
impl Default for BlobEventBus {
	fn default() -> Self {
		let (sender, receiver) = async_channel::unbounded();
		Self { sender, receiver }
	}
}

// the native directory watcher is the only publisher that pushes: the in-world
// stores hand their provider the bus `Sender` and let it send.
#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
impl BlobEventBus {
	/// Send a [`BlobEvent`] into the bus, ignoring a dropped receiver.
	pub fn send(&self, event: BlobEvent) { self.sender.try_send(event).ok(); }
}

/// Drains the [`BlobEventBus`] channel, triggering each [`BlobEvent`] globally.
#[cfg(feature = "std")]
pub(crate) fn drain_blob_events(
	bus: Res<BlobEventBus>,
	mut commands: Commands,
) {
	while let Ok(event) = bus.receiver.try_recv() {
		commands.trigger(event);
	}
}

/// Wakes the runner while the [`BlobEventBus`] holds events sent after this
/// update's drain, ie by an observer it triggered, so the next update drains
/// them.
#[cfg(feature = "std")]
pub(crate) fn wake_for_blob_events(
	bus: Res<BlobEventBus>,
	waker: Option<Res<FrameWaker>>,
) {
	if !bus.receiver.is_empty()
		&& let Some(waker) = waker
	{
		waker.wake();
	}
}

/// Marks each [`BlobStore`] `Changed` when it owns the event scope.
///
/// Deliberately asymmetric with [`propagate_blob_changes`]: a store's observable
/// surface is its *listing*, and only `Created` / `Removed` change that. Rewritten
/// bytes leave the listing identical, so marking every covering store on every
/// write would re-run each listing consumer (a `<RoutesFolder>` scan, a folder
/// render) for a set that did not change. A consumer that wants the bytes watches
/// the [`Blob`] instead.
///
/// Reading through `Mut`'s `Deref` in the filter does not mark; only the matched
/// `set_changed()` marks, so unrelated stores stay unchanged.
pub(crate) fn propagate_blob_store_changes(
	ev: On<BlobEvent>,
	mut stores: Query<&mut BlobStore>,
) {
	if matches!(ev.kind, BlobEventKind::Created | BlobEventKind::Removed) {
		stores
			.iter_mut()
			.filter(|store| store.did_change(&ev))
			.for_each(|mut store| store.set_changed());
	}
}

/// Marks each [`Blob`] `Changed` when the event is its object.
///
/// `Removed` marks the [`Blob`] `Changed` but never despawns it, deliberately: a
/// [`Blob`] is a handle to a *path*, not a claim that the object exists, and `get`
/// / `exists` already model absence. Despawning would destroy the entity (and any
/// components a runtime hung beside the handle) on a deletion the object may recover
/// from moments later, eg an editor that writes by remove-then-create, whose
/// re-creation then resurrects through the same untouched handle.
pub(crate) fn propagate_blob_changes(
	ev: On<BlobEvent>,
	mut blobs: Query<&mut Blob>,
) {
	blobs
		.iter_mut()
		.filter(|blob| blob.matches_event(&ev))
		.for_each(|mut blob| blob.set_changed());
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	#[beet_core::test]
	fn key_covers_is_separator_aware() {
		// empty scope covers all
		key_covers(&FwdPath::default(), &fwd_path!("a/b")).xpect_true();
		// exact match
		key_covers(&fwd_path!("a/b"), &fwd_path!("a/b")).xpect_true();
		// child
		key_covers(&fwd_path!("a"), &fwd_path!("a/b")).xpect_true();
		// sibling-prefix is not a cover
		key_covers(&fwd_path!("a/b"), &fwd_path!("a/bc")).xpect_false();
		// unrelated
		key_covers(&fwd_path!("a"), &fwd_path!("b")).xpect_false();
	}

	/// `did_change` / `matches_event` truth table across distinct instances,
	/// nested subfolders (same backing, covering), and a mismatched backing.
	#[beet_core::test]
	fn routing_truth_table() {
		let base = BlobStore::temp();
		let other = BlobStore::temp();
		let sub = base.with_subfolder(fwd_path!("folder"));
		let ev = BlobEvent::new(
			base.clone(),
			fwd_path!("folder/x.txt"),
			BlobEventKind::Created,
		);

		// base covers the event (root scope covers all)
		base.did_change(&ev).xpect_true();
		// the matching subfolder store covers it
		sub.did_change(&ev).xpect_true();
		// a non-covering sibling subfolder does not
		base.with_subfolder(fwd_path!("other"))
			.did_change(&ev)
			.xpect_false();
		// a different backing instance never matches
		other.did_change(&ev).xpect_false();

		// blob object-exact match
		base.blob(fwd_path!("folder/x.txt"))
			.matches_event(&ev)
			.xpect_true();
		base.blob(fwd_path!("folder/y.txt"))
			.matches_event(&ev)
			.xpect_false();
	}

	/// In-memory insert/remove emits events that mark the owning [`BlobStore`]
	/// `Changed`, and never a sibling store with a different backing.
	#[beet_core::test]
	fn propagates_to_owning_store_only() {
		#[derive(Default, Resource)]
		struct Changes {
			owner: usize,
			sibling: usize,
		}

		let mut app = App::new();
		app.add_plugins((MinimalPlugins, AsyncPlugin, StorePlugin))
			.init_resource::<Changes>();
		let store = InMemoryBlobStore::new();
		let owner = app.world_mut().spawn(store.clone()).id();
		let sibling = app.world_mut().spawn(InMemoryBlobStore::new()).id();
		app.add_systems(
			Update,
			move |stores: Query<Entity, Changed<BlobStore>>,
			      mut changes: ResMut<Changes>| {
				stores.iter().for_each(|entity| {
					if entity == owner {
						changes.owner += 1;
					} else if entity == sibling {
						changes.sibling += 1;
					}
				});
			},
		);
		// first update subscribes the watcher and clears insertion Changed
		app.update();
		app.world_mut().resource_mut::<Changes>().owner = 0;
		app.world_mut().resource_mut::<Changes>().sibling = 0;

		// insert through the store (immediate + synchronous emit), then the next
		// update drains the bus and propagates
		async_ext::block_on(
			BlobStore::new(store).insert(&fwd_path!("a.txt"), "a"),
		)
		.unwrap();
		app.update();

		(app.world().resource::<Changes>().owner > 0).xpect_true();
		app.world().resource::<Changes>().sibling.xpect_eq(0);
	}

	/// The in-memory watcher emits a `Created` then a `Removed` [`BlobEvent`] for an
	/// insert then a remove of the same object, drained through the bus into the
	/// global `On<BlobEvent>`. The store-agnostic watcher path live reload rides.
	#[beet_core::test]
	async fn in_memory_watcher_emits_created_then_removed() {
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, AsyncPlugin, StorePlugin));
		let kinds = Store::<Vec<BlobEventKind>>::default();
		let captor = kinds.clone();
		app.world_mut()
			.add_observer(move |ev: On<BlobEvent>| captor.push(ev.kind));
		// spawning the store subscribes its watcher; the first update flushes it
		let store = InMemoryBlobStore::new();
		app.world_mut().spawn(store.clone());
		app.update();

		let handle = BlobStore::new(store);
		handle.insert(&fwd_path!("a.txt"), "a").await.unwrap();
		app.update();
		handle.remove(&fwd_path!("a.txt")).await.unwrap();
		app.update();

		kinds
			.get()
			.xpect_eq(vec![BlobEventKind::Created, BlobEventKind::Removed]);
	}
}
