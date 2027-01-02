//! [`CountingBlobStore`]: a store counting the operations made on it.
use crate::prelude::*;
use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use beet_core::prelude::*;
use bevy::platform::sync::Mutex;
use bytes::Bytes;
use core::ops::Range;
use core::sync::atomic::AtomicUsize;
use core::sync::atomic::Ordering;

/// A store serving every operation from the provider it wraps and counting
/// each by its [`BlobOp`]: for a test bounding the work a path does by what
/// it asks of a store, never by how long it takes.
///
/// Its counts are shared by every clone and every scope of it
/// ([`with_subfolder`](BlobProvider::with_subfolder), [`base`](BlobProvider::base)),
/// so a test keeps a clone and reads what a runtime holding another did.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// let counting = CountingBlobStore::new(InMemoryBlobStore::new());
/// let store = BlobStore::new(counting.clone());
/// store.insert(&fwd_path!("a.txt"), "a").await?;
/// store.get(&fwd_path!("a.txt")).await?;
/// counting.calls(BlobOp::Insert).xpect_eq(1);
/// counting.total_calls().xpect_eq(2);
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
pub struct CountingBlobStore {
	/// The provider every operation reaches.
	inner: Box<dyn BlobProvider>,
	/// How many times each operation was called, failed or not.
	calls: Arc<[AtomicUsize; BlobOp::COUNT]>,
	/// Each object read whole, see [`repeated_reads`](Self::repeated_reads).
	reads: Arc<Mutex<Vec<FwdPath>>>,
	/// Whether each write yields once before it lands, as a write to a file
	/// would, so concurrent writers interleave.
	yield_writes: bool,
	/// Whether each call yields once after it is answered, see
	/// [`with_yielding_answers`](Self::with_yielding_answers).
	yield_answers: bool,
	/// How long each write waits to answer once it has landed.
	late_answers: Option<Duration>,
	/// Whether each write is refused, as a store out of room refuses one.
	refuse_writes: bool,
	/// How many bytes the store takes in all, see [`with_room`](Self::with_room).
	room: Option<u64>,
	/// Where calls are held, see [`hold_from`](Self::hold_from).
	hold: Arc<CallHold>,
	/// The writes left before the machine stops, see
	/// [`stop_after`](Self::stop_after).
	writes_left: Arc<AtomicUsize>,
}

/// The calls a [`CountingBlobStore`] holds.
struct CallHold {
	/// How many calls are served before the rest wait.
	after: AtomicUsize,
	/// What a held call waits on.
	gate: Arc<async_lock::RwLock<()>>,
}

impl Default for CallHold {
	fn default() -> Self {
		Self {
			after: AtomicUsize::new(usize::MAX),
			gate: default(),
		}
	}
}

/// An operation of a [`BlobProvider`] a [`CountingBlobStore`] counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlobOp {
	/// [`BlobProvider::insert`].
	Insert,
	/// [`BlobProvider::insert_from`].
	InsertFrom,
	/// [`BlobProvider::insert_body`].
	InsertBody,
	/// [`BlobProvider::insert_if`].
	InsertIf,
	/// [`BlobProvider::get`] and [`BlobProvider::try_get`].
	Get,
	/// [`BlobProvider::get_range`].
	GetRange,
	/// [`BlobProvider::get_versioned`].
	GetVersioned,
	/// [`BlobProvider::version`].
	Version,
	/// [`BlobProvider::exists`].
	Exists,
	/// [`BlobProvider::stat`].
	Stat,
	/// [`BlobProvider::size`].
	Size,
	/// [`BlobProvider::list`].
	List,
	/// [`BlobProvider::list_folder`].
	ListFolder,
	/// [`BlobProvider::list_stats`].
	ListStats,
	/// [`BlobProvider::store_is_empty`].
	IsEmpty,
	/// [`BlobProvider::remove`].
	Remove,
	/// [`BlobProvider::remove_if`].
	RemoveIf,
	/// [`BlobProvider::get_folder_tree`].
	GetFolderTree,
}

impl BlobOp {
	const COUNT: usize = 18;
	/// Each that changes what the store holds.
	const WRITES: [Self; 6] = [
		Self::Insert,
		Self::InsertFrom,
		Self::InsertBody,
		Self::InsertIf,
		Self::Remove,
		Self::RemoveIf,
	];
}

impl Clone for CountingBlobStore {
	fn clone(&self) -> Self { self.scoped(self.inner.box_clone()) }
}

impl CountingBlobStore {
	/// The objects of `inner`, counting from zero.
	pub fn new(inner: impl BlobProvider) -> Self {
		Self {
			inner: Box::new(inner),
			calls: default(),
			reads: default(),
			yield_writes: false,
			yield_answers: false,
			late_answers: None,
			refuse_writes: false,
			room: None,
			hold: default(),
			writes_left: Arc::new(AtomicUsize::new(usize::MAX)),
		}
	}

	/// Yield once before each write lands, as a write to a file would, so
	/// writers racing through one handle interleave.
	pub fn with_yielding_writes(mut self) -> Self {
		self.yield_writes = true;
		self
	}

	/// Yield once after each call is served, reads among them, so another
	/// acts between what a path finds and what it does about it.
	pub fn with_yielding_answers(mut self) -> Self {
		self.yield_answers = true;
		self
	}

	/// Answer each write `delay` after it has landed, as a store across a
	/// network would, so what a write announces is seen before its answer.
	pub fn with_late_answers(mut self, delay: Duration) -> Self {
		self.late_answers = Some(delay);
		self
	}

	/// Refuse each write, as a store out of room does, what it holds still
	/// read.
	pub fn with_refused_writes(mut self) -> Self {
		self.refuse_writes = true;
		self
	}

	/// Refuse an [`insert`](BlobProvider::insert) or an
	/// [`insert_from`](BlobProvider::insert_from) that would have the store hold
	/// more than `room` bytes, as a browser out of room does.
	pub fn with_room(mut self, room: u64) -> Self {
		self.room = Some(room);
		self
	}

	/// `write`, of `size` bytes at `path`, refused where the store has no room
	/// for them.
	fn within_room(
		&self,
		path: &FwdPath,
		size: u64,
		write: SendBoxedFuture<Result>,
	) -> SendBoxedFuture<Result> {
		let Some(room) = self.room else {
			return write;
		};
		let (inner, full, path) =
			(self.inner.box_clone(), self.full(), path.clone());
		Box::pin(async move {
			let held = inner
				.list_stats()
				.await?
				.into_iter()
				.filter(|(held, _)| *held != path)
				.map(|(_, stat)| stat.size)
				.sum::<u64>();
			match held + size > room {
				true => Err(full),
				false => write.await,
			}
		})
	}

	/// The error of a write there is no room for.
	fn full(&self) -> BevyError {
		BlobStoreFull {
			store: self.describe().into(),
			reason: "a test's".into(),
		}
		.into()
	}

	/// How many times `op` was called, failed or not.
	pub fn calls(&self, op: BlobOp) -> usize {
		self.calls[op as usize].load(Ordering::SeqCst)
	}

	/// How many operations were called, of every kind.
	pub fn total_calls(&self) -> usize {
		self.calls
			.iter()
			.map(|calls| calls.load(Ordering::SeqCst))
			.sum()
	}

	/// How many writes were called, removals among them.
	pub fn total_writes(&self) -> usize {
		BlobOp::WRITES.iter().map(|op| self.calls(*op)).sum()
	}

	/// Land `writes` more writes, then fail every operation, reads among them,
	/// as a machine stopped there would: for a test stopping a caller at each
	/// step it takes.
	pub fn stop_after(&self, writes: usize) {
		self.writes_left.store(writes, Ordering::SeqCst);
	}

	/// Whether [`stop_after`](Self::stop_after)'s writes are spent.
	pub fn is_stopped(&self) -> bool {
		self.writes_left.load(Ordering::SeqCst) == 0
	}

	/// The error of every operation once stopped.
	fn stopped() -> BevyError { bevyhow!("counting: the machine stopped") }

	/// Each object read whole more than once, by its path from the store's
	/// root and how many times, in path order: for a test that nothing is
	/// asked for again once it has been answered or while it is on its way.
	pub fn repeated_reads(&self) -> Vec<(FwdPath, usize)> {
		let mut counts = BTreeMap::<FwdPath, usize>::new();
		for path in self.reads.lock().unwrap().iter() {
			*counts.entry(path.clone()).or_default() += 1;
		}
		counts.into_iter().filter(|(_, count)| *count > 1).collect()
	}

	/// Count a whole read of the object at `path`.
	fn read_whole<T: 'static + Send>(
		&self,
		path: &FwdPath,
		serve: SendBoxedFuture<Result<T>>,
	) -> SendBoxedFuture<Result<T>> {
		let path = self.inner.subfolder().join(path);
		self.reads.lock().unwrap().push(path);
		self.call(BlobOp::Get, serve)
	}

	/// This store's counts over another provider, ie a scope of its own.
	fn scoped(&self, inner: Box<dyn BlobProvider>) -> Self {
		Self {
			inner,
			calls: self.calls.clone(),
			reads: self.reads.clone(),
			yield_writes: self.yield_writes,
			yield_answers: self.yield_answers,
			late_answers: self.late_answers,
			refuse_writes: self.refuse_writes,
			room: self.room,
			hold: self.hold.clone(),
			writes_left: self.writes_left.clone(),
		}
	}

	/// Serve `calls` more operations and hold every one after until the guard
	/// drops, so a test acts at an exact point of what a path does.
	///
	/// # Panics
	/// Panics where calls are already held.
	pub fn hold_from(
		&self,
		calls: usize,
	) -> async_lock::RwLockWriteGuardArc<()> {
		let guard = self.hold.gate.try_write_arc().expect("already held");
		self.hold
			.after
			.store(self.total_calls() + calls, Ordering::SeqCst);
		guard
	}

	/// Count a read of `op`, failed once the machine has stopped.
	fn call<T: 'static + Send>(
		&self,
		op: BlobOp,
		serve: SendBoxedFuture<Result<T>>,
	) -> SendBoxedFuture<Result<T>> {
		let serve = match self.is_stopped() {
			true => Box::pin(async { Err(Self::stopped()) }),
			false => serve,
		};
		self.counted(op, serve)
	}

	/// Count a call of `op`, answered by `serve` once nothing holds it.
	fn counted<T: 'static + Send>(
		&self,
		op: BlobOp,
		serve: SendBoxedFuture<Result<T>>,
	) -> SendBoxedFuture<Result<T>> {
		let earlier = self.total_calls();
		self.calls[op as usize].fetch_add(1, Ordering::SeqCst);
		let serve = match self.yield_answers {
			true => Box::pin(async move {
				let answer = serve.await;
				async_ext::yield_now().await;
				answer
			}),
			false => serve,
		};
		if earlier < self.hold.after.load(Ordering::SeqCst) {
			return serve;
		}
		let gate = self.hold.gate.clone();
		Box::pin(async move {
			drop(gate.read_arc().await);
			serve.await
		})
	}

	/// Count a write of `op`, refused where writes are, else yielding first
	/// where writes yield and waiting after where they answer late.
	fn write<T: 'static + Send>(
		&self,
		op: BlobOp,
		write: SendBoxedFuture<Result<T>>,
	) -> SendBoxedFuture<Result<T>> {
		let write = match self.refuse_writes {
			true => {
				let full = self.full();
				Box::pin(async move { Err(full) })
			}
			false => write,
		};
		// the last write spared lands, though every call after it fails
		let is_spared = self
			.writes_left
			.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
				match left {
					usize::MAX => Some(left),
					left => left.checked_sub(1),
				}
			})
			.is_ok();
		let write = match is_spared {
			true => write,
			false => Box::pin(async { Err(Self::stopped()) }),
		};
		let write = self.counted(op, write);
		let (yields, late) = (self.yield_writes, self.late_answers);
		if !yields && late.is_none() {
			return write;
		}
		Box::pin(async move {
			if yields {
				async_ext::yield_now().await;
			}
			let written = write.await;
			if let Some(delay) = late {
				time_ext::sleep(delay).await;
			}
			written
		})
	}
}

impl StoreBackend for CountingBlobStore {
	fn id(&self) -> &'static str { self.inner.id() }
	fn describe(&self) -> String {
		format!("counting {}", self.inner.describe())
	}
	fn region(&self) -> Option<String> { self.inner.region() }
	fn store_exists(&self) -> SendBoxedFuture<Result<bool>> {
		self.inner.store_exists()
	}
	fn store_create(&self) -> SendBoxedFuture<Result> {
		self.inner.store_create()
	}
	fn store_remove(&self) -> SendBoxedFuture<Result> {
		self.inner.store_remove()
	}
}

impl BlobProvider for CountingBlobStore {
	fn box_clone(&self) -> Box<dyn BlobProvider> { Box::new(self.clone()) }
	fn with_subfolder(&self, path: FwdPath) -> Box<dyn BlobProvider> {
		Box::new(self.scoped(self.inner.with_subfolder(path)))
	}
	fn base(&self) -> Box<dyn BlobProvider> {
		Box::new(self.scoped(self.inner.base()))
	}
	fn rebase(
		&self,
		entry_name: &FwdPath,
		root: &SmolPath,
	) -> Result<(Box<dyn BlobProvider>, FwdPath)> {
		let (inner, entry_name) = self.inner.rebase(entry_name, root)?;
		(
			Box::new(self.scoped(inner)) as Box<dyn BlobProvider>,
			entry_name,
		)
			.xok()
	}
	fn reroot(&self, root: &SmolPath) -> Result<Box<dyn BlobProvider>> {
		(Box::new(self.scoped(self.inner.reroot(root)?))
			as Box<dyn BlobProvider>)
			.xok()
	}
	fn root_key(&self) -> SmolStr { self.inner.root_key() }
	fn subfolder(&self) -> FwdPath { self.inner.subfolder() }
	fn watch_dir(&self) -> Option<AbsPath> { self.inner.watch_dir() }
	fn base_dir(&self) -> Option<AbsPath> { self.inner.base_dir() }
	fn write_dir(&self) -> Option<AbsPath> { self.inner.write_dir() }
	fn did_change(&self, event: &BlobEvent) -> bool {
		self.inner.did_change(event)
	}
	fn matches_object(&self, event: &BlobEvent, path: &FwdPath) -> bool {
		self.inner.matches_object(event, path)
	}
	fn store_is_empty(&self) -> SendBoxedFuture<Result<bool>> {
		self.call(BlobOp::IsEmpty, self.inner.store_is_empty())
	}
	fn insert(&self, path: &FwdPath, body: Bytes) -> SendBoxedFuture<Result> {
		let size = body.len() as u64;
		let write = self.inner.insert(path, body);
		self.write(BlobOp::Insert, self.within_room(path, size, write))
	}
	fn insert_from(
		&self,
		path: &FwdPath,
		source: BlobSource,
	) -> SendBoxedFuture<Result> {
		let size = source.size();
		let write = self.inner.insert_from(path, source);
		self.write(BlobOp::InsertFrom, self.within_room(path, size, write))
	}
	fn insert_body(
		&self,
		path: &FwdPath,
		body: Body,
	) -> SendBoxedFuture<Result> {
		self.write(BlobOp::InsertBody, self.inner.insert_body(path, body))
	}
	fn list(&self) -> SendBoxedFuture<Result<Vec<FwdPath>>> {
		self.call(BlobOp::List, self.inner.list())
	}
	fn list_folder(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<BlobFolder>> {
		self.call(BlobOp::ListFolder, self.inner.list_folder(path))
	}
	fn get(&self, path: &FwdPath) -> SendBoxedFuture<Result<Bytes>> {
		self.read_whole(path, self.inner.get(path))
	}
	fn try_get(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<Bytes>>> {
		self.read_whole(path, self.inner.try_get(path))
	}
	fn get_range(
		&self,
		path: &FwdPath,
		range: Range<u64>,
	) -> SendBoxedFuture<Result<Bytes>> {
		self.call(BlobOp::GetRange, self.inner.get_range(path, range))
	}
	fn local_path(&self, path: &FwdPath) -> Option<AbsPath> {
		self.inner.local_path(path)
	}
	fn exists(&self, path: &FwdPath) -> SendBoxedFuture<Result<bool>> {
		self.call(BlobOp::Exists, self.inner.exists(path))
	}
	fn remove(&self, path: &FwdPath) -> SendBoxedFuture<Result> {
		self.write(BlobOp::Remove, self.inner.remove(path))
	}
	fn conditional_writes(&self) -> bool { self.inner.conditional_writes() }
	fn get_versioned(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<(Bytes, BlobVersion)>>> {
		self.call(BlobOp::GetVersioned, self.inner.get_versioned(path))
	}
	fn insert_if(
		&self,
		path: &FwdPath,
		body: Bytes,
		condition: BlobCondition,
	) -> SendBoxedFuture<Result<BlobVersion>> {
		self.write(
			BlobOp::InsertIf,
			self.inner.insert_if(path, body, condition),
		)
	}
	fn remove_if(
		&self,
		path: &FwdPath,
		condition: BlobCondition,
	) -> SendBoxedFuture<Result> {
		self.write(BlobOp::RemoveIf, self.inner.remove_if(path, condition))
	}
	fn version(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<BlobVersion>>> {
		self.call(BlobOp::Version, self.inner.version(path))
	}
	fn stat(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<BlobStat>>> {
		self.call(BlobOp::Stat, self.inner.stat(path))
	}
	fn size(&self, path: &FwdPath) -> SendBoxedFuture<Result<Option<u64>>> {
		self.call(BlobOp::Size, self.inner.size(path))
	}
	fn list_stats(&self) -> SendBoxedFuture<Result<Vec<(FwdPath, BlobStat)>>> {
		self.call(BlobOp::ListStats, self.inner.list_stats())
	}
	fn get_folder_tree(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<Vec<(FwdPath, Bytes)>>>> {
		self.call(BlobOp::GetFolderTree, self.inner.get_folder_tree(path))
	}
	fn empty_links(&self) -> SendBoxedFuture<Result<Vec<FwdPath>>> {
		self.inner.empty_links()
	}
	fn public_url(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<String>>> {
		self.inner.public_url(path)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// A scope's calls count toward the store it was scoped from, a path read
	/// twice told apart from one read once.
	#[beet_core::test]
	async fn scopes_share_counts() {
		let counting = CountingBlobStore::new(InMemoryBlobStore::new());
		let docs =
			BlobStore::new(counting.clone()).with_subfolder(fwd_path!("docs"));
		docs.insert(&fwd_path!("a.md"), "a").await.unwrap();
		docs.list().await.unwrap();
		counting.calls(BlobOp::Insert).xpect_eq(1);
		counting.calls(BlobOp::List).xpect_eq(1);
		counting.calls(BlobOp::Get).xpect_eq(0);
		docs.insert(&fwd_path!("b.md"), "b").await.unwrap();
		docs.get(&fwd_path!("b.md")).await.unwrap();
		docs.get(&fwd_path!("a.md")).await.unwrap();
		BlobStore::new(counting.clone())
			.get(&fwd_path!("docs/a.md"))
			.await
			.unwrap();
		counting
			.repeated_reads()
			.xpect_eq(vec![(fwd_path!("docs/a.md"), 2)]);
	}

	/// A machine stopped after a write has that write and nothing later, and
	/// answers nothing more.
	#[beet_core::test]
	async fn stops_after_a_write() {
		let inner = InMemoryBlobStore::new();
		let counting = CountingBlobStore::new(inner.clone());
		let store = BlobStore::new(counting.clone());
		counting.stop_after(1);
		store.insert(&fwd_path!("a.txt"), "a").await.unwrap();
		counting.is_stopped().xpect_true();
		store.insert(&fwd_path!("b.txt"), "b").await.xpect_err();
		store.remove(&fwd_path!("a.txt")).await.xpect_err();
		store.get(&fwd_path!("a.txt")).await.xpect_err();
		counting.total_writes().xpect_eq(3);
		BlobStore::new(inner)
			.list()
			.await
			.unwrap()
			.xpect_eq(vec![fwd_path!("a.txt")]);
	}
}
