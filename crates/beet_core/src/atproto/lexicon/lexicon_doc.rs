//! [`LexiconDoc`], one lexicon as the protocol publishes it, and
//! [`LexiconSchema`], one of its defs.
use crate::prelude::*;

/// One lexicon, a schema document naming its defs under one NSID: the body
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

/// One def of a [`LexiconDoc`], or the schema of one property within one,
/// tagged by its `type` as the lexicon language writes it: the types beet
/// generates, so a lexicon declaring another (a `query`, a `token`) does not
/// read as a [`LexiconDoc`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum LexiconSchema {
	/// A record collection, only ever a lexicon's `main`.
	Record {
		/// What a record of the collection is, as a person reads it, ie on
		/// a consent to share it.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		description: Option<SmolStr>,
		/// The kind of rkey a record is stored at: `tid`, `nsid`, `any` or
		/// `literal:<key>`.
		key: SmolStr,
		/// The record's body, an [`Object`](Self::Object).
		record: Box<LexiconSchema>,
	},
	/// An object with named properties, any other key allowed.
	Object(LexiconObject),
	/// The data model's null.
	Null,
	/// A boolean.
	Boolean,
	/// An integer within the data model's `i64`.
	Integer {
		/// The least value allowed.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		minimum: Option<i64>,
		/// The greatest value allowed.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		maximum: Option<i64>,
	},
	/// A string.
	String {
		/// What the string holds, a [`StringFormat`] by its lexicon name.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		format: Option<SmolStr>,
		/// The values a writer is known to use, never a restriction.
		#[serde(
			default,
			rename = "knownValues",
			skip_serializing_if = "Vec::is_empty"
		)]
		known_values: Vec<SmolStr>,
	},
	/// Raw bytes, `$bytes` in json.
	Bytes,
	/// A cid as a link, `$link` in json.
	CidLink,
	/// A blob reference, `$type: blob`.
	Blob,
	/// A list, each item one schema.
	Array {
		/// Each item's schema.
		items: Box<LexiconSchema>,
	},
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
	Unknown {
		/// What the object holds, where the shape is beet's alone, ie a map
		/// keyed by path.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		description: Option<SmolStr>,
	},
	/// A word that means itself alone: no value has this shape, a string holds
	/// its id, ie a report's `org.atgrp.mod.defs#reasonSpam`.
	Token {
		/// What the word means.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		description: Option<SmolStr>,
	},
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
}

impl LexiconDoc {
	/// The schema of the record this lexicon's `main` declares, its fields
	/// read back from the protocol's types: what a collection another
	/// package or app defined holds. A reference within this lexicon is
	/// followed, one beyond it, a union and an `unknown` holding any value.
	///
	/// ## Errors
	/// Errors when `main` declares no record.
	pub fn record_schema(&self) -> Result<ValueSchema> {
		match self.defs.get(Self::MAIN) {
			Some(LexiconSchema::Record {
				record,
				description,
				..
			}) => {
				let mut schema = self.value_schema(record, 0);
				// the collection's own description, where its body has none
				if let ValueSchema::Struct(object) = &mut schema
					&& object.description.is_none()
				{
					object.description = description.clone();
				}
				schema.xok()
			}
			_ => bevybail!("the lexicon `{}` declares no record", self.id),
		}
	}

	/// `schema` as a [`ValueSchema`], `depth` bounding the references
	/// followed so a recursive def terminates.
	fn value_schema(
		&self,
		schema: &LexiconSchema,
		depth: usize,
	) -> ValueSchema {
		match schema {
			LexiconSchema::Object(object) => {
				ValueSchema::Struct(StructSchema {
					name: None,
					description: object.description.clone(),
					allow_additional: true,
					fields: object
						.properties
						.iter()
						.map(|(key, property)| {
							let mut schema = self.value_schema(property, depth);
							if object.nullable.contains(key) {
								schema =
									ValueSchema::Optional(Box::new(schema));
							}
							let field =
								NamedFieldSchema::new(key.clone(), schema);
							match object.required.contains(key) {
								true => field,
								false => field.optional(),
							}
						})
						.collect(),
				})
			}
			LexiconSchema::Null => ValueSchema::Null,
			LexiconSchema::Boolean => ValueSchema::Bool(default()),
			LexiconSchema::Integer { minimum, maximum } => {
				ValueSchema::I64(I64Schema::bounded(*minimum, *maximum, None))
			}
			LexiconSchema::String { .. } => ValueSchema::String(default()),
			LexiconSchema::Bytes => ValueSchema::Bytes(default()),
			LexiconSchema::Array { items } => ValueSchema::List(ListSchema {
				item: Box::new(self.value_schema(items, depth)),
				..default()
			}),
			LexiconSchema::Ref { r#ref } if depth < 16 => {
				let local = r#ref.strip_prefix('#').or_else(|| {
					r#ref
						.strip_prefix(self.id.as_str())
						.and_then(|rest| rest.strip_prefix('#'))
				});
				match local.and_then(|name| self.defs.get(name)) {
					Some(def) => self.value_schema(def, depth + 1),
					None => ValueSchema::Any,
				}
			}
			_ => ValueSchema::Any,
		}
	}
}

impl LexiconSchema {
	/// The most characters a space type's `title` may hold.
	pub const SPACE_TITLE_MAX: usize = 64;

	/// A reference to the def `nsid` names.
	pub fn reference(nsid: impl Into<SmolStr>) -> Self {
		Self::Ref { r#ref: nsid.into() }
	}

	/// A string of `format`.
	pub fn string_format(format: Option<StringFormat>) -> Self {
		Self::String {
			format: format.map(|format| format.as_str().into()),
			known_values: Vec::new(),
		}
	}

	/// Unknown, described by `description`.
	pub fn unknown(description: impl Into<SmolStr>) -> Self {
		Self::Unknown {
			description: Some(description.into()),
		}
	}

	/// The `type` this schema is tagged by, as a lexicon spells it, ie
	/// `cid-link`.
	pub fn kind(&self) -> &'static str {
		match self {
			Self::Record { .. } => "record",
			Self::Object(_) => "object",
			Self::Null => "null",
			Self::Boolean => "boolean",
			Self::Integer { .. } => "integer",
			Self::String { .. } => "string",
			Self::Bytes => "bytes",
			Self::CidLink => "cid-link",
			Self::Blob => "blob",
			Self::Array { .. } => "array",
			Self::Ref { .. } => "ref",
			Self::Union { .. } => "union",
			Self::Unknown { .. } => "unknown",
			Self::Token { .. } => "token",
			Self::Space { .. } => "space",
		}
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
		match self {
			Self::Record { record, .. } => record.rewrite_nsids(rewrite)?,
			Self::Object(object) => object.rewrite_nsids(rewrite)?,
			Self::Array { items } => items.rewrite_nsids(rewrite)?,
			Self::Ref { r#ref } => rewrite_str(r#ref),
			Self::Union { refs, .. } => refs.iter_mut().for_each(rewrite_str),
			Self::Space { collections, .. } => {
				for collection in collections {
					if let Some(rewritten) = rewrite(collection.as_str()) {
						*collection = Nsid::parse(&rewritten)?;
					}
				}
			}
			Self::Null
			| Self::Boolean
			| Self::Integer { .. }
			| Self::String { .. }
			| Self::Bytes
			| Self::CidLink
			| Self::Blob
			| Self::Unknown { .. }
			| Self::Token { .. } => {}
		}
		Ok(())
	}
}

/// An object's properties: which must be present, which may be null, and
/// the schema of each. Any other key is allowed, so an object declaring none
/// is any object, which a named def holding a map is, since a def may not be
/// `unknown`.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct LexiconObject {
	/// What the object holds where its properties do not say, ie a map
	/// keyed by path.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub description: Option<SmolStr>,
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
