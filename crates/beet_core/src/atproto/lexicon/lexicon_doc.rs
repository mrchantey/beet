//! [`LexiconDoc`], one lexicon as the protocol publishes it, and
//! [`LexiconSchema`], one of its defs.
use crate::prelude::*;

/// One lexicon, an atproto document naming its defs under one NSID: the body
/// of a `com.atproto.lexicon.schema` record, rkey its [`id`](Self::id), in
/// the public repo of the account its authority's `_lexicon` record names
/// ([`Nsid::lexicon_record`]).
///
/// ```json
/// {
///   "lexicon": 1,
///   "id": "org.beet.home",
///   "defs": { "main": { "type": "record", "key": "literal:self", "record": { .. } } }
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LexiconDoc {
	/// The lexicon language version, [`VERSION`](Self::VERSION).
	pub lexicon: u32,
	/// The lexicon's name, never a fragment: its defs are `<id>#<name>`, and
	/// `main` is the bare `<id>`.
	pub id: Nsid,
	/// Each def by name.
	pub defs: BTreeMap<SmolStr, LexiconSchema>,
}

impl AtprotoRecord for LexiconDoc {
	const COLLECTION: Nsid = nsid!("com.atproto.lexicon.schema");
}

impl LexiconDoc {
	/// The lexicon language version every doc is written in.
	pub const VERSION: u32 = 1;
	/// The def a bare NSID names.
	pub const MAIN: &'static str = "main";

	/// The lexicon `id`, declaring no def yet.
	pub fn new(id: Nsid) -> Self {
		Self {
			lexicon: Self::VERSION,
			id,
			defs: default(),
		}
	}

	/// The doc paired with the rkey it is published at, its id.
	pub fn rkeyed(&self) -> Result<Rkeyed<Self>> {
		Rkeyed::new(Rkey::parse(self.id.as_str())?, self.clone()).xok()
	}

	/// Whether a def of it says more than the lexicon language can: beet
	/// published it, its [`LexiconShape`]s beside what every reader reads.
	pub fn is_shaped(&self) -> bool {
		self.defs.values().any(LexiconSchema::is_shaped)
	}

	/// Whether this lexicon, as published, holds every def of `generated` as
	/// it is, beside any it keeps from before.
	pub fn holds(&self, generated: &Self) -> bool {
		self.lexicon == generated.lexicon
			&& self.id == generated.id
			&& generated
				.defs
				.iter()
				.all(|(name, def)| self.defs.get(name) == Some(def))
	}

	/// Shorten each description to the first paragraph of the Rust docs it was
	/// taken from, which a stranger reads with no crate to follow a link into.
	pub fn summarize(&mut self) {
		for schema in self.defs.values_mut() {
			schema.summarize();
		}
	}

	/// Rewrite every NSID the doc names, its id, each ref, each record
	/// property keyed by one and each collection a space expects, through
	/// `rewrite`, which answers `None` to leave one as it is.
	pub fn rewrite_nsids(
		&mut self,
		rewrite: &impl Fn(&str) -> Option<String>,
	) -> Result {
		if let Some(id) = rewrite(self.id.as_str()) {
			self.id = Nsid::parse(&id)?;
		}
		for schema in self.defs.values_mut() {
			schema.rewrite_nsids(rewrite)?;
		}
		Ok(())
	}
}

/// One def of a [`LexiconDoc`], or the schema of one property within one: its
/// [`LexiconKind`], what it is for, and the [`LexiconShape`] beet adds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LexiconSchema {
	/// What the value is, tagged by its `type`.
	#[serde(flatten)]
	pub kind: LexiconKind,
	/// What the value is for, as a person reads it: a record's on a consent
	/// to share it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub description: Option<SmolStr>,
	/// What the lexicon language has no word for, dropped by a reader who
	/// knows nothing of beet.
	#[serde(
		default,
		rename = "org.beet.core#shape",
		skip_serializing_if = "Option::is_none"
	)]
	pub shape: Option<Box<LexiconShape>>,
}

/// What a [`LexiconSchema`] describes, tagged by its `type` as the lexicon
/// language writes it. A method's def is held as it is written, beet reading
/// the values beside it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum LexiconKind {
	/// A record collection, only ever a lexicon's `main`.
	Record {
		/// The kind of rkey a record is stored at: `tid`, `nsid`, `any` or
		/// `literal:<key>`, `any` where a lexicon leaves it out.
		#[serde(default = "LexiconKind::any_key")]
		key: SmolStr,
		/// The record's body, an [`Object`](Self::Object).
		record: Box<LexiconSchema>,
	},
	/// An object with named properties, any other key allowed.
	Object(LexiconObject),
	/// The data model's null, which no other reader takes as a type, so one
	/// is only ever within a [`LexiconShape`].
	Null,
	/// A boolean.
	Boolean {
		/// What an absent property reads.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		default: Option<bool>,
		/// The only value allowed.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		r#const: Option<bool>,
	},
	/// An integer within the data model's `i64`.
	Integer(LexiconInteger),
	/// A string.
	String(LexiconString),
	/// Raw bytes, `$bytes` in json.
	#[serde(rename_all = "camelCase")]
	Bytes {
		/// The fewest bytes held.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		min_length: Option<usize>,
		/// The most bytes held.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		max_length: Option<usize>,
	},
	/// A cid as a link, `$link` in json.
	CidLink,
	/// A blob reference, `$type: blob`.
	Blob,
	/// A list, each item one schema.
	Array(LexiconArray),
	/// Another def, by def id: `org.beet.core#provenance`, or a bare `<id>`
	/// for its `main`.
	Ref {
		/// The def named.
		r#ref: SmolStr,
	},
	/// One of several defs, the member naming itself in `$type`.
	Union {
		/// The defs a member may be.
		refs: Vec<SmolStr>,
		/// Whether a member outside `refs` is refused rather than kept.
		#[serde(default, skip_serializing_if = "core::ops::Not::not")]
		closed: bool,
	},
	/// Any object, validated by nothing.
	Unknown,
	/// A word that means itself alone: no value has this shape, a string holds
	/// its id, ie a report's `org.atgrp.mod.defs#reasonSpam`.
	Token,
	/// A space type, only ever a lexicon's `main`: a declaration defining no
	/// schema, the consent boundary a space's access is granted by.
	Space {
		/// The kind of key a space of the type is named by, ie `any`.
		key: SmolStr,
		/// What the consent screen calls the type, at most 64 characters.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		title: Option<SmolStr>,
		/// The collections a client should expect inside, a default and
		/// never a restriction.
		collections: Vec<Nsid>,
	},
	/// A method reading, only ever a lexicon's `main`, as it is written.
	Query(BTreeMap<SmolStr, Value>),
	/// A method writing, only ever a lexicon's `main`, as it is written.
	Procedure(BTreeMap<SmolStr, Value>),
	/// A stream of events, only ever a lexicon's `main`, as it is written.
	Subscription(BTreeMap<SmolStr, Value>),
	/// What an app may ask of an account, only ever a lexicon's `main`, as
	/// it is written.
	PermissionSet(BTreeMap<SmolStr, Value>),
}

/// What a [`LexiconKind::Integer`] holds.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct LexiconInteger {
	/// The only value allowed.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub r#const: Option<i64>,
	/// The only values allowed, empty for any.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub r#enum: Vec<i64>,
	/// The least value allowed.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub minimum: Option<i64>,
	/// The greatest value allowed.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub maximum: Option<i64>,
	/// What an absent property reads.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub default: Option<i64>,
}

/// What a [`LexiconKind::String`] holds.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LexiconString {
	/// What the string holds, a [`StringFormat`] by its lexicon name.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub format: Option<SmolStr>,
	/// The only value allowed.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub r#const: Option<SmolStr>,
	/// The fewest UTF-8 bytes held.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub min_length: Option<usize>,
	/// The most UTF-8 bytes held.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub max_length: Option<usize>,
	/// The fewest graphemes held.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub min_graphemes: Option<usize>,
	/// The most graphemes held, ie an accented letter one however it is
	/// written.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub max_graphemes: Option<usize>,
	/// The values a writer is known to use, never a restriction.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub known_values: Vec<SmolStr>,
	/// The only values allowed, empty for any: never written by beet, whose
	/// choices may gain a case.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub r#enum: Vec<SmolStr>,
	/// What an absent property reads.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub default: Option<SmolStr>,
}

/// What a [`LexiconKind::Array`] holds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LexiconArray {
	/// Each item's schema.
	pub items: Box<LexiconSchema>,
	/// The fewest items held.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub min_length: Option<usize>,
	/// The most items held.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub max_length: Option<usize>,
}

/// A list of any objects.
impl Default for LexiconArray {
	fn default() -> Self {
		Self {
			items: Box::new(LexiconKind::Unknown.into()),
			min_length: None,
			max_length: None,
		}
	}
}

impl From<LexiconKind> for LexiconSchema {
	fn from(kind: LexiconKind) -> Self {
		Self {
			kind,
			description: None,
			shape: None,
		}
	}
}

impl LexiconSchema {
	/// The most characters a space type's `title` may hold.
	pub const SPACE_TITLE_MAX: usize = 64;

	/// A reference to the def `nsid` names.
	pub fn reference(nsid: impl Into<SmolStr>) -> Self {
		LexiconKind::Ref { r#ref: nsid.into() }.into()
	}

	/// A string of `format`.
	pub fn string_format(format: Option<StringFormat>) -> Self {
		LexiconKind::String(LexiconString {
			format: format.map(|format| format.as_str().into()),
			..default()
		})
		.into()
	}

	/// Any object, described by `description`.
	pub fn unknown(description: impl Into<SmolStr>) -> Self {
		Self::from(LexiconKind::Unknown).with_description(description)
	}

	/// This schema, `description` saying what it is for.
	pub fn with_description(mut self, description: impl Into<SmolStr>) -> Self {
		self.description = Some(description.into());
		self
	}

	/// The [`is_shaped`](LexiconDoc::is_shaped) of one def.
	fn is_shaped(&self) -> bool {
		self.shape.is_some()
			|| match &self.kind {
				LexiconKind::Record { record, .. } => record.is_shaped(),
				LexiconKind::Object(object) => {
					object.properties.values().any(Self::is_shaped)
				}
				LexiconKind::Array(array) => array.items.is_shaped(),
				_ => false,
			}
	}

	/// The [`summarize`](LexiconDoc::summarize) of one def.
	fn summarize(&mut self) {
		if let Some(description) = &mut self.description {
			*description = Self::summary(description);
		}
		let Self { kind, shape, .. } = self;
		let within: Vec<&mut Self> = match kind {
			LexiconKind::Record { record, .. } => vec![record],
			LexiconKind::Object(object) => {
				object.properties.values_mut().collect()
			}
			LexiconKind::Array(array) => vec![&mut array.items],
			_ => Vec::new(),
		};
		let shaped = shape.iter_mut().flat_map(|shape| shape.schemas_mut());
		for schema in within.into_iter().chain(shaped) {
			schema.summarize();
		}
	}

	/// The first paragraph of a doc comment on one line, each link its text.
	fn summary(docs: &str) -> SmolStr {
		let paragraph = docs
			.split("\n\n")
			.next()
			.unwrap_or_default()
			.replace('\n', " ");
		let mut summary = String::new();
		let mut rest = paragraph.as_str();
		while let Some((before, link)) = rest.split_once("[`") {
			summary.push_str(before);
			let Some((text, after)) = link.split_once("`]") else {
				summary.push_str("[`");
				rest = link;
				continue;
			};
			summary.push_str(&format!("`{text}`"));
			rest = after
				.strip_prefix('(')
				.and_then(|target| target.split_once(')'))
				.map_or(after, |(_, after)| after);
		}
		summary.push_str(rest);
		summary.trim().into()
	}

	/// The shape to add to, an empty one where it has none.
	pub(super) fn shape_mut(&mut self) -> &mut LexiconShape {
		self.shape.get_or_insert_default()
	}

	/// The [`rewrite_nsids`](LexiconDoc::rewrite_nsids) of one def.
	fn rewrite_nsids(
		&mut self,
		rewrite: &impl Fn(&str) -> Option<String>,
	) -> Result {
		let rewrite_str = |text: &mut SmolStr| {
			if let Some(rewritten) = rewrite(text) {
				*text = rewritten.into();
			}
		};
		match &mut self.kind {
			LexiconKind::Record { record, .. } => {
				record.rewrite_nsids(rewrite)?
			}
			LexiconKind::Object(object) => object.rewrite_nsids(rewrite)?,
			LexiconKind::Array(array) => array.items.rewrite_nsids(rewrite)?,
			LexiconKind::Ref { r#ref } => rewrite_str(r#ref),
			LexiconKind::Union { refs, .. } => {
				refs.iter_mut().for_each(rewrite_str)
			}
			LexiconKind::Space { collections, .. } => {
				for collection in collections {
					if let Some(rewritten) = rewrite(collection.as_str()) {
						*collection = Nsid::parse(&rewritten)?;
					}
				}
			}
			LexiconKind::Null
			| LexiconKind::Boolean { .. }
			| LexiconKind::Integer(_)
			| LexiconKind::String(_)
			| LexiconKind::Bytes { .. }
			| LexiconKind::CidLink
			| LexiconKind::Blob
			| LexiconKind::Unknown
			| LexiconKind::Token
			| LexiconKind::Query(_)
			| LexiconKind::Procedure(_)
			| LexiconKind::Subscription(_)
			| LexiconKind::PermissionSet(_) => {}
		}
		if let Some(shape) = &mut self.shape {
			shape.order.iter_mut().for_each(rewrite_str);
			shape.untyped = core::mem::take(&mut shape.untyped)
				.into_iter()
				.map(|(mut key, schema)| {
					rewrite_str(&mut key);
					(key, schema)
				})
				.collect();
			for schema in shape.schemas_mut() {
				schema.rewrite_nsids(rewrite)?;
			}
		}
		Ok(())
	}
}

impl LexiconKind {
	fn any_key() -> SmolStr { SmolStr::new_static("any") }

	/// The `type` this kind is tagged by, as a lexicon spells it, ie
	/// `cid-link`.
	pub fn as_str(&self) -> &'static str {
		match self {
			Self::Record { .. } => "record",
			Self::Object(_) => "object",
			Self::Null => "null",
			Self::Boolean { .. } => "boolean",
			Self::Integer(_) => "integer",
			Self::String(_) => "string",
			Self::Bytes { .. } => "bytes",
			Self::CidLink => "cid-link",
			Self::Blob => "blob",
			Self::Array(_) => "array",
			Self::Ref { .. } => "ref",
			Self::Union { .. } => "union",
			Self::Unknown => "unknown",
			Self::Token => "token",
			Self::Space { .. } => "space",
			Self::Query(_) => "query",
			Self::Procedure(_) => "procedure",
			Self::Subscription(_) => "subscription",
			Self::PermissionSet(_) => "permission-set",
		}
	}
}

/// An object's properties: which must be present, which may be null, and
/// the schema of each. Any other key is allowed, so an object declaring none
/// is any object, which a named def holding a map is, since a def may not be
/// `unknown`.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct LexiconObject {
	/// The properties a writer always writes.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub required: Vec<SmolStr>,
	/// The properties that may hold null.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub nullable: Vec<SmolStr>,
	/// Each property's schema by name.
	pub properties: BTreeMap<SmolStr, LexiconSchema>,
}

impl LexiconObject {
	/// The [`rewrite_nsids`](LexiconDoc::rewrite_nsids) of one object, its
	/// keys included, since a record's are NSIDs.
	fn rewrite_nsids(
		&mut self,
		rewrite: &impl Fn(&str) -> Option<String>,
	) -> Result {
		let rename = |key: &SmolStr| -> SmolStr {
			rewrite(key)
				.map(SmolStr::from)
				.unwrap_or_else(|| key.clone())
		};
		self.required = self.required.iter().map(rename).collect();
		self.nullable = self.nullable.iter().map(rename).collect();
		let mut properties = BTreeMap::default();
		for (key, mut schema) in core::mem::take(&mut self.properties) {
			schema.rewrite_nsids(rewrite)?;
			properties.insert(rename(&key), schema);
		}
		self.properties = properties;
		Ok(())
	}
}
