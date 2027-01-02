//! The documents of a thread: its folder in a [`DocStore`], named by its id,
//! and how each document there reads.
//!
//! ```text
//! 3lf2kq7abcd2x/        the thread, a partition of its own
//!   index               its name, `Thread` and `Participants`
//!   actors/ann          an actor's name
//!   posts/3lf2kr9mnop4y a post
//! ```
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// On a thread's document: each actor in it and the role it plays to a
/// model.
///
/// An actor is added in the batch storing its first post, so whoever reads
/// the thread knows its cast without reading its posts, which stay the truth
/// it can be made from again. It says who takes part and never who may.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Serialize,
	Deserialize,
	Reflect,
	Component,
	LexiconDef,
)]
#[reflect(Default, Serialize, Deserialize, Component, LexiconDef)]
pub struct Participants {
	/// In the order they joined.
	pub actors: Vec<Participant>,
}

/// An actor of a thread, a row of its [`Participants`].
///
/// As a component it is the role somebody a scene writes plays in the thread
/// they are written in. An [`Actor`] needs none, a person read as a user and an
/// agent as an agent, so it is for a voice that is neither, ie the rules a
/// thread opens with, `<Participant role="System">`, and for an actor read as
/// something other than what they are.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Serialize,
	Deserialize,
	Reflect,
	Component,
)]
#[reflect(Default, Serialize, Deserialize, Component)]
pub struct Participant {
	/// The actor's document: `./actors/ann` for one of the thread's own, and
	/// the path of one its package holds. `None` in a scene, where it is
	/// whoever this is on.
	pub actor: Option<DocPath>,
	/// What it is to a model reading the thread.
	pub role: ActorRole,
}

impl Participant {
	/// The rules a thread opens with.
	pub const SYSTEM: Self = Self {
		actor: None,
		role: ActorRole::System,
	};
	/// Rules a provider ranks beneath the system's.
	pub const DEVELOPER: Self = Self {
		actor: None,
		role: ActorRole::Developer,
	};

	/// Whose row this is, `None` for one naming no actor.
	fn id(&self) -> Option<ActorId> {
		ThreadPaths::parse_actor(self.actor.as_ref()?, "./").ok()
	}

	fn is(&self, id: &ActorId) -> bool { self.id().as_ref() == Some(id) }
}

impl Participants {
	/// The role of the actor `id`, a person's where the thread lists none.
	pub fn role(&self, id: &ActorId) -> ActorRole {
		self.actors
			.iter()
			.find(|participant| participant.is(id))
			.map_or(ActorRole::User, |participant| participant.role)
	}

	/// Where the actor `id` stands in the order they joined, last where the
	/// thread lists none.
	pub fn position(&self, id: &ActorId) -> usize {
		self.actors
			.iter()
			.position(|participant| participant.is(id))
			.unwrap_or(self.actors.len())
	}

	/// List `actor`, or the role it now plays.
	pub fn insert(&mut self, actor: &ThreadActor) -> Result {
		let role = actor.role();
		match self.actors.iter_mut().find(|listed| listed.is(actor.id())) {
			Some(listed) => listed.role = role,
			None => self.actors.push(Participant {
				actor: Some(ThreadPaths::participant(actor.id())?),
				role,
			}),
		}
		OK
	}

	/// The actors its package holds, whose documents are not the thread's.
	pub(crate) fn of_package(&self) -> impl Iterator<Item = ActorId> + '_ {
		self.actors
			.iter()
			.filter_map(Participant::id)
			.filter(|id| id.package_path().is_some())
	}
}

/// Where the documents of a thread are, from the root of the store holding
/// it.
pub(crate) struct ThreadPaths;

impl ThreadPaths {
	const ACTORS: &str = "actors";
	const POSTS: &str = "posts";

	/// The thread's own document.
	pub fn index(thread: ThreadId) -> Result<FwdPath> {
		FwdPath::new(format!("{thread}/index"))
	}
	/// The folder of its actors.
	pub fn actors(thread: ThreadId) -> Result<FwdPath> {
		FwdPath::new(format!("{thread}/{}", Self::ACTORS))
	}
	/// The document of the actor `id`, `None` for one its package holds.
	pub fn actor(thread: ThreadId, id: &ActorId) -> Result<Option<FwdPath>> {
		match id.package_path() {
			Some(_) => Ok(None),
			None => FwdPath::new(format!("{thread}/{}/{id}", Self::ACTORS))
				.map(Some),
		}
	}
	/// The folder of its posts.
	pub fn posts(thread: ThreadId) -> Result<FwdPath> {
		FwdPath::new(format!("{thread}/{}", Self::POSTS))
	}
	/// The document of the post `id`.
	pub fn post(thread: ThreadId, id: PostId) -> Result<FwdPath> {
		FwdPath::new(format!("{thread}/{}/{id}", Self::POSTS))
	}

	/// How a post names its author.
	pub fn author(id: &ActorId) -> Result<DocPath> {
		Self::actor_path(id, "../")
	}
	/// How the thread's own document names an actor in it.
	pub fn participant(id: &ActorId) -> Result<DocPath> {
		Self::actor_path(id, "./")
	}
	/// The path naming the actor `id`: from a document to one of its thread's
	/// own, the way out of its folder being `out`, or from the package's root
	/// to one it holds.
	fn actor_path(id: &ActorId, out: &str) -> Result<DocPath> {
		match id.package_path() {
			Some(path) => DocPath::from(path).xok(),
			None => DocPath::parse(&format!("{out}{}/{id}", Self::ACTORS)),
		}
	}
	/// The actor the path `actor` names, [`Self::actor_path`]'s reading.
	fn parse_actor(actor: &DocPath, out: &str) -> Result<ActorId> {
		if !actor.is_relative() {
			return ActorId::of_package(&actor.fwd_path()?);
		}
		actor
			.as_str()
			.strip_prefix(out)
			.and_then(|path| path.strip_prefix(Self::ACTORS))
			.and_then(|path| path.strip_prefix('/'))
			.ok_or_else(|| {
				bevyhow!(
					"`{actor}` is no actor: expected `{out}{}/<name>` for one \
					 of the thread's own, or the path of one its package holds",
					Self::ACTORS
				)
			})?
			.xmap(ActorId::parse)
	}

	/// How a post of `thread` is named from anywhere in its package, `kept_in`
	/// the folder keeping the thread.
	pub fn post_reference(
		kept_in: &FwdPath,
		thread: ThreadId,
		post: PostId,
	) -> Result<DocPath> {
		kept_in
			.join(&Self::post(thread, post)?)
			.xinto::<DocPath>()
			.xok()
	}
	/// The post the path `reference` names, and the thread holding it.
	pub fn parse_post(reference: &DocPath) -> Result<(ThreadId, PostId)> {
		let parsed = || {
			let (thread, post) = reference
				.as_str()
				.rsplit_once(&format!("/{}/", Self::POSTS))?;
			let thread = thread.rsplit('/').next()?;
			(ThreadId::parse(thread).ok()?, PostId::parse(post).ok()?).xsome()
		};
		parsed().ok_or_else(|| {
			bevyhow!(
				"`{reference}` names no post: expected the path of one, ie \
				 `threads/<thread id>/{}/<post id>`",
				Self::POSTS
			)
		})
	}

	/// The actor of a thread's own whose document is at `path`.
	pub fn own_actor(path: &FwdPath) -> Result<ActorId> {
		ActorId::parse(Self::split(path)?.1)
	}

	/// The thread whose folder `path` is in, and the document's own name.
	pub(super) fn split(path: &FwdPath) -> Result<(ThreadId, &str)> {
		let (thread, within) = path
			.as_str()
			.split_once('/')
			.ok_or_else(|| bevyhow!("`{path}` is in no thread's folder"))?;
		let name = within.rsplit('/').next().unwrap_or(within);
		(ThreadId::parse(thread)?, name).xok()
	}
}

/// What a thread's own document holds of it.
pub(crate) type ThreadComponents =
	(Option<DocMeta>, Thread, Option<Participants>);

/// A thread's own document: its [`Thread`], named by its [`DocMeta`], and
/// its [`Participants`].
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ThreadDocument {
	pub thread: Thread,
	pub participants: Participants,
}

impl ThreadDocument {
	/// The document read at a thread's index, the thread kept in the
	/// folder `kept_in` of its package.
	pub fn of(
		document: LoadedDocument<ThreadComponents>,
		kept_in: &FwdPath,
	) -> Result<Self> {
		let (id, _) = ThreadPaths::split(document.path())?;
		let (meta, thread, participants) = document.into_value();
		let title = meta.and_then(|meta| meta.title);
		Self {
			thread: thread.stored(id, title, kept_in.clone()),
			participants: participants.unwrap_or_default(),
		}
		.xok()
	}

	/// Write this into `record`, keeping every other component it holds.
	#[cfg(feature = "action")]
	pub fn write(&self, record: &mut DocumentRecord) -> Result {
		record.insert(&DocMeta {
			title: self.thread.name().to_string().xsome(),
			..record.try_get()?.unwrap_or_default()
		})?;
		// its name is the document's title
		let mut thread = Value::from_serde(&self.thread)?.into_map()?;
		thread.remove("name");
		record.insert_value(Thread::DEF, Value::Map(thread).try_into()?)?;
		record.insert(&self.participants)
	}
}

impl ThreadActor {
	/// The actor `id` in the role its thread lists, named by the title its
	/// document has, else by the document.
	pub(crate) fn of_document(
		id: ActorId,
		title: Option<String>,
		participants: &Participants,
	) -> Self {
		let role = participants.role(&id);
		let name = title.unwrap_or_else(|| {
			id.package_path()
				.and_then(|path| Some(path.file_stem()?.to_string()))
				.unwrap_or_else(|| id.to_string())
		});
		Self::new_with_id(id, name, role)
	}

	/// This actor as its document.
	pub(crate) fn to_record(&self) -> Result<DocumentRecord> {
		DocumentRecord::default().with(&DocMeta {
			title: self.name().to_string().xsome(),
			..default()
		})
	}
}

/// What a post's document decodes to: everything it holds, whatever spilled
/// read back, of a type this runtime knows or not.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PostComponents {
	author: ActorId,
	post: Post,
	meta: Option<ResponseMeta>,
	body: EntityBody,
}

impl DocComponents for PostComponents {
	fn defs() -> Vec<DefId> { vec![DocMeta::DEF, Post::DEF, ResponseMeta::DEF] }
	fn reads_all() -> bool { true }

	/// ## Errors
	///
	/// Errors on a post naming as its content a component it lacks, or
	/// crediting nobody.
	fn read(record: &DocumentRecord, meta: &DocMeta) -> Result<Self> {
		let post = record.get::<Post>()?;
		post.check_content(record.contains(&post.content)?)?;
		let mut meta = meta.clone();
		if meta.authors.is_empty() {
			bevybail!("the post credits no author");
		}
		let author = ThreadPaths::parse_actor(&meta.authors.remove(0), "../")?;
		let mut body = Map::default();
		for (def, value) in record.components() {
			if ![DocMeta::DEF, Post::DEF, ResponseMeta::DEF].contains(def) {
				body.insert(def.as_str(), value.clone().decode());
			}
		}
		if meta != DocMeta::default() {
			body.insert(DocMeta::DEF.as_str(), Value::from_serde(&meta)?);
		}
		Self {
			author,
			post,
			meta: record.try_get()?,
			body: body.into(),
		}
		.xok()
	}
}

impl LoadedPost {
	/// The post whose document is `document`, and what is known of the
	/// response it came in.
	pub(crate) fn of_document(
		document: LoadedDocument<PostComponents>,
	) -> Result<(Self, Option<ResponseMeta>)> {
		let (thread, id) = ThreadPaths::split(document.path())?;
		let id = PostId::parse(id)?;
		let PostComponents {
			author,
			post,
			meta,
			body,
		} = document.into_value();
		(
			Self::from_parts(id, thread, author, post, body),
			meta.map(|meta| ResponseMeta {
				post_id: id,
				..meta
			}),
		)
			.xok()
	}

	/// What a window shows in place of a post whose document does not read: an
	/// error of the system's, saying which file it is and what is wrong in it.
	/// It is no post of the thread's, and none is written for it.
	pub(crate) fn unread(unread: &UnreadDocument) -> Result<Self> {
		let (thread, id) = ThreadPaths::split(&unread.path)?;
		warn!("a message of {thread} is not shown: {unread}");
		AgentPost::new_error(
			ActorId::SYSTEM,
			thread,
			format!("This message can't be shown. {}", unread.reason),
			PostStatus::Completed,
		)
		.with_id(PostId::parse(id)?)
		.xok()
	}

	/// This post as its document, `meta` a component of it.
	pub(crate) fn to_record(
		&self,
		meta: Option<&ResponseMeta>,
	) -> Result<DocumentRecord> {
		let mut record = DocumentRecord::default();
		for (def, value) in self.body().iter() {
			record.insert_value(
				DefId::parse(def)?,
				AtprotoValue::try_from(value.clone())?,
			)?;
		}
		let mut doc = record.try_get::<DocMeta>()?.unwrap_or_default();
		doc.authors.insert(0, ThreadPaths::author(self.author())?);
		record.insert(&doc)?;
		record.insert(self.post())?;
		if let Some(meta) = meta {
			record.insert(meta)?;
		}
		record.xok()
	}

	/// Whether `other` would be stored as this is.
	pub(crate) fn is_stored_as(&self, other: &Self) -> Result<bool> {
		(self.to_record(None)? == other.to_record(None)?).xok()
	}
}
