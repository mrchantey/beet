//! What a compiled scene carries and what its package record says of it:
//! [`Imports`], the scene meta beside [`DocumentSchema`]; [`Scenes`], [`LoadSets`] and
//! [`Edits`], the package meta; and the instance's [`LoadRoot`] and
//! [`Preload`].
use crate::prelude::*;
use alloc::collections::BTreeMap;

/// `org.beet.core#imports`, on scene meta: every path this document references
/// through a [`DocPath`] in any component, package absolute with its
/// extension, and how it reaches each. Which of them are documents is the
/// package's business ([`LoadSets`]), so the meta stays a function of the
/// document alone. Written by the compiler, which finds every reference by its
/// type.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Component,
	Reflect,
	LexiconDef,
	Serialize,
	Deserialize,
)]
#[reflect(Component, Default, LexiconDef, Serialize, Deserialize)]
pub struct Imports(pub BTreeMap<FwdPath, ImportEdge>);

impl Imports {
	/// Record a reference to `path`, keeping the eagerest edge reaching it.
	pub fn insert(&mut self, path: FwdPath, edge: ImportEdge) {
		let entry = self.0.entry(path).or_insert(edge);
		entry.kind = entry.kind.min(edge.kind);
		entry.instance |= edge.instance;
		entry.rendered |= edge.rendered;
	}
}

/// How a document reaches one of its [`Imports`].
#[derive(
	Debug, Default, Clone, Copy, PartialEq, Eq, Reflect, Serialize, Deserialize,
)]
#[reflect(Default, Serialize, Deserialize)]
pub struct ImportEdge {
	/// The eagerest load edge reaching the path.
	pub kind: ImportKind,
	/// Whether an [`Instance`] names it, the edges a cycle is found through:
	/// activation is eager once a set has loaded, so a cycle of instances
	/// would never finish building.
	#[serde(default)]
	#[reflect(@OnMissing::Zero)]
	pub instance: bool,
	/// Whether an [`Instance`] outside every `<template>` names it, so it
	/// renders with this document rather than as a clone per instance: the edges
	/// what a document reads as it renders is found through.
	#[serde(default)]
	pub rendered: bool,
}

/// How an instance reaches its target, set by the components beside the
/// [`Instance`] on the instance; a reference held by any other component is
/// [`Eager`](Self::Eager). Ordered eagerest first.
#[derive(
	Debug,
	Default,
	Clone,
	Copy,
	PartialEq,
	Eq,
	PartialOrd,
	Ord,
	Reflect,
	Serialize,
	Deserialize,
)]
#[reflect(Default, Serialize, Deserialize)]
pub enum ImportKind {
	/// In this document's load set.
	#[default]
	Eager,
	/// [`LoadRoot`] with [`Preload`]: the target's own set, fetched in the
	/// parent's round trip.
	Preload,
	/// [`LoadRoot`]: the target's own set, fetched when the instance activates.
	Lazy,
}

/// On an instance beside its [`Instance`]: this instance is lazy, its target fetched
/// with its own load set when the instance activates. An edge, never the target's
/// meta, so one document can be a route in one place and inline in another.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct LoadRoot;

/// Beside [`LoadRoot`]: fetch the target's set in the parent's round trip.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct Preload;

/// `org.beet.core#scenes`, on a package record: every document of the
/// package, sub packages excluded, keyed by its path in `Files`.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Component,
	Reflect,
	LexiconDef,
	Serialize,
	Deserialize,
)]
#[reflect(Component, Default, LexiconDef, Serialize, Deserialize)]
pub struct Scenes(pub BTreeMap<FwdPath, SceneRef>);

/// A document of a package record or a release: its content-keyed scene
/// record, its metadata, and the heads of the Automerge document it was
/// compiled from, empty when it was not one. Where the document stands in a
/// branch is said here, never on the scene record, which is content shared
/// by any number of branches and releases.
#[derive(Debug, Clone, PartialEq, Eq, Reflect, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
pub struct SceneRef {
	/// The scene record as it was, what a loader verifies a fetch against.
	pub record: StrongRef,
	/// The document's metadata, each frontmatter component of its scene record
	/// (its title, dates, order) keyed by NSID, copied here so anything listing
	/// a package's documents, a router's pages or a file explorer, reads them
	/// all with the package record and fetches no scene. Empty for a document
	/// declaring none.
	#[serde(default, skip_serializing_if = "Map::is_empty")]
	#[reflect(@OnMissing::Zero)]
	pub meta: Map,
	/// The Automerge heads it was compiled at.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	#[reflect(@OnMissing::Zero)]
	pub heads: Vec<ChangeHash>,
}

/// `org.beet.scene#link`: one exact scene record, the member of a standard
/// site document's open `links` union naming the scene its post compiled
/// into, beside the post itself inline in its `content` (design item 101).
/// A strong ref under beet's own `$type`, so a reader of the union knows what
/// it points at.
///
/// ```json
/// {"$type":"org.beet.scene#link","uri":"at://did:plc:../org.beet.scene/bafkrei..","cid":"bafyrei.."}
/// ```
#[derive(
	Debug, Clone, PartialEq, Eq, Reflect, LexiconDef, Serialize, Deserialize,
)]
#[lexicon_def(nsid = "org.beet.scene#link")]
#[reflect(LexiconDef, Serialize, Deserialize)]
pub struct SceneLink {
	/// The scene record's address.
	pub uri: AtUri,
	/// The scene record's cid, the version linked.
	pub cid: Cid,
}

impl SceneLink {
	/// The copy of `record`, a scene record wherever it was compiled, that a
	/// publish puts in `did`'s public repo: the same rkey and the same cid,
	/// since a scene record is the same bytes wherever it lives.
	pub fn published(record: &StrongRef, did: Did) -> Self {
		Self {
			uri: AtUri::new(
				did,
				SceneRecord::COLLECTION,
				record.uri.rkey().clone(),
			),
			cid: record.cid.clone(),
		}
	}

	/// The link as a member of an open union, its `$type` written.
	pub fn to_union(&self) -> Result<OpenUnion> {
		OpenUnion::new(Self::NSID, Value::from_serde(self)?)
	}

	/// The link `union` holds, `None` when it is another member.
	pub fn from_union(union: &OpenUnion) -> Option<Self> {
		(union.r#type() == &Self::NSID)
			.then(|| union.clone().into_serde().ok())
			.flatten()
	}
}

impl SceneRef {
	/// The cid of the scene's body, the scene record's rkey and what a load
	/// set names it by.
	///
	/// ## Errors
	/// Errors when the record's rkey is no cid.
	pub fn body_cid(&self) -> Result<Cid> {
		Cid::parse(self.record.uri.rkey().as_str())
	}
}

/// `org.beet.core#loadSets`, on a package record: per document, everything
/// one round trip fetches when that document is a load root, its closure
/// through eager and preload [`Imports`] stopping at a lazy one, whose target
/// fetches its own set when the instance activates.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Component,
	Reflect,
	LexiconDef,
	Serialize,
	Deserialize,
)]
#[reflect(Component, Default, LexiconDef, Serialize, Deserialize)]
pub struct LoadSets(pub BTreeMap<FwdPath, LoadSet>);

/// One document's load set.
#[derive(
	Debug, Default, Clone, PartialEq, Eq, Reflect, Serialize, Deserialize,
)]
#[reflect(Default, Serialize, Deserialize)]
pub struct LoadSet {
	/// The scene body blobs, the document's own first.
	pub scenes: Vec<Cid>,
	/// The plain files reached.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	#[reflect(@OnMissing::Zero)]
	pub blobs: Vec<Cid>,
	/// The union of the members' [`RequireCfg`], checked against a runtime's
	/// registration before any body is fetched.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub requires: Option<SmolStr>,
	/// The eagerest [`RuntimeNeed`] of the members: whether a page rooted
	/// here needs a runtime in the tab, and how soon.
	#[serde(default, skip_serializing_if = "BootPolicy::is_never")]
	#[reflect(@OnMissing::Zero)]
	#[reflect(default)]
	pub boot: BootPolicy,
}

/// `org.beet.core#edits`, on a package record: each document whose scene is
/// an edit the user kept in front of its source, by path. An edit is the
/// user's version, so a compile keeps it in [`Scenes`] and [`LoadSets`]
/// whatever changed in the source, and records here what the source compiles
/// to now, which discarding the edit restores.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Component,
	Reflect,
	LexiconDef,
	Serialize,
	Deserialize,
)]
#[reflect(Component, Default, LexiconDef, Serialize, Deserialize)]
pub struct Edits(pub BTreeMap<FwdPath, Edit>);

/// One kept edit of [`Edits`].
#[derive(Debug, Clone, PartialEq, Eq, Reflect, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
pub struct Edit {
	/// The compiled scene the edit was first made from.
	pub edited_from: StrongRef,
	/// The scene the document's source compiles to now.
	pub compiled: SceneRef,
	/// Each instance the edit leaves failing, its own or another document's of
	/// it, naming the instance, the field and the edit's cid: written whatever the
	/// check finds, since renaming a field and its instances takes several edits.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	#[reflect(@OnMissing::Zero)]
	pub diagnostics: Vec<SmolStr>,
}

impl Edit {
	/// Whether the source changed under the edit since it was made, so the
	/// edit no longer shadows the scene it was made from.
	///
	/// ## Errors
	/// Errors when either record's rkey is no cid.
	pub fn source_moved(&self) -> Result<bool> {
		(Cid::parse(self.edited_from.uri.rkey().as_str())?
			!= self.compiled.body_cid()?)
		.xok()
	}

	/// What is said of an edit whose source moved under it, `edited` the
	/// edit's own scene: the document, the edit and what its source compiles
	/// to now.
	///
	/// ## Errors
	/// Errors when a record's rkey is no cid.
	pub fn moved(&self, path: &FwdPath, edited: &SceneRef) -> Result<String> {
		format!(
			"`{path}` changed under the edit kept in front of it: the edit is \
			 {}, its source now compiles to {}; discard the edit to take the \
			 source (`beet edits/discard`)",
			edited.body_cid()?,
			self.compiled.body_cid()?,
		)
		.xok()
	}
}
