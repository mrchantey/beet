use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::exports::bytes::Bytes;
use beet_net::prelude::*;

/// What only a post has, beside the components any document may carry: which
/// of them is its content, its status, its subject and where it was brought
/// from (the model page, [`crate::table`], "Posts").
///
/// ```json
/// {"content":"org.beet.thread#toolOutput", "status":"completed", "subject":"3mw.."}
/// ```
#[derive(
	Debug,
	Clone,
	PartialEq,
	Eq,
	Serialize,
	Deserialize,
	Reflect,
	Component,
	LexiconDef,
)]
#[reflect(Default, Serialize, Deserialize, Component, LexiconDef, DocIndexes)]
pub struct Post {
	/// The component that is its content ([`PostContent`]), text where a post
	/// names none.
	#[serde(default = "Post::default_content")]
	pub content: DefId,
	#[serde(default)]
	pub status: PostStatus,
	/// The post this one is about: the call an output answers, the post a
	/// log edits or deletes, the post a person replies to.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub subject: Option<PostId>,
	/// The id of what the post was brought from, ie a message of a chat
	/// elsewhere, unique to it wherever it came from, ie
	/// `whatsapp/447700900123/wamid.HBg`: `None` for a post made here.
	/// Several posts of one message share it ([`EntryPosts`]).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub origin: Option<SmolStr>,
}

impl Default for Post {
	fn default() -> Self { Self::new(Self::default_content()) }
}

/// By what it is about, by what it is and who said it, and by where it was
/// brought from.
impl DocIndexes for Post {
	fn indexes() -> Vec<TableIndex> {
		// a kind by whoever said it first reads two components
		let by_content = TableIndex {
			name: Self::BY_CONTENT.into(),
			fields: [
				TableIndex::over("content", &Self::DEF, ["content"]),
				TableIndex::over("author", &DocMeta::DEF, [FieldPath::parse(
					"authors.[0]",
				)]),
			]
			.into_iter()
			.flat_map(|index| index.fields)
			.collect(),
		};
		vec![
			TableIndex::over(Self::BY_SUBJECT, &Self::DEF, ["subject"]),
			by_content,
			TableIndex::over(Self::BY_ORIGIN, &Self::DEF, ["origin"]),
		]
	}
}

impl Post {
	pub(super) const BY_SUBJECT: &str = "post_by_subject";
	pub(super) const BY_CONTENT: &str = "post_by_content";
	pub(super) const BY_ORIGIN: &str = "post_by_origin";

	/// A completed post whose content is `content`.
	pub fn new(content: DefId) -> Self {
		Self {
			content,
			status: PostStatus::Completed,
			subject: None,
			origin: None,
		}
	}

	fn default_content() -> DefId { PostText::DEF }

	/// Refuse a post whose document does not hold the content it names, by
	/// `is_held`.
	pub(crate) fn check_content(&self, is_held: bool) -> Result {
		if !is_held {
			bevybail!(
				"it names `{}` as its content and holds none",
				self.content
			);
		}
		OK
	}
}

// ═══════════════════════════════════════════════════════════════════════
// LoadedPost
// ═══════════════════════════════════════════════════════════════════════

/// A post as loaded, what every reader passes around: its [`Post`], every
/// component of its document as data, and the author, thread and id its
/// document and its place give it.
///
/// Its id carries its time and its folder is its thread, so its document
/// stores neither: a branch's records hold several threads' posts. The bytes
/// of the files a post holds ([`Self::files`]) are never in its document: they
/// ride on it in memory
/// ([`Self::file_bytes`]) until a flush writes them to the blob store, and are
/// read back for a request.
///
/// Read what it says through its typed view ([`AgentPost`]) or as its own type
/// ([`Self::content`]). Posts order by id.
#[derive(Clone, PartialEq)]
pub struct LoadedPost {
	/// Its document's name.
	id: PostId,
	/// The thread whose folder holds it.
	thread: ThreadId,
	/// The actor that authored this post.
	author: ActorId,
	post: Post,
	/// Every other component of the post's document, by def id.
	body: EntityBody,
	/// The bytes of each file the post holds, in [`Self::files`] order, in
	/// memory alone: empty once released.
	bytes: Vec<Bytes>,
}

impl std::fmt::Debug for LoadedPost {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("LoadedPost")
			.field("id", &self.id)
			.field("thread", &self.thread)
			.field("author", &self.author)
			.field("post", &self.post)
			.field("body", &self.body)
			.field(
				"bytes",
				&self
					.bytes
					.iter()
					.map(|bytes| bytes.len())
					.collect::<Vec<_>>(),
			)
			.finish()
	}
}

impl PartialOrd for LoadedPost {
	fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
		Some(self.id.cmp(&other.id))
	}
}

// ═══════════════════════════════════════════════════════════════════════
// PostStatus
// ═══════════════════════════════════════════════════════════════════════

/// Whether a post is complete, in progress, closed by an interrupt, or
/// deleted by its author, a tombstone whose row keeps its body (the model
/// page, [`crate::table`], "Editing and deleting").
#[derive(
	Debug,
	Clone,
	Copy,
	Default,
	PartialEq,
	Eq,
	PartialOrd,
	Ord,
	Hash,
	Serialize,
	Deserialize,
	Reflect,
)]
#[reflect(Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PostStatus {
	#[default]
	Completed,
	Interrupted,
	InProgress,
	Deleted,
}

impl PostStatus {
	/// The status's written name, ie `in_progress`.
	pub fn as_str(&self) -> &'static str {
		match self {
			Self::Completed => "completed",
			Self::Interrupted => "interrupted",
			Self::InProgress => "in_progress",
			Self::Deleted => "deleted",
		}
	}
}

// ═══════════════════════════════════════════════════════════════════════
// Accessors
// ═══════════════════════════════════════════════════════════════════════

impl LoadedPost {
	/// A post holding `content`, by `author` on `thread`, minted now. Prefer
	/// the [`AgentPost`] constructors, ie [`AgentPost::new_text`].
	///
	/// ## Errors
	///
	/// Errors unless `content` serializes.
	pub fn new<T: PostContent>(
		author: ActorId,
		thread: ThreadId,
		content: &T,
		status: PostStatus,
	) -> Result<Self> {
		Self::from_value(
			author,
			thread,
			T::DEF,
			Value::from_serde(content)?,
			status,
		)
		.xok()
	}

	/// A completed log post of `log`, by `author` on `thread`.
	///
	/// ## Errors
	///
	/// Errors unless `log` serializes.
	pub fn new_log<T: PostContent>(
		author: ActorId,
		thread: ThreadId,
		log: &T,
	) -> Result<Self> {
		Self::new(author, thread, log, PostStatus::Completed)
	}

	/// The post its document's components make, by `author` on `thread`,
	/// minted now.
	///
	/// ## Errors
	///
	/// Errors on a post naming as its content a component it lacks.
	pub(crate) fn from_components(
		author: ActorId,
		thread: ThreadId,
		post: Post,
		body: EntityBody,
	) -> Result<Self> {
		let id = PostId::now();
		post.check_content(body.contains(post.content.as_str()))
			.map_err(|err| bevyhow!("the post {id}: {err}"))?;
		Self::from_parts(id, thread, author, post, body).xok()
	}

	/// A post whose content is the component `content`, its value `value`.
	pub(crate) fn from_value(
		author: ActorId,
		thread: ThreadId,
		content: DefId,
		value: impl Into<Value>,
		status: PostStatus,
	) -> Self {
		let mut body = Map::default();
		body.insert(content.as_str(), value.into());
		Self {
			id: PostId::now(),
			thread,
			author,
			post: Post {
				status,
				..Post::new(content)
			},
			body: body.into(),
			bytes: Vec::new(),
		}
	}

	/// The post of these parts, as its document reads.
	pub(crate) fn from_parts(
		id: PostId,
		thread: ThreadId,
		author: ActorId,
		post: Post,
		body: EntityBody,
	) -> Self {
		Self {
			id,
			thread,
			author,
			post,
			body,
			bytes: Vec::new(),
		}
	}

	pub fn id(&self) -> PostId { self.id }
	/// This post under `id`, ie one minted when what it records began, so
	/// it sorts there: a spoken utterance's, as its speech started.
	pub fn with_id(mut self, id: PostId) -> Self {
		self.id = id;
		self
	}
	pub fn author(&self) -> &ActorId { &self.author }
	pub fn thread(&self) -> ThreadId { self.thread }
	/// What only a post has.
	pub fn post(&self) -> &Post { &self.post }
	pub fn status(&self) -> PostStatus { self.post.status }
	pub fn subject(&self) -> Option<PostId> { self.post.subject }
	/// The id of what this post was brought from ([`Post::origin`]).
	pub fn origin(&self) -> Option<&SmolStr> { self.post.origin.as_ref() }
	/// Every component of the post's document but its [`Post`], by def id.
	pub fn body(&self) -> &EntityBody { &self.body }
	/// The instant the post was created, its id's.
	pub fn created(&self) -> Timestamp { self.id.created() }

	/// The def id of the component that is its content.
	pub fn content_def(&self) -> &DefId { &self.post.content }

	/// What its content reads as to a person, ie `ToolCall`.
	pub fn content_label(&self) -> SmolStr {
		EntityBody::type_label(self.post.content.as_str())
	}

	/// Whether it is the log of a change made to its subject.
	pub(crate) fn is_change(&self) -> bool {
		self.is::<PostEdited>() || self.is::<PostDeleted>()
	}

	/// Whether its content is a `T`.
	pub fn is<T: PostContent>(&self) -> bool { self.post.content == T::DEF }

	/// Its content as a `T`, `None` where it is of another type or was
	/// emptied.
	pub fn content<T: PostContent>(&self) -> Option<T> {
		self.is::<T>()
			.then(|| self.body.get(T::DEF.as_str()).ok())
			.flatten()
			.and_then(|value| value.clone().into_serde().ok())
	}

	/// What a reader must know of its content ([`PostContent::TYPE`]).
	pub fn content_traits(&self) -> ContentTraits {
		ContentTraits::of(&self.post.content)
	}

	/// Whether this post is a log ([`ContentTraits::is_log`]).
	pub fn is_log(&self) -> bool { self.content_traits().is_log }

	/// Whether this post is something someone said, a candidate for the last
	/// word ([`ThreadRecords::last_word`]): neither a log nor a
	/// [`ToolOutput`] closing an interrupted call, which nobody said.
	pub fn is_word(&self) -> bool {
		let closed_call =
			self.status() == PostStatus::Interrupted && self.is::<ToolOutput>();
		!self.is_log() && !closed_call
	}

	/// Whether the post is a turn cut short before it said anything, an
	/// empty interrupted text, read by a model as its note alone
	/// ([`ThreadRecords::interruption_note`]).
	pub fn is_unsaid(&self) -> bool {
		self.status() == PostStatus::Interrupted
			&& self.is::<PostText>()
			&& self.text().is_none_or(str::is_empty)
	}

	/// Whether the post is reasoning with no words of it told, ie kept for its
	/// provider alone ([`PostReplay`]), so a view has nothing to show.
	pub fn is_untold(&self) -> bool {
		self.is_reasoning() && self.text().is_none_or(str::is_empty)
	}

	/// Whether the post is a model's reasoning or a summary of it.
	pub fn is_reasoning(&self) -> bool {
		self.is::<Reasoning>() || self.is::<ReasoningSummary>()
	}

	/// Whether the post is still streaming.
	pub fn in_progress(&self) -> bool {
		self.status() == PostStatus::InProgress
	}

	/// Whether the post's author deleted it.
	pub fn is_deleted(&self) -> bool { self.status() == PostStatus::Deleted }

	pub fn set_status(&mut self, status: PostStatus) {
		self.post.status = status;
	}

	/// Name the thread whose partition holds this post, as it loads.
	#[cfg(feature = "action")]
	pub(crate) fn set_thread(&mut self, thread: ThreadId) {
		self.thread = thread;
	}

	/// This post about `subject`.
	pub fn with_subject(mut self, subject: PostId) -> Self {
		self.post.subject = Some(subject);
		self
	}

	/// This post brought from `origin` ([`Post::origin`]).
	pub fn with_origin(mut self, origin: impl Into<SmolStr>) -> Self {
		self.post.origin = Some(origin.into());
		self
	}

	/// This tool output of a call that failed ([`ToolOutput::failed`]).
	pub fn with_failed(mut self) -> Self {
		self.set_field("failed", true);
		self
	}

	/// This post carrying `component` beside its content, replacing any of
	/// its type.
	///
	/// ## Errors
	///
	/// Errors unless `component` serializes.
	pub fn with_component<T: TypePath + Serialize>(
		mut self,
		component: &T,
	) -> Result<Self> {
		self.body.insert_typed(component)?;
		self.xok()
	}

	/// The fields of its content, `None` where it was emptied.
	fn content_map(&self) -> Option<&Map> {
		self.body
			.get(self.post.content.as_str())
			.ok()?
			.as_map()
			.ok()
	}

	/// The string field `name` of its content, borrowed, so reading a long
	/// text copies nothing.
	pub fn field(&self, name: &str) -> Option<&str> {
		self.content_map()?.get(name).ok()?.as_str().ok()
	}

	/// Whether the field `name` of its content is `true`.
	pub(crate) fn flag(&self, name: &str) -> bool {
		self.content_map()
			.and_then(|content| content.get(name).ok())
			.is_some_and(|flag| flag == &Value::Bool(true))
	}

	/// The text its content streams into ([`ContentTraits::text_field`]).
	pub fn text(&self) -> Option<&str> {
		match self.is_lost() {
			true => Some(Self::LOST),
			false => self.field(self.content_traits().text_field?),
		}
	}

	/// What stands in place of content whose blob is gone.
	pub const LOST: &'static str = "[content unavailable]";

	/// Whether its content was too long for its row and the blob it is kept
	/// in is gone, which reads as [`Self::LOST`].
	pub fn is_lost(&self) -> bool {
		self.content_map().is_none()
			&& self
				.body
				.get_typed::<Spilled>()
				.is_ok_and(|spilled| spilled.contains_key(self.content_def()))
	}

	/// Append to the text its content streams into.
	pub fn push_str(&mut self, text: &str) {
		let mut joined = self.text().unwrap_or_default().to_string();
		joined.push_str(text);
		self.set_text(joined);
	}

	/// Replace the text its content streams into.
	pub fn set_text(&mut self, text: impl Into<String>) {
		if let Some(field) = self.content_traits().text_field {
			self.set_field(field, text.into());
		}
	}

	/// Set the field `name` of its content.
	pub(crate) fn set_field(&mut self, name: &str, value: impl Into<Value>) {
		let content = self.post.content.as_str();
		if let Some(Value::Map(fields)) = self.body.get_mut(content) {
			fields.insert(name, value.into());
		}
	}

	/// The components of its document, mutably.
	pub(crate) fn body_mut(&mut self) -> &mut EntityBody { &mut self.body }

	/// Replace its components, ie with those it had before an edit.
	pub(crate) fn set_body(&mut self, body: EntityBody) { self.body = body; }

	/// A copy with its components and bytes emptied, as shown in place of
	/// what was taken back ([`ShownPosts`]).
	pub(crate) fn emptied(&self) -> Self {
		Self {
			body: EntityBody::default(),
			bytes: Vec::new(),
			..self.clone()
		}
	}

	/// The bytes of the file at `index` of [`Self::files`], while the post
	/// holds them in memory.
	pub fn file_bytes(&self, index: usize) -> Option<&Bytes> {
		self.bytes.get(index)
	}

	/// Whether the post holds its files' bytes in memory.
	pub fn holds_bytes(&self) -> bool { !self.bytes.is_empty() }

	/// Hold the bytes of each of [`Self::files`] in memory, in order.
	pub(crate) fn set_bytes(&mut self, bytes: Vec<Bytes>) {
		self.bytes = bytes;
	}

	/// Drop the bytes held in memory, which the blob store, if any, holds.
	pub(crate) fn release_bytes(&mut self) { self.bytes.clear(); }
}

impl std::fmt::Display for LoadedPost {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		if let Some(text) = self.text() {
			return f.write_str(text);
		}
		match self.files().first() {
			Some(file) => {
				write!(f, "[{}, {} bytes]", file.media_type(), file.size())
			}
			None if self.is_log() => write!(f, "[{}]", self.content_label()),
			None => {
				let title = self
					.body()
					.get_typed::<DocMeta>()
					.ok()
					.and_then(|meta| meta.title);
				match title {
					Some(title) => write!(f, "[document: {title}]"),
					None => {
						f.write_str(&RichTexts::fallback(self.content_def()))
					}
				}
			}
		}
	}
}

/// Content for constructing a new [`LoadedPost`].
///
/// What an entry posts ([`EntryPosts`]) and an edit writes ([`EditPost`]).
/// Prefer [`AgentPost`] constructors for full control over kind and status.
#[derive(Debug, Clone)]
pub enum IntoPost {
	Text(String),
	Url {
		url: String,
		media_type: MediaType,
		file_stem: Option<String>,
	},
	Bytes {
		media_type: MediaType,
		bytes: Vec<u8>,
		file_stem: Option<String>,
	},
	FunctionCall {
		name: String,
		call_id: String,
		arguments: String,
	},
	FunctionCallOutput {
		call: PostId,
		call_id: String,
		output: String,
	},
}

impl IntoPost {
	/// Converts into a [`LoadedPost`] with the given author, thread and status.
	pub fn into_post(
		self,
		author: ActorId,
		thread: ThreadId,
		status: PostStatus,
	) -> LoadedPost {
		match self {
			IntoPost::Text(text) => {
				AgentPost::new_text(author, thread, text, status)
			}
			IntoPost::Url {
				url,
				media_type,
				file_stem,
			} => AgentPost::new_link(
				author, thread, url, media_type, file_stem, status,
			),
			IntoPost::Bytes {
				media_type,
				bytes,
				file_stem,
			} => AgentPost::new_attachment(
				author, thread, media_type, bytes, file_stem, status,
			),
			IntoPost::FunctionCall {
				name,
				call_id,
				arguments,
			} => AgentPost::new_function_call(
				author, thread, name, call_id, arguments, status,
			),
			IntoPost::FunctionCallOutput {
				call,
				call_id,
				output,
			} => AgentPost::new_function_call_output(
				author, thread, call, call_id, output, status,
			),
		}
	}
}

impl From<String> for IntoPost {
	fn from(text: String) -> Self { IntoPost::Text(text) }
}

impl From<&str> for IntoPost {
	fn from(text: &str) -> Self { IntoPost::Text(text.to_string()) }
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// `post` as its document's json.
	fn document(post: &LoadedPost) -> String {
		post.to_record(None)
			.unwrap()
			.xmap(EntityBodyRecord::from)
			.xmap(AtprotoValue::from)
			.to_json_string()
	}

	/// `post` written to its document and read back.
	fn read_back(post: &LoadedPost) -> LoadedPost {
		LoadedDocument::new(
			ThreadPaths::post(post.thread(), post.id()).unwrap(),
			Cid::new(Cid::DAG_CBOR, b"read back"),
			post.to_record(None).unwrap(),
		)
		.and_then(LoadedPost::of_document)
		.unwrap()
		.0
	}

	/// The document is its components alone: neither the id, the thread nor
	/// any bytes.
	#[beet_core::test]
	fn a_document_is_its_components() {
		let thread = ThreadId::now();
		let call = AgentPost::new_function_call(
			ActorId::AGENT,
			thread,
			"search",
			"c1",
			"{}",
			PostStatus::Completed,
		);
		let rows = [
			AgentPost::new_text(
				ActorId::USER,
				thread,
				"hi",
				PostStatus::Completed,
			),
			AgentPost::new_link(
				ActorId::USER,
				thread,
				"https://example.com/cat.png",
				MediaType::Png,
				Some("cat".into()),
				PostStatus::Completed,
			),
			AgentPost::new_attachment(
				ActorId::USER,
				thread,
				MediaType::Png,
				vec![1, 2, 3],
				None,
				PostStatus::Completed,
			),
			AgentPost::new_refusal(
				ActorId::AGENT,
				thread,
				"no",
				PostStatus::Completed,
			),
			AgentPost::new_error(
				ActorId::AGENT,
				thread,
				"failed",
				PostStatus::Interrupted,
			),
			AgentPost::new_reasoning(
				ActorId::AGENT,
				thread,
				"hmm",
				PostStatus::Completed,
			),
			AgentPost::new_reasoning_summary(
				ActorId::AGENT,
				thread,
				"thought",
				PostStatus::InProgress,
			),
			call.clone(),
			AgentPost::new_function_call_output(
				ActorId::AGENT,
				thread,
				call.id(),
				"c1",
				"found",
				PostStatus::Completed,
			),
			LoadedPost::new_log(
				ActorId::USER,
				thread,
				&SessionOpened::default(),
			)
			.unwrap(),
		]
		.into_iter()
		.map(|post| {
			document(&post)
				// the subject is an id minted now
				.replace(&call.id().to_string(), "<call>")
		})
		.collect::<Vec<_>>()
		.join("\n");
		rows.xpect_snapshot();
	}

	/// A document reads back as the post it was, its id and thread from its
	/// path.
	#[beet_core::test]
	fn reads_back_from_its_document() {
		let post = AgentPost::new_text(
			ActorId::USER,
			ThreadId::now(),
			"hi",
			PostStatus::Completed,
		);
		read_back(&post).xpect_eq(post);
	}

	/// An origin is a field of the document where there is one.
	#[beet_core::test]
	fn an_origin_is_optional() {
		let post = AgentPost::new_text(
			ActorId::USER,
			ThreadId::now(),
			"hi",
			PostStatus::Completed,
		);
		document(&post)
			.xpect_contains("status")
			.xnot()
			.xpect_contains("origin");
		read_back(&post).origin().xpect_none();
		read_back(&post.with_origin("shop:1042"))
			.origin()
			.map(SmolStr::as_str)
			.xpect_eq(Some("shop:1042"));
	}

	/// A post naming a content it does not hold is refused, naming both.
	#[beet_core::test]
	fn refuses_a_content_it_lacks() {
		let post = AgentPost::new_text(
			ActorId::USER,
			ThreadId::now(),
			"hi",
			PostStatus::Completed,
		);
		let mut record = post.to_record(None).unwrap();
		record.remove(&PostText::DEF).unwrap();
		PostComponents::read(&record, &default())
			.unwrap_err()
			.to_string()
			.xpect_contains("org.beet.thread#postText");
	}
}
