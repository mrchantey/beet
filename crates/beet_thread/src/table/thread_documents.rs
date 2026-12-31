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
	/// The path of the actor's document from the thread's folder, blank in a
	/// scene, where it is whoever this is on.
	pub actor: SmolStr,
	/// What it is to a model reading the thread.
	pub role: ThreadActorKind,
}

impl Participant {
	/// The rules a thread opens with.
	pub const SYSTEM: Self = Self {
		actor: SmolStr::new_static(""),
		role: ThreadActorKind::System,
	};
	/// Rules a provider ranks beneath the system's.
	pub const DEVELOPER: Self = Self {
		actor: SmolStr::new_static(""),
		role: ThreadActorKind::Developer,
	};
}

impl Participants {
	/// The role of the actor `id`, a person's where the thread lists none.
	pub fn role(&self, id: &ActorId) -> ThreadActorKind {
		let path = ThreadPaths::actor_within(id);
		self.actors
			.iter()
			.find(|participant| participant.actor == path)
			.map_or(ThreadActorKind::User, |participant| participant.role)
	}

	/// Where the actor `id` stands in the order they joined, last where the
	/// thread lists none.
	pub fn position(&self, id: &ActorId) -> usize {
		let path = ThreadPaths::actor_within(id);
		self.actors
			.iter()
			.position(|participant| participant.actor == path)
			.unwrap_or(self.actors.len())
	}

	/// List `actor`, or the role it now plays.
	pub fn insert(&mut self, actor: &ThreadActor) {
		let participant = Participant {
			actor: ThreadPaths::actor_within(actor.id()),
			role: actor.kind(),
		};
		match self
			.actors
			.iter_mut()
			.find(|listed| listed.actor == participant.actor)
		{
			Some(listed) => *listed = participant,
			None => self.actors.push(participant),
		}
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
	/// The document of the actor `id`.
	pub fn actor(thread: ThreadId, id: &ActorId) -> Result<FwdPath> {
		FwdPath::new(format!("{thread}/{}", Self::actor_within(id)))
	}
	/// The document of the actor `id` from its thread's folder.
	fn actor_within(id: &ActorId) -> SmolStr {
		format!("{}/{id}", Self::ACTORS).into()
	}
	/// The folder of its posts.
	pub fn posts(thread: ThreadId) -> Result<FwdPath> {
		FwdPath::new(format!("{thread}/{}", Self::POSTS))
	}
	/// The document of the post `id`.
	pub fn post(thread: ThreadId, id: PostId) -> Result<FwdPath> {
		FwdPath::new(format!("{thread}/{}/{id}", Self::POSTS))
	}

	/// How a post names its author, a path from the post to the actor's
	/// document.
	pub fn author(id: &ActorId) -> Result<DocPath> {
		DocPath::parse(&format!("../{}", Self::actor_within(id)))
	}
	/// The author the path `author` of a post names.
	fn parse_author(author: &DocPath) -> Result<ActorId> {
		author
			.as_str()
			.strip_prefix("../")
			.and_then(|path| path.strip_prefix(Self::ACTORS))
			.and_then(|path| path.strip_prefix('/'))
			.ok_or_else(|| {
				bevyhow!(
					"the author `{author}` is no actor of the thread: \
					 expected `../{}/<name>`",
					Self::ACTORS
				)
			})?
			.xmap(ActorId::parse)
	}

	/// The thread whose folder `path` is in, and the document's own name.
	fn split(path: &FwdPath) -> Result<(ThreadId, &str)> {
		let (thread, within) = path
			.as_str()
			.split_once('/')
			.ok_or_else(|| bevyhow!("`{path}` is in no thread's folder"))?;
		let name = within.rsplit('/').next().unwrap_or(within);
		(ThreadId::parse(thread)?, name).xok()
	}
}

/// A thread's own document: its [`Thread`], named by its [`DocMeta`], and
/// its [`Participants`].
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ThreadDocument {
	pub thread: Thread,
	pub participants: Participants,
}

impl ThreadDocument {
	/// The document read at a thread's index.
	pub fn of(
		document: LoadedDocument<(
			Option<DocMeta>,
			Thread,
			Option<Participants>,
		)>,
	) -> Result<Self> {
		let (id, _) = ThreadPaths::split(document.path())?;
		let (meta, thread, participants) = document.into_value();
		Self {
			thread: thread.stored(id, meta.and_then(|meta| meta.title)),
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
	/// The actor whose document is `document`, in the role its thread lists.
	pub(crate) fn of_document(
		document: &LoadedDocument<Option<DocMeta>>,
		participants: &Participants,
	) -> Result<Self> {
		let (_, name) = ThreadPaths::split(document.path())?;
		let id = ActorId::parse(name)?;
		let role = participants.role(&id);
		let title = document
			.value()
			.as_ref()
			.and_then(|meta| meta.title.clone())
			.unwrap_or_else(|| name.to_string());
		Self::new_with_id(id, title, role).xok()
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
/// read back where this runtime knows its type.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PostComponents {
	author: ActorId,
	post: Post,
	meta: Option<ResponseMeta>,
	body: EntityBody,
}

impl DocComponents for PostComponents {
	fn defs() -> Vec<DefId> {
		ContentTraits::installed()
			.chain([DocMeta::DEF, Post::DEF, ResponseMeta::DEF])
			.collect()
	}

	/// ## Errors
	///
	/// Errors on a post naming as its content a component it lacks, or
	/// crediting nobody.
	fn read(record: &DocumentRecord) -> Result<Self> {
		let post = record.get::<Post>()?;
		if !record.contains(&post.content)? {
			bevybail!(
				"the post names `{}` as its content and holds none",
				post.content
			);
		}
		let mut meta = record.try_get::<DocMeta>()?.unwrap_or_default();
		if meta.authors.is_empty() {
			bevybail!("the post credits no author");
		}
		let author = ThreadPaths::parse_author(&meta.authors.remove(0))?;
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
