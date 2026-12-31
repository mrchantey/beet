//! One document as a store holds it, [`DocumentRecord`], as code reads it,
//! [`LoadedDocument`], and what was too large for its row, [`Spilled`].
use crate::prelude::*;
use alloc::collections::BTreeMap;
use bytes::Bytes;
use variadics_please::all_tuples;

/// `org.beet.document`: a document's components keyed by def id, the row
/// every doc store keeps one as, whatever backs it. Its key is its path, so it
/// names neither its place nor its kind.
///
/// A component a binary does not know is held as stored and written back
/// untouched. One too large for the row is [`Spilled`] to a blob the row
/// names, which [`get`](Self::get) says and a doc store reads.
///
/// ```
/// # use beet_core::prelude::*;
/// let record = DocumentRecord::default()
/// 	.with(&Provenance::default())
/// 	.unwrap();
/// record.get::<Provenance>().unwrap().xpect_eq(Provenance::default());
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "EntityBodyRecord", into = "EntityBodyRecord")]
pub struct DocumentRecord(EntityBodyRecord);

impl AtprotoRecord for DocumentRecord {
	const COLLECTION: Nsid = nsid!("org.beet.document");
}

impl LexiconRecord for DocumentRecord {
	const KEY: &'static str = "any";
	fn components() -> Vec<LexiconComponent> {
		vec![
			LexiconComponent::of::<Spilled>(false),
			LexiconComponent::of::<SpilledRefs>(false),
		]
	}
}

impl Default for DocumentRecord {
	fn default() -> Self { Self(EntityBodyRecord::new(Self::COLLECTION)) }
}

impl TryFrom<EntityBodyRecord> for DocumentRecord {
	type Error = BevyError;
	fn try_from(body: EntityBodyRecord) -> Result<Self> {
		match body.collection() == &Self::COLLECTION {
			true => Self(body).xok(),
			false => bevybail!(
				"a document is a record of `{}`, not `{}`",
				Self::COLLECTION,
				body.collection()
			),
		}
	}
}

impl From<DocumentRecord> for EntityBodyRecord {
	fn from(record: DocumentRecord) -> Self { record.0 }
}

/// `org.beet.core#spilled`, on a [`DocumentRecord`]: each component too large
/// for the row, by def id, and the blob holding it. Naming the blobs is what
/// makes a PDS retain them.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Deref,
	DerefMut,
	Component,
	Reflect,
	LexiconDef,
	Serialize,
	Deserialize,
)]
#[reflect(Component, Default, LexiconDef, Serialize, Deserialize)]
pub struct Spilled(pub BTreeMap<DefId, BlobRef>);

/// `org.beet.core#spilledRefs`, beside a [`Spilled`]: the blobs named within
/// each spilled component, by the component's def id, ie a scene body's
/// pictures. The row so names every blob the document needs, whether a PDS, a
/// backup or a sweep is reading it.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Deref,
	DerefMut,
	Component,
	Reflect,
	LexiconDef,
	Serialize,
	Deserialize,
)]
#[reflect(Component, Default, LexiconDef, Serialize, Deserialize)]
pub struct SpilledRefs(pub BTreeMap<DefId, Vec<BlobRef>>);

/// A blob a document names and its bytes, on their way to be kept: a file one
/// of its components holds, or a component itself
/// ([`DocumentRecord::spill`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentBlob {
	/// What the document names them by.
	pub blob: BlobRef,
	/// The bytes.
	pub bytes: Bytes,
}

impl DocumentRecord {
	/// The most bytes of json a document holds in its row before its largest
	/// components spill: a page of fifty stays within a few megabytes, and a
	/// row well beneath what any table store takes.
	pub const INLINE_MAX: usize = 64 * 1024;

	/// Every component held in the row itself, by def id, [`Spilled`] and
	/// [`SpilledRefs`] among them.
	pub fn components(&self) -> impl Iterator<Item = (&DefId, &AtprotoValue)> {
		self.0.components()
	}

	/// The def id of every component of the document, in its row or spilled.
	pub fn defs(&self) -> Result<Vec<DefId>> {
		let mut defs = self
			.components()
			.map(|(def, _)| def.clone())
			.filter(|def| ![Spilled::DEF, SpilledRefs::DEF].contains(def))
			.chain(self.spilled()?.0.into_keys())
			.collect::<Vec<_>>();
		defs.sort();
		defs.xok()
	}

	/// Whether the document holds the component `def`, spilled or not.
	pub fn contains(&self, def: &DefId) -> Result<bool> {
		(self.0.contains(def) || self.spilled()?.contains_key(def)).xok()
	}

	/// What has spilled.
	pub fn spilled(&self) -> Result<Spilled> {
		self.0.try_get::<Spilled>()?.unwrap_or_default().xok()
	}

	/// The blobs what has spilled names itself.
	pub fn spilled_refs(&self) -> Result<SpilledRefs> {
		self.0.try_get::<SpilledRefs>()?.unwrap_or_default().xok()
	}

	/// The component `def` as stored in the row, `None` where it is absent or
	/// spilled.
	pub fn get_value(&self, def: &DefId) -> Option<&AtprotoValue> {
		self.0.get_value(def)
	}

	/// The `T` this holds.
	///
	/// ## Errors
	/// Errors where it is absent, spilled or does not read as a `T`.
	pub fn get<T: LexiconDef + DeserializeOwned>(&self) -> Result<T> {
		self.try_get()?
			.ok_or_else(|| bevyhow!("the document holds no `{}`", T::DEF))
	}

	/// The `T` this holds, `None` where it has none.
	///
	/// ## Errors
	/// Errors where it is spilled or does not read as a `T`.
	pub fn try_get<T: LexiconDef + DeserializeOwned>(
		&self,
	) -> Result<Option<T>> {
		match self.0.try_get::<T>()? {
			Some(component) => component.xsome().xok(),
			None if self.spilled()?.contains_key(&T::DEF) => bevybail!(
				"`{}` is kept in a blob: read it through the document's store",
				T::DEF
			),
			None => None.xok(),
		}
	}

	/// Store `component`, replacing any of its type, spilled or not.
	pub fn insert<T: LexiconDef + Serialize>(
		&mut self,
		component: &T,
	) -> Result {
		self.insert_value(T::DEF, AtprotoValue::from_serde(component)?)
	}

	/// This document with `component`.
	pub fn with<T: LexiconDef + Serialize>(
		mut self,
		component: &T,
	) -> Result<Self> {
		self.insert(component)?;
		self.xok()
	}

	/// Store `value` as the component `def`, replacing any there, spilled or
	/// not.
	pub fn insert_value(&mut self, def: DefId, value: AtprotoValue) -> Result {
		self.forget_spilled(&def)?;
		self.0.insert_value(def, value);
		OK
	}

	/// Remove the component `def`, spilled or not, answering whether it was
	/// there.
	pub fn remove(&mut self, def: &DefId) -> Result<bool> {
		let was_spilled = self.forget_spilled(def)?;
		(self.0.remove(def).is_some() || was_spilled).xok()
	}

	/// Stop naming the blob of `def`, answering whether one was named.
	fn forget_spilled(&mut self, def: &DefId) -> Result<bool> {
		let mut spilled = self.spilled()?;
		if spilled.remove(def).is_none() {
			return false.xok();
		}
		let mut refs = self.spilled_refs()?;
		refs.remove(def);
		self.set_spilled(spilled, refs)?;
		true.xok()
	}

	fn set_spilled(&mut self, spilled: Spilled, refs: SpilledRefs) -> Result {
		self.0.remove(&Spilled::DEF);
		self.0.remove(&SpilledRefs::DEF);
		if !spilled.is_empty() {
			self.0.insert(&spilled)?;
		}
		if !refs.is_empty() {
			self.0.insert(&refs)?;
		}
		OK
	}

	/// Move into blobs what the row cannot hold, answering each for its
	/// caller to keep before it writes the row: every scene body, whose
	/// entities stand in an order a record does not keep, then the largest
	/// component until the rest is within [`INLINE_MAX`](Self::INLINE_MAX).
	/// Neither its [`DocMeta`], which every listing reads, nor one `kept`, ie
	/// one an index reads, ever moves, even where that leaves the row larger.
	pub fn spill(
		&mut self,
		kept: impl Fn(&DefId) -> bool,
	) -> Result<Vec<DocumentBlob>> {
		let mut blobs = Vec::new();
		let mut spilled = self.spilled()?;
		let mut refs = self.spilled_refs()?;
		let mut sizes = self
			.0
			.components()
			.map(|(def, value)| (value.to_json_string().len(), def.clone()))
			.collect::<Vec<_>>();
		// the smallest first, so the largest is popped
		sizes.sort();
		let mut size = sizes.iter().map(|(size, _)| size).sum::<usize>();
		let scene = SceneBody::DEF;
		let is_kept = |def: &DefId| {
			[Spilled::DEF, SpilledRefs::DEF, DocMeta::DEF].contains(def)
				|| kept(def)
		};
		let scenes = sizes.iter().position(|(_, def)| def == &scene);
		let mut next = scenes.map(|index| sizes.remove(index));
		loop {
			let Some((bytes, def)) = next.take().or_else(|| {
				(size > Self::INLINE_MAX).then(|| sizes.pop()).flatten()
			}) else {
				break;
			};
			if is_kept(&def) {
				continue;
			}
			let Some(value) = self.0.remove(&def) else {
				continue;
			};
			let named = value.blob_refs();
			if !named.is_empty() {
				refs.insert(def.clone(), named);
			}
			let blob = DocumentBlob::spilled(&def, value)?;
			size -= bytes;
			spilled.insert(def, blob.blob.clone());
			blobs.push(blob);
		}
		if !blobs.is_empty() {
			self.set_spilled(spilled, refs)?;
		}
		blobs.xok()
	}

	/// Put the component `def` back in the row from the `bytes` of the blob
	/// it spilled to.
	///
	/// ## Errors
	/// Errors where the document names no blob for it, or the bytes are not
	/// what one holds.
	pub fn unspill(&mut self, def: &DefId, bytes: &[u8]) -> Result {
		let Some(blob) = self.spilled()?.remove(def) else {
			bevybail!("the document keeps no `{def}` in a blob");
		};
		let value = blob.read_spilled(def, bytes)?;
		self.insert_value(def.clone(), value)
	}
}

impl DocumentBlob {
	/// The blob `bytes` are, named as a `media_type`.
	pub fn new(bytes: impl Into<Bytes>, media_type: MediaType) -> Self {
		let bytes = bytes.into();
		Self {
			blob: BlobRef::of(&bytes, media_type),
			bytes,
		}
	}

	/// The blob holding the component `def`: a string as text any tool reads,
	/// a scene body as the compiler writes one, so the two share a blob, and
	/// anything else as postcard.
	fn spilled(def: &DefId, value: AtprotoValue) -> Result<Self> {
		let (bytes, media_type) = match value.decode() {
			Value::Str(text) => (text.as_bytes().to_vec(), MediaType::Text),
			value if def == &SceneBody::DEF => SceneBody::from_value(value)?
				.to_bytes(MediaType::Postcard)?
				.xmap(|media| (media.bytes().to_vec(), MediaType::Postcard)),
			value => {
				(MediaType::Postcard.serialize(&value)?, MediaType::Postcard)
			}
		};
		Self::new(bytes, media_type).xok()
	}
}

impl BlobRef {
	/// The component `def` the `bytes` of this blob hold, see
	/// [`DocumentRecord::spill`].
	fn read_spilled(&self, def: &DefId, bytes: &[u8]) -> Result<AtprotoValue> {
		match &self.mime_type {
			MediaType::Text => Value::Str(core::str::from_utf8(bytes)?.into()),
			_ if def == &SceneBody::DEF => MediaType::Postcard
				.deserialize::<SceneBody>(bytes)?
				.to_value()?,
			_ => MediaType::Postcard.deserialize::<Value>(bytes)?,
		}
		.xmap(AtprotoValue::try_from)
	}
}

/// A document in memory: its path, the version read, the `T` its reader
/// asked for, decoded once and reached by dereferencing, and everything else
/// it holds, decoded as asked for.
///
/// `T` is one component, an [`Option`] of one the document may lack, a tuple
/// of either, or nothing. One that does not decode fails the load, and any
/// other fails its own [`get`](Self::get).
///
/// ```
/// # use beet_core::prelude::*;
/// let record = DocumentRecord::default()
/// 	.with(&Provenance::default())
/// 	.unwrap();
/// let document = LoadedDocument::<Provenance>::new(
/// 	fwd_path!("notes/first"),
/// 	Cid::new(Cid::DAG_CBOR, b"first"),
/// 	record,
/// )
/// .unwrap();
/// document.sources.len().xpect_eq(0);
/// document.get::<BlobRef>().unwrap_err();
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct LoadedDocument<T = ()> {
	path: FwdPath,
	cid: Cid,
	meta: DocMeta,
	value: T,
	record: DocumentRecord,
	/// What the listing this is of leaves out, see
	/// [`with_unlisted`](LoadedDocument::with_unlisted).
	unlisted: Vec<DefId>,
}

impl<T> core::ops::Deref for LoadedDocument<T> {
	type Target = T;
	fn deref(&self) -> &T { &self.value }
}

impl<T: DocComponents> LoadedDocument<T> {
	/// The document at `path`, `cid` the version its store answered.
	///
	/// ## Errors
	/// Errors naming the path where the record does not hold a `T`, or a
	/// [`DocMeta`] that reads as one.
	pub fn new(
		path: FwdPath,
		cid: Cid,
		record: DocumentRecord,
	) -> Result<Self> {
		let read = || -> Result<(DocMeta, T)> {
			let meta = record.try_get::<DocMeta>()?.unwrap_or_default();
			let value = T::read(&record, &meta)?;
			(meta, value).xok()
		};
		let (meta, value) =
			read().map_err(|err| bevyhow!("the document `{path}`: {err}"))?;
		Self {
			path,
			cid,
			meta,
			value,
			record,
			unlisted: Vec::new(),
		}
		.xok()
	}
}

impl<T> LoadedDocument<T> {
	/// Its path, from the root of the store it was read through.
	pub fn path(&self) -> &FwdPath { &self.path }

	/// The version read, what a conditional write swaps on.
	pub fn cid(&self) -> &Cid { &self.cid }

	/// What it declares of itself, its title and authors among it, the
	/// default where it declares nothing.
	pub fn meta(&self) -> &DocMeta { &self.meta }

	/// The components asked for as it was loaded.
	pub fn value(&self) -> &T { &self.value }

	/// The components asked for as it was loaded, alone.
	pub fn into_value(self) -> T { self.value }

	/// This, of a listing that leaves out each of `defs` whether or not the
	/// document holds it, so an error says so and never that there is none.
	pub fn with_unlisted(mut self, defs: Vec<DefId>) -> Self {
		self.unlisted = defs;
		self
	}

	/// Everything its store answered of it, as stored: all it holds, but in a
	/// listing of a package's compiled documents, which answers their
	/// frontmatter alone.
	pub fn record(&self) -> &DocumentRecord { &self.record }

	/// Its components as stored, for an edit.
	pub fn into_record(self) -> DocumentRecord { self.record }

	/// The component `C`, decoded now, see [`DocumentRecord::get`].
	pub fn get<C: LexiconDef + DeserializeOwned>(&self) -> Result<C> {
		if self.unlisted.contains(&C::DEF) && !self.record.contains(&C::DEF)? {
			bevybail!(
				"the listing `{}` was read from leaves out `{}`: read it \
				 through the document's store",
				self.path,
				C::DEF
			);
		}
		self.record
			.get()
			.map_err(|err| bevyhow!("the document `{}`: {err}", self.path))
	}

	/// The same document read as holding a `U`.
	pub fn read_as<U: DocComponents>(self) -> Result<LoadedDocument<U>> {
		let unlisted = self.unlisted;
		LoadedDocument::<U>::new(self.path, self.cid, self.record)?
			.with_unlisted(unlisted)
			.xok()
	}
}

/// What a [`LoadedDocument`] decodes as it loads.
pub trait DocComponents: Sized {
	/// The components it reads, which a store fetches first where they
	/// [`Spilled`].
	fn defs() -> Vec<DefId>;
	/// Whether it reads every component there is, those [`defs`](Self::defs)
	/// cannot name included, so a store fetches whatever [`Spilled`]. One of
	/// those whose blob is gone is left spilled, where a missing one of
	/// [`defs`](Self::defs) is an error.
	fn reads_all() -> bool { false }
	/// Read it from `record`, nothing its [`defs`](Self::defs) name spilled,
	/// `meta` the document's [`DocMeta`], decoded already.
	fn read(record: &DocumentRecord, meta: &DocMeta) -> Result<Self>;
}

impl<T: LexiconDef + DeserializeOwned> DocComponents for T {
	fn defs() -> Vec<DefId> { vec![T::DEF] }
	fn read(record: &DocumentRecord, _: &DocMeta) -> Result<Self> {
		record.get()
	}
}

impl<T: LexiconDef + DeserializeOwned> DocComponents for Option<T> {
	fn defs() -> Vec<DefId> { vec![T::DEF] }
	fn read(record: &DocumentRecord, _: &DocMeta) -> Result<Self> {
		record.try_get()
	}
}

macro_rules! impl_doc_components_tuple {
	($($name:ident),*) => {
		impl<$($name: DocComponents),*> DocComponents for ($($name,)*) {
			fn defs() -> Vec<DefId> {
				#[allow(unused_mut)]
				let mut defs = Vec::new();
				$(defs.extend($name::defs());)*
				defs
			}
			fn reads_all() -> bool { false $(|| $name::reads_all())* }
			#[allow(clippy::unused_unit)]
			fn read(
				_record: &DocumentRecord,
				_meta: &DocMeta,
			) -> Result<Self> {
				Ok(($($name::read(_record, _meta)?,)*))
			}
		}
	};
}

all_tuples!(impl_doc_components_tuple, 0, 8, T);

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// What a document says in words.
	#[derive(
		Debug, Clone, PartialEq, Reflect, LexiconDef, Serialize, Deserialize,
	)]
	struct Words(String);

	/// How far along it is.
	#[derive(
		Debug, Clone, PartialEq, Reflect, LexiconDef, Serialize, Deserialize,
	)]
	struct Progress {
		done: f64,
		note: Option<String>,
	}

	/// A picture and what is said of it.
	#[derive(
		Debug, Clone, PartialEq, Reflect, LexiconDef, Serialize, Deserialize,
	)]
	struct Album {
		picture: BlobRef,
		caption: String,
	}

	fn words(len: usize) -> Words { Words("w".repeat(len)) }

	fn progress(len: usize) -> Progress {
		Progress {
			done: 0.5,
			note: Some("n".repeat(len)),
		}
	}

	/// The largest goes first and only until the rest fits, each back as it
	/// was, text as text.
	#[crate::test]
	fn spills_the_largest_until_it_fits() {
		let whole = DocumentRecord::default()
			.with(&words(50_000))
			.unwrap()
			.with(&progress(40_000))
			.unwrap()
			.with(&Provenance::default())
			.unwrap();
		let mut record = whole.clone();
		let blobs = record.spill(|_| false).unwrap();
		blobs.len().xpect_eq(1);
		blobs[0].blob.mime_type.clone().xpect_eq(MediaType::Text);
		blobs[0].bytes.len().xpect_eq(50_000);
		record.defs().unwrap().xpect_eq(whole.defs().unwrap());
		record
			.get::<Words>()
			.unwrap_err()
			.to_string()
			.xpect_contains("kept in a blob");
		record.get::<Progress>().unwrap().xpect_eq(progress(40_000));
		// nothing more to move
		record.spill(|_| false).unwrap().len().xpect_eq(0);
		record.unspill(&Words::DEF, &blobs[0].bytes).unwrap();
		record.xpect_eq(whole);
	}

	/// A component an index reads stays, whatever its size, and one beside it
	/// that is no string crosses with its floats.
	#[crate::test]
	fn never_spills_what_is_kept() {
		let whole = DocumentRecord::default()
			.with(&words(90_000))
			.unwrap()
			.with(&progress(10_000))
			.unwrap();
		let mut record = whole.clone();
		let blobs = record.spill(|def| def == &Words::DEF).unwrap();
		blobs.len().xpect_eq(1);
		blobs[0]
			.blob
			.mime_type
			.clone()
			.xpect_eq(MediaType::Postcard);
		record.get::<Words>().unwrap().xpect_eq(words(90_000));
		record.unspill(&Progress::DEF, &blobs[0].bytes).unwrap();
		record.xpect_eq(whole);
	}

	/// A scene body goes to the blob its compiled scene is, however small,
	/// its entities in the order they stood.
	#[crate::test]
	fn a_scene_body_is_the_blob_its_compile_writes() {
		let mut scene = SceneBody::root(default());
		for key in ["0/p.0", "0/h1.0", "0/p.1"] {
			scene
				.entities
				.insert(EntityKey::parse(key).unwrap(), default());
		}
		let mut record = DocumentRecord::default();
		record
			.insert_value(
				SceneBody::DEF,
				AtprotoValue::from_serde(&scene).unwrap(),
			)
			.unwrap();
		let blobs = record.spill(|_| false).unwrap();
		let compiled = scene.to_bytes(MediaType::Postcard).unwrap();
		blobs[0]
			.blob
			.xref()
			.xpect_eq(BlobRef::of(compiled.bytes(), MediaType::Postcard));
	}

	/// A blob named within a component is named by the row once the component
	/// has spilled, for as long as it stays so.
	#[crate::test]
	fn names_the_blobs_within_what_spilled() {
		let picture = BlobRef::of(b"a picture", MediaType::Png);
		let named = |record: &DocumentRecord| {
			AtprotoValue::from(EntityBodyRecord::from(record.clone()))
				.blob_refs()
				.contains(&picture)
		};
		let album = Album {
			picture: picture.clone(),
			caption: "w".repeat(90_000),
		};
		let mut record = DocumentRecord::default().with(&album).unwrap();
		let whole = record.clone();
		let blobs = record.spill(|_| false).unwrap();
		named(&record).xpect_true();
		record.defs().unwrap().xpect_eq(vec![Album::DEF]);
		record.unspill(&Album::DEF, &blobs[0].bytes).unwrap();
		record.clone().xpect_eq(whole);
		record.spill(|_| false).unwrap();
		record.remove(&Album::DEF).unwrap();
		record.xpect_eq(DocumentRecord::default());
	}

	/// Replacing or removing a component forgets the blob that held it.
	#[crate::test]
	fn an_edit_forgets_a_blob() {
		let mut record =
			DocumentRecord::default().with(&words(90_000)).unwrap();
		record.spill(|_| false).unwrap();
		let mut edited = record.clone();
		edited.insert(&words(3)).unwrap();
		edited.get::<Words>().unwrap().xpect_eq(words(3));
		edited.spilled().unwrap().len().xpect_eq(0);
		record.remove(&Words::DEF).unwrap().xpect_true();
		record.xpect_eq(DocumentRecord::default());
	}

	/// What was asked for is read as it loads, an optional one absent, and a
	/// component this binary has no type for is kept.
	#[crate::test]
	fn loads_what_it_is_asked_for() {
		let unknown = DefId::parse("com.example.shop#price").unwrap();
		let mut record = DocumentRecord::default().with(&words(3)).unwrap();
		record
			.insert_value(
				unknown.clone(),
				AtprotoValue::from_serde(&value!({ "cents": 5 })).unwrap(),
			)
			.unwrap();
		let cid = Cid::new(Cid::DAG_CBOR, b"document");
		let path = fwd_path!("notes/first");
		let document = LoadedDocument::<(Words, Option<Progress>)>::new(
			path.clone(),
			cid.clone(),
			record,
		)
		.unwrap();
		document.0.clone().xpect_eq(words(3));
		document.1.clone().xpect_none();
		document.record().get_value(&unknown).xpect_some();
		document
			.read_as::<Progress>()
			.unwrap_err()
			.to_string()
			.xpect_contains("`notes/first`");
	}
}
