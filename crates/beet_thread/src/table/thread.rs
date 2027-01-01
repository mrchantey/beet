use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// A conversation's record, for its whole life, named by its [`ThreadId`]: a
/// component of its folder's `index` document, and of each window open onto
/// it. Its id carries the time it was created.
///
/// Two relations name another thread's post, each by the path of its document
/// and neither mirrored by an entity relationship, so the tree of threads
/// reads from records alone:
///
/// - [`Self::spawned_by`]: the post whose action started this thread, ie a
///   loop's decision, a delegate call or an actor opening a sub-thread. Causal
///   only, no context comes with it.
/// - [`Self::branch_of`]: the post this thread continues the history of before
///   going its own way. Its history is its ancestors' posts up to each branch
///   point, referenced rather than copied, then its own.
///
/// A thread may be both: a sub-thread opening with its parent's history is
/// spawned by and branched from the same post.
///
/// [`Self::seed`] names the last of the posts it opened with, written at
/// creation, so a canonical window holds the seed however little of the
/// thread it loads; a branch has none, its seed its lineage root's.
#[derive(
	Debug,
	Clone,
	PartialEq,
	Eq,
	Hash,
	Serialize,
	Deserialize,
	Reflect,
	Component,
	LexiconDef,
)]
#[reflect(Default, Serialize, Deserialize, Component, LexiconDef, DocIndexes)]
// a page shows its views of a window, asked of whoever reads it there
#[require(Unserved)]
pub struct Thread {
	/// Its folder's name, never in its document: a thread read without one, ie
	/// authored as `<Thread name="Chat"/>`, mints its own.
	#[serde(skip, default = "ThreadId::now")]
	id: ThreadId,
	/// Its document's title once stored.
	#[serde(default = "Thread::default_name")]
	name: String,
	/// The filled path of the mount it was created through
	/// ([`MountThreadStore`]), which lists it: where its documents are is its
	/// id's alone.
	#[serde(default, skip_serializing_if = "Thread::is_unmounted")]
	mount: FwdPath,
	/// The folder of its package its store keeps it in, its own directly
	/// beneath, empty until it is stored and never in its document.
	#[serde(skip)]
	kept_in: FwdPath,
	/// The post whose action started this thread.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	spawned_by: Option<DocPath>,
	/// The post this thread branches from, continuing its history.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	branch_of: Option<DocPath>,
	/// The last post of the seed this thread opened with.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	seed: Option<PostId>,
	/// The directory its work is in, as whoever opened it named it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	directory: Option<SmolStr>,
}

impl Default for Thread {
	fn default() -> Self { Self::new(Self::default_name()) }
}

/// By the mount listing it.
impl DocIndexes for Thread {
	fn indexes() -> Vec<TableIndex> {
		vec![TableIndex::over(Self::BY_MOUNT, &Self::DEF, ["mount"])]
	}
}

impl Thread {
	pub(super) const BY_MOUNT: &str = "thread_by_mount";

	pub fn new(name: impl Into<String>) -> Self {
		Self {
			id: ThreadId::now(),
			name: name.into(),
			mount: default(),
			kept_in: default(),
			spawned_by: None,
			branch_of: None,
			seed: None,
			directory: None,
		}
	}

	fn default_name() -> String { "New Thread".into() }

	/// Whether `mount` is no mount, a thread's before it is created.
	fn is_unmounted(mount: &FwdPath) -> bool { mount.as_str().is_empty() }

	/// This record as read from the document of the thread `id`, `title` its
	/// title and `kept_in` the folder keeping it.
	pub(crate) fn stored(
		mut self,
		id: ThreadId,
		title: Option<String>,
		kept_in: FwdPath,
	) -> Self {
		self.id = id;
		self.kept_in = kept_in;
		if let Some(title) = title {
			self.name = title;
		}
		self
	}

	pub fn id(&self) -> ThreadId { self.id }
	/// The instant the thread was created, its id's.
	pub fn created(&self) -> Timestamp { self.id.created() }
	/// Mint this record a new id, for a thread whose id another already took.
	#[cfg(any(test, feature = "action"))]
	pub(crate) fn remint(&mut self) { self.id = ThreadId::now(); }
	/// Name this record another's id, as a tab's takes its server's.
	#[cfg(feature = "ui")]
	pub(crate) fn set_id(&mut self, id: ThreadId) { self.id = id; }
	pub fn name(&self) -> &str { &self.name }
	/// What names its post `post` from anywhere in its package, ie another
	/// thread it spawns: the path of the post's document.
	pub fn post_path(&self, post: PostId) -> Result<DocPath> {
		ThreadPaths::post_reference(&self.kept_in, self.id, post)
	}

	/// The filled path of the mount that lists it, empty until it is created.
	pub fn mount(&self) -> &FwdPath { &self.mount }
	#[cfg(feature = "action")]
	pub(crate) fn set_mount(&mut self, mount: FwdPath) { self.mount = mount; }
	/// Name the folder of its package its store keeps it in.
	#[cfg(feature = "action")]
	pub(crate) fn set_kept_in(&mut self, kept_in: FwdPath) {
		self.kept_in = kept_in;
	}

	/// The post whose action started this thread.
	pub fn spawned_by(&self) -> Option<&DocPath> { self.spawned_by.as_ref() }
	pub fn set_spawned_by(&mut self, spawned_by: Option<DocPath>) {
		self.spawned_by = spawned_by;
	}
	pub fn with_spawned_by(mut self, spawned_by: DocPath) -> Self {
		self.spawned_by = Some(spawned_by);
		self
	}

	/// The post this thread branches from.
	pub fn branch_of(&self) -> Option<&DocPath> { self.branch_of.as_ref() }
	pub fn set_branch_of(&mut self, branch_of: Option<DocPath>) {
		self.branch_of = branch_of;
	}
	pub fn with_branch_of(mut self, branch_of: DocPath) -> Self {
		self.branch_of = Some(branch_of);
		self
	}

	/// The last post of the seed this thread opened with, `None` for a
	/// thread opening with none, and for a branch, whose seed is its lineage
	/// root's.
	pub fn seed(&self) -> Option<PostId> { self.seed }
	pub fn set_seed(&mut self, seed: Option<PostId>) { self.seed = seed; }

	/// The directory the thread's work is in, ie an editor's project, `None`
	/// where whoever opened it named none.
	pub fn directory(&self) -> Option<&SmolStr> { self.directory.as_ref() }
	pub fn set_directory(&mut self, directory: Option<SmolStr>) {
		self.directory = directory;
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// A thread authored by its fields, ie `<Thread name="Chat"/>`, carries no
	/// id, and two of them in one store must not share the zero one.
	#[beet_core::test]
	fn authored_thread_mints_its_id() {
		let thread = value!({"name": "Chat"}).into_serde::<Thread>().unwrap();
		thread.name().xpect_eq("Chat");
		thread.id().xpect_not_eq(ThreadId::default());
	}
}
