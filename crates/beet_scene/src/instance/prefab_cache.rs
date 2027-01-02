//! [`PrefabCache`]: each scene a package instantiates, held once.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use bevy::ecs::entity_disabling::Disabled;
use bevy::ecs::query::Allow;
use bevy::ecs::reflect::AppTypeRegistry;

/// A scene held to be instantiated: its body, which every instance builds from.
///
/// Held as data rather than as entities, since what a document says runs where
/// it is used: a template expands per instance, under the request rendering it, a
/// default is minted per instance, and a component acts as it lands, a server
/// binding its port or a layout joining its middleware, which a held copy must
/// never do. No saver dumps it: it is the runtime's copy of a scene, never
/// content.
#[derive(Clone)]
pub struct InstancePrefab {
	/// The package the document is of, its [`LinkedPackage::key`].
	package: PackageKey,
	/// The document's path in its package, its extension written.
	path: FwdPath,
	/// The content id of the scene it holds, the content it shows.
	cid: Cid,
	body: Arc<SceneBody>,
	/// Where the document was written, where its sources are at hand, so what
	/// an instance builds names it. Never the scene as it was read, which is
	/// [`body`](Self::body) before its references resolved and would hold
	/// each document twice.
	positions: Option<Arc<DocumentPositions>>,
	/// The document's schema, hoisted from its fields as its scene record's
	/// is, `None` for a document declaring no field.
	schema: Option<DocumentSchema>,
	/// Why the fields do not fold into a schema, for a body an edit left
	/// mid-change, ie a field added before it is named: written as the user's
	/// version all the same, its instances refused with this until it folds.
	refused: Option<SmolStr>,
}

impl InstancePrefab {
	/// Hold `body`, the scene `cid` of the document at `path` of the package
	/// keyed `package`, its schema hoisted once, or the refusal of its fields
	/// where they do not fold.
	///
	/// ## Errors
	/// Errors when the body does not reflect against `world`'s registry.
	pub fn new(
		world: &World,
		package: PackageKey,
		path: FwdPath,
		cid: Cid,
		body: Arc<SceneBody>,
	) -> Result<Self> {
		DynamicTemplate::reflect_document(world, &body, Some(&path))
			.map_err(|err| bevyhow!("`{path}`: {err}"))?;
		let (schema, refused) = match SceneMetaHoist::new(
			world.resource::<AppTypeRegistry>(),
			world.resource::<DefIds>(),
		)
		.schema(&body, &path)
		{
			Ok(schema) => (schema, None),
			Err(err) if err.downcast_ref::<SceneMetaError>().is_some() => {
				(None, Some(format!("{path}: {err}").into()))
			}
			Err(err) => return Err(bevyhow!("`{path}`: {err}")),
		};
		Self {
			package,
			path,
			cid,
			body,
			positions: None,
			schema,
			refused,
		}
		.xok()
	}

	/// With where the document was written, which an instance's entities then
	/// answer their positions from.
	pub fn with_positions(mut self, positions: Arc<DocumentPositions>) -> Self {
		self.positions = Some(positions);
		self
	}

	/// The package the document is of, its [`LinkedPackage::key`].
	pub fn package(&self) -> &PackageKey { &self.package }

	/// The document's path in its package.
	pub fn path(&self) -> &FwdPath { &self.path }

	/// The content id of the scene it holds, what its instances show:
	/// [`LoadedPackage::scene`]'s.
	pub fn cid(&self) -> &Cid { &self.cid }

	/// This prefab held under `cid`, the content id the same scene is shown
	/// under: an editor's edit once its patches are written, which names it
	/// by its scene and its patches rather than its bytes.
	pub fn shown_as(&self, cid: Cid) -> Self {
		Self {
			cid,
			..self.clone()
		}
	}

	/// This prefab holding `body` in place of its own, its schema and
	/// sources kept: one instant of a timeline sampled over it, shown at a
	/// site as a scene load shows any body.
	#[cfg(feature = "std")]
	pub(crate) fn with_body(&self, body: Arc<SceneBody>) -> Self {
		Self {
			body,
			..self.clone()
		}
	}

	/// What one instance builds, pruned to this binary: each branch whose
	/// [`Cfg`] is unmet tombstoned ([`CfgExcluded`]).
	///
	/// ## Errors
	/// Errors when the body no longer reads against `world`'s registry.
	pub fn reflect(&self, world: &World) -> Result<DynamicTemplate> {
		match &self.positions {
			Some(positions) => DynamicTemplate::reflect_sourced(
				world,
				&self.body,
				positions.clone(),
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

	/// The document's fields, each document and each shape they name inlined,
	/// so they read with no resolver.
	///
	/// ## Errors
	/// Errors when the document, or one its fields name, declares no field.
	pub fn fields(&self, schemas: &SchemaRegistry) -> Result<ValueSchema> {
		let schema = self
			.schema
			.as_ref()
			.ok_or_else(|| bevyhow!("`{}` declares no field", self.path))?;
		schema
			.schema
			.clone()
			.resolve_documents(&self.path)?
			.inline_documents(&|named: &FwdPath| match schemas
				.lookup_located(Some(&self.package), named)
			{
				SchemaLookup::Found(schema) => Some(schema.clone()),
				_ => None,
			})?
			.inline_defs(&|def: &DefId| schemas.registered(def).cloned())
			.xok()
	}

	/// A design of this document, `value` or its defaults where `None`,
	/// completed against its fields within its package
	/// ([`DocumentSchema::complete_design`]): the props a derivation draws.
	/// `design` names it in a refusal, ie `` `design/logo/default.json` ``.
	///
	/// ## Errors
	/// Errors when the document declares no field, and as
	/// [`DocumentSchema::complete_design`] does.
	pub async fn complete_design(
		&self,
		world: &AsyncWorld,
		design: impl 'static + Send + core::fmt::Display,
		value: Option<Value>,
	) -> Result<Value> {
		let schema = self.schema.clone().ok_or_else(|| {
			bevyhow!(
				"`{}` declares no field, so it shapes no design",
				self.path
			)
		})?;
		let (package, path) = (self.package.clone(), self.path.clone());
		world
			.with(move |world: &mut World| {
				let schemas =
					world.get_resource_or_init::<SchemaRegistry>().clone();
				let types = world.resource::<AppTypeRegistry>().clone();
				let types = types.read();
				let resolver = SchemaResolver::new(&schemas, &types)
					.with_package(&package);
				async_ext::try_block_on(
					schema.complete_design(resolver, &design, &path, value),
				)
			})
			.await?
	}

	/// Why the document's fields do not fold into a schema, where they do
	/// not.
	pub fn refused(&self) -> Option<&SmolStr> { self.refused.as_ref() }

	/// Enter this document's schema into the located index under its
	/// package, or that it declares no field; fields that do not fold leave
	/// the entry as it stood, the schema the edit was made from.
	pub fn locate(&self, schemas: &mut SchemaRegistry) {
		match (&self.schema, &self.refused) {
			(Some(schema), _) => schemas.insert_located_in(
				&self.package,
				self.path.clone(),
				schema.schema.clone(),
			),
			(None, None) => {
				schemas.insert_no_field_in(&self.package, self.path.clone())
			}
			(None, Some(_)) => {}
		}
	}

	/// The scene as compiled, builders and all.
	pub fn body(&self) -> &SceneBody { &self.body }

	/// Where the document was written, where its sources are at hand.
	pub fn positions(&self) -> Option<&Arc<DocumentPositions>> {
		self.positions.as_ref()
	}
}

/// Every scene held, by its package, its document's path and its body's cid,
/// so a recompiled document is a new entry, none is ever stale, and one path
/// in two packages is two entries. A reload drops the versions it replaced
/// once nothing stands on them ([`Self::drop_replaced`]).
#[derive(Default, Clone, Resource)]
pub struct PrefabCache(
	HashMap<(PackageKey, FwdPath, Cid), Arc<InstancePrefab>>,
);

impl PrefabCache {
	/// The prefab of the document at `path` of the package keyed `package`
	/// showing `cid`, if held.
	pub fn get(
		&self,
		package: &PackageKey,
		path: &FwdPath,
		cid: &Cid,
	) -> Option<Arc<InstancePrefab>> {
		self.0
			.get(&(package.clone(), path.clone(), cid.clone()))
			.cloned()
	}

	/// How many scenes are held.
	pub fn len(&self) -> usize { self.0.len() }

	/// Whether none is.
	pub fn is_empty(&self) -> bool { self.0.is_empty() }

	/// Hold `prefab`.
	pub fn insert(&mut self, prefab: InstancePrefab) -> Arc<InstancePrefab> {
		let prefab = Arc::new(prefab);
		self.0.insert(
			(
				prefab.package.clone(),
				prefab.path.clone(),
				prefab.cid.clone(),
			),
			prefab.clone(),
		);
		prefab
	}

	/// Drop each version held of `documents` that nothing stands on, so a
	/// document changed all day is held as it is now rather than once a
	/// change. A version stays while:
	///
	/// - a [`LinkedPackage`] shows it, a live page's of before the change
	///   among them
	/// - an instance, a live page, its layers or an editor names it
	/// - its [`Arc`] is held, as a load holds what it loaded until it answers
	///
	/// One dropped is loaded again should its package be asked for it.
	pub(crate) fn drop_replaced(
		world: &mut World,
		documents: &HashSet<(PackageKey, FwdPath)>,
	) {
		let replaceable = |(package, path, _): &(PackageKey, FwdPath, Cid)| {
			documents.contains(&(package.clone(), path.clone()))
		};
		if !world
			.get_resource::<Self>()
			.is_some_and(|cache| cache.0.keys().any(replaceable))
		{
			return;
		}
		let mut named = HashSet::<(PackageKey, FwdPath, Cid)>::default();
		// what is built, an entity a query passes over by default among it
		let mut built = world.query_filtered::<(
			Option<&Activation>,
			Option<&TransientScene>,
			Option<&LayeredScene>,
			Option<&SceneDocument>,
		), (
			Or<(With<Activation>, With<TransientScene>, With<SceneDocument>)>,
			Allow<Held>,
			Allow<Disabled>,
		)>();
		for (activation, transient, layered, editor) in built.iter(world) {
			let activation = activation
				.map(|scene| (&scene.package, &scene.path, &scene.cid));
			let transient = transient
				.map(|scene| (&scene.package, &scene.path, &scene.cid));
			for (package, path, cid) in activation.into_iter().chain(transient)
			{
				// one laid over an earlier scene is laid again, its own unread
				let shown = layered
					.filter(|layered| layered.base() == cid)
					.map(LayeredScene::shown);
				named.extend(
					core::iter::once(cid).chain(shown).map(|cid| {
						(package.clone(), path.clone(), cid.clone())
					}),
				);
			}
			if let Some(editor) = editor {
				named.insert((
					editor.package().clone(),
					editor.path().clone(),
					editor.cid().clone(),
				));
			}
		}
		// what each package shows
		let mut packages = world
			.query_filtered::<&LinkedPackage, (Allow<Held>, Allow<Disabled>)>();
		for linked in packages.iter(world) {
			for member in linked.graph() {
				let key = member.key();
				named.extend(
					documents
						.iter()
						.filter(|(package, _)| package == &key)
						.filter_map(|(package, path)| {
							let (path, cid) = member
								.package()
								.scene(&DocPath::from(path.clone()))
								.ok()?;
							Some((package.clone(), path, cid))
						}),
				);
			}
		}
		world.resource_mut::<Self>().0.retain(|key, prefab| {
			!replaceable(key)
				|| named.contains(key)
				|| Arc::strong_count(prefab) > 1
		});
	}
}
