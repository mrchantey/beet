//! What a post holds, each kind of content a component of its own
//! ([`PostContent`]): something said ([`PostText`], [`PostLink`], [`Attachments`]), a
//! model's [`Refusal`], [`ResponseError`], [`Reasoning`] or [`ToolCall`], a
//! [`ToolOutput`], or a log of what happened ([`post_log`](super)).
//!
//! A [`Post`] names its content by def id, so a post may carry other
//! components beside it, ie its [`Attachments`] or one this build does not
//! know, and which one was said is never told by what is present.
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::platform::sync::LazyLock;
use bevy::platform::sync::RwLock;

/// A component a post may name as its content ([`Post::content`]).
///
/// What a reader must know of one without its type in hand, ie whether it is
/// a log or which field streams, is its [`TYPE`](Self::TYPE). A content no
/// installed type names reads as a log, so a crate's own log needs only this
/// impl, and content a crate adds that is said rather than logged is
/// installed, `app.install_types::<ContentType<Sketch>>()`.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_thread::prelude::*;
/// #[derive(Debug, PartialEq, Serialize, Deserialize, LexiconDef, TypePath)]
/// struct Decided {
/// 	option: SmolStr,
/// }
/// impl PostContent for Decided {}
///
/// let decided = Decided { option: "b".into() };
/// let post = LoadedPost::new_log(ActorId::USER, ThreadId::now(), &decided).unwrap();
/// post.is_log().xpect_true();
/// post.content::<Decided>().xpect_eq(Some(decided));
/// post.content::<PostText>().xpect_none();
/// ```
pub trait PostContent:
	LexiconDef + Serialize + serde::de::DeserializeOwned
{
	/// What a reader must know of this content, by default a log's.
	const TYPE: ContentTraits = ContentTraits::LOG;
}

/// What a reader must know of a kind of content, said by its type
/// ([`PostContent::TYPE`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContentTraits {
	/// Whether it is a log, what happened to the thread rather than what was
	/// said in it.
	pub is_log: bool,
	/// Whether a model reads it as a note, ie a join, an edit or a deletion
	/// ([`ThreadRecords::note`]).
	pub is_noted: bool,
	/// Whether a post of it replies to its subject: something said, ie text
	/// or a file, rather than a call, its output or a log, whose subject is
	/// what they are about.
	pub replies: bool,
	/// The string field it streams into and is read by, `None` for one that
	/// never streams.
	pub text_field: Option<&'static str>,
}

impl ContentTraits {
	/// A log, and any content no installed type names.
	pub const LOG: Self = Self {
		is_log: true,
		is_noted: false,
		replies: false,
		text_field: None,
	};
	/// A log a model reads as a note.
	pub const NOTED: Self = Self {
		is_noted: true,
		..Self::LOG
	};
	/// Content that is no log, ie a tool's call.
	pub const EVENT: Self = Self {
		is_log: false,
		..Self::LOG
	};
	/// Something said, which may reply to another post.
	pub const SAID: Self = Self {
		replies: true,
		..Self::EVENT
	};

	/// These, streaming into `field`.
	pub const fn with_text(self, field: &'static str) -> Self {
		Self {
			text_field: Some(field),
			..self
		}
	}

	/// The def id of every content this runtime knows.
	pub fn installed() -> impl Iterator<Item = DefId> {
		INSTALLED
			.read()
			.unwrap_or_else(|poisoned| poisoned.into_inner())
			.keys()
			.cloned()
			.collect::<Vec<_>>()
			.into_iter()
	}

	/// The traits of the content `def` names, a [`LOG`](Self::LOG)'s where no
	/// installed type has it.
	pub fn of(def: &DefId) -> Self {
		INSTALLED
			.read()
			.unwrap_or_else(|poisoned| poisoned.into_inner())
			.get(def)
			.copied()
			.unwrap_or(Self::LOG)
	}
}

/// Every content beet has, listed once: installed before any world, since a
/// record is read far from one, and registered by [`BeetContents`].
macro_rules! beet_contents {
	($($content:ty),* $(,)?) => {
		/// The traits of each content by def id: beet's own, and any a crate
		/// installs. The process's, as [`LiteralParser`]'s are.
		static INSTALLED: LazyLock<RwLock<HashMap<DefId, ContentTraits>>> =
			LazyLock::new(|| {
				RwLock::new(HashMap::from_iter([
					$((<$content>::DEF, <$content as PostContent>::TYPE),)*
					// a whole scene somebody posts
					(SceneBody::DEF, ContentTraits::SAID),
				]))
			});

		/// Installs every content beet has ([`ContentType`]).
		pub(crate) struct BeetContents;

		impl TypeInstaller for BeetContents {
			fn install(app: &mut App) {
				$(ContentType::<$content>::install(app);)*
			}
		}
	};
}

beet_contents![
	PostText,
	PostLink,
	Attachments,
	Refusal,
	ResponseError,
	Reasoning,
	ReasoningSummary,
	ToolCall,
	ToolOutput,
	SessionOpened,
	PostEdited,
	PostDeleted,
	Compaction,
	VoiceOpened,
	VoiceClosed,
	VoiceReconnecting,
	ModelChanged,
	Choice,
	Chosen,
];

/// Installs the content `T`: registers its type and what a reader must know
/// of it, `app.install_types::<ContentType<PostText>>()`.
pub struct ContentType<T>(core::marker::PhantomData<T>);

impl<T: PostContent + Component + bevy::reflect::GetTypeRegistration>
	TypeInstaller for ContentType<T>
{
	fn install(app: &mut App) {
		app.register_type::<T>();
		INSTALLED
			.write()
			.unwrap_or_else(|poisoned| poisoned.into_inner())
			.insert(T::DEF, T::TYPE);
	}
}

/// Derive what every content component is: content alone on its entity is a
/// post's, so it requires the [`Post`] naming it, but for one a post also
/// carries `beside` another.
macro_rules! post_content {
	($(#[$meta:meta])* pub struct $name:ident $body:tt = $traits:expr;) => {
		post_content! {
			@ [#[require(Post = Post::new($name::DEF))]]
			$(#[$meta])* pub struct $name $body = $traits;
		}
	};
	($(#[$meta:meta])* pub struct $name:ident $body:tt = $traits:expr, beside;) => {
		post_content! {
			@ [] $(#[$meta])* pub struct $name $body = $traits;
		}
	};
	(@ [$($require:tt)*] $(#[$meta:meta])* pub struct $name:ident $body:tt = $traits:expr;) => {
		$(#[$meta])*
		#[derive(
			Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize,
			Reflect, Component, LexiconDef,
		)]
		#[reflect(Default, Serialize, Deserialize, Component, LexiconDef)]
		$($require)*
		pub struct $name $body

		impl PostContent for $name {
			const TYPE: ContentTraits = $traits;
		}
	};
}

post_content! {
	/// Something said.
	pub struct PostText {
		pub text: String,
	} = ContentTraits::SAID.with_text("text");
}

impl PostText {
	pub fn new(text: impl Into<String>) -> Self { Self { text: text.into() } }
}

post_content! {
	/// A link to a file elsewhere.
	pub struct PostLink {
		pub url: String,
		/// The linked file's media type.
		pub media_type: MediaType,
		/// The file's name without its extension.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		pub file_stem: Option<SmolStr>,
	} = ContentTraits::SAID.with_text("url");
}

post_content! {
	/// The files a post holds, each its bytes by reference: the content of a
	/// post that is a file, and beside a [`ToolOutput`] the files its tool
	/// answered.
	pub struct Attachments {
		pub files: Vec<AttachedFile>,
	} = ContentTraits::SAID, beside;
}

/// One file of a post's [`Attachments`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[reflect(Serialize, Deserialize)]
pub struct AttachedFile {
	/// The reference to the file's bytes.
	pub blob: BlobRef,
	/// The file's name without its extension.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub file_stem: Option<SmolStr>,
}

post_content! {
	/// A model refused.
	pub struct Refusal {
		pub text: String,
	} = ContentTraits::EVENT.with_text("text");
}

post_content! {
	/// A response failed.
	pub struct ResponseError {
		pub text: String,
	} = ContentTraits::EVENT.with_text("text");
}

post_content! {
	/// A model's reasoning.
	pub struct Reasoning {
		pub text: String,
		/// What its provider needs to have it back.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		pub replay: Option<PostReplay>,
	} = ContentTraits::EVENT.with_text("text");
}

post_content! {
	/// A summary of a model's reasoning.
	pub struct ReasoningSummary {
		pub text: String,
	} = ContentTraits::EVENT.with_text("text");
}

post_content! {
	/// A tool called.
	pub struct ToolCall {
		pub name: String,
		/// The provider's identifier of the call.
		pub call_id: String,
		/// The arguments as a JSON string.
		pub arguments: String,
	} = ContentTraits::EVENT.with_text("arguments");
}

post_content! {
	/// What a tool answered, its post's subject the call, any files it
	/// answered beside it as [`Attachments`].
	pub struct ToolOutput {
		/// The provider's identifier of the call answered.
		pub call_id: String,
		pub text: String,
		/// Whether the text is why the tool could not answer.
		#[serde(default, skip_serializing_if = "core::ops::Not::not")]
		pub failed: bool,
	} = ContentTraits::EVENT.with_text("text");
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// Each content is named by its type, the name a stored post holds.
	#[beet_core::test]
	fn content_is_named_by_its_type() {
		PostText::DEF.as_str().xpect_eq("org.beet.thread#postText");
		ToolCall::DEF.as_str().xpect_eq("org.beet.thread#toolCall");
		Attachments::DEF
			.as_str()
			.xpect_eq("org.beet.thread#attachments");
	}

	/// Content no installed type names is a log.
	#[beet_core::test]
	fn unknown_content_is_a_log() {
		ContentTraits::of(&def_id!("com.example.shop#order"))
			.xpect_eq(ContentTraits::LOG);
		ContentTraits::of(&PostText::DEF).is_log.xpect_false();
	}
}
