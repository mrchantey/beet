//! Entering a thread: which stored thread a window opens onto, created or
//! continued, and the records it enters with.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Declare where a thread's records persist, a path beneath a folder of its
/// package that a store of its own keeps
/// ([`DocFolder`](beet_net::prelude::DocFolder)):
///
/// ```html
/// <SqliteStore bx:ref="chats" path="target/chat/threads.db"/>
/// <FsStore bx:ref="files" path="target/chat"/>
/// <DocFolder path="threads" store=$entity:chats blobs=$entity:files partition="Child"/>
/// <Thread {(Sequence, MountThreadStore{path:"threads/coach/{claim}"})}>
/// ```
///
/// Entering with no such folder is an error. The folder decides what keeps its
/// threads, each a partition of its own, and how often they are backed up.
///
/// The path lists the thread. Each `{param}` is filled from the request
/// entering it ([`ThreadEntry::fill_path`]), and the newest thread the
/// filled path lists continues, so `threads/coach/{claim}` continues a thread
/// per claim. That is not where its documents are,
/// which is `threads/<thread id>`, so filing it elsewhere breaks no reference
/// to it ([`ThreadStore`]).
///
/// The bytes of a post's file, a `media` post's or a tool's answer, are kept
/// in the folder's blob store. A thread mounting nothing holds bytes in memory
/// on its window, only those its agents' contexts carry ([`KeepBlobs`]), so a
/// file older than any context keeps is gone when the runtime stops.
///
/// A window opens on the newest posts and reads older ones as its reader
/// scrolls to them, `load` at a time; a window holding an agent opens on the
/// whole thread, its agent's context, or back through each agent's newest
/// compaction where every one compacts ([`Compact`]), and a canonical window
/// holds the seed too ([`Reach`]).
///
/// A deferred mount:
/// [`Thread::enter`] fills it, picks the stored thread and only then inserts
/// the [`ThreadStore`], so the persistence sync never flushes a thread before
/// it knows which one it is.
#[derive(Debug, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub struct MountThreadStore {
	/// The path listing the thread, beneath the folder keeping it, each `{param}` the
	/// entering request's value for it.
	pub path: FwdPath,
	/// Persist and never continue: every entry creates a thread, as if it
	/// carried `--new`.
	pub new: bool,
	/// How many of the newest posts a window without an agent opens on,
	/// enough to fill a view, and how many more each read of older posts
	/// takes.
	pub load: usize,
}

impl Default for MountThreadStore {
	fn default() -> Self {
		Self {
			path: default(),
			new: false,
			load: Self::DEFAULT_LOAD,
		}
	}
}

impl MountThreadStore {
	/// How many posts a window opens on and reads at a time by default.
	pub const DEFAULT_LOAD: usize = 50;

	/// A mount continuing the newest thread under `path`.
	pub fn new(path: impl Into<FwdPath>) -> Self {
		Self {
			path: path.into(),
			..default()
		}
	}

	/// A mount creating a thread on every entry.
	pub fn always_new(mut self) -> Self {
		self.new = true;
		self
	}

	/// The name of each `{param}` the path fills, in order.
	pub fn param_names(&self) -> Vec<SmolStr> {
		let mut names = Vec::new();
		// the fill only fails on an unclosed `{`, which names nothing more
		let _ = ThreadEntry::fill_with(self.path.as_str(), |name| {
			names.push(SmolStr::from(name));
			String::new().xok()
		});
		names
	}

	/// The [`ThreadStore`] `entry` opens: the filled path in `documents`.
	///
	/// ## Errors
	///
	/// Errors when the path names a param the request lacks or one whose
	/// value would leave the mount's prefix, and as [`ThreadStore::new`].
	pub fn build(
		&self,
		documents: &DocStore,
		entry: &ThreadEntry,
	) -> Result<ThreadStore> {
		ThreadStore::new(documents, entry.fill_path(&self.path)?)?
			.with_load(self.load)
			.xok()
	}
}

/// The params an entry reads off its request, taken by [`ThreadRoute`] and
/// [`RunThread`], so `--help` lists them and a strict server validates them.
#[derive(Debug, Default, Clone, Reflect)]
pub struct ThreadEntryParams {
	/// Create a thread rather than continuing the newest the mount lists.
	pub new: bool,
	/// Continue this stored thread rather than the newest.
	pub thread: Option<ThreadId>,
	/// The post whose action asked for this entry, by the path of its
	/// document, `threads/<thread id>/posts/<post id>`:
	/// a thread the entry creates records it as [`Thread::spawned_by`], and
	/// each of the entry's joins as its cause.
	pub spawned_by: Option<DocPath>,
	/// Create a thread continuing the history of this post,
	/// `threads/<thread id>/posts/<post id>`, which the mount must list
	/// ([`Thread::branch_of`]).
	pub branch_of: Option<DocPath>,
	/// The directory the work is in, which a thread the entry creates records
	/// as [`Thread::directory`].
	pub directory: Option<SmolStr>,
}

/// One request entering a thread: the request's parts, which fill the
/// mount's path, its [`ThreadEntryParams`], and the message it posts, if
/// any.
///
/// [`Thread::enter`] keeps it on the window, so the window's behavior reads
/// the request it was entered with by ancestry, ie
/// `AncestorQuery<&ThreadEntry>` and [`Self::parts`].
#[derive(Debug, Default, Clone, Component)]
pub struct ThreadEntry {
	/// The parts of the request entering.
	parts: RequestParts,
	/// The params of the request entering.
	params: ThreadEntryParams,
	/// The request's message, filled, posted once the thread is entered.
	message: Option<String>,
	/// The author of the message, else the first User actor the scene
	/// authors.
	actor: Option<ActorId>,
	/// What was said elsewhere, posted in place of the message.
	posts: Option<EntryPosts>,
	/// Whether the thread already held those posts.
	repeats: bool,
}

impl ThreadEntry {
	/// An entry for the request `parts`, reading `params`.
	pub fn new(parts: RequestParts, params: ThreadEntryParams) -> Self {
		Self {
			parts,
			params,
			message: None,
			actor: None,
			posts: None,
			repeats: false,
		}
	}

	/// An entry for the request `parts`, its params parsed off them.
	pub fn parse(parts: RequestParts) -> Result<Self> {
		let params = parts.parse_params::<ThreadEntryParams>()?;
		Self::new(parts, params).xok()
	}

	/// The params of the request entering.
	pub fn params(&self) -> &ThreadEntryParams { &self.params }

	/// The parts of the request entering.
	pub fn parts(&self) -> &RequestParts { &self.parts }

	/// Post `message` once the thread is entered, each `{param}` filled from
	/// the request, authored by `actor`, else the first User actor the scene
	/// authors.
	///
	/// ## Errors
	///
	/// Errors when `message` names a param the request lacks, or opens a `{`
	/// it never closes.
	pub fn with_message(
		mut self,
		message: &str,
		actor: Option<ActorId>,
	) -> Result<Self> {
		self.message = Some(self.fill(message)?);
		self.actor = actor;
		self.xok()
	}

	/// Post `message` as it is once the thread is entered, filling nothing,
	/// authored by `actor`, else the first User actor the scene authors: a
	/// message a program composed, ie a compaction's.
	pub fn with_text(
		mut self,
		message: impl Into<String>,
		actor: Option<ActorId>,
	) -> Self {
		self.message = Some(message.into());
		self.actor = actor;
		self
	}

	/// Post `posts` once the thread is entered, in place of any message.
	pub fn with_posts(mut self, posts: EntryPosts) -> Self {
		self.posts = Some(posts);
		self
	}

	/// Whether this entry brought posts its thread already held, ie a vendor
	/// telling twice, so it posted nothing. Known once the thread is joined.
	pub fn repeats(&self) -> bool { self.repeats }

	/// `text` with each `{param}` replaced by the request's value for it, the
	/// values of a param holding several, ie a greedy path param's segments,
	/// joined by `/`. `{{` and `}}` spell a literal brace.
	///
	/// ## Errors
	///
	/// Errors on a param the request lacks and on an unclosed `{`.
	pub fn fill(&self, text: &str) -> Result<String> {
		Self::fill_with(text, |name| self.param(text, name))
	}

	/// The request's value for the param `name`, which `text` names: its
	/// path capture, a greedy one's segments, ie `build/*rubric`'s
	/// `acme/01-plan`, joined as the path they were, else its query values,
	/// joined the same way.
	///
	/// ## Errors
	///
	/// Errors when the request lacks the param.
	fn param(&self, text: &str, name: &str) -> Result<String> {
		self.parts
			.captures()
			.joined(name)
			.or_else(|| {
				let values = self.parts.get_params(name);
				(!values.is_empty()).then(|| values.join("/"))
			})
			.ok_or_else(|| {
				bevyhow!(
					"`{text}` names the param `{name}`, which the request `{}` lacks",
					self.parts.path_string()
				)
			})
	}

	/// `path` filled as [`Self::fill`] fills text, refusing a value holding a
	/// `..` segment, starting with `/` or empty, naming the param and the
	/// mount. [`FwdPath`] would drop such a value silently, so the check is
	/// on the value before it is joined: what it protects is the mount's own
	/// prefix, never just the store.
	///
	/// ## Errors
	///
	/// Errors as [`Self::fill`], and on an escaping value.
	pub fn fill_path(&self, path: &FwdPath) -> Result<FwdPath> {
		Self::fill_with(path.as_str(), |name| {
			let value = self.param(path.as_str(), name)?;
			let refusal = if value.is_empty() {
				"is empty"
			} else if value.starts_with('/') {
				"starts with `/`"
			} else if value.split('/').any(|segment| segment == "..") {
				"holds a `..` segment"
			} else {
				return value.xok();
			};
			bevybail!(
				"the param `{name}` filling the mount `{path}` {refusal}: `{value}`"
			)
		})?
		.xmap(FwdPath::new)
	}

	/// The fill shared by text, paths and their param names, `value`
	/// answering each `{param}` by its name, or refusing it.
	fn fill_with(
		text: &str,
		mut value: impl FnMut(&str) -> Result<String>,
	) -> Result<String> {
		let mut out = String::with_capacity(text.len());
		let mut chars = text.chars().peekable();
		while let Some(next) = chars.next() {
			match (next, chars.peek()) {
				('{', Some('{')) | ('}', Some('}')) => {
					out.push(next);
					chars.next();
				}
				('{', _) => {
					let mut name = String::new();
					loop {
						match chars.next() {
							Some('}') => break,
							Some(ch) => name.push(ch),
							None => {
								bevybail!(
									"`{text}` opens a `{{` it never closes"
								)
							}
						}
					}
					out.push_str(&value(name.trim())?);
				}
				(other, _) => out.push(other),
			}
		}
		out.xok()
	}

	/// The stored thread this entry continues, `None` when it creates one.
	/// Reads only: the folder created its store and listed each thread a
	/// process died before listing as it opened
	/// ([`DocFolder`](beet_net::prelude::DocFolder)).
	///
	/// ## Errors
	///
	/// Errors when `--thread` names a thread the store lacks, when it is
	/// given beside `--branch-of`, or when `--branch-of` names a post the
	/// store lacks.
	#[cfg(feature = "action")]
	async fn find(
		&self,
		mount: &MountThreadStore,
		store: &ThreadStore,
	) -> Result<Option<Thread>> {
		match (&self.params.thread, &self.params.branch_of) {
			(Some(_), Some(_)) => bevybail!(
				"`--branch-of` creates a thread, so it cannot continue `--thread`"
			),
			(Some(id), None) => store
				.thread(*id)
				.await?
				.ok_or_else(|| {
					bevyhow!("the mount `{}` holds no thread {id}", mount.path)
				})?
				.xsome()
				.xok(),
			(None, Some(point)) => {
				Self::assert_branch_point(mount, store, point).await?;
				Ok(None)
			}
			(None, None) if self.params.new || mount.new => Ok(None),
			(None, None) => store.newest().await,
		}
	}

	/// Refuse a branch point the mount's store lacks: a branch lives in its
	/// parent's store.
	#[cfg(feature = "action")]
	async fn assert_branch_point(
		mount: &MountThreadStore,
		store: &ThreadStore,
		point: &DocPath,
	) -> Result {
		let (parent, post) = ThreadPaths::parse_post(point)?;
		// kept here and listed by the mount, at the path it was named by
		let parent = store.thread(parent).await?.filter(|parent| {
			parent.post_path(post).ok().as_ref() == Some(point)
		});
		let parent = parent.ok_or_else(|| {
			bevyhow!(
				"`--branch-of={point}` names a thread the mount `{}` lacks",
				mount.path
			)
		})?;
		match store.holds_post(&parent, post).await? {
			true => Ok(()),
			false => bevybail!(
				"`--branch-of={point}` names a post the thread {} lacks",
				parent.id()
			),
		}
	}

	/// Refuse params only a store can honor, for a thread mounting none.
	#[cfg(feature = "action")]
	fn assert_storeless(&self) -> Result {
		if let Some(id) = self.params.thread {
			bevybail!(
				"`--thread={id}` names a stored thread, but the thread mounts no store"
			);
		}
		if let Some(point) = &self.params.branch_of {
			bevybail!(
				"`--branch-of={point}` branches in its parent's store, but the thread mounts no store"
			);
		}
		Ok(())
	}

	/// The record of a thread this entry creates: `fresh`, lineage recorded.
	#[cfg(feature = "action")]
	fn create(&self, mut fresh: Thread) -> Thread {
		fresh.set_spawned_by(self.params.spawned_by.clone());
		fresh.set_directory(self.params.directory.clone());
		fresh.set_branch_of(self.params.branch_of.clone());
		fresh
	}

	/// The join this entry writes for each actor.
	#[cfg(feature = "action")]
	fn opened(&self) -> SessionOpened {
		SessionOpened {
			spawned_by: self.params.spawned_by.clone(),
		}
	}

	/// Post what the entry brings into `records`, `found` being what the
	/// thread's store holds of it: its [`EntryPosts`], else its message. The
	/// author of the posts joins unless they are `present`, answered where
	/// they did.
	///
	/// ## Errors
	///
	/// Errors as [`EntryPosts::apply`], and when a message names no actor and
	/// the records hold no User actor.
	#[cfg(feature = "action")]
	fn post_entry(
		&mut self,
		records: &mut ThreadRecords,
		thread: ThreadId,
		found: FoundOrigins,
		is_present: impl Fn(&ActorId) -> bool,
	) -> Result<Option<ActorId>> {
		let Some(posts) = self.posts.clone() else {
			self.post_message(records, thread)?;
			return Ok(None);
		};
		let author = posts.author.id().clone();
		let opened = (!is_present(&author)).then(|| self.opened());
		let brought = !posts.posts.is_empty();
		let posted = posts.post(records, thread, found, opened.as_ref())?;
		self.repeats = brought && posted.is_empty();
		(!self.repeats && brought && opened.is_some())
			.then_some(author)
			.xok()
	}

	/// Post the request's message into `records`, if the entry carries one.
	///
	/// ## Errors
	///
	/// Errors when no actor is named and the records hold no User actor.
	#[cfg(feature = "action")]
	fn post_message(
		&self,
		records: &mut ThreadRecords,
		thread: ThreadId,
	) -> Result {
		let Some(message) = &self.message else {
			return Ok(());
		};
		let author = records.author(self.actor.as_ref())?;
		records.upsert_post(AgentPost::new_text(
			author,
			thread,
			message.clone(),
			PostStatus::Completed,
		));
		Ok(())
	}
}

/// Which stored thread an entry selects, and in which store
/// ([`Thread::resolve`]): found by reading, so resolving writes nothing.
///
/// [`Thread::open`] loads what a view of it shows, and [`Thread::join`]
/// claims it. A caller naming the thread itself, ie the one a canonical
/// window is already on, sets it with [`Self::with_thread`], so no param is
/// rewritten.
#[derive(Clone, Get, SetWith)]
#[set_with(skip)]
pub struct ResolvedThread {
	/// The mount, `None` for a thread mounting no store.
	mount: Option<MountThreadStore>,
	/// The store the mount's filled path names.
	store: Option<ThreadStore>,
	/// The request entering.
	#[set_with]
	entry: ThreadEntry,
	/// The stored thread the entry selects, `None` when joining creates one.
	#[set_with(unwrap_option)]
	thread: Option<Thread>,
}

#[cfg(feature = "action")]
impl ResolvedThread {
	/// Find the stored thread again, as an earlier answer may be stale, ie
	/// another window created the thread meanwhile.
	///
	/// ## Errors
	///
	/// Errors as [`Thread::resolve`].
	pub async fn refresh(&mut self) -> Result {
		if let (Some(mount), Some(store)) = (&self.mount, &self.store) {
			self.thread = self.entry.find(mount, store).await?;
		}
		Ok(())
	}

	/// This onto `thread`, begun in `store`, where it found none and `store` is
	/// the one it would have continued a thread of, which an entry or a mount
	/// asking for a thread of its own would not.
	fn as_begun(&self, store: &ThreadStore, thread: &Thread) -> Option<Self> {
		let params = &self.entry.params;
		let continues = params.branch_of.is_none()
			&& !params.new
			&& self.mount.as_ref().is_some_and(|mount| !mount.new);
		(continues
			&& self.thread.is_none()
			&& self.join_key()
				== Some((store.describe(), store.mount().clone())))
		.then(|| Self {
			thread: Some(thread.clone()),
			..self.clone()
		})
	}

	/// The key every window resolving the same path of the same store shares,
	/// `None` for a thread mounting none.
	pub(crate) fn join_key(&self) -> Option<(String, FwdPath)> {
		self.store
			.as_ref()
			.map(|store| (store.describe(), store.mount().clone()))
	}
}

/// A thread entity opened and not joined ([`Thread::open`]): its records
/// are loaded from the store, and it is no window, so it receives no post,
/// writes none and is seen by no other window until it joins.
#[derive(Clone, Component, Deref)]
pub struct OpenedThread(ResolvedThread);

#[cfg(feature = "action")]
impl OpenedThread {
	/// Take the one of `begun` this would have continued, if any, as this
	/// one's, so it is followed once however often it is looked for.
	fn claim<'a>(
		&mut self,
		mut begun: impl Iterator<Item = (&'a ThreadStore, &'a Thread)>,
	) -> Option<ResolvedThread> {
		let begun =
			begun.find_map(|(store, thread)| self.0.as_begun(store, thread))?;
		self.0 = begun.clone();
		begun.xsome()
	}
}

impl Thread {
	/// Resolve which stored thread `entry` selects through `mount`, reading
	/// only:
	///
	/// 1. fill the mount's path from the request, refusing an escaping
	///    value;
	/// 2. find the stored thread it selects ([`ThreadEntryParams`],
	///    [`MountThreadStore::new`], else the newest the mount lists), none
	///    when joining creates one.
	///
	/// The stores are the nearest `anchor`'s: the thread entity itself, or
	/// the route a detached page's thread is declared by. A thread mounting no
	/// store resolves as storeless, so joining creates it.
	///
	/// ## Errors
	///
	/// Errors when the mount's path cannot be filled, when no folder of the
	/// package of `anchor` keeps it, and when the params name a thread or
	/// post the store lacks, or a store a storeless thread has none of.
	#[cfg(feature = "action")]
	pub async fn resolve(
		world: &AsyncWorld,
		anchor: Entity,
		mount: Option<&MountThreadStore>,
		entry: &ThreadEntry,
	) -> Result<ResolvedThread> {
		let Some(mount) = mount else {
			entry.assert_storeless()?;
			return ResolvedThread {
				mount: None,
				store: None,
				entry: entry.clone(),
				thread: None,
			}
			.xok();
		};
		let anchor = world.entity(anchor);
		let documents = DocStoreQuery::resolve(&anchor).await?;
		let store = mount.build(&documents, entry)?;
		let thread = entry.find(mount, &store).await?;
		ResolvedThread {
			mount: Some(mount.clone()),
			store: Some(store),
			entry: entry.clone(),
			thread,
		}
		.xok()
	}

	/// Open the thread entity `entity` onto `resolved`, reading only: load
	/// its newest [`MountThreadStore::load`] posts with no seed, and insert
	/// the stored [`Thread`], its [`ThreadRecords`] and an [`OpenedThread`].
	/// A thread not created yet opens as empty records. Its scene is not
	/// reduced, its actors waiting for the join.
	///
	/// ## Errors
	///
	/// Errors when `entity` is no thread, and when the store cannot be read.
	#[cfg(feature = "action")]
	pub async fn open(
		world: &AsyncWorld,
		entity: Entity,
		resolved: &ResolvedThread,
	) -> Result {
		let records = match (&resolved.store, &resolved.thread) {
			(Some(store), Some(thread)) => {
				store
					.open(thread, Reach::Newest {
						count: store.load(),
						seed: false,
					})
					.await?
			}
			_ => ThreadRecords::new(),
		};
		let resolved = resolved.clone();
		world
			.with(move |world: &mut World| -> Result {
				let mut opened = world
					.get_entity_mut(entity)
					.ok()
					.filter(|opened| opened.contains::<Thread>())
					.ok_or_else(|| bevyhow!("opened {entity} is no thread"))?;
				if let Some(thread) = resolved.thread.clone() {
					opened.insert(thread);
				}
				opened.insert((records, OpenedThread(resolved)));
				Ok(())
			})
			.await
	}

	/// Open the thread entity `entity` onto `resolved` as [`open`](Self::open)
	/// does, and go on showing it as it changes ([`FollowedThread`]): what its
	/// windows have yet to store too, and the thread once somebody begins it
	/// where there is none yet.
	///
	/// ## Errors
	///
	/// Errors as [`Self::open`].
	#[cfg(feature = "action")]
	pub async fn follow(
		world: &AsyncWorld,
		entity: Entity,
		resolved: &ResolvedThread,
	) -> Result {
		Self::open(world, entity, resolved).await?;
		let begun = world
			.with(move |world: &mut World| {
				let live = world.with_state::<(
					ThreadWindows,
					Query<(&Thread, &ThreadRecords, Option<&SyncedRecords>)>,
				), _>(|(windows, records)| {
					let (thread, opened, _) = records.get(entity).ok()?;
					let newest = opened.last_post().map(LoadedPost::id);
					let (_, live, synced) = windows
						.of(thread.id(), entity)
						.find_map(|window| records.get(window).ok())?;
					live.joining_changes(newest, synced).xsome()
				});
				let mut opened = world.get_entity_mut(entity).ok()?;
				opened.insert(FollowedThread);
				if let Some(live) = live
					&& let Some(mut records) = opened.get_mut::<ThreadRecords>()
				{
					records.apply_changes(&live);
				}
				// one begun since it was looked for, before this followed it
				world.with_state::<(
					Query<(&ThreadStore, &Thread)>,
					Query<&mut OpenedThread>,
				), _>(|(begun, mut opened)| {
					opened.get_mut(entity).ok()?.claim(begun.iter())
				})
			})
			.await;
		match begun {
			Some(begun) => Box::pin(Self::follow(world, entity, &begun)).await,
			None => Ok(()),
		}
	}

	/// Join the thread entity `entity` onto `resolved` before its behavior
	/// runs, making it a window, the one place that knows whether its thread
	/// is created or continued:
	///
	/// 1. claim the thread, refusing a second canonical window ([`ThreadWindows::assert_canonical`]);
	/// 2. creating: record `spawned_by` and `branch_of`, and for a fresh
	///    thread write each seed post without its text yet, in author order, and reduce the
	///    scene keeping its seed posts;
	/// 3. continuing, or branching: reduce the scene dropping its seed posts,
	///    reading no seed source;
	/// 4. load the stored posts the window opens on ([`Reach`]: back through
	///    each agent's newest compaction where every agent compacts, the
	///    whole thread for a window holding an agent, else the newest
	///    [`MountThreadStore::load`], with the seed for a canonical window),
	///    take a live window's unstored posts and its actors. Continuing in
	///    the canonical window, answer each tool call the thread's last
	///    runtime left without an output, owing its agent the turn again
	///    ([`OwedTurn`]). Then post a join for each actor the scene authors
	///    whose role is not System and no other window holds
	///    ([`PresentActors`]), then what the entry brings, its
	///    [`EntryPosts`], else its message, and write them. A thread created
	///    here records the last post of its seed ([`Thread::seed`]). The
	///    window keeps the entry.
	///
	/// An entity that was opened ([`Self::open`]) keeps its records, the
	/// scene's merged in, unless it joins another thread than it opened,
	/// which replaces them, and stops being an [`OpenedThread`].
	///
	/// A thread mounting no store persists nothing, so every join creates
	/// it. A branch joins with its parent's history up to the branch point,
	/// so it opens with its parent's posts and reads no seed. Once per
	/// entity: the mount is consumed by the first join.
	///
	/// ## Errors
	///
	/// Errors when the store cannot be read, when another window
	/// holds the thread's behavior, when a seed cannot be read, naming it,
	/// and when the request's message has no author.
	#[cfg(feature = "action")]
	pub async fn join(
		world: &AsyncWorld,
		entity: Entity,
		resolved: ResolvedThread,
	) -> Result {
		let ResolvedThread {
			store,
			mut entry,
			thread: stored,
			..
		} = resolved;
		// 1. claim the thread as this window's
		// a branch opens with its parent's posts, so only a fresh thread seeds
		let keep_seeds = stored.is_none() && entry.params.branch_of.is_none();
		let creating = stored.is_none() && store.is_some();
		let continuing = stored.is_some();
		let creator = entry.clone();
		let (record, replace) = world
			.with(move |world: &mut World| -> Result<(Thread, bool)> {
				let fresh = world
					.get::<Thread>(entity)
					.cloned()
					.ok_or_else(|| bevyhow!("entered {entity} is no thread"))?;
				let opened = world.get::<OpenedThread>(entity).is_some();
				let record =
					stored.unwrap_or_else(|| creator.create(fresh.clone()));
				let id = record.id();
				world.with_state::<ThreadWindows, _>(|windows| {
					windows.assert_canonical(id, entity)
				})?;
				world.entity_mut(entity).insert(record.clone());
				// opened onto another thread, its records give way
				(record, opened && fresh.id() != id).xok()
			})
			.await?;

		// 2. creating: write each seed post; 3. continuing reads none
		if keep_seeds {
			SeedQuery::write(world, entity, &entry).await?;
		}
		world
			.with(move |world: &mut World| {
				ThreadRecords::reduce_entered(
					world, entity, keep_seeds, replace,
				)
			})
			.await?;

		let record_id = record.id();
		// 4. load the stored posts the window opens on, take a live window's
		// unstored ones, close what the last runtime left open, join each
		// absent actor, then post what the entry brings
		let loaded = match &store {
			Some(store) => {
				let load = store.load();
				let reach = world
					.with(move |world: &mut World| -> Result<Reach> {
						world
							.with_state::<(ThreadWindows, Query<&ThreadRecords>), _>(
								|(windows, records)| {
									let records = records.get(entity)?;
									match (
										windows
											.compacting_agents(entity, records),
										windows.holds_agent(entity, records),
										windows.holds_behavior(entity),
									) {
										(Some(agents), ..) => {
											Reach::Compacted { agents }
										}
										(None, true, _) => Reach::Whole,
										(None, false, seed) => {
											Reach::Newest { count: load, seed }
										}
									}
									.xok()
								},
							)
					})
					.await?;
				store.open(&record, reach).await?
			}
			None => ThreadRecords::new(),
		};
		let found = match &entry.posts {
			Some(posts) => posts.find(store.as_ref(), &record).await?,
			None => FoundOrigins::default(),
		};
		let mut record = record;
		let flush = world
			.with(move |world: &mut World| -> Result<Option<ThreadFlush>> {
				let id = record.id();
				let mut present = world
					.get::<ThreadRecords>(entity)
					.ok_or_else(|| bevyhow!("thread {entity} despawned"))?
					.actors()
					.iter()
					.map(|actor| actor.id().clone())
					.collect::<Vec<_>>();
				let newest = loaded.last_post().map(LoadedPost::id);
				let author =
					entry.posts.as_ref().map(|posts| posts.author.id().clone());
				let (live, absent, behaves, author_present) = world
					.with_state::<(
						ThreadWindows,
						Query<(&ThreadRecords, Option<&SyncedRecords>)>,
					), _>(|(windows, records)| {
						let live = windows
							.of(id, entity)
							.find_map(|window| records.get(window).ok())
							.map(|(records, synced)| {
								records.joining_changes(newest, synced)
							});
						let absent = present
							.iter()
							.filter(|actor| {
								!windows.holds_actor(id, entity, actor)
							})
							.cloned()
							.collect::<Vec<_>>();
						let author_present = author.is_some_and(|author| {
							windows.holds_actor(id, entity, &author)
						});
						(
							live,
							absent,
							windows.holds_behavior(entity),
							author_present,
						)
					});
				let mut synced = SyncedRecords::default();
				synced.hold_actors(loaded.actors());
				let mut records = world
					.get_mut::<ThreadRecords>(entity)
					.ok_or_else(|| bevyhow!("thread {entity} despawned"))?;
				// a fresh thread's seed is its posts before anyone joins
				if creating && keep_seeds {
					let seed = records.last_post().map(LoadedPost::id);
					record.set_seed(seed);
					records.set_seed(seed);
				}
				records.merge_stored(loaded);
				if let Some(live) = live {
					synced.receive(&live);
					records.apply_changes(&live);
				}
				// what a branch inherits is answered as it is made
				if creating {
					records.close_inherited(id);
				}
				let owed = (continuing && behaves)
					.then(|| records.close_dangling(id))
					.flatten();
				records.join(id, absent, &entry.opened())?;
				let joined =
					entry.post_entry(&mut records, id, found, |author| {
						present.contains(author) || author_present
					})?;
				present.extend(joined);
				// a thread created here is written whole, then listed
				let flush = creating
					.then(|| ThreadFlush::all(&record, &records, &mut synced));
				world
					.entity_mut(entity)
					.insert((
						PresentActors::new(present),
						synced,
						record,
						entry,
					))
					.remove::<OpenedThread>();
				// owed only where the actor acts, else nothing ends the debt
				if let Some(owed) = owed
					&& world.with_state::<ThreadWindows, _>(|windows| {
						windows.acts_as(entity, &owed)
					}) {
					world.entity_mut(entity).insert(owed);
				}
				flush.xok()
			})
			.await?;
		let Some(store) = store else {
			return Ok(());
		};
		if let Some(mut flush) = flush {
			store.create(&mut flush).await?;
			// a thread whose id another took was minted again
			let created = flush.thread().clone();
			world
				.with(move |world: &mut World| -> Result {
					let mut entity = world.entity_mut(entity);
					if let Some(mut records) = entity.get_mut::<ThreadRecords>()
					{
						records.rename_thread(record_id, created.id());
					}
					entity.insert(created);
					Ok(())
				})
				.await?;
		}
		world.entity(entity).insert(store).await?;
		// written at once, so the next entry finds the thread it continues
		ThreadStore::flush(&world.entity(entity)).await
	}

	/// Enter the window at `entity` before its behavior runs: resolve the
	/// thread its own [`MountThreadStore`] selects for `entry`
	/// ([`Self::resolve`], the entity as anchor), then join it
	/// ([`Self::join`]).
	///
	/// ## Errors
	///
	/// Errors as [`Self::resolve`] and [`Self::join`].
	#[cfg(feature = "action")]
	pub async fn enter(
		world: AsyncWorld,
		entity: Entity,
		entry: ThreadEntry,
	) -> Result {
		let mount = world
			.with(move |world: &mut World| {
				world.get::<MountThreadStore>(entity).cloned()
			})
			.await;
		let resolved =
			Self::resolve(&world, entity, mount.as_ref(), &entry).await?;
		Self::join(&world, entity, resolved).await
	}
}

/// System: open each [`FollowedThread`] that found no thread, as somebody
/// begins the one it would have.
#[cfg(feature = "action")]
pub(crate) fn follow_begun(
	begun: Populated<(&ThreadStore, &Thread), Added<ThreadStore>>,
	mut followed: Query<(Entity, &mut OpenedThread), With<FollowedThread>>,
	commands: AsyncCommands,
) {
	for (entity, mut opened) in followed.iter_mut() {
		let Some(begun) = opened.claim(begun.iter()) else {
			continue;
		};
		commands.run_local(async move |world: AsyncWorld| {
			/// How long until one that did not open is followed again.
			const AGAIN: Duration = Duration::from_secs(10);
			while let Err(err) = Thread::follow(&world, entity, &begun).await {
				// whoever followed it may have left
				if !world.entity(entity).is_alive().await {
					return;
				}
				warn!(
					"a thread begun since its page opened did not read: {err}"
				);
				time_ext::sleep(AGAIN).await;
			}
		});
	}
}

#[cfg(all(test, feature = "action"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// Spawn a thread under a root holding `store`, mounting `mount`, its
	/// System actor seeded with `seed` and a User actor beside it, then enter
	/// it with `request` and flush: the thread's record and records, or the
	/// entry's error.
	async fn enter(
		store: &BlobStore,
		mount: MountThreadStore,
		seed: impl Bundle,
		request: Request,
	) -> Result<(Thread, ThreadRecords)> {
		let (app, thread) = entered(store, mount, seed, request).await?;
		(
			app.world().get::<Thread>(thread).unwrap().clone(),
			app.world().get::<ThreadRecords>(thread).unwrap().clone(),
		)
			.xok()
	}

	/// [`enter`], answering the `App` and the entered window.
	async fn entered(
		store: &BlobStore,
		mount: MountThreadStore,
		seed: impl Bundle,
		request: Request,
	) -> Result<(App, Entity)> {
		let (mut app, thread) = spawned(store, mount, seed);
		let entry = ThreadEntry::parse(request.parts().clone())?;
		app.world_mut()
			.run_async_local_then(async move |world: AsyncWorld| -> Result {
				Thread::enter(world.clone(), thread, entry).await?;
				ThreadStore::flush(&world.entity(thread)).await
			})
			.await?;
		(app, thread).xok()
	}

	/// The thread [`enter`] enters, spawned and not entered.
	fn spawned(
		store: &BlobStore,
		mount: MountThreadStore,
		seed: impl Bundle,
	) -> (App, Entity) {
		let mut app = App::new();
		app.add_plugins(MinimalPlugins)
			.install_types::<ThreadPlugin>();
		let thread = app
			.world_mut()
			.spawn((store.clone(), ThreadStore::package_in(&store), children![
				(Thread::default(), mount, children![
					(
						Participant::SYSTEM,
						ActorRef(actor_id!("actor-1")),
						children![seed],
					),
					(
						Actor::PERSON,
						DocMeta::titled("Person"),
						ActorRef(actor_id!("actor-2"))
					),
				])
			]))
			.get::<Children>()
			.unwrap()[0];
		(app, thread)
	}

	/// Resolve the spawned `thread` of `app` by its mount and open it,
	/// answering what it resolved.
	async fn opened(
		app: &mut App,
		thread: Entity,
		request: Request,
	) -> Result<ResolvedThread> {
		let entry = ThreadEntry::parse(request.parts().clone())?;
		app.world_mut()
			.run_async_local_then(async move |world: AsyncWorld| {
				let mount = world
					.with(move |world: &mut World| {
						world.get::<MountThreadStore>(thread).cloned()
					})
					.await;
				let resolved =
					Thread::resolve(&world, thread, mount.as_ref(), &entry)
						.await?;
				Thread::open(&world, thread, &resolved).await?;
				resolved.xok()
			})
			.await
	}

	fn pump(app: &mut App) {
		for _ in 0..10 {
			app.update();
		}
	}

	/// Resolving and opening write nothing: a store with no tables stays
	/// without them, and a stored thread gains no post and no join while the
	/// opened entity holds its posts.
	#[beet_core::test]
	async fn resolving_and_opening_write_nothing() {
		let store = BlobStore::temp();
		let (mut app, thread) =
			spawned(&store, mount("threads"), PostText::new("be brief"));
		opened(&mut app, thread, request(&[]))
			.await
			.unwrap()
			.thread()
			.xpect_none();
		pump(&mut app);
		app.world()
			.get::<ThreadRecords>(thread)
			.unwrap()
			.is_empty()
			.xpect_true();
		// no table was written, not even the index
		store.list().await.unwrap().xpect_empty();

		let (stored, _) = enter(
			&store,
			mount("threads"),
			PostText::new("be brief"),
			request(&[]),
		)
		.await
		.unwrap();
		let count = threads(&store, "threads")
			.posts(stored.id())
			.await
			.unwrap()
			.len();
		let (mut app, thread) =
			spawned(&store, mount("threads"), PostText::new("unread"));
		opened(&mut app, thread, request(&[]))
			.await
			.unwrap()
			.thread()
			.as_ref()
			.map(Thread::id)
			.xpect_eq(Some(stored.id()));
		pump(&mut app);
		threads(&store, "threads")
			.posts(stored.id())
			.await
			.unwrap()
			.len()
			.xpect_eq(count);
		let world = app.world();
		world.get::<ThreadStore>(thread).xpect_none();
		world.get::<OpenedThread>(thread).xpect_some();
		world
			.get::<Thread>(thread)
			.unwrap()
			.id()
			.xpect_eq(stored.id());
		texts(world.get::<ThreadRecords>(thread).unwrap())
			.xpect_eq(vec!["be brief".to_string()]);
	}

	/// What a store notes before it lists a thread, see
	/// [`TableDocStore::settle`].
	#[derive(Clone, Serialize, Deserialize, TypePath)]
	struct OwedListing {
		write: Tid,
		folder: SmolStr,
		path: FwdPath,
	}

	impl TableStoreRow for OwedListing {
		fn table_name() -> SmolStr { "document_copies_owed".into() }
		fn key(&self) -> TableKey { self.write.to_string().into() }
	}

	/// REGRESSION: a thread its process died before listing is the one the
	/// next entry continues, where a new one was made in its place.
	#[beet_core::test]
	async fn continues_a_thread_never_listed() {
		let store = BlobStore::temp();
		let seed = || PostText::new("be brief");
		let (created, _) =
			enter(&store, mount("threads"), seed(), request(&[]))
				.await
				.unwrap();
		// what the process leaves dying between the thread and its listing
		let folder = created.id().to_string();
		for path in store.list().await.unwrap() {
			if !path.as_str().contains(&folder) {
				store.remove(&path).await.unwrap();
			}
		}
		stored(&store, "threads").await.xpect_empty();
		JsonTableStore::over(store.clone())
			.unwrap()
			.table::<OwedListing>()
			.put(OwedListing {
				write: Tid::from_parts(1, 0),
				folder: folder.into(),
				path: fwd_path!("index"),
			})
			.await
			.unwrap();
		// the next process, whose folder opens over the same store
		let (mut app, thread) = spawned(&store, mount("threads"), seed());
		let kept = app
			.world_mut()
			.spawn((JsonTableStore::over(store.clone()).unwrap(), store))
			.id();
		app.world_mut()
			.spawn(DocFolder::of_children(fwd_path!("threads"), kept));
		opened(&mut app, thread, request(&[]))
			.await
			.unwrap()
			.thread()
			.as_ref()
			.map(Thread::id)
			.xpect_eq(Some(created.id()));
	}

	/// A mount at `path`.
	fn mount(path: &str) -> MountThreadStore {
		MountThreadStore::new(FwdPath::new(path).unwrap())
	}

	/// A request with `params`.
	fn request(params: &[(&str, &str)]) -> Request {
		params
			.iter()
			.fold(Request::get("chat"), |request, (key, value)| {
				request.with_param(key, value)
			})
	}

	/// The text of each message post of `records`, the joins aside.
	fn texts(records: &ThreadRecords) -> Vec<String> {
		records
			.content_posts()
			.map(|view| view.post.to_string())
			.collect()
	}

	/// The threads stored under `path` in `store`.
	async fn stored(store: &BlobStore, path: &str) -> Vec<Thread> {
		threads(store, path).threads().await.unwrap()
	}

	/// The thread store of `path` in `store`.
	fn threads(store: &BlobStore, path: &str) -> ThreadStore {
		ThreadStore::new(
			&ThreadStore::package_in(&store),
			FwdPath::new(path).unwrap(),
		)
		.unwrap()
	}

	/// The window keeps the entry it was entered with, so its behavior reads
	/// the request's params.
	#[beet_core::test]
	async fn the_window_keeps_its_entry() {
		let (app, thread) = entered(
			&BlobStore::temp(),
			mount("threads/{claim}"),
			PostText::new("be brief"),
			request(&[("claim", "per-weekend")]),
		)
		.await
		.unwrap();
		app.world()
			.get::<ThreadEntry>(thread)
			.unwrap()
			.parts()
			.get_param("claim")
			.xpect_eq(Some("per-weekend"));
	}

	/// A continued thread writes no seed post, one that would fail among them,
	/// and enters with its stored posts.
	#[beet_core::test]
	async fn a_continued_thread_reads_no_seed() {
		let store = BlobStore::temp();
		let (first, _) = enter(
			&store,
			mount("threads"),
			PostText::new("be brief"),
			request(&[]),
		)
		.await
		.unwrap();
		let (thread, records) = enter(
			&store,
			mount("threads"),
			RoutePost::new("nowhere"),
			request(&[]),
		)
		.await
		.unwrap();
		thread.id().xpect_eq(first.id());
		texts(&records).xpect_eq(vec!["be brief".to_string()]);
	}

	/// A thread being created writes its seed, and a post that cannot be
	/// written fails the entry, naming it.
	#[beet_core::test]
	async fn a_created_thread_reads_its_seed() {
		let store = BlobStore::temp();
		enter(
			&store,
			mount("threads"),
			RoutePost::new("nowhere"),
			request(&[]),
		)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("the seed route `nowhere`");
	}

	/// The filled path is the key: two values keep two threads, the same
	/// value continues one.
	#[beet_core::test]
	async fn the_path_names_the_thread() {
		let store = BlobStore::temp();
		let mut ids = Vec::new();
		for claim in ["one", "two", "one"] {
			let (thread, _) = enter(
				&store,
				mount("threads/{claim}"),
				PostText::new("hi"),
				request(&[("claim", claim)]),
			)
			.await
			.unwrap();
			ids.push(thread.id());
		}
		ids[0].xpect_eq(ids[2]);
		(ids[0] != ids[1]).xpect_true();
		stored(&store, "threads/one").await.len().xpect_eq(1);
		stored(&store, "threads/two").await.len().xpect_eq(1);
	}

	/// A greedy param fills as the path it captured, so the filled path nests.
	#[beet_core::test]
	async fn a_greedy_param_nests() {
		let store = BlobStore::temp();
		let mut request = Request::get("build/acme/01-plan");
		let mut captures = PathCaptures::new();
		captures.push("rubric", ["acme".into(), "01-plan".into()]);
		request.request_parts_mut().set_captures(captures);
		enter(
			&store,
			mount("threads/{rubric}"),
			PostText::new("hi"),
			request,
		)
		.await
		.unwrap();
		stored(&store, "threads/acme/01-plan")
			.await
			.len()
			.xpect_eq(1);
	}

	/// A value escaping the mount's prefix is refused, naming the param.
	#[beet_core::test]
	async fn an_escaping_param_is_refused() {
		for (value, refusal) in [
			("..", "holds a `..` segment"),
			("a/../../b", "holds a `..` segment"),
			("/etc", "starts with `/`"),
			("", "is empty"),
		] {
			enter(
				&BlobStore::temp(),
				mount("threads/{claim}"),
				PostText::new("hi"),
				request(&[("claim", value)]),
			)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains(format!(
				"the param `claim` filling the mount `threads/{{claim}}` {refusal}"
			));
		}
	}

	/// A `new` mount persists every thread and continues none.
	#[beet_core::test]
	async fn a_new_mount_never_continues() {
		let store = BlobStore::temp();
		for _ in 0..2 {
			enter(
				&store,
				MountThreadStore::new(fwd_path!("threads")).always_new(),
				PostText::new("hi"),
				request(&[]),
			)
			.await
			.unwrap();
		}
		stored(&store, "threads").await.len().xpect_eq(2);
	}

	/// `--new` creates a thread, which the next entry continues, and
	/// `--thread` continues a stored thread by id.
	#[beet_core::test]
	async fn new_and_thread_pick_the_thread() {
		let store = BlobStore::temp();
		let enter = async |params: &[(&str, &str)]| {
			enter(
				&store,
				mount("threads"),
				PostText::new("hi"),
				request(params),
			)
			.await
			.map(|(thread, _)| thread.id())
		};
		let first = enter(&[]).await.unwrap();
		let second = enter(&[("new", "true")]).await.unwrap();
		(first != second).xpect_true();
		enter(&[]).await.unwrap().xpect_eq(second);
		enter(&[("thread", &first.to_string())])
			.await
			.unwrap()
			.xpect_eq(first);
		enter(&[("thread", &ThreadId::now().to_string())])
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("holds no thread");
	}

	/// A branch enters with its parent's history up to the post, reading no
	/// seed, and writes its own posts to its own thread.
	#[beet_core::test]
	async fn a_branch_continues_its_parent() {
		let store = BlobStore::temp();
		let (parent, records) = enter(
			&store,
			mount("threads"),
			PostText::new("be brief"),
			request(&[]),
		)
		.await
		.unwrap();
		let point = parent.post_path(records.posts()[0].id()).unwrap();
		// creating it recorded the last post of its seed, in its row too
		parent.seed().xpect_eq(Some(records.posts()[0].id()));
		threads(&store, "threads")
			.thread(parent.id())
			.await
			.unwrap()
			.unwrap()
			.seed()
			.xpect_eq(Some(records.posts()[0].id()));
		// a second entry joins the parent after the branch point
		enter(
			&store,
			mount("threads"),
			PostText::new("unread"),
			request(&[]),
		)
		.await
		.unwrap();
		let (branch, records) = enter(
			&store,
			mount("threads"),
			RoutePost::new("nowhere"),
			request(&[("branch-of", &point.to_string())]),
		)
		.await
		.unwrap();
		branch.branch_of().xpect_eq(Some(&point));
		// a branch's seed is its lineage root's
		branch.seed().xpect_none();
		(branch.id() != parent.id()).xpect_true();
		texts(&records).xpect_eq(vec!["be brief".to_string()]);
		// the branch's join is its own, the parent's posts untouched
		let threads = threads(&store, "threads");
		threads
			.posts(branch.id())
			.await
			.unwrap()
			.iter()
			.all(|post| post.thread() == branch.id())
			.xpect_true();
		threads.posts(parent.id()).await.unwrap().len().xpect_eq(3);
	}

	/// A branch point the mount's store lacks is refused, as is a branch
	/// beside `--thread`.
	#[beet_core::test]
	async fn a_branch_is_refused() {
		let store = BlobStore::temp();
		let enter_helper = async |store: &BlobStore, path: &str| {
			enter(store, mount(path), PostText::new("hi"), request(&[]))
				.await
				.unwrap()
		};
		let (parent, _) =
			enter(&store, mount("threads"), PostText::new("hi"), request(&[]))
				.await
				.unwrap();
		let enter = async |params: &[(&str, &str)]| {
			enter(
				&store,
				mount("threads"),
				PostText::new("hi"),
				request(params),
			)
			.await
			.unwrap_err()
			.to_string()
		};
		let lost_post = parent.post_path(PostId::now()).unwrap();
		enter(&[("branch-of", &lost_post.to_string())])
			.await
			.xpect_contains("names a post the thread");
		let lost_thread = Thread::new("lost").post_path(PostId::now()).unwrap();
		enter(&[("branch-of", &lost_thread.to_string())])
			.await
			.xpect_contains("names a thread the mount `threads` lacks");
		// a thread of the same store, but listed in another folder: its
		// partition reads as any other, so the index is what refuses it
		let (elsewhere, records) = enter_helper(&store, "elsewhere").await;
		let unlisted = elsewhere.post_path(records.posts()[0].id()).unwrap();
		enter(&[("branch-of", &unlisted.to_string())])
			.await
			.xpect_contains("names a thread the mount `threads` lacks");
		enter(&[
			("branch-of", &lost_post.to_string()),
			("thread", &parent.id().to_string()),
		])
		.await
		.xpect_contains("cannot continue `--thread`");
	}
}
