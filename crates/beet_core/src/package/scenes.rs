//! What a compiled scene carries and what its package says of it:
//! [`Imports`], the scene meta beside [`DocumentSchema`]; the [`SceneRef`]
//! and [`LoadSet`] its folder lists it with; the instance's [`LoadRoot`] and
//! [`Preload`]; and [`ReflectLazyReferences`], a type whose references are
//! lazy edges.
use crate::prelude::*;
use alloc::collections::BTreeMap;
use bevy::reflect::CreateTypeData;

/// `org.beet.core#imports`, on scene meta: every path this document references
/// through a [`DocPath`] in any component, package absolute with its
/// extension, and how it reaches each. Which of them are documents is the
/// package's business ([`LoadSet`]), so the meta stays a function of the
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
		entry.held |= edge.held;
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
	/// Whether what a component holds unbuilt ([`HoldChildren`]) instances it,
	/// ie a server island's content, so it renders later than this document
	/// and apart from it. An instance in a `<template>` is not held: it is one
	/// that is not [`rendered`](Self::rendered).
	#[serde(default, skip_serializing_if = "core::ops::Not::not")]
	#[reflect(@OnMissing::Zero)]
	pub held: bool,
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

/// Type data marking a type whose references load on their own schedule and
/// never as its document loads, ie a player building its document only where
/// a runtime plays it: each [`DocPath`] it holds is an
/// [`ImportKind::Lazy`] edge, out of every load set, so what the referenced
/// document needs never reaches the page holding the reference. Registered
/// as `#[reflect(LazyReferences)]`, or by
/// `app.register_type_data::<T, ReflectLazyReferences>()`. A
/// [frontmatter](ReflectFrontmatter) component's references are lazy without
/// it.
#[derive(Debug, Default, Clone, Copy)]
pub struct ReflectLazyReferences;

impl<T> CreateTypeData<T> for ReflectLazyReferences {
	fn create_type_data(_input: ()) -> Self { Self }
}

/// A scene record by content alone: what names it in a [`FolderRecord`], the
/// same bytes in whichever repo the folder is copied to.
#[derive(
	Debug, Clone, PartialEq, Eq, Hash, Reflect, Serialize, Deserialize,
)]
#[reflect(Serialize, Deserialize)]
pub struct SceneKey {
	/// The cid of the scene's body, the scene record's rkey and what a load
	/// set names it by.
	pub body: Cid,
	/// The scene record's cid, what a loader verifies a fetch against.
	pub cid: Cid,
}

impl SceneKey {
	/// The key of the scene record `record` names.
	///
	/// ## Errors
	/// Errors when the record's rkey is no cid.
	pub fn of(record: &StrongRef) -> Result<Self> {
		Self {
			body: Cid::parse(record.uri.rkey().as_str())?,
			cid: record.cid.clone(),
		}
		.xok()
	}

	/// The rkey the scene record lives at.
	pub fn rkey(&self) -> Rkey { Rkey::from(&self.body) }
}

/// A document of a compiled package: its content-keyed scene record, its
/// metadata, and the heads of the Automerge document it was
/// compiled from, empty when it was not one. Where the document stands in a
/// branch is said here, never on the scene record, which is content shared
/// by any number of branches and releases.
#[derive(Debug, Clone, PartialEq, Eq, Reflect, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
pub struct SceneRef {
	/// The scene record.
	pub record: SceneKey,
	/// The document's metadata, each frontmatter component of its scene record
	/// (its title, dates, order) keyed by def id, copied here so anything listing
	/// a package's documents, a router's pages or a file explorer, reads them
	/// all with its folders and fetches no scene. Empty for a document
	/// declaring none.
	#[serde(default, skip_serializing_if = "Map::is_empty")]
	#[reflect(@OnMissing::Zero)]
	pub meta: Map,
	/// The Automerge heads it was compiled at.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	#[reflect(@OnMissing::Zero)]
	pub heads: Vec<ChangeHash>,
	/// On a branch, the scene its patches resolve [`record`](Self::record)
	/// to, its [`Provenance`] naming that scene and each patch: what a
	/// release holds in the document's place. Absent where nothing patches
	/// the document, and on a release, whose scenes are already resolved.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub patched: Option<SceneKey>,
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
#[lexicon_def(def = "org.beet.scene#link")]
#[reflect(LexiconDef, Serialize, Deserialize)]
pub struct SceneLink {
	/// The scene record's address.
	pub uri: AtUri,
	/// The scene record's cid, the version linked.
	pub cid: Cid,
}

impl SceneLink {
	/// The scene `record` names as a publish holds it in `did`'s public repo.
	pub fn published(record: &SceneKey, did: Did) -> Self {
		Self {
			uri: AtUri::new(did, SceneRecord::COLLECTION, record.rkey()),
			cid: record.cid.clone(),
		}
	}

	/// The link as a member of an open union, its `$type` written.
	pub fn to_union(&self) -> Result<OpenUnion> {
		OpenUnion::new(Self::DEF, Value::from_serde(self)?)
	}

	/// The link `union` holds, `None` when it is another member.
	pub fn from_union(union: &OpenUnion) -> Option<Self> {
		(union.r#type() == &Self::DEF)
			.then(|| union.clone().into_serde().ok())
			.flatten()
	}
}

impl SceneRef {
	/// The document resolved, as a release holds it: its
	/// [`patched`](Self::patched) scene in its place where its branch patches
	/// it.
	pub fn resolved(self) -> Self {
		match self.patched {
			Some(patched) => Self {
				record: patched,
				patched: None,
				..self
			},
			None => self,
		}
	}
}

/// One document's load set: everything one round trip fetches when the
/// document is a load root, its closure through eager and preload
/// [`Imports`] stopping at a lazy one, whose target fetches its own set when
/// the instance activates.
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
	/// here needs a runtime in the tab, which one and how soon.
	#[serde(default, skip_serializing_if = "RuntimeNeed::is_never")]
	#[reflect(@OnMissing::Zero)]
	#[reflect(default)]
	pub need: RuntimeNeed,
}
