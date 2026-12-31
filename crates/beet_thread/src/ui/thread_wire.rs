//! What a thread's server and a tab showing it say to each other, over the
//! [`ClientIo`](beet_router::prelude::ClientIo) channel.
use crate::prelude::*;
use beet_core::prelude::*;
use std::sync::Arc;

/// A tab's first message: show the thread of the page at [`Self::path`].
#[derive(
	Debug, Clone, Serialize, Deserialize, LexiconDef, EntityTargetEvent,
)]
pub struct JoinThread {
	/// The page's path and query within the server.
	pub path: String,
}

/// A tab has drawn the last [`ThreadPosts`], and may be sent the next.
#[derive(
	Debug, Clone, Serialize, Deserialize, LexiconDef, EntityTargetEvent,
)]
pub struct GotPosts {}

/// A person in a tab asks something of its thread.
#[derive(
	Debug, Clone, Serialize, Deserialize, LexiconDef, EntityTargetEvent,
)]
pub struct TabAsk {
	/// The tab's own number for it, which its [`TabAnswer`] carries.
	pub number: u32,
	/// What is asked.
	pub request: ThreadRequest,
}

/// What became of a [`TabAsk`].
#[derive(
	Debug, Clone, Serialize, Deserialize, LexiconDef, EntityTargetEvent,
)]
pub struct TabAnswer {
	/// The number asked under.
	pub number: u32,
	/// Why it was refused, `None` where it was done.
	pub refused: Option<String>,
}

/// A tab may not show the thread it asked for.
#[derive(
	Debug, Clone, Serialize, Deserialize, LexiconDef, EntityTargetEvent,
)]
pub struct JoinRefused {
	/// Why.
	pub reason: String,
}

/// What changed in a thread since its tab was last told, the whole run as it
/// joins: each post as shown ([`ThreadRecords::shown`]), so what was deleted
/// or edited away never leaves the server.
#[derive(
	Debug, Clone, Serialize, Deserialize, LexiconDef, EntityTargetEvent,
)]
pub struct ThreadPosts {
	thread: ThreadId,
	actors: Vec<WireActor>,
	posts: Vec<WirePost>,
	/// The oldest post of the run, where the thread holds older.
	run_start: Option<PostId>,
}

/// An [`ThreadActor`] as a tab is sent it.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct WireActor {
	id: ActorId,
	name: String,
	kind: ThreadActorKind,
}

/// A [`LoadedPost`] as a tab is sent it, without its files' bytes.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct WirePost {
	id: PostId,
	thread: ThreadId,
	author: ActorId,
	post: Post,
	body: EntityBody,
}

impl ThreadPosts {
	/// What `records` of `thread` changed after `since`, all they hold for
	/// `None`, which its server alone reads.
	#[cfg(not(target_arch = "wasm32"))]
	pub(super) fn since(
		thread: ThreadId,
		records: &ThreadRecords,
		since: Option<Revision>,
	) -> Self {
		let shown = match since {
			None => records.shown(..).to_vec(),
			Some(since) => records
				.changed_since(since)
				.filter_map(|(id, _)| {
					records.shown(id..=id).first().map(Arc::clone)
				})
				.collect::<Vec<_>>(),
		};
		Self {
			thread,
			actors: records
				.actors()
				.iter()
				.map(|actor| WireActor {
					id: actor.id().clone(),
					name: actor.name().to_string(),
					kind: actor.kind(),
				})
				.collect(),
			posts: shown
				.into_iter()
				.map(|post| WirePost {
					id: post.id(),
					thread: post.thread(),
					author: post.author().clone(),
					post: post.post().clone(),
					body: post.body().clone(),
				})
				.collect(),
			run_start: records.run_start(),
		}
	}

	/// The thread these are of.
	pub(super) fn thread(&self) -> ThreadId { self.thread }

	/// Take these into a tab's `records`. A run starting after all they hold
	/// was sent by a server that moved on while the tab was away, and starts
	/// theirs, so what lies between is read as older posts are.
	pub(super) fn apply(self, records: &mut ThreadRecords) {
		let held = records.posts().first().map(|post| post.id());
		let newest = records.last_post().map(LoadedPost::id);
		let start = match (self.run_start, held) {
			(Some(start), Some(held))
				if held < start && newest >= Some(start) =>
			{
				records.run_start()
			}
			(start, _) => start,
		};
		records.set_run_start(start);
		records.apply_changes(&ThreadChanges {
			actors: self
				.actors
				.into_iter()
				.map(|actor| {
					ThreadActor::new_with_id(actor.id, actor.name, actor.kind)
				})
				.collect(),
			posts: self
				.posts
				.into_iter()
				.map(|post| {
					Arc::new(LoadedPost::from_parts(
						post.id,
						post.thread,
						post.author,
						post.post,
						post.body,
					))
				})
				.collect(),
			metas: Vec::new(),
		});
	}
}
