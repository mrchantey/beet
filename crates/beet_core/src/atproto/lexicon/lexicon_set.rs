//! [`LexiconSet`]: lexicons generated from the types they describe.
use crate::prelude::*;
use bevy::reflect::TypeInfo;
use bevy::reflect::Typed;
use heck::ToLowerCamelCase;

/// A record type whose lexicon is generated from its components: the kind of
/// rkey it is stored at and each component its record def names. A beet
/// record's components are its keys, so its record def names each by def id
/// and refers to the component's own def.
pub trait LexiconRecord: AtprotoRecord {
	/// The kind of rkey a record is stored at: `tid`, `nsid`, `any` or
	/// `literal:<key>`.
	const KEY: &'static str;

	/// Every component the record def names, its identity components first.
	fn components() -> Vec<LexiconComponent>;
}

/// One component a [`LexiconRecord`] names: its NSID, its type, and whether
/// every record carries it.
#[derive(Debug, Clone)]
pub struct LexiconComponent {
	/// The key the component is stored under, its [`LexiconDef::DEF`].
	pub def: DefId,
	/// The component's type, whose serialized form its def describes.
	pub type_info: &'static TypeInfo,
	/// Whether every record carries it: its identity components.
	pub required: bool,
}

impl LexiconComponent {
	/// The component `T`, required or not.
	pub fn of<T: LexiconDef + Typed>(required: bool) -> Self {
		Self {
			def: T::DEF,
			type_info: T::type_info(),
			required,
		}
	}
}

/// Lexicons generated from the types they describe, keyed by id: a record
/// collection's from its [`LexiconRecord`], a component's or any other def's
/// from the [`ValueSchema`] its type reflects, which is the one
/// interpretation of a type's serialized form.
///
/// Each named type reached gets a def of its own beside the def reaching it,
/// `org.beet.core#sceneRef`, and a field refers to it, since an object's
/// property is never an object written in place. What the lexicon language
/// cannot say is `unknown` where a property, a map of string keys the common
/// case, and an object declaring no property where a def, which may never be
/// `unknown`: legible to beet, opaque to a code generator. An enum of unit
/// variants is a string with its variants as known values, and one of
/// payloads, externally tagged, is an object, while a tuple or an enum
/// mixing the two has no form and refuses the generation.
///
/// ```
/// # use beet_core::prelude::*;
/// let mut set = LexiconSet::default();
/// set.insert_type::<Provenance>().unwrap();
/// set.def("org.beet.core#provenance").xpect_some();
/// ```
#[derive(Debug, Default, Clone, PartialEq)]
pub struct LexiconSet {
	/// Each lexicon by id.
	docs: BTreeMap<SmolStr, LexiconDoc>,
}

impl LexiconSet {
	/// Every lexicon, by id.
	pub fn docs(&self) -> impl Iterator<Item = &LexiconDoc> {
		self.docs.values()
	}

	/// The lexicon `id`.
	pub fn get(&self, id: &str) -> Option<&LexiconDoc> { self.docs.get(id) }

	/// The def `def` names, `<id>#<name>` or a bare `<id>`'s `main`.
	pub fn def(&self, def: &str) -> Option<&LexiconSchema> {
		let (id, name) = def.split_once('#').unwrap_or((def, LexiconDoc::MAIN));
		self.docs.get(id)?.defs.get(name)
	}

	/// Declare `def` as `schema`.
	///
	/// # Errors
	/// Errors when the name is declared already as something else, two types
	/// lowering to one def, ie two structs of one name in one lexicon.
	pub fn insert(&mut self, def: &DefId, schema: LexiconSchema) -> Result {
		let id = def.lexicon();
		let name = def.name();
		let doc = self
			.docs
			.entry(id.as_str().into())
			.or_insert_with(|| LexiconDoc::new(id));
		match doc.defs.get(name) {
			Some(existing) if *existing != schema => bevybail!(
				"`{def}` is declared twice, as two different defs: two types \
				 of one name lower to it"
			),
			_ => {
				doc.defs.insert(name.into(), schema);
			}
		}
		Ok(())
	}

	/// Declare every def of `doc`, a lexicon as its authority publishes it,
	/// each reference within it (`#grant`) named in full.
	///
	/// # Errors
	/// Errors as [`insert`](Self::insert) does.
	pub fn insert_doc(&mut self, mut doc: LexiconDoc) -> Result {
		let id = doc.id.clone();
		doc.rewrite_nsids(&|nsid| {
			nsid.starts_with('#').then(|| format!("{id}{nsid}"))
		})?;
		for (name, schema) in doc.defs {
			let def = match name.as_str() {
				LexiconDoc::MAIN => id.main(),
				name => DefId::parse(&format!("{id}#{name}"))?,
			};
			self.insert(&def, schema)?;
		}
		Ok(())
	}

	/// Declare `T`'s def at its [`LexiconDef::DEF`], and every named type it
	/// reaches beside it.
	pub fn insert_type<T: LexiconDef + Typed>(&mut self) -> Result {
		self.insert_value_schema(&T::DEF, &ValueSchema::of::<T>())
	}

	/// Declare `def` as the lexicon form of `schema`, and every named type
	/// it reaches beside it.
	pub fn insert_value_schema(
		&mut self,
		def: &DefId,
		schema: &ValueSchema,
	) -> Result {
		let lowered = Lowering::new(self, def)
			.def(schema)
			.map_err(|err| bevyhow!("`{def}` has no lexicon form: {err}"))?;
		self.insert(def, lowered)
	}

	/// Declare the record collection `T`: its record def at
	/// [`AtprotoRecord::COLLECTION`]'s main, naming each component by def id,
	/// and each
	/// component's own def.
	pub fn insert_record<T: LexiconRecord>(&mut self) -> Result {
		let mut object = LexiconObject::default();
		for component in T::components() {
			self.insert_value_schema(
				&component.def,
				&ValueSchema::from_type_info(component.type_info),
			)?;
			let key = SmolStr::from(component.def.as_str());
			if component.required {
				object.required.push(key.clone());
			}
			object
				.properties
				.insert(key.clone(), LexiconSchema::reference(key));
		}
		self.insert(&T::COLLECTION.main(), LexiconSchema::Record {
			description: None,
			key: T::KEY.into(),
			record: Box::new(LexiconSchema::Object(object)),
		})
	}

	/// Declare the record collection `collection`, keyed by `key` (a
	/// lexicon's key kind, `any`, `tid` or `literal:self`), its record the
	/// object `fields` lowers to and its description theirs: a package's
	/// declared collection ([`Collections::lexicons`]).
	///
	/// # Errors
	/// Errors when `fields` is no struct, or a field has no lexicon form.
	pub fn insert_collection(
		&mut self,
		collection: &Nsid,
		key: &str,
		fields: &ValueSchema,
	) -> Result {
		let def = collection.main();
		let ValueSchema::Struct(fields) = fields else {
			bevybail!("the record of `{collection}` is no object");
		};
		let record =
			Lowering::new(self, &def).object(fields).map_err(|err| {
				bevyhow!("`{collection}` has no lexicon form: {err}")
			})?;
		self.insert(&def, LexiconSchema::Record {
			description: fields.description.clone(),
			key: key.into(),
			record: Box::new(record),
		})
	}

	/// The set with every NSID under the authority `from` moved under `to`,
	/// `org.beet` to `org.beet.beetmania`, each id, ref and record key: the
	/// same lexicons published under another authority, ie a rehearsal's.
	pub fn under_authority(self, from: &str, to: &str) -> Result<Self> {
		let prefix = format!("{from}.");
		let rewrite = |nsid: &str| -> Option<String> {
			nsid.strip_prefix(&prefix)
				.map(|rest| format!("{to}.{rest}"))
		};
		let mut docs = BTreeMap::default();
		for (_, mut doc) in self.docs {
			doc.rewrite_nsids(&rewrite)?;
			docs.insert(SmolStr::from(doc.id.as_str()), doc);
		}
		Self { docs }.xok()
	}

	/// The `_lexicon` record each lexicon resolves through, once each, ie
	/// `_lexicon.beet.org`.
	pub fn lexicon_records(&self) -> Vec<String> {
		self.docs
			.values()
			.map(|doc| doc.id.lexicon_record())
			.collect::<BTreeSet<_>>()
			.into_iter()
			.collect()
	}
}

/// One def being lowered: the set it declares the named types it reaches
/// into, and the lexicon they join.
struct Lowering<'a> {
	set: &'a mut LexiconSet,
	/// The lexicon a named type reached joins, the def's own.
	lexicon: Nsid,
	/// The named types being lowered, so a recursive one refers to itself.
	visiting: Vec<SmolStr>,
}

impl<'a> Lowering<'a> {
	fn new(set: &'a mut LexiconSet, def: &DefId) -> Self {
		Self {
			set,
			lexicon: def.lexicon(),
			visiting: Vec::new(),
		}
	}

	/// The def `schema` is declared as, never a `ref`, `union` or
	/// `unknown`, which a named def may not be: a struct is an object, a map
	/// an object declaring no property, a protocol reference the def it
	/// names written in place.
	fn def(&mut self, schema: &ValueSchema) -> Result<LexiconSchema> {
		match schema {
			ValueSchema::Struct(schema) => self.object(schema),
			ValueSchema::Map(_) | ValueSchema::Any => {
				let described = self.property(schema)?.0;
				LexiconSchema::Object(LexiconObject {
					description: match described {
						LexiconSchema::Unknown { description } => description,
						_ => None,
					},
					..default()
				})
				.xok()
			}
			ValueSchema::Ref(SchemaRef::Name(name))
				if name.as_str() == StrongRef::DEF.as_str() =>
			{
				self.def(&StrongRef::wire_schema())
			}
			ValueSchema::Enum(schema) if Self::is_payload_enum(schema) => {
				LexiconSchema::Object(LexiconObject {
					description: Some(Self::enum_description(schema).into()),
					..default()
				})
				.xok()
			}
			schema => match self.property(schema)?.0 {
				LexiconSchema::Ref { r#ref } => bevybail!(
					"it refers to `{ref}`, and a def may not be a reference"
				),
				def => def.xok(),
			},
		}
	}

	/// The schema of a property holding `schema`, and whether it may hold
	/// null.
	fn property(
		&mut self,
		schema: &ValueSchema,
	) -> Result<(LexiconSchema, bool)> {
		let schema = match schema {
			ValueSchema::Optional(inner) => {
				return (self.property(inner)?.0, true).xok();
			}
			ValueSchema::Any => LexiconSchema::Unknown { description: None },
			ValueSchema::Null => LexiconSchema::Null,
			ValueSchema::Bool(_) => LexiconSchema::Boolean,
			ValueSchema::I64(schema) => LexiconSchema::Integer {
				minimum: schema.constraints.iter().find_map(|constraint| {
					match constraint {
						I64Constraint::Min(min) => Some(min.value),
						_ => None,
					}
				}),
				maximum: schema.constraints.iter().find_map(|constraint| {
					match constraint {
						I64Constraint::Max(max) => Some(max.value),
						_ => None,
					}
				}),
			},
			ValueSchema::U64(schema) => LexiconSchema::Integer {
				minimum: schema
					.constraints
					.iter()
					.find_map(|constraint| match constraint {
						U64Constraint::Min(min) => {
							i64::try_from(min.value).ok()
						}
						_ => None,
					})
					.or(Some(0)),
				// a bound past `i64` bounds nothing the data model holds
				maximum: schema.constraints.iter().find_map(|constraint| {
					match constraint {
						U64Constraint::Max(max) => {
							i64::try_from(max.value).ok()
						}
						_ => None,
					}
				}),
			},
			// the data model has no float, so one crosses as its own def
			ValueSchema::F64(_) => {
				LexiconSchema::reference(AtprotoValue::FLOAT.as_str())
			}
			ValueSchema::String(schema) => {
				LexiconSchema::string_format(schema.format())
			}
			ValueSchema::Bytes(_) => LexiconSchema::Bytes,
			// an entity reference crosses as its target's key
			ValueSchema::Entity(_) => LexiconSchema::string_format(None),
			ValueSchema::Struct(schema) => match &schema.name {
				Some(name) => self.named(name, schema)?,
				None => LexiconSchema::Unknown { description: None },
			},
			ValueSchema::List(list) => LexiconSchema::Array {
				items: Box::new(self.property(&list.item)?.0),
			},
			ValueSchema::Map(MapSchema::Uniform { value }) => {
				let value = self.property(value)?.0;
				LexiconSchema::unknown(format!(
					"A map of string keys to {}.",
					Self::describe(&value)
				))
			}
			ValueSchema::Map(MapSchema::Keyed) => LexiconSchema::unknown(
				"A map of component keys to their values.",
			),
			ValueSchema::Enum(schema) => {
				if schema
					.variants
					.iter()
					.all(|variant| variant.payload.is_none())
				{
					LexiconSchema::String {
						format: None,
						known_values: schema
							.variants
							.iter()
							.map(|variant| variant.name.clone())
							.collect(),
					}
				} else if Self::is_payload_enum(schema) {
					LexiconSchema::unknown(Self::enum_description(schema))
				} else {
					bevybail!(
						"`{}` mixes unit variants, written as strings, with \
						 payload variants, written as objects",
						schema.name.as_deref().unwrap_or("an enum")
					)
				}
			}
			ValueSchema::Tuple(schema) => bevybail!(
				"`{}` is a tuple, written as an array of mixed items",
				schema.name.as_deref().unwrap_or("a tuple")
			),
			ValueSchema::Ref(SchemaRef::Name(name)) => {
				if name.as_str() == BlobRef::DEF.as_str() {
					LexiconSchema::Blob
				} else {
					LexiconSchema::reference(self.def_name(name))
				}
			}
			// a recursive type, by its own def id
			ValueSchema::Ref(SchemaRef::Def(def)) => {
				LexiconSchema::reference(def.as_str())
			}
			ValueSchema::Ref(_) => LexiconSchema::Unknown { description: None },
		};
		(schema, false).xok()
	}

	/// A reference to the def a named struct is declared as in this
	/// lexicon, declaring it the first time it is reached.
	fn named(
		&mut self,
		name: &SmolStr,
		schema: &StructSchema,
	) -> Result<LexiconSchema> {
		let nsid = self.def_name(name);
		if !self.visiting.contains(name) {
			self.visiting.push(name.clone());
			let object = self.object(schema)?;
			self.visiting.pop();
			self.set.insert(&DefId::parse(&nsid)?, object)?;
		}
		LexiconSchema::reference(nsid).xok()
	}

	/// A struct's fields as an object: required unless optional or read
	/// with a zero when absent, nullable where optional.
	fn object(&mut self, schema: &StructSchema) -> Result<LexiconSchema> {
		let mut object = LexiconObject::default();
		for field in &schema.fields {
			let (property, nullable) = self
				.property(&field.schema)
				.map_err(|err| bevyhow!("field `{}`: {err}", field.key))?;
			if field.required && !nullable {
				object.required.push(field.key.clone());
			}
			if nullable {
				object.nullable.push(field.key.clone());
			}
			object.properties.insert(field.key.clone(), property);
		}
		LexiconSchema::Object(object).xok()
	}

	/// The def a type named `name` lowers to: its own where `name` is a def
	/// id, a reflected type's name, else an authored name's def in this
	/// lexicon, ie `org.beet.core#sceneRef`.
	fn def_name(&self, name: &str) -> String {
		match DefId::parse(name) {
			Ok(def) => def.as_str().to_string(),
			_ => format!("{}#{}", self.lexicon, name.to_lower_camel_case()),
		}
	}

	/// Whether every variant carries a payload, so each is written as an
	/// object keyed by its name.
	fn is_payload_enum(schema: &EnumSchema) -> bool {
		schema
			.variants
			.iter()
			.all(|variant| variant.payload.is_some())
	}

	/// What a property of a payload enum holds: one key naming its variant.
	fn enum_description(schema: &EnumSchema) -> String {
		format!(
			"One key naming the variant, one of {}, holding its payload.",
			schema
				.variants
				.iter()
				.map(|variant| format!("`{}`", variant.name))
				.collect::<Vec<_>>()
				.join(", ")
		)
	}

	/// How a map's description names what its values hold.
	fn describe(schema: &LexiconSchema) -> String {
		match schema {
			LexiconSchema::Ref { r#ref } => format!("`{ref}`"),
			LexiconSchema::String {
				format: Some(format),
				..
			} => format!("`{format}` strings"),
			LexiconSchema::String { .. } => "strings".into(),
			LexiconSchema::Integer { .. } => "integers".into(),
			LexiconSchema::Boolean => "booleans".into(),
			LexiconSchema::Array { items } => {
				format!("arrays of {}", Self::describe(items))
			}
			LexiconSchema::Blob => "blobs".into(),
			_ => "objects".into(),
		}
	}
}
