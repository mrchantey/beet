//! The store a thread's records persist in, see [`ThreadStore`].
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::exports::bytes::Bytes;
use beet_net::prelude::*;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::Mutex;

/// The stored threads of one folder, the truth every window of them is
/// open onto, in the table store declared at or above the mount.
///
/// A thread is a folder of documents named by its [`ThreadId`], its own
/// partition of that store: `index` its [`Thread`] and [`Participants`],
/// `actors/<name>` and `posts/<id>`, each a row of components keyed by its
/// path. The root partition holds a copy of each `index`, so a folder's
/// threads are found by the mount their [`Thread`] names, the newest with
/// one read of one row. No query or atomic batch spans two threads.
///
/// Creating a thread writes its actors, seed and index in one batch, then
/// the root's copy of it, so a listed thread is whole and a crash between
/// the two leaves one the next entry to the folder lists. A store without
/// atomic batches is refused, and one without indexes taken with a warning
/// ([`Self::new`]).
///
/// A window opens on the newest of a thread's posts and reads older ones as
/// needed ([`Self::open`], [`Self::read_older`]), each read a range of keys
/// in one partition after another along a branch's lineage, with the actors
/// that authored them and their metadata, never a whole table.
///
/// A window's records flush into it as they change, each flush one atomic
/// batch of the posts it has not written and their metadata, a task of its
/// own; [`ThreadStore::flush`] awaits every one, so a window is torn down
/// only once its records are written. A flush whose write failed is kept and
/// written again with the next, and one still failing is `flush`'s error, so
/// a caller answered `Ok` knows every completed post is stored. The bytes of
/// a file a post holds are written to `blobs/<thread>/<cid>` in the nearest
/// blob store before its row, so a stored reference always resolves.
///
/// The store holds everything, a deleted post's body and an edit's original
/// included, and so does every read of it ([`Self::posts`], [`Self::open`]):
/// what an actor reads is the records shown
/// ([`ThreadRecords::shown`]). An edit or a deletion is written by the window
/// making it, as one batch ([`EditPost`], [`DeletePost`]).
#[derive(Clone, Component)]
#[require(SyncedRecords)]
pub struct ThreadStore {
	/// The tables every thread is kept in, and the blobs the bytes of a
	/// post's file are, with a component too long for its row.
	tables: TableDocStore,
	/// The documents they are, each thread a folder.
	documents: DocStore,
	/// The documents of the package the threads are of, where an actor of
	/// its own is named, `None` where there is none to ask.
	package: Option<DocStore>,
	/// The mount's filled folder, which each of its threads names.
	folder: FwdPath,
	/// How many posts a window without an agent opens on, and how many
	/// more each read of older posts takes.
	load: usize,
	/// The flushes not yet written, oldest first, each kept until its write
	/// lands ([`Self::write_queued`]).
	queued: Arc<Mutex<Vec<Arc<ThreadFlush>>>>,
	/// Held by the one task writing them.
	writing: Arc<async_lock::Mutex<()>>,
}

/// How far back a window opens onto its thread ([`ThreadStore::open`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reach {
	/// Every post, for a window holding an agent, whose context is the
	/// whole thread until a compaction bounds it.
	Whole,
	/// The newest `count` posts, back to the last word at least, and the
	/// seed before them when `seed`, which a canonical window always holds.
	Newest {
		/// How many of the newest posts.
		count: usize,
		/// Whether the seed is held apart from the run.
		seed: bool,
	},
	/// Back through the newest compaction of each of `agents`, a window
	/// whose every agent compacts ([`Compact`](crate::prelude::Compact)):
	/// each agent's context, and the seed held apart; the whole thread when
	/// any of them has no compaction yet.
	Compacted {
		/// The agents whose contexts the window holds.
		agents: Vec<ActorId>,
	},
}

/// A post read, with what is known of the response it came in.
type ReadPost = (LoadedPost, Option<ResponseMeta>);

impl ThreadStore {
	/// The threads kept under `folder` in `tables`, each a partition of its
	/// own.
	///
	/// ## Errors
	///
	/// Errors when `tables` lacks atomic batches, naming it and the fix. One
	/// without indexes is taken with a warning: finding a thread, a reply or a
	/// compaction there reads every row.
	pub fn new(tables: TableStore, folder: FwdPath) -> Result<Self> {
		TableDocStore::new(tables, DocBlobs::None)
			.with_partition(DocPartition::Child)
			.xmap(|tables| Self::over(tables, folder))
	}

	/// The threads kept under `folder` in the repo `pds` is scoped to, which
	/// has no partitions: every thread's documents are records of the one
	/// collection.
	///
	/// ## Errors
	///
	/// As [`Self::new`].
	pub fn of_pds(pds: Pds, folder: FwdPath) -> Result<Self> {
		Self::over(TableDocStore::of_pds(pds), folder)
	}

	/// The threads in `tables`, indexed by a folder's threads and a thread's
	/// posts by what they are about, what they are and where they were
	/// brought from.
	fn over(tables: TableDocStore, folder: FwdPath) -> Result<Self> {
		let store = tables.tables();
		if !store.supports(Capability::AtomicApply) {
			bevybail!(
				"a thread's store needs {}, which `{}` lacks: declare one that has them, ie `<FsStore path=\"..\" {{JsonTableStore}}/>` or `<SqliteStore path=\"..\"/>`",
				Capability::AtomicApply,
				store.describe()
			);
		}
		if !store.supports(Capability::Indexes) {
			warn_once!(
				"the threads of `{}` are found by reading every row: it keeps no indexes",
				store.describe()
			);
		}
		// a kind by whoever said it first reads two components
		let by_content = TableIndex {
			name: Self::BY_CONTENT.into(),
			fields: [
				TableIndex::over("content", &Post::DEF, ["content"]),
				TableIndex::over("author", &DocMeta::DEF, [FieldPath::parse(
					"authors.[0]",
				)]),
			]
			.into_iter()
			.flat_map(|index| index.fields)
			.collect(),
		};
		let tables = tables.with_indexes([
			TableIndex::over(Self::BY_MOUNT, &Thread::DEF, ["mount"]),
			TableIndex::over(Self::BY_SUBJECT, &Post::DEF, ["subject"]),
			by_content,
			TableIndex::over(Self::BY_ORIGIN, &Post::DEF, ["origin"]),
		]);
		Self {
			documents: DocStore::new(tables.clone()),
			tables,
			package: None,
			folder,
			load: MountThreadStore::DEFAULT_LOAD,
			queued: default(),
			writing: default(),
		}
		.xok()
	}

	const BY_MOUNT: &str = "by_mount";
	const BY_SUBJECT: &str = "by_subject";
	const BY_CONTENT: &str = "by_content";
	const BY_ORIGIN: &str = "by_origin";

	/// Open windows on the newest `load` posts and read `load` more at a
	/// time.
	pub fn with_load(mut self, load: usize) -> Self {
		self.load = load.max(1);
		self
	}

	/// How many posts a window without an agent opens on, and how many more
	/// each read of older posts takes.
	pub fn load(&self) -> usize { self.load }

	/// Write the bytes of posts' files to `blobs`.
	pub fn with_blobs(mut self, blobs: BlobStore) -> Self {
		self.tables = self.tables.with_blobs(DocBlobs::beside(&blobs));
		self.documents = DocStore::new(self.tables.clone());
		self
	}

	/// Name the actors `package` holds by their documents there.
	pub fn with_package(mut self, package: DocStore) -> Self {
		self.package = Some(package);
		self
	}

	/// The documents of every thread kept beside this folder's.
	pub(super) fn documents(&self) -> &DocStore { &self.documents }

	/// Whether a blob store keeps the bytes of posts' files.
	pub fn keeps_blobs(&self) -> bool {
		!matches!(self.tables.blobs(), DocBlobs::None)
	}

	/// The folder this store's threads are listed under.
	pub fn folder(&self) -> &FwdPath { &self.folder }

	/// Ensure the backing store exists, creating it if needed.
	pub async fn try_create(&self) -> Result {
		self.tables.tables().store_try_create().await?;
		self.settle().await
	}

	/// List each thread a process died before listing.
	pub(crate) async fn settle(&self) -> Result {
		self.tables.settle().await?;
		OK
	}

	/// Whether the backing store exists, so a read writes nothing to find
	/// out that it lists no thread.
	pub async fn exists(&self) -> Result<bool> {
		self.tables.tables().store_exists().await
	}

	/// Which table store this is, for keying what is shared by every handle
	/// onto it.
	pub fn describe(&self) -> String { self.tables.describe() }

	/// Every thread listed in this folder, by id, never one of a nested
	/// folder.
	pub async fn threads(&self) -> Result<Vec<Thread>> {
		let mut threads = Vec::new();
		let mut cursor = None;
		loop {
			let page = self
				.listed(IndexScan::default().with_cursor(cursor))
				.await?;
			threads.extend(page.rows);
			cursor = page.cursor;
			if cursor.is_none() {
				return threads.xok();
			}
		}
	}

	/// The newest thread listed in this folder, the one an entry
	/// continues: one row of the root partition.
	pub async fn newest(&self) -> Result<Option<Thread>> {
		self.listed(IndexScan::default().reverse().limit(1))
			.await?
			.rows
			.pop()
			.xok()
	}

	/// The thread `id`, if this folder lists it.
	pub async fn thread(&self, id: ThreadId) -> Result<Option<Thread>> {
		self.read_thread(id)
			.await?
			.map(|document| document.thread)
			.filter(|thread| thread.mount() == &self.folder)
			.xok()
	}

	/// Every post of `thread` alone, by [`PostId`], its whole table, for a
	/// program reading everything, what was edited away and deleted
	/// included: a window reads only as far as it needs
	/// ([`Self::open`]), and a branch's inherited posts are its parent's.
	pub async fn posts(&self, thread: ThreadId) -> Result<Vec<LoadedPost>> {
		let scan = DocScan::beneath(ThreadPaths::posts(thread)?);
		self.read_posts(scan, None)
			.await?
			.0
			.into_iter()
			.map(|(post, _)| post)
			.collect::<Vec<_>>()
			.xok()
	}

	/// The actors of `thread` alone, its own and then its package's.
	pub async fn actors(&self, thread: ThreadId) -> Result<Vec<ThreadActor>> {
		let participants = self
			.read_thread(thread)
			.await?
			.map(|document| document.participants)
			.unwrap_or_default();
		let mut actors = self
			.documents
			.list_all::<()>(DocScan::beneath(ThreadPaths::actors(thread)?))
			.await?
			.iter()
			.map(|document| {
				ThreadActor::of_document(
					ThreadPaths::own_actor(document.path())?,
					document.meta().title.clone(),
					&participants,
				)
				.xok()
			})
			.collect::<Result<Vec<_>>>()?;
		for id in participants.of_package() {
			actors.extend(self.actor(thread, id, &participants).await?);
		}
		actors.xok()
	}

	/// The actor `id` of `thread`, `None` for one of the thread's own with no
	/// document.
	async fn actor(
		&self,
		thread: ThreadId,
		id: ActorId,
		participants: &Participants,
	) -> Result<Option<ThreadActor>> {
		let title = match (ThreadPaths::actor(thread, &id)?, &self.package) {
			(Some(own), _) => match self.documents.get::<()>(&own).await? {
				Some(document) => document.meta().title.clone(),
				None => return Ok(None),
			},
			(None, Some(package)) => {
				let path = id.package_path().unwrap_or_default();
				package
					.get::<()>(&path)
					.await?
					.and_then(|document| document.meta().title.clone())
			}
			(None, None) => None,
		};
		ThreadActor::of_document(id, title, participants)
			.xsome()
			.xok()
	}

	/// Whether `post` is in `thread`'s history: its own, or for a branch its
	/// parent's up to the branch point, recursively.
	///
	/// ## Errors
	///
	/// Errors when a branch names a thread the store lacks, or the branches
	/// form a cycle.
	pub async fn holds_post(
		&self,
		thread: &Thread,
		post: PostId,
	) -> Result<bool> {
		for (id, until) in self.lineage(thread).await? {
			let path = ThreadPaths::post(id, post)?;
			if until.is_none_or(|until| post <= until)
				&& self.documents.get::<()>(&path).await?.is_some()
			{
				return Ok(true);
			}
		}
		Ok(false)
	}

	/// The post `id` of `thread`'s history, its own or for a branch its
	/// parent's up to the branch point, everything included.
	///
	/// ## Errors
	///
	/// Errors as [`Self::open`].
	pub async fn read_post(
		&self,
		thread: &Thread,
		id: PostId,
	) -> Result<Option<LoadedPost>> {
		for (partition, until) in self.lineage(thread).await? {
			if until.is_some_and(|until| id > until) {
				continue;
			}
			let path = ThreadPaths::post(partition, id)?;
			if let Some(document) = self.documents.get(&path).await? {
				let (post, _) = LoadedPost::of_document(document)?;
				return post.xsome().xok();
			}
		}
		Ok(None)
	}

	/// Up to `count` posts of `thread`'s history from `from` on, oldest
	/// first, across a branch's lineage, with their authors and metadata:
	/// everything, a deleted post's body and an edit's original included.
	///
	/// ## Errors
	///
	/// Errors as [`Self::open`].
	pub async fn read_from(
		&self,
		thread: &Thread,
		from: PostId,
		count: usize,
	) -> Result<ThreadRecords> {
		let lineage = self.lineage(thread).await?;
		let mut posts = Vec::<ReadPost>::new();
		// the root's segment is the oldest, so read from it forward
		for (partition, until) in lineage.iter().rev() {
			if posts.len() >= count {
				break;
			}
			let path = |id| ThreadPaths::post(*partition, id);
			let mut scan = DocScan::beneath(ThreadPaths::posts(*partition)?)
				.from(path(from)?);
			if let Some(until) = until {
				scan = scan.through(path(*until)?);
			}
			// a branch's own posts follow the point it left its parent at
			if let Some((after, _)) = posts.last() {
				scan = scan.after(path(after.id())?);
			}
			let left = Some(count - posts.len());
			posts.append(&mut self.read_posts(scan, left).await?.0);
		}
		self.records_of(&lineage, posts, None).await
	}

	/// The posts of `origin` in `thread`'s history ([`Post::origin`]), by
	/// [`PostId`], found by the `by_origin` index.
	///
	/// ## Errors
	///
	/// Errors as [`Self::open`].
	pub async fn posts_of_origin(
		&self,
		thread: &Thread,
		origin: &str,
	) -> Result<Vec<LoadedPost>> {
		self.scan_origins(thread, IndexScan::default().eq([origin]), None)
			.await
	}

	/// Whether any post of `thread`'s history came from elsewhere, carrying
	/// an origin ([`Post::origin`]).
	///
	/// ## Errors
	///
	/// Errors as [`Self::open`].
	pub async fn holds_origin(&self, thread: &Thread) -> Result<bool> {
		// a post of no origin sorts first, as null
		let scan = IndexScan::default().after([Value::Null]);
		let found = self.scan_origins(thread, scan, Some(1)).await?;
		(!found.is_empty()).xok()
	}

	/// The posts of `thread`'s history within `scan` of the `by_origin`
	/// index, by [`PostId`], stopping once `count` are found.
	async fn scan_origins(
		&self,
		thread: &Thread,
		mut scan: IndexScan,
		count: Option<usize>,
	) -> Result<Vec<LoadedPost>> {
		scan.limit = count;
		let enough = |posts: &Vec<LoadedPost>| {
			count.is_some_and(|count| posts.len() >= count)
		};
		let mut posts = Vec::new();
		for (partition, until) in self.lineage(thread).await? {
			let mut cursor = None;
			while !enough(&posts) {
				let page = self
					.find_posts(
						partition,
						Self::BY_ORIGIN,
						scan.clone().with_cursor(cursor),
					)
					.await?;
				posts.extend(page.rows.into_iter().filter(|post| {
					until.is_none_or(|until| post.id() <= until)
				}));
				cursor = page.cursor;
				if cursor.is_none() {
					break;
				}
			}
		}
		posts.sort_by_key(LoadedPost::id);
		posts.xok()
	}

	/// The oldest of each of `agents`' newest compaction across `thread`'s
	/// lineage, found by the `by_content` index, `None` when any of them has
	/// none. On a backend whose index lags, ie Dynamo, an older compaction
	/// may be found, which reads more posts, never fewer.
	///
	/// ## Errors
	///
	/// Errors as [`Self::open`].
	pub async fn oldest_newest_compaction(
		&self,
		thread: &Thread,
		agents: &[ActorId],
	) -> Result<Option<LoadedPost>> {
		let lineage = self.lineage(thread).await?;
		let mut oldest: Option<LoadedPost> = None;
		for agent in agents {
			let mut newest = None;
			for (partition, until) in &lineage {
				newest =
					self.newest_compaction(*partition, *until, agent).await?;
				if newest.is_some() {
					break;
				}
			}
			let Some(newest) = newest else {
				return Ok(None);
			};
			if oldest
				.as_ref()
				.is_none_or(|oldest| newest.id() < oldest.id())
			{
				oldest = Some(newest);
			}
		}
		oldest.xok()
	}

	/// The newest compaction by `agent` in the thread `partition` alone, up
	/// to the post `until`.
	async fn newest_compaction(
		&self,
		partition: ThreadId,
		until: Option<PostId>,
		agent: &ActorId,
	) -> Result<Option<LoadedPost>> {
		let scan = IndexScan::default()
			.eq([
				Value::from(Compaction::DEF.as_str()),
				Value::from(ThreadPaths::author(agent)?.as_str()),
			])
			.reverse()
			.limit(1);
		let mut cursor = None;
		loop {
			let page = self
				.find_posts(
					partition,
					Self::BY_CONTENT,
					scan.clone().with_cursor(cursor),
				)
				.await?;
			let found = page
				.rows
				.into_iter()
				.find(|post| until.is_none_or(|until| post.id() <= until));
			cursor = page.cursor;
			if found.is_some() || cursor.is_none() {
				return found.xok();
			}
		}
	}

	/// The records a window opens `thread` with, as far back as `reach`:
	/// posts in [`PostId`] order across a branch's lineage, each read from
	/// its own partition, the actors that authored them and their metadata,
	/// and the run's start where older posts exist
	/// ([`ThreadRecords::has_older`]). The run reaches back to the last word
	/// at least, so an actor's turn reads it ([`ThreadRecords::last_word`]).
	///
	/// ## Errors
	///
	/// Errors when a branch names a thread the store lacks, or the branches
	/// form a cycle.
	pub async fn open(
		&self,
		thread: &Thread,
		reach: Reach,
	) -> Result<ThreadRecords> {
		let lineage = self.lineage(thread).await?;
		// a compacting window reads back through each agent's newest
		// compaction, else the whole thread
		let (reach, stop) = match reach {
			Reach::Compacted { agents } => {
				match self.oldest_newest_compaction(thread, &agents).await? {
					Some(compaction) => (
						Reach::Newest {
							count: self.load,
							seed: true,
						},
						compaction.subject(),
					),
					None => (Reach::Whole, None),
				}
			}
			reach => (reach, None),
		};
		let (count, seed) = match reach {
			Reach::Newest { count, seed } => (Some(count.max(1)), seed),
			_ => (None, false),
		};
		let mut posts = match seed {
			true => self.seed_posts(&lineage).await?,
			false => Vec::new(),
		};
		let floor = posts.last().map(|(post, _)| post.id());
		let mut run = Vec::new();
		let mut more = true;
		// every post after the compaction's subject
		if let Some(stop) = stop {
			let (after, _) = self
				.posts_back(&lineage, None, floor.max(Some(stop)), None)
				.await?;
			run = after;
			more = !run.iter().any(|(post, _)| post.is_word());
		}
		// the newest `count`, then older runs of as many until one is said
		while more {
			let before = run.first().map(|(post, _)| post.id());
			let (mut older, has_more) =
				self.posts_back(&lineage, before, floor, count).await?;
			more = has_more;
			let said = older.iter().any(|(post, _)| post.is_word());
			older.append(&mut run);
			run = older;
			if said {
				break;
			}
		}
		// a compacting run leaves the posts its compaction covers unread
		let more = more || (stop.is_some() && stop > floor);
		let run_start = more
			.then(|| run.first().map(|(post, _)| post.id()))
			.flatten();
		posts.append(&mut run);
		let mut records = self.records_of(&lineage, posts, run_start).await?;
		records.set_seed(self.lineage_seed(&lineage).await?);
		records.xok()
	}

	/// The [`Self::load`] posts before the run of `records`, a window of
	/// `thread`, as records to merge under them
	/// ([`ThreadRecords::merge_stored`]): stopping at the seed it holds, and
	/// with no posts and no run start once nothing older is left.
	///
	/// ## Errors
	///
	/// Errors as [`Self::open`].
	pub async fn read_older(
		&self,
		thread: &Thread,
		records: &ThreadRecords,
	) -> Result<ThreadRecords> {
		match records.run_start() {
			Some(start) => {
				self.read_before(thread, start, records.run_floor()).await
			}
			None => Ok(ThreadRecords::new()),
		}
	}

	/// The [`Self::load`] posts of `thread` before `start` and after `floor`.
	async fn read_before(
		&self,
		thread: &Thread,
		start: PostId,
		floor: Option<PostId>,
	) -> Result<ThreadRecords> {
		let lineage = self.lineage(thread).await?;
		let (posts, more) = self
			.posts_back(&lineage, Some(start), floor, Some(self.load))
			.await?;
		let run_start = more
			.then(|| posts.first().map(|(post, _)| post.id()))
			.flatten();
		self.records_of(&lineage, posts, run_start).await
	}

	/// Read the posts before the run of the window `entity` into its
	/// records ([`Self::read_older`]), answering how many it read: none for a
	/// window holding its whole thread or mounting no store. A window whose
	/// run moved meanwhile keeps its own.
	pub async fn read_older_into(entity: &AsyncEntity) -> Result<usize> {
		let id = entity.id();
		let Some((store, thread, start, floor)) = entity
			.world()
			.with(move |world: &mut World| {
				let store = world.get::<ThreadStore>(id)?.clone();
				let thread = world.get::<Thread>(id)?.clone();
				let records = world.get::<ThreadRecords>(id)?;
				(store, thread, records.run_start()?, records.run_floor())
					.xsome()
			})
			.await
		else {
			return Ok(0);
		};
		let older = store.read_before(&thread, start, floor).await?;
		let read = older.posts().len();
		entity
			.world()
			.with(move |world: &mut World| {
				if let Some(mut records) = world.get_mut::<ThreadRecords>(id)
					&& records.run_start() == Some(start)
				{
					records.merge_stored(older);
				}
			})
			.await;
		read.xok()
	}

	/// Up to `count` posts before `before` along `lineage`, newest first in
	/// the reading and answered in [`PostId`] order, never at or below
	/// `floor`, and whether more are left; every post for `None`.
	async fn posts_back(
		&self,
		lineage: &[(ThreadId, Option<PostId>)],
		before: Option<PostId>,
		floor: Option<PostId>,
		count: Option<usize>,
	) -> Result<(Vec<ReadPost>, bool)> {
		let mut found = Vec::new();
		let mut more = false;
		for (id, until) in lineage {
			// the tighter of the segment's own end and `before`
			let (end, inclusive) = match (before, until) {
				(Some(before), Some(until)) if *until < before => {
					(Some(*until), true)
				}
				(Some(before), _) => (Some(before), false),
				(None, Some(until)) => (Some(*until), true),
				(None, None) => (None, false),
			};
			if floor.zip(end).is_some_and(|(floor, end)| floor >= end) {
				continue;
			}
			let path = |post| ThreadPaths::post(*id, post);
			let mut scan = DocScan::beneath(ThreadPaths::posts(*id)?).reverse();
			scan = match (end, inclusive) {
				(Some(end), true) => scan.through(path(end)?),
				(Some(end), false) => scan.before(path(end)?),
				(None, _) => scan,
			};
			if let Some(floor) = floor {
				scan = scan.after(path(floor)?);
			}
			more = match count.map(|count| count - found.len()) {
				// all read, so only whether one is left, and nothing of it
				Some(0) => {
					scan.limit = Some(1);
					!self.documents.list::<()>(scan).await?.rows.is_empty()
				}
				remaining => {
					let (mut posts, more) =
						self.read_posts(scan, remaining).await?;
					found.append(&mut posts);
					more
				}
			};
			if more {
				break;
			}
		}
		found.reverse();
		(found, more).xok()
	}

	/// The seed's last post of `lineage`, its root's ([`Thread::seed`]),
	/// no later than where the branch from the root leaves it.
	async fn lineage_seed(
		&self,
		lineage: &[(ThreadId, Option<PostId>)],
	) -> Result<Option<PostId>> {
		let Some((root, until)) = lineage.last() else {
			return Ok(None);
		};
		let seed = self
			.read_thread(*root)
			.await?
			.and_then(|document| document.thread.seed());
		seed.map(|seed| until.map_or(seed, |until| until.min(seed)))
			.xok()
	}

	/// The seed of `lineage`, its root's posts through the root's seed
	/// ([`Thread::seed`]), a branch's being its lineage root's.
	async fn seed_posts(
		&self,
		lineage: &[(ThreadId, Option<PostId>)],
	) -> Result<Vec<ReadPost>> {
		let Some((root, _)) = lineage.last() else {
			return Ok(Vec::new());
		};
		let Some(through) = self.lineage_seed(lineage).await? else {
			return Ok(Vec::new());
		};
		let scan = DocScan::beneath(ThreadPaths::posts(*root)?)
			.through(ThreadPaths::post(*root, through)?);
		self.read_posts(scan, None).await?.0.xok()
	}

	/// Records holding `posts`, read along `lineage`, with the actors that
	/// authored them and their metadata, each read from the partition of
	/// the post over the span loaded from it, and the run starting at
	/// `run_start`.
	async fn records_of(
		&self,
		lineage: &[(ThreadId, Option<PostId>)],
		posts: Vec<ReadPost>,
		run_start: Option<PostId>,
	) -> Result<ThreadRecords> {
		let mut records = ThreadRecords::new();
		for (id, _) in lineage {
			let authors = posts
				.iter()
				.map(|(post, _)| post)
				.filter(|post| post.thread() == *id)
				.map(LoadedPost::author)
				.filter(|author| records.actor(author).is_err())
				.collect::<HashSet<_>>();
			if authors.is_empty() {
				continue;
			}
			let participants = self
				.read_thread(*id)
				.await?
				.map(|document| document.participants)
				.unwrap_or_default();
			let mut actors = Vec::new();
			for author in authors {
				actors.extend(
					self.actor(*id, author.clone(), &participants).await?,
				);
			}
			// in the order they joined, whichever was read first
			actors.sort_by_key(|actor| participants.position(actor.id()));
			for actor in actors {
				records.insert_actor(actor);
			}
		}
		for (post, meta) in posts {
			records.upsert_read(post, meta);
		}
		records.set_run_start(run_start);
		records.xok()
	}

	/// The posts `scan` holds, `count` of them at most, each with what is
	/// known of the response it came in, and whether more are left.
	async fn read_posts(
		&self,
		mut scan: DocScan,
		count: Option<usize>,
	) -> Result<(Vec<ReadPost>, bool)> {
		let mut posts = Vec::new();
		loop {
			scan.limit = count.map(|count| count - posts.len());
			if scan.limit == Some(0) {
				return (posts, true).xok();
			}
			let page = self.documents.list(scan.clone()).await?;
			for document in page.rows {
				posts.push(LoadedPost::of_document(document)?);
			}
			match page.cursor {
				Some(cursor) => scan.cursor = Some(cursor),
				None => return (posts, false).xok(),
			}
		}
	}

	/// One page of the posts of the thread `partition` alone that `index`
	/// holds within `scan`.
	async fn find_posts(
		&self,
		partition: ThreadId,
		index: &str,
		scan: IndexScan,
	) -> Result<TablePage<LoadedPost>> {
		let find =
			DocFind::new(ThreadPaths::posts(partition)?, index).with_scan(scan);
		self.documents.find(find).await?.try_map(|document| {
			LoadedPost::of_document(document).map(|(post, _)| post)
		})
	}

	/// Create `flush`'s thread: its actors, posts and index in its partition,
	/// the index last, then the root's copy of it, so a listed thread is
	/// whole. A thread id another thread already took is minted
	/// again, renaming the thread of `flush`'s posts.
	#[cfg(any(test, feature = "action"))]
	pub(crate) async fn create(&self, flush: &mut ThreadFlush) -> Result {
		while self.read_thread(flush.thread.id()).await?.is_some() {
			flush.remint();
		}
		flush.thread.set_mount(self.folder.clone());
		let mut index = ThreadDocument {
			thread: flush.thread.clone(),
			participants: default(),
		};
		for actor in &flush.actors {
			index.participants.insert(actor)?;
		}
		let mut record = DocumentRecord::default();
		index.write(&mut record)?;
		let mut writes = flush.writes(self)?;
		writes.push(DocWrite::set(
			ThreadPaths::index(flush.thread.id())?,
			record,
			Precondition::Absent,
		));
		self.apply(flush, writes).await
	}

	/// Write `flush` into its thread's partition as one atomic batch, its
	/// bytes first: its posts, and each actor new or changed, listed among
	/// the thread's [`Participants`] with them. Metadata landing after its
	/// post was written is then set on it.
	async fn write(&self, flush: &ThreadFlush) -> Result {
		ConflictRetry::default()
			.run(|| async {
				let mut writes = flush.writes(self)?;
				if !flush.actors.is_empty() {
					writes.push(self.list_actors(flush).await?);
				}
				self.apply(flush, writes).await
			})
			.await?;
		for meta in flush.late_metas() {
			self.documents
				.edit(
					&ThreadPaths::post(flush.thread.id(), meta.post_id)?,
					|record| record.insert(meta),
				)
				.await?;
		}
		OK
	}

	/// The write listing `flush`'s actors among its thread's participants,
	/// refused where another writer listed one since.
	async fn list_actors(&self, flush: &ThreadFlush) -> Result<DocWrite> {
		let path = ThreadPaths::index(flush.thread.id())?;
		let document = self
			.documents
			.get::<Option<Participants>>(&path)
			.await?
			.ok_or_else(|| {
				bevyhow!("the store holds no thread {}", flush.thread.id())
			})?;
		let mut participants = document.value().clone().unwrap_or_default();
		for actor in &flush.actors {
			participants.insert(actor)?;
		}
		let cid = document.cid().clone();
		DocWrite::set(
			path,
			document.into_record().with(&participants)?,
			Precondition::Matches(cid),
		)
		.xok()
	}

	/// Write every queued flush, oldest first, one task at a time, each
	/// leaving the queue only once written, so one that failed or whose task
	/// was dropped is written by the next call. A failure never holds back
	/// the flushes after it.
	///
	/// ## Errors
	///
	/// Answers the first failure, once every flush was tried.
	async fn write_queued(&self) -> Result {
		let _writing = self.writing.lock().await;
		let queued =
			|| self.queued.lock().unwrap_or_else(|err| err.into_inner());
		let mut failed = None;
		// only the task writing removes, and the rest push at the end
		let mut index = 0;
		loop {
			let Some(flush) = queued().get(index).cloned() else {
				break;
			};
			match self.write(&flush).await {
				Ok(()) => {
					let mut queued = queued();
					queued.remove(index);
					// a failed flush never writes what this one replaced
					for older in &mut queued[..index] {
						Arc::make_mut(older).leave_out(&flush);
					}
				}
				Err(err) => {
					failed.get_or_insert(err);
					index += 1;
				}
			}
		}
		match failed {
			Some(err) => Err(err),
			None => Ok(()),
		}
	}

	/// Queue `flush` to be written.
	fn queue(&self, flush: ThreadFlush) {
		self.queued
			.lock()
			.unwrap_or_else(|err| err.into_inner())
			.push(Arc::new(flush));
	}

	/// Write the window `entity`'s records it has not yet written, waiting
	/// out a flush in flight and writing again any that failed, so once this
	/// returns `Ok` the store holds every completed post of the records. A
	/// thread with no store has nothing to flush.
	///
	/// ## Errors
	///
	/// Errors when a write fails, an earlier flush's included, which stays
	/// queued for the next.
	pub async fn flush(entity: &AsyncEntity) -> Result {
		let id = entity.id();
		let Some((store, flush)) =
			entity
				.world()
				.with(move |world: &mut World| {
					let store = world.get::<ThreadStore>(id)?.clone();
					let flush = world.with_state::<Query<(
						&Thread,
						&ThreadRecords,
						&mut SyncedRecords,
					)>, _>(|mut query| {
						query.get_mut(id).ok().and_then(
							|(thread, records, mut synced)| {
								ThreadFlush::take(thread, records, &mut synced)
							},
						)
					});
					(store, flush).xsome()
				})
				.await
		else {
			return Ok(());
		};
		if let Some(flush) = flush {
			store.queue(flush);
		}
		store.write_queued().await
	}

	/// Queue `flush` and write it in a task of its own.
	fn spawn_flush(&self, commands: &AsyncCommands, flush: ThreadFlush) {
		self.queue(flush);
		let store = self.clone();
		commands.run(async move |_: AsyncWorld| -> Result {
			store.write_queued().await
		});
	}

	/// A page of the threads this folder lists, within `scan`'s paging.
	async fn listed(&self, scan: IndexScan) -> Result<TablePage<Thread>> {
		let find = DocFind::new(default(), Self::BY_MOUNT)
			.with_scan(scan.eq([self.folder.as_str()]));
		self.documents.find(find).await?.try_map(|document| {
			ThreadDocument::of(document).map(|document| document.thread)
		})
	}

	/// The document of the thread `id`, listed or not.
	async fn read_thread(
		&self,
		id: ThreadId,
	) -> Result<Option<ThreadDocument>> {
		self.documents
			.get(&ThreadPaths::index(id)?)
			.await?
			.map(ThreadDocument::of)
			.transpose()
	}

	/// `write`, which sets `post`, with the bytes of each file it holds in
	/// memory, kept in the thread's folder of blobs before its row for as
	/// long as a row of the thread names them: a post edited or deleted keeps
	/// its file, as it keeps its row. Without a blob store the bytes stay in
	/// memory on the window.
	pub(super) fn with_files(
		&self,
		write: DocWrite,
		post: &LoadedPost,
	) -> DocWrite {
		if !self.keeps_blobs() {
			return write;
		}
		write.with_blobs(post.files().into_iter().filter_map(|file| {
			DocumentBlob {
				blob: file.blob().clone(),
				bytes: post.file_bytes(file.index())?.clone(),
			}
			.xsome()
		}))
	}

	/// Read the bytes of `file` from the blob store.
	pub async fn read_file(&self, file: &PostFile) -> Result<Bytes> {
		self.documents
			.get_blob(
				&ThreadPaths::post(file.thread(), file.post())?,
				file.blob(),
			)
			.await
	}

	/// Apply `writes` as one batch, in chunks only past the backend's limit.
	/// A post of `flush` stored already is a retry of an earlier flush and
	/// dropped ([`Self::is_written`]); any other conflict is raised.
	async fn apply(
		&self,
		flush: &ThreadFlush,
		mut writes: Vec<DocWrite>,
	) -> Result {
		loop {
			let Err(err) = self.documents.apply(writes.clone()).await else {
				return OK;
			};
			match TableError::of(&err) {
				Some(TableError::Limit { limit, .. }) if *limit > 0 => {
					let limit = *limit;
					for chunk in writes.chunks(limit) {
						Box::pin(self.apply(flush, chunk.to_vec())).await?;
					}
					return OK;
				}
				Some(TableError::Conflict { key, .. }) => {
					let Some(index) = writes.iter().position(|write| {
						write.path().as_str() == key.as_str()
					}) else {
						return Err(err);
					};
					match self.is_written(flush, writes[index].path()).await? {
						true => writes.remove(index),
						false => return Err(err),
					};
				}
				_ => return Err(err),
			}
		}
	}

	/// Whether the document at `path` is a post of `flush` stored as it is
	/// there, whatever of its response was learned since, or since edited or
	/// deleted, which stands.
	async fn is_written(
		&self,
		flush: &ThreadFlush,
		path: &FwdPath,
	) -> Result<bool> {
		if !flush
			.posts
			.iter()
			.any(|post| path.as_str().ends_with(&format!("/{}", post.id())))
		{
			return false.xok();
		}
		let Some(document) = self.documents.get(path).await? else {
			return false.xok();
		};
		let (stored, _) = LoadedPost::of_document(document)?;
		match flush.posts.iter().find(|post| post.id() == stored.id()) {
			Some(post) if stored.is_stored_as(post)? => true.xok(),
			Some(post) if stored.author() == post.author() => {
				self.was_changed(&stored).await
			}
			_ => false.xok(),
		}
	}

	/// Whether `post` was ever edited or deleted, by the log each leaves.
	async fn was_changed(&self, post: &LoadedPost) -> Result<bool> {
		let mut scan =
			IndexScan::default().eq([Value::from(post.id().to_string())]);
		loop {
			let page = self
				.find_posts(post.thread(), Self::BY_SUBJECT, scan.clone())
				.await?;
			if page.rows.iter().any(LoadedPost::is_change) {
				return true.xok();
			}
			match page.cursor {
				Some(cursor) => scan = scan.with_cursor(Some(cursor)),
				None => return false.xok(),
			}
		}
	}

	/// `thread`, then each thread it branches from, each paired with the last
	/// post of it the history holds, `None` for all of them.
	async fn lineage(
		&self,
		thread: &Thread,
	) -> Result<Vec<(ThreadId, Option<PostId>)>> {
		let mut lineage = vec![(thread.id(), None)];
		let mut branch = thread.branch_of().cloned();
		while let Some(point) = branch {
			let (branched, last) = ThreadPaths::parse_post(&point)?;
			if lineage.iter().any(|(id, _)| *id == branched) {
				bevybail!("thread {} branches in a cycle", thread.id());
			}
			let parent = self
				.read_thread(branched)
				.await?
				.ok_or_else(|| {
					bevyhow!(
						"thread {} branches from {point}, whose thread the store lacks",
						thread.id(),
					)
				})?
				.thread;
			lineage.push((parent.id(), Some(last)));
			branch = parent.branch_of().cloned();
		}
		lineage.xok()
	}
}

#[cfg(test)]
impl ThreadStore {
	/// Create `thread` in this store holding `actors` and `posts`, as an
	/// entry creating it would.
	pub(crate) async fn store_thread(
		&self,
		thread: &Thread,
		actors: Vec<ThreadActor>,
		posts: Vec<LoadedPost>,
	) -> Result {
		let mut records = ThreadRecords::new();
		for actor in actors {
			records.insert_actor(actor);
		}
		for post in posts {
			records.upsert_post(post);
		}
		let mut flush =
			ThreadFlush::all(thread, &records, &mut SyncedRecords::default());
		self.create(&mut flush).await
	}

	/// Write every post of `records` to the stored `thread`, as a window's
	/// flush would.
	pub(crate) async fn append(
		&self,
		thread: &Thread,
		records: &ThreadRecords,
	) -> Result {
		self.write(&ThreadFlush::all(
			thread,
			records,
			&mut SyncedRecords::default(),
		))
		.await
	}
}

/// A window's flush progress: the revision of its records the flush last
/// read, the window's own posts and metadata not yet written, and each actor
/// as last written, so a flush writes only the window's own new records. It
/// holds what is unwritten, never what is, so it does not grow with the
/// thread; a post loaded or received is never the window's to write.
#[derive(Debug, Default, Clone, Component)]
pub struct SyncedRecords {
	/// The revision of the records the flush last read.
	read: Revision,
	/// The window's own posts not yet written, ie still in progress.
	posts: BTreeSet<PostId>,
	/// The metadata set here not yet written.
	metas: BTreeSet<PostId>,
	/// Each actor as last written, or as loaded.
	actors: HashMap<ActorId, ThreadActor>,
}

impl SyncedRecords {
	/// Every record of `records` held already, ie as loaded.
	pub fn of(records: &ThreadRecords) -> Self {
		let mut synced = Self {
			read: records.revision(),
			..default()
		};
		synced.hold_actors(records.actors());
		synced
	}

	/// Mark `actors` written as they stand, ie as loaded.
	pub fn hold_actors(&mut self, actors: &[ThreadActor]) {
		self.actors.extend(
			actors
				.iter()
				.map(|actor| (actor.id().clone(), actor.clone())),
		);
	}

	/// Mark the actors of `changes`, another window's, written: its author's
	/// window writes them.
	pub fn receive(&mut self, changes: &ThreadChanges) {
		self.hold_actors(&changes.actors);
	}

	/// The window's own posts `records` holds that are not yet written: those
	/// queued, and those changed here since the flush last read.
	pub fn unwritten<'a>(
		&'a self,
		records: &'a ThreadRecords,
	) -> impl Iterator<Item = PostId> + 'a {
		self.posts.iter().copied().chain(
			records
				.changed_since(self.read)
				.filter(|(_, change)| change.local_after(self.read))
				.map(|(id, _)| id),
		)
	}

	/// Queue what `records` changed here since the flush last read.
	fn read(&mut self, records: &ThreadRecords) {
		for (id, change) in records.changed_since(self.read) {
			if change.local_after(self.read) {
				self.posts.insert(id);
			}
			if change.meta_after(self.read) {
				self.metas.insert(id);
			}
		}
		self.read = records.revision();
	}
}

/// The records a window holds that its store does not yet: its own completed
/// posts, the metadata of its posts not yet written, and the authors of
/// either that changed. A branch's inherited posts are its parent's, never
/// written again.
#[derive(Clone)]
pub(crate) struct ThreadFlush {
	thread: Thread,
	actors: Vec<ThreadActor>,
	posts: Vec<LoadedPost>,
	metas: Vec<ResponseMeta>,
}

impl ThreadFlush {
	/// What the records changed here that is not yet written, marking it
	/// written, or `None` when everything is. Reads only what changed since
	/// the last take. A post in progress stays queued until it completes,
	/// and so does its metadata.
	pub(crate) fn take(
		thread: &Thread,
		records: &ThreadRecords,
		synced: &mut SyncedRecords,
	) -> Option<Self> {
		synced.read(records);
		let ready = synced
			.posts
			.iter()
			.copied()
			.filter(|id| {
				records.post(*id).is_none_or(|post| !post.in_progress())
			})
			.collect::<Vec<_>>();
		let mut posts = Vec::new();
		for id in ready {
			synced.posts.remove(&id);
			if let Some(post) =
				records.post(id).filter(|post| post.thread() == thread.id())
			{
				posts.push(post.clone());
			}
		}
		// the metadata of posts written, ie a usage landing after its post
		// flushed, or written now, never of one a branch inherits, which is its
		// parent's to write
		let is_own = |id| {
			records
				.post(id)
				.is_none_or(|post| post.thread() == thread.id())
		};
		let ready = synced
			.metas
			.iter()
			.copied()
			.filter(|id| !synced.posts.contains(id))
			.collect::<Vec<_>>();
		let mut metas = Vec::new();
		for id in ready {
			synced.metas.remove(&id);
			if let Some(meta) = records.meta(id).filter(|_| is_own(id)) {
				metas.push(meta.clone());
			}
		}
		let mut actors = Vec::new();
		for post in &posts {
			if let Ok(actor) = records.actor(post.author())
				&& synced.actors.get(actor.id()) != Some(actor)
			{
				synced.actors.insert(actor.id().clone(), actor.clone());
				actors.push(actor.clone());
			}
		}
		if posts.is_empty() && metas.is_empty() {
			return None;
		}
		Self {
			thread: thread.clone(),
			actors,
			posts,
			metas,
		}
		.xsome()
	}

	/// Everything `records` holds of its own thread, for creating it.
	#[cfg(any(test, feature = "action"))]
	pub(crate) fn all(
		thread: &Thread,
		records: &ThreadRecords,
		synced: &mut SyncedRecords,
	) -> Self {
		Self::take(thread, records, synced).unwrap_or_else(|| Self {
			thread: thread.clone(),
			actors: Vec::new(),
			posts: Vec::new(),
			metas: Vec::new(),
		})
	}

	/// Leave out each actor and meta `newer` writes, each written over
	/// rather than once.
	fn leave_out(&mut self, newer: &Self) {
		self.actors.retain(|actor| {
			!newer.actors.iter().any(|other| other.id() == actor.id())
		});
		self.metas.retain(|meta| {
			!newer
				.metas
				.iter()
				.any(|other| other.post_id == meta.post_id)
		});
	}

	/// The thread this flush writes.
	#[cfg(any(test, feature = "action"))]
	pub(crate) fn thread(&self) -> &Thread { &self.thread }

	/// Mint the thread a new id, its posts following it.
	#[cfg(any(test, feature = "action"))]
	fn remint(&mut self) {
		self.thread.remint();
		for post in &mut self.posts {
			post.set_thread(self.thread.id());
		}
	}

	/// The writes to `store` of its actors, each over any there, and of its
	/// posts, each the first, with its files and what is known of the
	/// response it came in.
	fn writes(&self, store: &ThreadStore) -> Result<Vec<DocWrite>> {
		let thread = self.thread.id();
		let mut writes = Vec::new();
		for actor in &self.actors {
			// one its package holds is written there, by its author
			if let Some(path) = ThreadPaths::actor(thread, actor.id())? {
				writes.push(DocWrite::set(
					path,
					actor.to_record()?,
					Precondition::Any,
				));
			}
		}
		for post in &self.posts {
			let meta = self.metas.iter().find(|meta| meta.post_id == post.id());
			let write = DocWrite::set(
				ThreadPaths::post(thread, post.id())?,
				post.to_record(meta)?,
				Precondition::Absent,
			);
			writes.push(store.with_files(write, post));
		}
		writes.xok()
	}

	/// The metadata of posts an earlier flush wrote.
	fn late_metas(&self) -> impl Iterator<Item = &ResponseMeta> {
		self.metas.iter().filter(|meta| {
			!self.posts.iter().any(|post| post.id() == meta.post_id)
		})
	}
}

/// Flush each window's records to its [`ThreadStore`] whenever they change.
///
/// Only records not yet in [`SyncedRecords`] are written ([`ThreadFlush`]).
/// Each flush is a task of its own, which [`ThreadStore::flush`] awaits. A window without a [`ThreadStore`] is ignored, and so is an
/// opened thread ([`OpenedThread`]): only [`Thread::join`] inserts the store,
/// so opening never writes.
pub(crate) fn sync_records_to_store(
	async_commands: AsyncCommands,
	mut changed: Query<
		(&Thread, &ThreadRecords, &ThreadStore, &mut SyncedRecords),
		Changed<ThreadRecords>,
	>,
) -> Result {
	for (thread, records, store, mut synced) in changed.iter_mut() {
		if let Some(flush) = ThreadFlush::take(thread, records, &mut synced) {
			store.spawn_flush(&async_commands, flush);
		}
	}
	Ok(())
}

/// The suite every backend of a [`TableStore`] passes as a thread's store.
#[cfg(test)]
pub(crate) mod thread_store_test {
	use super::ThreadFlush;
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// A completed text post by `author` in `thread`.
	fn post(author: &ActorId, thread: ThreadId, text: &str) -> LoadedPost {
		AgentPost::new_text(author.clone(), thread, text, PostStatus::Completed)
	}

	/// The text of each of `posts`.
	fn texts(posts: &[impl core::borrow::Borrow<LoadedPost>]) -> Vec<String> {
		posts.iter().map(|post| post.borrow().to_string()).collect()
	}

	/// Create `thread` in `store` holding `posts` by `actor`.
	async fn create(
		store: &ThreadStore,
		thread: &Thread,
		actor: &ThreadActor,
		posts: Vec<LoadedPost>,
	) {
		store
			.store_thread(thread, vec![actor.clone()], posts)
			.await
			.unwrap();
	}

	/// Append `posts` to the stored `thread`, as a window's flush.
	async fn append(
		store: &ThreadStore,
		thread: &Thread,
		posts: Vec<LoadedPost>,
	) {
		let mut records = ThreadRecords::new();
		for post in posts {
			records.upsert_post(post);
		}
		store.append(thread, &records).await.unwrap();
	}

	/// [`run_over`] each folder of `table`.
	pub async fn run(table: TableStore) {
		run_over(|folder| ThreadStore::new(table.clone(), folder).unwrap())
			.await;
	}

	/// Exercises the [`ThreadStore`] of each folder `open` answers over one
	/// backend: folders, ordering, actors and metadata per thread, branches,
	/// two writers on one thread, a retried flush and an orphan.
	async fn run_over(open: impl Fn(FwdPath) -> ThreadStore) {
		let store = open(fwd_path!("threads/a"));
		store.try_create().await.unwrap();
		let actor = ThreadActor::user();
		let actor_id = actor.id().clone();

		// a thread of three posts, created out of order
		let thread = Thread::new("Conformance");
		let posts = (0..3)
			.map(|i| post(&actor_id, thread.id(), &format!("post {i}")))
			.collect::<Vec<_>>();
		let mut shuffled = posts.clone();
		shuffled.reverse();
		create(&store, &thread, &actor, shuffled).await;

		// reads come back id ordered
		texts(&store.posts(thread.id()).await.unwrap())
			.xpect_eq(vec!["post 0", "post 1", "post 2"]);
		store.actors(thread.id()).await.unwrap().len().xpect_eq(1);
		store.posts(ThreadId::now()).await.unwrap().xpect_empty();

		// a folder lists its own threads, never a nested or a sibling
		// folder's, though they share its name as a prefix
		for folder in ["threads/a/nested", "threads/ab"] {
			let other = Thread::new(folder);
			create(&open(FwdPath::new(folder).unwrap()), &other, &actor, vec![
				post(&actor_id, other.id(), folder),
			])
			.await;
		}
		store
			.threads()
			.await
			.unwrap()
			.iter()
			.map(Thread::id)
			.collect::<Vec<_>>()
			.xpect_eq(vec![thread.id()]);
		store.thread(thread.id()).await.unwrap().xpect_some();
		store.thread(ThreadId::now()).await.unwrap().xpect_none();

		// the newest thread is the index's last row, a nested folder's
		// newer thread beside it never counting
		let newer = Thread::new("Newer");
		create(&store, &newer, &actor, vec![post(
			&actor_id,
			newer.id(),
			"newer",
		)])
		.await;
		let nested = Thread::new("Nested and newest");
		create(&open(fwd_path!("threads/a/z")), &nested, &actor, vec![]).await;
		store
			.newest()
			.await
			.unwrap()
			.unwrap()
			.id()
			.xpect_eq(newer.id());

		// metadata loads with its post, for `previous_response_id`
		let meta = ResponseMeta {
			post_id: posts[2].id(),
			provider_slug: "openai".into(),
			model_slug: "gpt-5-mini".into(),
			response_id: "resp_1".into(),
			response_stored: true,
			usage: None,
			read: Some(posts[1].id()),
			mid_turn: false,
		};
		let mut records = store.open(&thread, Reach::Whole).await.unwrap();
		let mut synced = SyncedRecords::of(&records);
		records.set_meta(meta.clone());
		store
			.write(&ThreadFlush::take(&thread, &records, &mut synced).unwrap())
			.await
			.unwrap();
		store
			.open(&thread, Reach::Whole)
			.await
			.unwrap()
			.meta(posts[2].id())
			.xpect_eq(Some(&meta));

		// and rides on it, so a post read alone answers its own
		store
			.documents()
			.get::<ResponseMeta>(
				&ThreadPaths::post(thread.id(), posts[2].id()).unwrap(),
			)
			.await
			.unwrap()
			.unwrap()
			.response_id
			.clone()
			.xpect_eq("resp_1");

		// a branch of the second post holds the parent's history up to it,
		// then its own, and a sibling branch of that post is independent
		let point = thread.post_path(posts[1].id()).unwrap();
		for text in ["left", "right"] {
			let branch = Thread::new(text).with_branch_of(point.clone());
			create(&store, &branch, &actor, vec![post(
				&actor_id,
				branch.id(),
				text,
			)])
			.await;
			let records = store.open(&branch, Reach::Whole).await.unwrap();
			texts(records.posts()).xpect_eq(vec!["post 0", "post 1", text]);
			records.posts().len().xpect_eq(3);
			records.actor(&actor_id).unwrap();
			records.meta(posts[2].id()).xpect_none();
		}

		// two stores on one folder, as two runtimes, each write rows of
		// their own and never erase the other's
		let other = open(fwd_path!("threads/a"));
		let (mine, theirs) = (
			post(&actor_id, thread.id(), "mine"),
			post(&actor_id, thread.id(), "theirs"),
		);
		append(&store, &thread, vec![mine.clone()]).await;
		append(&other, &thread, vec![theirs]).await;
		texts(&store.posts(thread.id()).await.unwrap())
			.xpect_eq(vec!["post 0", "post 1", "post 2", "mine", "theirs"]);

		// whoever first speaks is listed among the participants with it
		let guest = ThreadActor::new("Guest", ActorRole::Agent).unwrap();
		let mut records = ThreadRecords::new();
		records.insert_actor(guest.clone());
		let said = post(guest.id(), thread.id(), "hello");
		records.upsert_post(said.clone());
		store.append(&thread, &records).await.unwrap();
		store
			.actors(thread.id())
			.await
			.unwrap()
			.iter()
			.map(|actor| (actor.id().clone(), actor.role()))
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				(guest.id().clone(), ActorRole::Agent),
				(actor_id.clone(), ActorRole::User),
			]);
		// and the document they are listed in keeps its name
		store
			.thread(thread.id())
			.await
			.unwrap()
			.unwrap()
			.name()
			.xpect_eq("Conformance");
		store
			.documents()
			.remove(&ThreadPaths::post(thread.id(), said.id()).unwrap())
			.await
			.unwrap();

		// a flush retried after it landed writes nothing twice
		append(&store, &thread, vec![mine.clone()]).await;
		store.posts(thread.id()).await.unwrap().len().xpect_eq(5);
		// another post at that id is a conflict, raised
		let mut forged = post(&actor_id, thread.id(), "forged");
		forged = forged.with_id(mine.id());
		let mut records = ThreadRecords::new();
		records.upsert_post(forged);
		store
			.write(
				&ThreadFlush::take(
					&thread,
					&records,
					&mut SyncedRecords::default(),
				)
				.unwrap(),
			)
			.await
			.unwrap_err();

		// a change puts the post under the cid it was read at with its log,
		// and a second change from the same stale read is refused
		let stored_mine = store
			.posts(thread.id())
			.await
			.unwrap()
			.into_iter()
			.find(|post| post.id() == mine.id())
			.unwrap();
		let change = |text: &str| {
			let mut changed = stored_mine.clone();
			changed.set_text(text);
			let log = LoadedPost::new_log(
				actor_id.clone(),
				thread.id(),
				&PostEdited {
					was: stored_mine.body().clone(),
				},
			)
			.unwrap()
			.with_subject(mine.id());
			[changed, log]
		};
		store.change(&stored_mine, &change("edited")).await.unwrap();
		store
			.change(&stored_mine, &change("again"))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("changed since it was read");
		let posts = store.posts(thread.id()).await.unwrap();
		texts(&posts[..6]).xpect_eq(vec![
			"post 0",
			"post 1",
			"post 2",
			"edited",
			"theirs",
			"[PostEdited]",
		]);
		posts.len().xpect_eq(6);

		// a thread the root never listed is an orphan no listing holds
		let orphan = Thread::new("Orphan");
		create(&store, &orphan, &actor, Vec::new()).await;
		store
			.tables
			.tables()
			.remove(
				DocumentRecord::COLLECTION.as_str(),
				format!("{}:index", orphan.id()),
				Precondition::Any,
			)
			.await
			.unwrap();
		store
			.threads()
			.await
			.unwrap()
			.iter()
			.any(|thread| thread.id() == orphan.id())
			.xpect_false();
	}

	/// A repo keeps no indexes and no partitions, and passes all the same.
	#[beet_core::test]
	async fn pds() {
		let pds = Pds::temp();
		run_over(|folder| ThreadStore::of_pds(pds.clone(), folder).unwrap())
			.await;
	}

	#[beet_core::test]
	async fn memory() { run(TableStore::new(InMemoryTableStore::new())).await; }

	#[beet_core::test(timeout_ms = 30000)]
	async fn json() {
		let dir = TempDir::new_ws().unwrap();
		run(JsonTableStore::over(BlobStore::new(FsStore::new(
			dir.path().clone(),
		)))
		.unwrap())
		.await;
	}

	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test(timeout_ms = 30000)]
	async fn sqlite_files() {
		let dir = TempDir::new_ws().unwrap();
		run(TableStore::new(SqliteStore::new(dir.join("threads.db")))).await;
	}

	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test(timeout_ms = 30000)]
	async fn sqlite_memory() {
		run(TableStore::new(SqliteStore::memory("thread-suite"))).await;
	}

	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test(timeout_ms = 60000)]
	async fn partition_host() {
		let host = PartitionHost::memory("thread-suite-host");
		run(TableStore::new(host.client().await.unwrap())).await;
	}

	/// The suite against DynamoDB Local
	/// (`podman run -p 8000:8000 amazon/dynamodb-local`).
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test(timeout_ms = 120_000)]
	#[ignore = "needs DynamoDB Local on 127.0.0.1:8000"]
	async fn dynamo() {
		// a table of its own each run, so a reused container holds no rows
		run(TableStore::new(
			DynamoStore::new(
				format!("beet-thread-{}", Tid::now()),
				"us-west-2",
			)
			.with_endpoint("http://127.0.0.1:8000"),
		))
		.await;
	}

	/// A `media` post's row holds a reference, its bytes landing once at
	/// `blobs/<thread>/<cid>` however many of its posts hold them, and read
	/// back from there.
	#[beet_core::test]
	async fn bytes_are_stored_by_reference() {
		let blobs = BlobStore::temp();
		let store = ThreadStore::new(
			TableStore::new(InMemoryTableStore::new()),
			fwd_path!("threads"),
		)
		.unwrap()
		.with_blobs(blobs.clone());
		let thread = Thread::new("Photos");
		let photo = || {
			AgentPost::new_attachment(
				ActorId::USER,
				thread.id(),
				MediaType::Png,
				vec![1, 2, 3],
				None,
				PostStatus::Completed,
			)
		};
		store
			.store_thread(&thread, vec![ThreadActor::user()], vec![
				photo(),
				photo(),
			])
			.await
			.unwrap();
		let stored = blobs.get_all().await.unwrap();
		stored.len().xpect_eq(1);
		stored[0]
			.0
			.to_string()
			.xpect_starts_with(format!("blobs/{}/", thread.id()).as_str());
		let posts = store.posts(thread.id()).await.unwrap();
		posts.len().xpect_eq(2);
		for post in &posts {
			post.holds_bytes().xpect_false();
			store
				.read_file(&post.files()[0])
				.await
				.unwrap()
				.to_vec()
				.xpect_eq(vec![1, 2, 3]);
		}
	}

	/// Each index reads a field its component has, so none is a misspelling
	/// that finds nothing.
	#[beet_core::test]
	fn indexes_read_fields_there_are() {
		let store = ThreadStore::new(
			TableStore::new(InMemoryTableStore::new()),
			default(),
		)
		.unwrap();
		let world = ThreadPlugin::world();
		let registry = world.resource::<AppTypeRegistry>().read();
		let spec = store.tables.spec();
		spec.indexes.len().xpect_eq(4);
		for index in spec.indexes {
			index
				.check(
					&ValueSchema::Map(MapSchema::Keyed),
					SchemaResolver::default().with_types(&registry),
				)
				.unwrap();
		}
	}

	/// A thread somebody writes by hand is a thread as any other: opened,
	/// posted to, backed up to its package's space, and carried on by another
	/// package from that backup, neither seeing what the other then says.
	// a backup is over sqlite, which no wasm run of this crate has
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test]
	async fn a_thread_written_by_hand() {
		let written = value!({
			"org.beet.document": {
				"index": {
					"$type": "org.beet.document",
					"org.beet.core#docMeta": {"title": "Garden"},
					"org.beet.thread#thread": {},
					"org.beet.thread#participants": {"actors": [
						{"actor": "./actors/ann", "role": "user"}
					]}
				},
				"actors:ann": {
					"$type": "org.beet.document",
					"org.beet.core#docMeta": {"title": "Ann"}
				},
				"posts:3n5wyvegmx643": {
					"$type": "org.beet.document",
					"org.beet.core#docMeta": {"authors": ["../actors/ann"]},
					"org.beet.thread#post": {
						"content": "org.beet.thread#postText",
						"status": "completed"
					},
					"org.beet.thread#postText": {"text": "when do we plant?"}
				}
			}
		});
		let files = BlobStore::temp();
		files
			.insert(
				&fwd_path!("3n5wyvegmrc43.json"),
				written.to_json_string().into_bytes(),
			)
			.await
			.unwrap();
		let open = |tables: TableStore, blobs: &BlobStore| {
			ThreadStore::new(tables, default())
				.unwrap()
				.with_blobs(blobs.clone())
		};
		let store = open(JsonTableStore::over(files.clone()).unwrap(), &files);
		let id = ThreadId::parse("3n5wyvegmrc43").unwrap();
		let thread = store.thread(id).await.unwrap().unwrap();
		thread.name().xpect_eq("Garden");

		// an agent answers at length, and with a picture
		let coach = ThreadActor::new("Coach", ActorRole::Agent).unwrap();
		let mut records = ThreadRecords::new();
		records.insert_actor(coach.clone());
		let long = "In spring. ".repeat(DocumentRecord::INLINE_MAX / 8);
		let answer = post(coach.id(), id, &long);
		records.set_meta(ResponseMeta {
			post_id: answer.id(),
			response_id: "resp_1".into(),
			..default()
		});
		records.upsert_post(answer.clone());
		let photo = AgentPost::new_attachment(
			coach.id().clone(),
			id,
			MediaType::Png,
			vec![1, 2, 3],
			Some("bed".into()),
			PostStatus::Completed,
		);
		records.upsert_post(photo.clone());
		store.append(&thread, &records).await.unwrap();

		let pds = Pds::temp().package_space("garden").unwrap();
		pds.create_space().await.unwrap();
		let folder = BackupOf::new(
			PackageName::parse("garden").unwrap(),
			fwd_path!("threads"),
		);
		TableBackup::of_documents(&store.tables, pds.clone(), folder.clone())
			.run()
			.await
			.unwrap()
			.missing
			.xpect_empty();

		let blobs = BlobStore::temp();
		let fork = open(TableStore::new(InMemoryTableStore::new()), &blobs);
		TableBackup::of_documents(&fork.tables, pds, folder)
			.restore()
			.await
			.unwrap();
		let forked = fork.thread(id).await.unwrap().unwrap();
		forked.xpect_eq(thread);
		texts(&fork.posts(id).await.unwrap()[..2])
			.xpect_eq(vec!["when do we plant?".to_string(), long]);
		fork.actors(id)
			.await
			.unwrap()
			.iter()
			.map(|actor| (actor.name().to_string(), actor.role()))
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				("Ann".to_string(), ActorRole::User),
				("Coach".to_string(), ActorRole::Agent),
			]);
		fork.read_file(&photo.files()[0])
			.await
			.unwrap()
			.to_vec()
			.xpect_eq(vec![1, 2, 3]);
		fork.documents()
			.get::<ResponseMeta>(&ThreadPaths::post(id, answer.id()).unwrap())
			.await
			.unwrap()
			.xpect_some();

		let mut said = ThreadRecords::new();
		said.upsert_post(post(coach.id(), id, "or autumn"));
		fork.append(&forked, &said).await.unwrap();
		fork.posts(id).await.unwrap().len().xpect_eq(4);
		store.posts(id).await.unwrap().len().xpect_eq(3);
	}

	/// A post whose content was too long for its row, and whose blob is gone,
	/// says so in its place and never keeps its thread from opening, a call
	/// with half of it lost told as one item, which no provider need pair.
	#[beet_core::test]
	async fn a_lost_blob_is_told_plainly() {
		let tables = TableStore::new(InMemoryTableStore::new());
		let open = || {
			ThreadStore::new(tables.clone(), fwd_path!("threads"))
				.unwrap()
				.with_blobs(BlobStore::temp())
		};
		let coach = ThreadActor::new("Coach", ActorRole::Agent).unwrap();
		let long = "word ".repeat(DocumentRecord::INLINE_MAX / 4);
		let thread = Thread::new("Lost");
		let id = thread.id();
		let done = PostStatus::Completed;
		let said = post(coach.id(), id, &long);
		let call = AgentPost::new_function_call(
			coach.id().clone(),
			id,
			"search",
			"c1",
			"{}",
			done,
		);
		let output = AgentPost::new_function_call_output(
			coach.id().clone(),
			id,
			call.id(),
			"c1",
			long.as_str(),
			done,
		);
		create(&open(), &thread, &coach, vec![
			said,
			call,
			output,
			post(coach.id(), id, "after"),
		])
		.await;

		// the same tables, their blobs gone
		let opened = open().open(&thread, Reach::Whole).await.unwrap();
		opened
			.posts()
			.iter()
			.map(|post| post.is_lost())
			.collect::<Vec<_>>()
			.xpect_eq(vec![true, false, true, false]);
		let lost = LoadedPost::LOST;
		opened.posts()[0].to_string().xpect_eq(lost);
		opened
			.model_posts(&opened.shown(..), coach.id(), None)
			.into_iter()
			.map(|item| match item {
				ModelPost::Post(view) => view.post.to_string(),
				ModelPost::Call { call, output } => {
					call.call_text(output.map(|view| view.post.to_string()))
				}
				ModelPost::Note(note) => note,
			})
			.collect::<Vec<_>>()
			.xmap(|items| {
				items.len().xpect_eq(3);
				items[0].as_str().xpect_eq(lost);
				items[1]
					.as_str()
					.xpect_contains("called `search`")
					.xpect_contains(lost);
				items[2].as_str().xpect_eq("after");
			});
	}

	/// Content of a type this build does not know is a line naming it, which
	/// no model is sent, and what is beside it reads as ever.
	#[beet_core::test]
	async fn unknown_content_is_named() {
		let store = ThreadStore::new(
			TableStore::new(InMemoryTableStore::new()),
			fwd_path!("threads"),
		)
		.unwrap();
		let ann = ThreadActor::new("Ann", ActorRole::User).unwrap();
		let thread = Thread::new("Shop");
		let said = post(ann.id(), thread.id(), "one cake");
		create(&store, &thread, &ann, vec![said.clone()]).await;
		let id = PostId::now();
		let path = ThreadPaths::post(thread.id(), id).unwrap();
		let mut record = DocumentRecord::default();
		for (def, value) in [
			(DocMeta::DEF, value!({ "authors": ["../actors/ann"] })),
			(
				Post::DEF,
				value!({
					"content": "com.example.shop#order",
					"status": "completed"
				}),
			),
			(
				def_id!("com.example.shop#order"),
				value!({ "cake": "SECRET-RECIPE" }),
			),
		] {
			record
				.insert_value(def, AtprotoValue::try_from(value).unwrap())
				.unwrap();
		}
		store.documents().set(&path, record).await.unwrap();

		let opened = store.open(&thread, Reach::Whole).await.unwrap();
		texts(opened.posts())
			.xpect_eq(vec!["one cake".to_string(), "[Order]".to_string()]);
		let shown = opened.shown(..);
		opened
			.model_posts(&shown, &ActorId::AGENT, None)
			.len()
			.xpect_eq(1);
		// what it holds is kept as it was
		format!("{:?}", opened.post(id).unwrap().body())
			.xpect_contains("SECRET-RECIPE");
	}

	/// The actors a thread lists are who its posts credit, whoever wrote
	/// them and however many wrote at once, so the list could be made again
	/// from the posts.
	#[beet_core::test]
	async fn the_actors_listed_are_who_the_posts_credit() {
		let store = ThreadStore::new(
			TableStore::new(InMemoryTableStore::new()),
			fwd_path!("threads"),
		)
		.unwrap();
		let actors = [
			ThreadActor::new("Ann", ActorRole::User).unwrap(),
			ThreadActor::new("Eve", ActorRole::User).unwrap(),
			ThreadActor::new_with_id(
				actor_id!("/actors/coach.md"),
				"Coach",
				ActorRole::Agent,
			),
			ThreadActor::system(),
		];
		let thread = Thread::new("Crowd");
		create(&store, &thread, &actors[0], vec![post(
			actors[0].id(),
			thread.id(),
			"hello",
		)])
		.await;
		async_ext::try_join_all(actors.iter().map(|actor| {
			let (store, thread) = (store.clone(), thread.clone());
			let mut records = ThreadRecords::new();
			records.insert_actor(actor.clone());
			for text in ["one", "two"] {
				records.upsert_post(post(actor.id(), thread.id(), text));
			}
			async move { store.append(&thread, &records).await }
		}))
		.await
		.unwrap();
		let mut credited = store
			.posts(thread.id())
			.await
			.unwrap()
			.iter()
			.map(|post| ThreadPaths::participant(post.author()).unwrap())
			.collect::<Vec<_>>();
		credited.sort();
		credited.dedup();
		let mut listed = store
			.documents()
			.get::<Participants>(&ThreadPaths::index(thread.id()).unwrap())
			.await
			.unwrap()
			.unwrap()
			.value()
			.actors
			.iter()
			.map(|listed| listed.actor.clone().unwrap())
			.collect::<Vec<_>>();
		listed.sort();
		listed.len().xpect_eq(actors.len());
		listed.xpect_eq(credited);
	}

	/// An actor its package holds is named by that document in every thread,
	/// which keeps no copy of it, so what it is called there is what it is
	/// called here.
	#[beet_core::test]
	async fn an_actor_of_its_package() {
		let memory = || {
			TableDocStore::new(
				TableStore::new(InMemoryTableStore::new()),
				DocBlobs::None,
			)
			.xmap(DocStore::new)
		};
		let package = memory();
		let path = fwd_path!("actors/coach.md");
		let titled = |title: &str| {
			DocumentRecord::default()
				.with(&DocMeta {
					title: title.to_string().xsome(),
					..default()
				})
				.unwrap()
		};
		package.set(&path, titled("Coach")).await.unwrap();
		let store = ThreadStore::new(
			TableStore::new(InMemoryTableStore::new()),
			fwd_path!("threads"),
		)
		.unwrap();
		let id = ActorId::of_package(&path).unwrap();
		let coach =
			ThreadActor::new_with_id(id.clone(), "Coach", ActorRole::Agent);
		let threads = [Thread::new("One"), Thread::new("Two")];
		for thread in &threads {
			store
				.store_thread(thread, vec![coach.clone()], vec![post(
					&id,
					thread.id(),
					"go",
				)])
				.await
				.unwrap();
		}
		package.set(&path, titled("Mentor")).await.unwrap();
		let named = store.clone().with_package(package);
		for thread in &threads {
			let said = &store.posts(thread.id()).await.unwrap()[0];
			said.author().xpect_eq(id.clone());
			let document = store
				.documents()
				.get::<()>(&ThreadPaths::post(thread.id(), said.id()).unwrap())
				.await
				.unwrap()
				.unwrap();
			document
				.meta()
				.authors
				.clone()
				.xpect_eq(vec![path.clone().into()]);
			named
				.open(thread, Reach::Whole)
				.await
				.unwrap()
				.actor(&id)
				.unwrap()
				.xmap(|actor| (actor.name().to_string(), actor.role()))
				.xpect_eq(("Mentor".to_string(), ActorRole::Agent));
			// where no package is there to ask, by its file
			for (store, name) in [(&named, "Mentor"), (&store, "coach")] {
				store
					.actors(thread.id())
					.await
					.unwrap()
					.iter()
					.map(ThreadActor::name)
					.collect::<Vec<_>>()
					.xpect_eq(vec![name]);
			}
		}
	}

	/// A post too long for its row reads back whole from its blob, and one
	/// with nowhere to put it from its row, so what somebody said is stored
	/// either way.
	#[beet_core::test]
	async fn a_long_post_spills() {
		let blobs = BlobStore::temp();
		let store = ThreadStore::new(
			TableStore::new(InMemoryTableStore::new()),
			fwd_path!("threads"),
		)
		.unwrap();
		let long = "word ".repeat(DocumentRecord::INLINE_MAX / 4);
		for (store, spilled) in
			[(store.clone(), 0), (store.with_blobs(blobs.clone()), 1)]
		{
			let thread = Thread::new("Long");
			let said = post(&ActorId::USER, thread.id(), &long);
			store
				.store_thread(&thread, vec![ThreadActor::user()], vec![said])
				.await
				.unwrap();
			blobs.get_all().await.unwrap().len().xpect_eq(spilled);
			texts(&store.posts(thread.id()).await.unwrap())
				.xpect_eq(vec![long.clone()]);
		}
	}

	/// Content of a type this runtime has not reads back whole from its blob,
	/// as any other does.
	#[beet_core::test]
	async fn a_long_unknown_content_reads_back() {
		let store = ThreadStore::new(
			TableStore::new(InMemoryTableStore::new()),
			fwd_path!("threads"),
		)
		.unwrap()
		.with_blobs(BlobStore::temp());
		let thread = Thread::new("Sketches");
		let sketch = DefId::parse("com.example.sketch").unwrap();
		let strokes = value!({
			"strokes": "stroke ".repeat(DocumentRecord::INLINE_MAX / 4)
		});
		let mut body = Map::default();
		body.insert(sketch.as_str(), strokes.clone());
		let post = LoadedPost::from_components(
			ActorId::USER,
			thread.id(),
			Post::new(sketch.clone()),
			body.into(),
		)
		.unwrap();
		store
			.store_thread(&thread, vec![ThreadActor::user()], vec![post])
			.await
			.unwrap();
		store.posts(thread.id()).await.unwrap()[0]
			.body()
			.get(sketch.as_str())
			.unwrap()
			.xpect_eq(strokes);
	}

	/// What is learned of a post a branch inherits is its parent's to write,
	/// so the branch's own flush leaves it and lands.
	#[beet_core::test]
	async fn a_branch_writes_no_metadata_of_its_parents() {
		let store = ThreadStore::new(
			TableStore::new(InMemoryTableStore::new()),
			fwd_path!("threads"),
		)
		.unwrap();
		let actor = ThreadActor::agent();
		let parent = Thread::new("Parent");
		let said = post(actor.id(), parent.id(), "said");
		create(&store, &parent, &actor, vec![said.clone()]).await;
		let branch = Thread::new("Branch")
			.with_branch_of(parent.post_path(said.id()).unwrap());
		create(&store, &branch, &actor, Vec::new()).await;
		let mut records = store.open(&branch, Reach::Whole).await.unwrap();
		records.set_meta(ResponseMeta {
			post_id: said.id(),
			..default()
		});
		records.upsert_post(post(actor.id(), branch.id(), "mine"));
		store.append(&branch, &records).await.unwrap();
		texts(&store.posts(branch.id()).await.unwrap())
			.xpect_eq(vec!["mine".to_string()]);
	}

	/// A branch holds nothing its parent went on to say after it left, however
	/// it is asked: by a run of posts, by a post's id or by where one came from.
	#[beet_core::test]
	async fn a_branch_leaves_out_what_its_parent_said_since() {
		let (store, actor) = long_thread(50);
		let brought = |post: LoadedPost| {
			let origin = post.to_string();
			post.with_origin(origin)
		};
		let parent = Thread::new("Parent");
		let posts = numbered(&actor, parent.id(), 4)
			.into_iter()
			.map(brought)
			.collect::<Vec<_>>();
		create(&store, &parent, &actor, posts.clone()).await;
		let branch = Thread::new("Branch")
			.with_branch_of(parent.post_path(posts[1].id()).unwrap());
		let own = brought(post(actor.id(), branch.id(), "own"));
		create(&store, &branch, &actor, vec![own.clone()]).await;

		let run = store.read_from(&branch, posts[0].id(), 10).await.unwrap();
		texts(run.posts()).xpect_eq(vec!["post 0", "post 1", "own"]);
		for (post, held) in posts
			.iter()
			.zip([true, true, false, false])
			.chain([(&own, true)])
		{
			store
				.read_post(&branch, post.id())
				.await
				.unwrap()
				.is_some()
				.xpect_eq(held);
			store
				.holds_post(&branch, post.id())
				.await
				.unwrap()
				.xpect_eq(held);
			store
				.posts_of_origin(&branch, post.origin().unwrap())
				.await
				.unwrap()
				.len()
				.xpect_eq(held as usize);
		}
	}

	/// Two runtimes whose agents first speak in a thread at once are both
	/// listed in it, each in its role.
	#[beet_core::test]
	async fn two_first_speaking_at_once_are_both_listed() {
		let tables = TableStore::new(
			FaultyTableStore::new(InMemoryTableStore::new()).yielding(),
		);
		let open =
			|| ThreadStore::new(tables.clone(), fwd_path!("threads")).unwrap();
		let thread = Thread::new("Busy");
		create(&open(), &thread, &ThreadActor::user(), Vec::new()).await;
		let speak = async |name: &str| {
			let agent = ThreadActor::new(name, ActorRole::Agent).unwrap();
			let mut records = ThreadRecords::new();
			records.upsert_post(post(agent.id(), thread.id(), "here"));
			records.insert_actor(agent);
			open().append(&thread, &records).await
		};
		let (coach, scribe) =
			futures_lite::future::zip(speak("Coach"), speak("Scribe")).await;
		coach.unwrap();
		scribe.unwrap();
		open()
			.actors(thread.id())
			.await
			.unwrap()
			.iter()
			.map(|actor| (actor.name().to_string(), actor.role()))
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				("Coach".to_string(), ActorRole::Agent),
				("Scribe".to_string(), ActorRole::Agent),
			]);
	}

	/// A runtime stopped at any step of an agent's first post leaves the post
	/// with the agent listed beside it, or neither, so no reader takes the
	/// agent's words for a person's.
	#[beet_core::test]
	async fn a_first_post_lands_with_its_author_or_not_at_all() {
		let mut landed = false;
		for writes in 0..16 {
			let tables = TableStore::new(InMemoryTableStore::new());
			let open = |tables: TableStore| {
				ThreadStore::new(tables, fwd_path!("threads")).unwrap()
			};
			let store = open(tables.clone());
			let thread = Thread::new("Stopped");
			create(&store, &thread, &ThreadActor::user(), Vec::new()).await;
			let agent = ThreadActor::new("Coach", ActorRole::Agent).unwrap();
			let mut records = ThreadRecords::new();
			records.upsert_post(post(agent.id(), thread.id(), "here"));
			records.insert_actor(agent.clone());
			let stopping = FaultyTableStore::over(tables).stop_after(writes);
			landed = open(TableStore::new(stopping))
				.append(&thread, &records)
				.await
				.is_ok();
			let read = store.open(&thread, Reach::Whole).await.unwrap();
			for post in read.posts() {
				read.actor(post.author())
					.unwrap()
					.role()
					.xpect_eq(ActorRole::Agent);
			}
			if landed {
				read.posts().len().xpect_eq(1);
				break;
			}
		}
		landed.xpect_true();
	}

	/// A flush that failed and is written after a newer one leaves the actor
	/// the name the newer gave them.
	#[beet_core::test]
	async fn a_flush_written_late_keeps_the_newer_name() {
		let faulty =
			FaultyTableStore::new(InMemoryTableStore::new()).yielding();
		let store = ThreadStore::new(
			TableStore::new(faulty.clone()),
			fwd_path!("threads"),
		)
		.unwrap();
		let thread = Thread::new("Renamed");
		create(&store, &thread, &ThreadActor::user(), Vec::new()).await;
		for (name, text) in [("Ann", "one"), ("Ann Smith", "two")] {
			let ann = ThreadActor::new_with_id(
				actor_id!("ann"),
				name,
				ActorRole::User,
			);
			let mut records = ThreadRecords::new();
			records.upsert_post(post(ann.id(), thread.id(), text));
			records.insert_actor(ann);
			store.queue(ThreadFlush::all(
				&thread,
				&records,
				&mut SyncedRecords::default(),
			));
		}
		// the store is back once the first has failed
		faulty.set_fault(TableOp::Apply, Some(TableFault::Unavailable));
		let before = faulty.calls(TableOp::Apply);
		let (written, ()) =
			futures_lite::future::zip(store.write_queued(), async {
				while faulty.calls(TableOp::Apply) == before {
					futures_lite::future::yield_now().await;
				}
				faulty.set_fault(TableOp::Apply, None);
			})
			.await;
		written.unwrap_err();
		texts(&store.posts(thread.id()).await.unwrap()).xpect_eq(vec!["two"]);
		store.write_queued().await.unwrap();
		texts(&store.posts(thread.id()).await.unwrap())
			.xpect_eq(vec!["one", "two"]);
		store
			.actors(thread.id())
			.await
			.unwrap()
			.iter()
			.map(ThreadActor::name)
			.collect::<Vec<_>>()
			.xpect_eq(vec!["Ann Smith"]);
	}

	/// Listing a folder's threads and a thread's actors reads no blob, and
	/// opening one reads its long posts' and no attachment's.
	#[beet_core::test]
	async fn a_listing_reads_no_blob() {
		let counted = CountingBlobStore::new(InMemoryBlobStore::new());
		let store = ThreadStore::new(
			TableStore::new(InMemoryTableStore::new()),
			fwd_path!("threads"),
		)
		.unwrap()
		.with_blobs(BlobStore::new(counted.clone()));
		let thread = Thread::new("Photos");
		let long = "word ".repeat(DocumentRecord::INLINE_MAX / 4);
		let photo = AgentPost::new_attachment(
			ActorId::USER,
			thread.id(),
			MediaType::Png,
			vec![1, 2, 3],
			None,
			PostStatus::Completed,
		);
		let posts = vec![post(&ActorId::USER, thread.id(), &long), photo];
		store
			.store_thread(&thread, vec![ThreadActor::user()], posts)
			.await
			.unwrap();
		let reads = || counted.calls(BlobOp::Get);
		let before = reads();
		store.threads().await.unwrap().len().xpect_eq(1);
		store.newest().await.unwrap().xpect_some();
		store.actors(thread.id()).await.unwrap();
		let newest = |count| Reach::Newest { count, seed: false };
		store.open(&thread, newest(1)).await.unwrap();
		(reads() - before).xpect_eq(1);
	}

	/// A store of `load` over memory, and `count` text posts by the user.
	fn long_thread(load: usize) -> (ThreadStore, ThreadActor) {
		let store = ThreadStore::new(
			TableStore::new(InMemoryTableStore::new()),
			fwd_path!("threads"),
		)
		.unwrap()
		.with_load(load);
		(store, ThreadActor::user())
	}

	/// `count` text posts by `actor` in `thread`, `post 0` first.
	fn numbered(
		actor: &ThreadActor,
		thread: ThreadId,
		count: usize,
	) -> Vec<LoadedPost> {
		(0..count)
			.map(|i| post(actor.id(), thread, &format!("post {i}")))
			.collect()
	}

	/// Read every older run into `records`, answering the ids in the order
	/// they were read, newest first.
	async fn read_back(
		store: &ThreadStore,
		thread: &Thread,
		records: &mut ThreadRecords,
	) -> Vec<PostId> {
		let mut read = records
			.posts()
			.iter()
			.rev()
			.map(|post| post.id())
			.collect::<Vec<_>>();
		while records.has_older() {
			let older = store.read_older(thread, records).await.unwrap();
			read.extend(older.posts().iter().rev().map(|post| post.id()));
			records.merge_stored(older);
		}
		read
	}

	/// A window opens on the newest posts, and reading back to the first
	/// post yields every post once: in order in the records, and in reverse
	/// as it was read.
	#[beet_core::test]
	async fn reads_back_to_the_first_post() {
		let (store, actor) = long_thread(7);
		let thread = Thread::new("Long");
		let posts = numbered(&actor, thread.id(), 50);
		store
			.store_thread(&thread, vec![actor.clone()], posts.clone())
			.await
			.unwrap();
		let mut records = store
			.open(&thread, Reach::Newest {
				count: 7,
				seed: false,
			})
			.await
			.unwrap();
		texts(records.posts()).xpect_eq(texts(&posts[43..]));
		records.has_older().xpect_true();
		records.actor(actor.id()).unwrap();
		let read = read_back(&store, &thread, &mut records).await;
		let ids = posts.iter().map(LoadedPost::id).collect::<Vec<_>>();
		records
			.posts()
			.iter()
			.map(|post| post.id())
			.collect::<Vec<_>>()
			.xpect_eq(ids.clone());
		read.into_iter().rev().collect::<Vec<_>>().xpect_eq(ids);
		// the whole thread reads at once, and nothing is older
		let whole = store.open(&thread, Reach::Whole).await.unwrap();
		whole.posts().len().xpect_eq(50);
		whole.has_older().xpect_false();
	}

	/// A window holding the seed opens on it and the newest posts, and
	/// reading back stops at the seed, every post held once.
	#[beet_core::test]
	async fn the_seed_is_held_apart_from_the_run() {
		let (store, actor) = long_thread(5);
		let mut thread = Thread::new("Seeded");
		let posts = numbered(&actor, thread.id(), 30);
		thread.set_seed(Some(posts[1].id()));
		store
			.store_thread(&thread, vec![actor.clone()], posts.clone())
			.await
			.unwrap();
		let mut records = store
			.open(&thread, Reach::Newest {
				count: 5,
				seed: true,
			})
			.await
			.unwrap();
		texts(records.posts()).xpect_eq(
			[
				"post 0", "post 1", "post 25", "post 26", "post 27", "post 28",
				"post 29",
			]
			.map(String::from)
			.to_vec(),
		);
		records.run_floor().xpect_eq(Some(posts[1].id()));
		read_back(&store, &thread, &mut records).await;
		texts(records.posts()).xpect_eq(texts(&posts));
	}

	/// A branch opens on a run crossing into its parent, and reads back
	/// through the parent's posts up to the branch point.
	#[beet_core::test]
	async fn a_branchs_run_crosses_into_its_parent() {
		let (store, actor) = long_thread(4);
		let parent = Thread::new("Parent");
		let parent_posts = numbered(&actor, parent.id(), 20);
		store
			.store_thread(&parent, vec![actor.clone()], parent_posts.clone())
			.await
			.unwrap();
		let branch = Thread::new("Branch")
			.with_branch_of(parent.post_path(parent_posts[9].id()).unwrap());
		let own = vec![
			post(actor.id(), branch.id(), "mine 0"),
			post(actor.id(), branch.id(), "mine 1"),
		];
		store
			.store_thread(&branch, vec![actor.clone()], own.clone())
			.await
			.unwrap();
		let mut records = store
			.open(&branch, Reach::Newest {
				count: 4,
				seed: false,
			})
			.await
			.unwrap();
		texts(records.posts()).xpect_eq(
			["post 8", "post 9", "mine 0", "mine 1"]
				.map(String::from)
				.to_vec(),
		);
		records.posts()[0].thread().xpect_eq(parent.id());
		read_back(&store, &branch, &mut records).await;
		let mut expected = texts(&parent_posts[..10]);
		expected.extend(texts(&own));
		texts(records.posts()).xpect_eq(expected);
	}

	/// A run reaches back to the last word, past any logs newer than it.
	#[beet_core::test]
	async fn a_run_holds_the_last_word() {
		let (store, actor) = long_thread(3);
		let thread = Thread::new("Joins");
		let mut posts = vec![post(actor.id(), thread.id(), "said")];
		for _ in 0..8 {
			posts.push(
				LoadedPost::new_log(
					actor.id().clone(),
					thread.id(),
					&SessionOpened::default(),
				)
				.unwrap(),
			);
		}
		store
			.store_thread(&thread, vec![actor.clone()], posts)
			.await
			.unwrap();
		let records = store
			.open(&thread, Reach::Newest {
				count: 3,
				seed: false,
			})
			.await
			.unwrap();
		records.last_word().unwrap().to_string().xpect_eq("said");
		records.has_older().xpect_false();
	}

	/// A window joining the thread it opened asks its store for as much
	/// whatever it opened on: the posts it read are the store's already, and
	/// written back would each be refused and read again.
	#[cfg(feature = "action")]
	#[beet_core::test]
	async fn joining_writes_no_post_it_read() {
		async fn calls_joining(count: usize) -> Vec<usize> {
			let tables = FaultyTableStore::new(InMemoryTableStore::new());
			let (_, actor) = long_thread(1);
			let thread = Thread::new("Long");
			let posts = numbered(&actor, thread.id(), count);
			ThreadStore::new(
				TableStore::new(tables.clone()),
				fwd_path!("threads"),
			)
			.unwrap()
			.store_thread(&thread, vec![actor], posts)
			.await
			.unwrap();

			let mut app = App::new();
			app.add_plugins(MinimalPlugins)
				.install_types::<ThreadPlugin>();
			let window = app
				.world_mut()
				.spawn((
					TableStore::new(tables.clone()),
					Thread::default(),
					MountThreadStore::new(fwd_path!("threads")),
					children![Actor::PERSON],
				))
				.id();
			app.world_mut()
				.run_async_local_then(async move |world: AsyncWorld| {
					let mount = world
						.with(move |world: &mut World| {
							world.get::<MountThreadStore>(window).cloned()
						})
						.await;
					let resolved = Thread::resolve(
						&world,
						window,
						mount.as_ref(),
						&default(),
					)
					.await?;
					Thread::open(&world, window, &resolved).await?;
					let calls = || {
						[TableOp::Get, TableOp::Put, TableOp::Apply]
							.map(|op| tables.calls(op))
					};
					let opened = calls();
					Thread::join(&world, window, resolved).await?;
					calls()
						.into_iter()
						.zip(opened)
						.map(|(joined, opened)| joined - opened)
						.collect::<Vec<_>>()
						.xok::<BevyError>()
				})
				.await
				.unwrap()
		}
		calls_joining(20).await.xpect_eq(calls_joining(2).await);
	}

	/// A write that failed in the background is the next flush's error, and
	/// is written once the store is back, with what came after it.
	#[cfg(feature = "action")]
	#[beet_core::test]
	async fn a_failed_write_is_answered_and_kept() {
		let mut app = App::new();
		app.add_plugins(MinimalPlugins)
			.install_types::<ThreadPlugin>();
		RaisedErrors::record(app.world_mut());
		let faulty = FaultyTableStore::new(InMemoryTableStore::new());
		let window = app
			.world_mut()
			.spawn((
				TableStore::new(faulty.clone()),
				Thread::default(),
				MountThreadStore::new(fwd_path!("threads")),
				children![Actor::PERSON],
			))
			.id();
		app.world_mut()
			.run_async_local_then(async move |world: AsyncWorld| {
				Thread::enter(world, window, default()).await
			})
			.await
			.unwrap();
		let id = app.world().get::<Thread>(window).unwrap().id();
		let say = |app: &mut App, text: &str| {
			app.world_mut()
				.get_mut::<ThreadRecords>(window)
				.unwrap()
				.upsert_post(post(&ActorId::USER, id, text));
		};
		async fn flush(app: &mut App, window: Entity) -> Result {
			app.world_mut()
				.run_async_local_then(async move |world: AsyncWorld| {
					ThreadStore::flush(&world.entity(window)).await
				})
				.await
		}

		// a post alone is one put, and one with its author a batch
		let set_fault = |fault: Option<TableFault>| {
			for op in [TableOp::Put, TableOp::Apply] {
				faulty.set_fault(op, fault);
			}
		};
		set_fault(Some(TableFault::Unavailable));
		say(&mut app, "one");
		// written on a worker thread, whose turn a busy machine may hold back
		let started = Instant::now();
		let mut raised = RaisedErrors::take();
		while raised.is_empty() && started.elapsed() < Duration::from_secs(4) {
			app.update();
			raised = RaisedErrors::take();
		}
		raised.is_empty().xpect_false();
		flush(&mut app, window)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("unavailable");
		set_fault(None);
		say(&mut app, "two");
		flush(&mut app, window).await.unwrap();
		let store = app.world().get::<ThreadStore>(window).unwrap().clone();
		texts(&store.posts(id).await.unwrap())
			.into_iter()
			.filter(|text| text == "one" || text == "two")
			.collect::<Vec<_>>()
			.xpect_eq(vec!["one", "two"]);
	}

	/// A store lacking atomic batches or indexes is refused, naming the fix.
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test]
	fn refuses_a_store_without_batches() {
		// a client that never asked its server knows of no capability
		let client = TableWireClient::new(
			PartitionHost::memory("thread-refusal-host").transport(),
		);
		ThreadStore::new(TableStore::new(client), fwd_path!("threads"))
			.err()
			.unwrap()
			.to_string()
			.xpect_contains("JsonTableStore");
	}
}
