//! [`PrefabCache`]: each scene a package instantiates, held once.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use bevy::ecs::reflect::AppTypeRegistry;

/// A scene held to be instantiated: its body, which every use builds from.
///
/// Held as data rather than as entities, since what a document says runs where
/// it is used: a template expands per use, under the request rendering it, a
/// default is minted per use, and a component acts as it lands, a server
/// binding its port or a layout joining its middleware, which a held copy must
/// never do. No saver dumps it: it is the runtime's copy of a scene, never
/// content.
pub struct InstancePrefab {
	/// The document's path in its package, its extension written.
	path: FwdPath,
	/// The cid of the scene body, the content it shows.
	cid: Cid,
	body: Arc<SceneBody>,
	/// The document as it was read, where its sources are at hand, so what a
	/// use builds names where it was written.
	source: Option<Arc<DocumentSource>>,
	/// The document's schema, hoisted from its fields as its scene record's
	/// is, `None` for a document declaring no field.
	schema: Option<DocumentSchema>,
}

impl InstancePrefab {
	/// Hold `body`, the scene `cid` of the document at `path`, its input
	/// hoisted once.
	///
	/// ## Errors
	/// Errors when the body does not reflect against `world`'s registry, or
	/// its fields do not fold into a schema.
	pub fn new(
		world: &World,
		path: FwdPath,
		cid: Cid,
		body: Arc<SceneBody>,
	) -> Result<Self> {
		DynamicTemplate::reflect_document(world, &body, Some(&path))
			.map_err(|err| bevyhow!("`{path}`: {err}"))?;
		let schema = SceneMetaHoist::new(world.resource::<AppTypeRegistry>())
			.schema(&body, &path)
			.map_err(|err| bevyhow!("`{path}`: {err}"))?;
		Self {
			path,
			cid,
			body,
			source: None,
			schema,
		}
		.xok()
	}

	/// With the document `source` was read from, which a use's entities then
	/// answer their positions from.
	pub fn with_source(mut self, source: Arc<DocumentSource>) -> Self {
		self.source = Some(source);
		self
	}

	/// The document's path in its package.
	pub fn path(&self) -> &FwdPath { &self.path }

	/// The cid of its scene body.
	pub fn cid(&self) -> &Cid { &self.cid }

	/// What one use builds, pruned to this binary: each branch whose
	/// [`Cfg`] is unmet tombstoned ([`CfgExcluded`]).
	///
	/// ## Errors
	/// Errors when the body no longer reads against `world`'s registry.
	pub fn reflect(&self, world: &World) -> Result<DynamicTemplate> {
		match &self.source {
			Some(source) => DynamicTemplate::reflect_sourced(
				world,
				&self.body,
				source.clone(),
			),
			None => DynamicTemplate::reflect_document(
				world,
				&self.body,
				Some(&self.path),
			)
			.map_err(|err| bevyhow!("`{}`: {err}", self.path)),
		}
	}

	/// The document's schema, `None` for one declaring no field.
	pub fn schema(&self) -> Option<&DocumentSchema> { self.schema.as_ref() }

	/// The scene as compiled, builders and all.
	pub fn body(&self) -> &SceneBody { &self.body }

	/// The document as it was read, where its sources are at hand.
	pub fn source(&self) -> Option<&Arc<DocumentSource>> {
		self.source.as_ref()
	}
}

/// Every scene held so far, by its document's path and its body's cid, so a
/// recompiled document is a new entry and none is ever invalidated.
#[derive(Default, Clone, Resource)]
pub struct PrefabCache(HashMap<(FwdPath, Cid), Arc<InstancePrefab>>);

impl PrefabCache {
	/// The prefab of the document at `path` showing `cid`, if held.
	pub fn get(
		&self,
		path: &FwdPath,
		cid: &Cid,
	) -> Option<Arc<InstancePrefab>> {
		self.0.get(&(path.clone(), cid.clone())).cloned()
	}

	/// How many scenes are held.
	pub fn len(&self) -> usize { self.0.len() }

	/// Whether none is.
	pub fn is_empty(&self) -> bool { self.0.is_empty() }

	/// Hold `prefab`.
	pub fn insert(&mut self, prefab: InstancePrefab) -> Arc<InstancePrefab> {
		let prefab = Arc::new(prefab);
		self.0
			.insert((prefab.path.clone(), prefab.cid.clone()), prefab.clone());
		prefab
	}
}
