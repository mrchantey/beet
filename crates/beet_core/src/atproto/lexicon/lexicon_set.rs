//! [`LexiconSet`]: lexicons generated from the types they describe.
use super::lexicon_lowering::Lowering;
use crate::prelude::*;
use bevy::reflect::TypeInfo;
use bevy::reflect::Typed;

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
/// Each struct reached gets a def of its own beside the def reaching it, and
/// a field refers to it, since an object's property is never an object written
/// in place: a named one by its name, `org.beet.core#sceneRef`, an unnamed
/// group by the path of its field, `org.beet.site.logo#framing`. What the
/// language has no word for, a label, a step, a float's bounds, is added as a
/// [`LexiconShape`], which also describes a field no lexicon type holds, left
/// out of its object's properties.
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
	/// Errors when the name is declared already as something else, two shapes
	/// of one name in one lexicon.
	pub fn insert(&mut self, def: &DefId, schema: LexiconSchema) -> Result {
		let id = def.lexicon();
		let name = def.name();
		let doc = self
			.docs
			.entry(id.as_str().into())
			.or_insert_with(|| LexiconDoc::new(id));
		match doc.defs.get(name) {
			Some(existing) if *existing != schema => bevybail!(
				"`{def}` is published already as another shape of the \
				 package: rename one, or offer the document of one under a \
				 name of its own with `<SchemaDef>`"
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

	/// Declare `T`'s def at its [`LexiconDef::DEF`], and every struct it
	/// reaches beside it.
	pub fn insert_type<T: LexiconDef + Typed>(&mut self) -> Result {
		self.insert_value_schema(&T::DEF, &ValueSchema::of::<T>())
	}

	/// Declare `def` as the lexicon form of `schema`, and every struct it
	/// reaches beside it.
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
		self.insert(
			&T::COLLECTION.main(),
			LexiconKind::Record {
				key: T::KEY.into(),
				record: Box::new(LexiconKind::Object(object).into()),
			}
			.into(),
		)
	}

	/// Declare the record collection `collection`, keyed by `key` (a
	/// lexicon's key kind, `any`, `tid` or `literal:self`), its record the
	/// object `fields` lowers to and its description theirs: a package's
	/// declared collection ([`Collections::lexicons`]).
	///
	/// # Errors
	/// Errors when `fields` is no struct, names a document not read into it,
	/// or holds two groups that would share a def.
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
			Lowering::new(self, &def).record(fields).map_err(|err| {
				bevyhow!("`{collection}` has no lexicon form: {err}")
			})?;
		self.insert(&def, LexiconSchema {
			description: fields.description.clone(),
			..LexiconKind::Record {
				key: key.into(),
				record: Box::new(record),
			}
			.into()
		})
	}

	/// Each lexicon's descriptions shortened to a summary
	/// ([`LexiconDoc::summarize`]), for a set generated from Rust types.
	pub fn summarized(mut self) -> Self {
		for doc in self.docs.values_mut() {
			doc.summarize();
		}
		self
	}

	/// Keep each def of the lexicons `published` that this set declares the
	/// lexicon of and not the def: one published is never withdrawn, since a
	/// stranger's lexicon may refer to it.
	pub fn keep_defs(
		&mut self,
		published: impl IntoIterator<Item = LexiconDoc>,
	) {
		for before in published {
			let Some(doc) = self.docs.get_mut(before.id.as_str()) else {
				continue;
			};
			for (name, def) in before.defs {
				doc.defs.entry(name).or_insert(def);
			}
		}
	}

	/// The set with only the lexicons `keep` answers for.
	pub fn retain(mut self, keep: impl Fn(&Nsid) -> bool) -> Self {
		self.docs.retain(|_, doc| keep(&doc.id));
		self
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
