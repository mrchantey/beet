//! The basic markup-node data types shared by every front-end (the `rsx!`
//! macro, the BSX parser, serde) and read by the renderers.
//!
//! An [`Element`] is a single XML node (`div`, `span`, …); its
//! [`Attribute`](crate::prelude::Attribute)s are related entities. [`Comment`],
//! [`Doctype`], [`CData`] and [`ProcessingInstruction`] are the sibling node
//! kinds. These are pure data: rendering them to HTML or charcell lives in
//! `beet_ui`.
use crate::prelude::*;
#[cfg(feature = "tokens")]
use beet_core_macros::ToTokens;

/// A single markup element node, ie `<div>`/`<span>`/`<p>`. Its tag name is the
/// inner string; its attributes are related [`Attribute`] entities and its
/// children are the usual [`Children`].
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	PartialOrd,
	Ord,
	Hash,
	Reflect,
	Component,
)]
#[reflect(Default, Component)]
#[cfg_attr(feature = "serde", reflect(NeedsRuntime))]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "tokens", derive(ToTokens))]
#[component(immutable)]
// `Default` (empty tag) gives `Element` Bevy's blanket `FromTemplate` impl
// (`Clone + Default`) and backs `#[reflect(Default)]`; the blanket `Template`
// impl needs only `Clone`. The default is always overwritten.
pub struct Element(SmolStr);

/// A control edits the value bound to it, where any other element shows one as
/// text and needs nothing itself.
#[cfg(feature = "serde")]
impl NeedsRuntime for Element {
	fn need(&self) -> RuntimeNeed { RuntimeNeed::NEVER }
	fn follows(&self) -> bool { self.displays_value() }
}

impl Element {
	/// Tags whose text content is whitespace-significant, so their children are
	/// left verbatim (the cascade reads `white-space: pre` on these). The single
	/// shared list for every whitespace-normalisation pass (the BSX parser, the
	/// markdown tree builder).
	pub const PRE_ELEMENTS: &[&str] = &["pre", "textarea", "script", "style"];

	/// Phrasing tags, which sit inline in their line of text, so the whitespace
	/// between two of them is a space a reader sees, ie `<b>a</b> <i>b</i>`.
	pub const INLINE_ELEMENTS: &[&str] = &[
		"a", "abbr", "b", "bdi", "bdo", "cite", "code", "data", "del", "dfn",
		"em", "i", "img", "ins", "kbd", "mark", "q", "s", "samp", "small",
		"span", "strong", "sub", "sup", "time", "u", "var",
	];

	/// Form-control tags whose own [`Value`] is their displayed content, ie
	/// the text an `<input>` holds. Every other element's own [`Value`] is
	/// binding state, never rendered as text.
	pub const VALUE_ELEMENTS: &[&str] = &["input", "textarea", "select"];

	/// Construct an element with the given tag name.
	pub fn new(name: impl Into<SmolStr>) -> Self { Self(name.into()) }
	/// The tag name of this element, ie `div`, `span`, `p`.
	pub fn tag(&self) -> &str { &self.0 }
	/// Whether this element displays its own [`Value`], one of
	/// [`Self::VALUE_ELEMENTS`].
	pub fn displays_value(&self) -> bool {
		Self::VALUE_ELEMENTS.contains(&self.tag())
	}
	/// Bundle this element with inner text, using [`OnSpawn`] to avoid
	/// clobbering other children.
	pub fn with_inner_text(self, text: &str) -> impl Bundle {
		(self, OnSpawn::insert_child(Value::Str(text.into())))
	}
}

/// A component that is an element, so its tag takes the element's own
/// attributes beside its fields. Register `#[reflect(ElementAttributes)]` and
/// `<PolygonShape class="logo-part">` lowers `class` as `<div class="logo-part">`
/// does, rather than refusing it as no field. A field of the same name wins.
pub trait ElementAttributes {
	/// The attributes its tag gives its element.
	const ATTRIBUTES: &'static [&'static str] = &["class", "id"];
}

/// Reflect type data for an [`ElementAttributes`] component, so a lowering
/// reads a tag known only by name.
#[derive(Clone)]
pub struct ReflectElementAttributes {
	attributes: &'static [&'static str],
}

impl ReflectElementAttributes {
	/// The attributes its tag gives its element.
	pub fn attributes(&self) -> &'static [&'static str] { self.attributes }
}

impl<T: ElementAttributes> bevy::reflect::CreateTypeData<T>
	for ReflectElementAttributes
{
	fn create_type_data(_input: ()) -> Self {
		Self {
			attributes: T::ATTRIBUTES,
		}
	}
}

/// A query filter matching markup punctuation: a node the document carries for
/// the reader, never for the behavior or the layout.
///
/// One name for the rule, so a walker that has to skip a `<!-- -->` and a
/// `<!DOCTYPE html>` says which nodes it means rather than open-coding the
/// pair. Used by layout (a comment has no box) and by control flow (a comment
/// is not a step).
pub type Punctuation =
	Or<(With<Comment>, With<Doctype>, With<ProcessingInstruction>)>;

/// A comment node. The inner string is the comment content excluding the
/// `<!--` and `-->` delimiters.
#[derive(
	Debug,
	Clone,
	PartialEq,
	Eq,
	PartialOrd,
	Ord,
	Hash,
	Deref,
	Reflect,
	Component,
)]
#[reflect(Component)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "tokens", derive(ToTokens))]
#[component(immutable)]
pub struct Comment(pub String);

impl Comment {
	/// Construct a comment from its (delimiter-free) content.
	pub fn new(content: impl Into<String>) -> Self { Self(content.into()) }
}

/// A doctype declaration. The inner string is the doctype value, usually
/// `"html"` for `<!DOCTYPE html>`.
#[derive(
	Debug,
	Clone,
	PartialEq,
	Eq,
	PartialOrd,
	Ord,
	Hash,
	Deref,
	Reflect,
	Component,
)]
#[reflect(Component)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "tokens", derive(ToTokens))]
#[component(immutable)]
pub struct Doctype(pub SmolStr);

impl Doctype {
	/// Construct a doctype from its value (ie `"html"`).
	pub fn new(value: impl Into<SmolStr>) -> Self { Self(value.into()) }
}

/// A CDATA section, `<![CDATA[..]]>`: character data written unescaped. The
/// inner string is its content excluding the delimiters, and a reader reads
/// it as text.
#[derive(
	Debug,
	Clone,
	PartialEq,
	Eq,
	PartialOrd,
	Ord,
	Hash,
	Deref,
	Reflect,
	Component,
)]
#[reflect(Component)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "tokens", derive(ToTokens))]
#[component(immutable)]
pub struct CData(pub String);

impl CData {
	/// Construct a CDATA section from its (delimiter-free) content.
	pub fn new(content: impl Into<String>) -> Self { Self(content.into()) }
}

/// A processing instruction, `<?target data?>`, ie the XML declaration
/// `<?xml version="1.0"?>`. The inner string is its content excluding the
/// delimiters, as written.
#[derive(
	Debug,
	Clone,
	PartialEq,
	Eq,
	PartialOrd,
	Ord,
	Hash,
	Deref,
	Reflect,
	Component,
)]
#[reflect(Component)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "tokens", derive(ToTokens))]
#[component(immutable)]
pub struct ProcessingInstruction(pub String);

impl ProcessingInstruction {
	/// Construct a processing instruction from its (delimiter-free) content.
	pub fn new(content: impl Into<String>) -> Self { Self(content.into()) }

	/// The target, the first word, ie `xml`.
	pub fn target(&self) -> &str {
		self.0.split_whitespace().next().unwrap_or_default()
	}
}
