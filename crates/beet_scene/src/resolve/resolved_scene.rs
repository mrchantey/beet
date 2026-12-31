//! [`ResolvedScene`]: a scene body with its patches laid over it, and what
//! became of each patch.
use crate::prelude::*;
use alloc::borrow::Cow;
use beet_core::prelude::*;

/// A scene with its patches laid over it as data, before anything spawns
/// (design items 134 and 151), and the [`PatchStatus`] of every patch.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_scene::prelude::*;
/// let body = SceneBody::root(EntityBody::default());
/// let hue = ScenePatch::parse(
/// 	"main.bsx#org.beet.ui#theme",
/// 	PatchOp::Set(value!({ "hue": 300 })),
/// )
/// .unwrap();
/// let resolved = ResolvedScene::resolve(body, &[vec![hue]], default());
/// resolved.statuses()[0][0].xpect_eq(PatchStatus::Applied);
/// resolved
/// 	.body()
/// 	.resources
/// 	.get("org.beet.ui#theme")
/// 	.unwrap()
/// 	.clone()
/// 	.xpect_eq(value!({ "hue": 300 }));
/// ```
#[derive(Debug, Clone, PartialEq, Get)]
pub struct ResolvedScene {
	/// The body with every patch that applies laid over it.
	body: SceneBody,
	/// Each patch's status, a list per layer in the order the patches were
	/// given.
	statuses: Vec<Vec<PatchStatus>>,
}

/// What resolve made of one patch, listed where its layer's owner looks
/// (`beet check` for an author's, the editor's edits list for anyone's) and
/// never on the page. A patch is never dropped: whatever its status it is
/// kept in its layer untouched, and applies again once its target returns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatchStatus {
	/// Laid over the scene as written.
	Applied,
	/// What it changed was taken by a remove in its own layer or a later
	/// one, an entity it sits under or the component it set: that layer
	/// chose, so it is listed and never a diagnostic.
	Shadowed,
	/// The scene no longer has what it names, so it applied in part or not
	/// at all, as the [`Orphan`] says.
	Orphaned(Orphan),
}

/// What an [orphaned](PatchStatus::Orphaned) patch names that the scene no
/// longer has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Orphan {
	/// An entity it names is gone, its target, an insert's parent or a
	/// move's new parent: nothing applied.
	Entity(EntityKey),
	/// The component a remove names is not on its target: nothing applied.
	Component(DefId),
	/// The fields a set names that its component's type no longer has: the
	/// rest applied.
	Fields(Vec<FieldPath>),
	/// The fields a set enters that its component stores whole, ie a
	/// `Vec3` as `[x, y, z]`, set only at the whole field: the rest
	/// applied.
	StoredWhole(Vec<FieldPath>),
	/// The sibling an insert or a move follows is gone or moved away: the
	/// entity is placed last among its siblings.
	Sibling(EntityKey),
	/// A move's new parent is the entity itself or under it: nothing
	/// applied.
	Cycle(EntityKey),
}

impl From<PatchStatus> for KeptStatus {
	fn from(status: PatchStatus) -> Self {
		match status {
			PatchStatus::Applied => Self::APPLIED,
			PatchStatus::Shadowed => Self::SHADOWED,
			PatchStatus::Orphaned(orphan) => Self::orphaned(orphan.to_string()),
		}
	}
}

impl core::fmt::Display for Orphan {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Self::Entity(key) => write!(f, "the entity `{key}` is gone"),
			Self::Component(def) => {
				write!(f, "the component `{def}` it removes is gone")
			}
			Self::Fields(fields) => write!(
				f,
				"its type no longer has {}, the rest applied",
				fields
					.iter()
					.map(|field| format!("`{field}`"))
					.collect::<Vec<_>>()
					.join(", ")
			),
			Self::StoredWhole(fields) => write!(
				f,
				"it enters {}, stored whole and set only whole, the rest \
				 applied",
				fields
					.iter()
					.map(|field| format!("`{field}`"))
					.collect::<Vec<_>>()
					.join(", ")
			),
			Self::Sibling(key) => write!(
				f,
				"the sibling `{key}` it follows is gone, so it is placed last"
			),
			Self::Cycle(key) => {
				write!(f, "its new parent `{key}` is the entity or under it")
			}
		}
	}
}

impl ResolvedScene {
	/// Lay `layers` over `body`, later layers winning, each patch's schema
	/// read through `resolver`.
	///
	/// Within a layer inserts apply first (shallowest first), then moves,
	/// then sets and component removes, then entity removes, each group in
	/// the order given; a layer holds one patch per target, so nothing in
	/// it conflicts on one. A set merges by struct field and map key and
	/// replaces an enum, a list or a scalar whole, a later set winning field
	/// by field; a component its type is unknown for merges its maps by key,
	/// and so does an `org.beet.core#value`, whose fields an inline record
	/// sets. A field the type lacks is orphaned only where `resolver` knows
	/// the type.
	pub fn resolve(
		body: SceneBody,
		layers: &[Vec<ScenePatch>],
		resolver: SchemaResolver,
	) -> Self {
		let mut resolve = Resolve {
			body,
			resolver,
			statuses: Vec::with_capacity(layers.len()),
			applied: Vec::new(),
		};
		for (layer, patches) in layers.iter().enumerate() {
			resolve
				.statuses
				.push(vec![PatchStatus::Applied; patches.len()]);
			let mut order = (0..patches.len()).collect::<Vec<_>>();
			order.sort_by_key(|index| Self::order_of(&patches[*index]));
			for index in order {
				let patch = &patches[index];
				let status =
					resolve.apply(layer, index, patch.target(), patch.op());
				resolve.statuses[layer][index] = status;
			}
		}
		Self {
			body: resolve.body,
			statuses: resolve.statuses,
		}
	}

	/// What a patch entering the instance at `key` of this scene makes of
	/// it (design item 135): the document the instance shows where the
	/// resolved scene holds an `Instance` there, the patch resolving with
	/// that document once its step is stripped ([`ScenePatch::entering`]),
	/// else its status, [shadowed](PatchStatus::Shadowed) where a patch
	/// removed an entity `compiled`, the scene as compiled, holds, and
	/// [orphaned](PatchStatus::Orphaned) where the scene lacks it or it
	/// shows no document. An instance nested deeper strips a step at each
	/// level, asked again of the document this answers.
	///
	/// ## Errors
	/// Errors with the status of a patch that resolves with no document.
	pub fn instance_at(
		&self,
		compiled: &SceneBody,
		key: &EntityKey,
	) -> Result<DocPath, PatchStatus> {
		Self::instance_in(&self.body, compiled, key)
	}

	/// [`instance_at`](Self::instance_at) over `shown`, a scene resolved or
	/// one no patch reached.
	///
	/// ## Errors
	/// Errors as [`instance_at`](Self::instance_at) does.
	pub fn instance_in(
		shown: &SceneBody,
		compiled: &SceneBody,
		key: &EntityKey,
	) -> Result<DocPath, PatchStatus> {
		let orphaned = || PatchStatus::Orphaned(Orphan::Entity(key.clone()));
		let Some(components) = shown.entities.get(key) else {
			return match compiled.entities.contains_key(key) {
				true => Err(PatchStatus::Shadowed),
				false => Err(orphaned()),
			};
		};
		components
			.get(DefId::of::<Instance>().as_str())
			.ok()
			.and_then(|instance| instance.get("document"))
			.and_then(|document| document.as_str().ok())
			.and_then(|document| DocPath::parse(document).ok())
			.ok_or_else(orphaned)
	}

	/// Lay `op` at `target`, a place of one step at most, over `body` as a
	/// patch resolves, its schema read through `resolver`: one edit of a
	/// timeline sampled ([`TimelineSampler`]), which applies each in the
	/// order it was made rather than a layer's.
	pub(crate) fn apply_op(
		body: &mut SceneBody,
		target: &SceneAddress,
		op: &PatchOp,
		resolver: SchemaResolver,
	) -> PatchStatus {
		let mut resolve = Resolve {
			body: core::mem::take(body),
			resolver,
			statuses: vec![vec![PatchStatus::Applied]],
			applied: Vec::new(),
		};
		let status = resolve.apply(0, 0, target, op);
		*body = resolve.body;
		status
	}

	/// Where `patch` falls in its layer's order.
	fn order_of(patch: &ScenePatch) -> (u8, usize) {
		Self::op_order(patch.target(), patch.op())
	}

	/// Where `op` at `target` falls in a layer's order: inserts shallowest
	/// first, then moves, then sets and component removes, then entity
	/// removes.
	pub(crate) fn op_order(target: &SceneAddress, op: &PatchOp) -> (u8, usize) {
		match op {
			PatchOp::Insert { .. } => {
				(0, target.entity().map_or(0, ScenePatch::inserted_depth))
			}
			PatchOp::Move { .. } => (1, 0),
			PatchOp::Remove if target.def().is_none() => (3, 0),
			PatchOp::Set(_) | PatchOp::Remove => (2, 0),
		}
	}

	/// The statuses of every patch that did not apply as written, with its
	/// layer and its index there.
	pub fn unapplied(
		&self,
	) -> impl Iterator<Item = (usize, usize, &PatchStatus)> {
		self.statuses
			.iter()
			.enumerate()
			.flat_map(|(layer, statuses)| {
				statuses
					.iter()
					.enumerate()
					.filter(|(_, status)| **status != PatchStatus::Applied)
					.map(move |(index, status)| (layer, index, status))
			})
	}
}

/// One resolve in progress.
struct Resolve<'a> {
	body: SceneBody,
	resolver: SchemaResolver<'a>,
	statuses: Vec<Vec<PatchStatus>>,
	/// What each applied patch touched, so a later remove can shadow it.
	applied: Vec<Touched>,
}

/// What one applied patch touched: an entity (`None` for the scene's
/// resources) and the component it set, if it set one.
struct Touched {
	layer: usize,
	index: usize,
	entity: Option<EntityKey>,
	set: Option<DefId>,
}

/// Bound on [`ValueSchema::Ref`] hops while following a schema to its kind.
const MAX_REFERENCE_HOPS: usize = 32;

impl Resolve<'_> {
	/// Apply `op` at `target`, the patch at `index` of `layer`, answering
	/// its status.
	fn apply(
		&mut self,
		layer: usize,
		index: usize,
		target: &SceneAddress,
		op: &PatchOp,
	) -> PatchStatus {
		let entity = target.entity().cloned();
		let status = match (op, target.def()) {
			(PatchOp::Set(value), Some(def)) => {
				self.set(entity.as_ref(), def, target, value)
			}
			(PatchOp::Remove, Some(def)) => {
				self.remove_component(entity.as_ref(), def)
			}
			(PatchOp::Remove, None) => {
				self.remove_entity(entity.as_ref().expect("checked on build"))
			}
			(PatchOp::Insert { after, components }, _) => self.insert(
				entity.as_ref().expect("checked on build"),
				after.as_ref(),
				components,
			),
			(PatchOp::Move { parent, after }, _) => self.r#move(
				entity.as_ref().expect("checked on build"),
				parent.as_ref(),
				after.as_ref(),
			),
			(PatchOp::Set(_), None) => {
				unreachable!("a set names a component, checked on build")
			}
		};
		if !matches!(
			status,
			PatchStatus::Orphaned(
				Orphan::Entity(_) | Orphan::Component(_) | Orphan::Cycle(_)
			)
		) {
			self.applied.push(Touched {
				layer,
				index,
				entity,
				set: match op {
					PatchOp::Set(_) => target.def().cloned(),
					_ => None,
				},
			});
		}
		status
	}

	/// The components of `entity`, the scene's resources for `None`.
	fn components(
		&mut self,
		entity: Option<&EntityKey>,
	) -> Option<&mut EntityBody> {
		match entity {
			Some(entity) => self.body.entities.get_mut(entity),
			None => Some(&mut self.body.resources),
		}
	}

	/// Merge `value` into the component `def` at the target's field,
	/// adding the component when absent.
	fn set(
		&mut self,
		entity: Option<&EntityKey>,
		def: &DefId,
		target: &SceneAddress,
		value: &Value,
	) -> PatchStatus {
		// the value nested under the target's field, so one merge from the
		// component's root checks every field it names
		let nested = target.field().iter().rev().fold(
			value.clone(),
			|inner, segment| {
				Value::Map(Map::new([(segment.to_string(), inner)]))
			},
		);
		let schema = self.component_schema(def);
		let resolver = self.resolver;
		let Some(components) = self.components(entity) else {
			return PatchStatus::Orphaned(Orphan::Entity(
				entity.cloned().expect("resources are always present"),
			));
		};
		let added = !components.contains(def.as_str());
		let component = components
			.entry(SmolStr::new(def.as_str()))
			.or_insert(Value::Null);
		let mut orphans = Vec::new();
		let mut stored_whole = Vec::new();
		SetMerge {
			resolver,
			orphans: &mut orphans,
			stored_whole: &mut stored_whole,
		}
		.merge(component, nested, schema.as_ref(), &mut default(), 0);
		// a set naming no field its type still has adds no component
		let empty = matches!(component, Value::Map(map) if map.is_empty());
		if added && empty && !(orphans.is_empty() && stored_whole.is_empty()) {
			components.remove(def.as_str());
		}
		match (orphans.is_empty(), stored_whole.is_empty()) {
			(true, true) => PatchStatus::Applied,
			(false, _) => PatchStatus::Orphaned(Orphan::Fields(orphans)),
			(true, false) => {
				PatchStatus::Orphaned(Orphan::StoredWhole(stored_whole))
			}
		}
	}

	/// The schema `def`'s values are merged by, `None` to merge maps by
	/// key: a type the resolver does not know, or any value at all.
	fn component_schema(&self, def: &DefId) -> Option<ValueSchema> {
		if *def == DefId::of::<Value>() {
			return None;
		}
		self.resolver.def_schema(def).ok().map(Cow::into_owned)
	}

	/// Remove the component `def` from `entity`, shadowing every earlier
	/// set of it. An attribute is what its [`Attribute`] names, so removing
	/// that removes the attribute's entity.
	fn remove_component(
		&mut self,
		entity: Option<&EntityKey>,
		def: &DefId,
	) -> PatchStatus {
		if let Some(entity) = entity
			&& *def == DefId::of::<Attribute>()
			&& self.body.entities.get(entity).is_some_and(|components| {
				components.contains(def.as_str())
					&& components.contains_typed::<AttributeOf>()
			}) {
			return self.remove_entity(entity);
		}
		let Some(components) = self.components(entity) else {
			return PatchStatus::Orphaned(Orphan::Entity(
				entity.cloned().expect("resources are always present"),
			));
		};
		if components.remove(def.as_str()).is_none() {
			return PatchStatus::Orphaned(Orphan::Component(def.clone()));
		}
		self.shadow(|touched| {
			touched.entity.as_ref() == entity
				&& touched.set.as_ref() == Some(def)
		});
		PatchStatus::Applied
	}

	/// Remove `entity` and its subtree, shadowing every earlier patch
	/// beneath it.
	fn remove_entity(&mut self, entity: &EntityKey) -> PatchStatus {
		if !self.body.entities.contains_key(entity) {
			return PatchStatus::Orphaned(Orphan::Entity(entity.clone()));
		}
		let subtree = self.subtree(entity);
		for key in &subtree {
			self.body.entities.shift_remove(key);
		}
		self.shadow(|touched| {
			touched
				.entity
				.as_ref()
				.is_some_and(|entity| subtree.contains(entity))
		});
		PatchStatus::Applied
	}

	/// Mark every applied patch `taken` says a remove took as shadowed.
	fn shadow(&mut self, taken: impl Fn(&Touched) -> bool) {
		for touched in self.applied.iter().filter(|touched| taken(touched)) {
			self.statuses[touched.layer][touched.index] = PatchStatus::Shadowed;
		}
	}

	/// Add the entity `key` under the parent its key names, after `after`.
	fn insert(
		&mut self,
		key: &EntityKey,
		after: Option<&EntityKey>,
		components: &EntityBody,
	) -> PatchStatus {
		let parent = ScenePatch::inserted_parent(key)
			.expect("an insert's key names its parent, checked on build");
		if !self.body.entities.contains_key(&parent) {
			return PatchStatus::Orphaned(Orphan::Entity(parent));
		}
		// an insert landing on its own key again replaces the entity, its
		// children kept
		self.body.entities.shift_remove(key);
		let mut components = components.clone();
		// an attribute is of its element, never among its children
		let relation = match components.contains_typed::<AttributeOf>() {
			true => DefId::of::<AttributeOf>(),
			false => DefId::of::<ChildOf>(),
		};
		components.insert(relation.as_str(), parent.reference());
		self.place(vec![(key.clone(), components)], Some(&parent), after)
	}

	/// Give `entity` the parent `parent`, its current one when `None`, after
	/// `after`, its subtree moving with it.
	fn r#move(
		&mut self,
		entity: &EntityKey,
		parent: Option<&EntityKey>,
		after: Option<&EntityKey>,
	) -> PatchStatus {
		if !self.body.entities.contains_key(entity) {
			return PatchStatus::Orphaned(Orphan::Entity(entity.clone()));
		}
		let parent = match parent {
			Some(parent) => Some(parent.clone()),
			None => self.parent_of(entity),
		};
		if let Some(parent) = &parent {
			if !self.body.entities.contains_key(parent) {
				return PatchStatus::Orphaned(Orphan::Entity(parent.clone()));
			}
		}
		let subtree = self.subtree(entity);
		if let Some(parent) =
			parent.as_ref().filter(|parent| subtree.contains(parent))
		{
			return PatchStatus::Orphaned(Orphan::Cycle(parent.clone()));
		}
		// the subtree leaves in file order, so it lands as it stood
		let mut block = self
			.body
			.entities
			.iter()
			.filter(|(key, _)| subtree.contains(key))
			.map(|(key, components)| (key.clone(), components.clone()))
			.collect::<Vec<_>>();
		for key in &subtree {
			self.body.entities.shift_remove(key);
		}
		let child_of = DefId::of::<ChildOf>();
		let (_, components) = block
			.iter_mut()
			.find(|(key, _)| key == entity)
			.expect("an entity is in its own subtree");
		match &parent {
			Some(parent) => {
				components.insert(child_of.as_str(), parent.reference());
			}
			None => {
				components.remove(child_of.as_str());
			}
		}
		self.place(block, parent.as_ref(), after)
	}

	/// Land `block`, an entity then whatever of its subtree moves with it,
	/// among the children of `parent` after the sibling `after`, first when
	/// `None` and last when that sibling is gone.
	fn place(
		&mut self,
		block: Vec<(EntityKey, EntityBody)>,
		parent: Option<&EntityKey>,
		after: Option<&EntityKey>,
	) -> PatchStatus {
		let siblings = self
			.body
			.entities
			.keys()
			.filter(|key| self.parent_of(key).as_ref() == parent)
			.cloned()
			.collect::<Vec<_>>();
		let follows = |sibling: &EntityKey| self.subtree_end(sibling);
		let after_parent = || {
			parent
				.and_then(|parent| self.body.entities.get_index_of(parent))
				.map_or(0, |index| index + 1)
		};
		let (index, status) = match after {
			Some(after) if siblings.contains(after) => {
				(follows(after), PatchStatus::Applied)
			}
			Some(after) => (
				siblings.last().map_or_else(after_parent, follows),
				PatchStatus::Orphaned(Orphan::Sibling(after.clone())),
			),
			None => (
				siblings
					.first()
					.and_then(|first| self.body.entities.get_index_of(first))
					.unwrap_or_else(after_parent),
				PatchStatus::Applied,
			),
		};
		for (offset, (key, components)) in block.into_iter().enumerate() {
			self.body
				.entities
				.shift_insert(index + offset, key, components);
		}
		status
	}

	/// The key `entity`'s `ChildOf` names.
	fn parent_of(&self, entity: &EntityKey) -> Option<EntityKey> {
		self.body
			.entities
			.get(entity)?
			.get(DefId::of::<ChildOf>().as_str())
			.ok()
			.and_then(EntityKey::of_reference)
	}

	/// The def id of every relation removing an entity takes the entities
	/// related to it by: `ChildOf`, the hierarchy every scene body is, and
	/// each the type registry marks linked by spawn
	/// ([`ReflectRelationship::linked_spawn`]), ie an attribute's
	/// `AttributeOf`.
	fn linked_relations(&self) -> Vec<SmolStr> {
		let child_of = SmolStr::from(DefId::of::<ChildOf>().as_str());
		let Some(types) = self.resolver.types() else {
			return vec![child_of];
		};
		let def_ids = self.resolver.def_ids().cloned().unwrap_or_default();
		types
			.iter()
			.filter(|registration| {
				registration
					.data::<ReflectRelationship>()
					.is_some_and(ReflectRelationship::linked_spawn)
			})
			.filter_map(|registration| {
				def_ids.def_of(registration).ok().flatten()
			})
			.map(|def| SmolStr::from(def.as_str()))
			.filter(|def| *def != child_of)
			.xmap(|linked| core::iter::once(child_of.clone()).chain(linked))
			.collect()
	}

	/// Each entity `entity` is related to by one of `relations`, so removing
	/// any of them takes it.
	fn owners_of(
		&self,
		entity: &EntityKey,
		relations: &[SmolStr],
	) -> Vec<EntityKey> {
		let Some(components) = self.body.entities.get(entity) else {
			return Vec::new();
		};
		relations
			.iter()
			.filter_map(|relation| {
				components
					.get(relation.as_str())
					.ok()
					.and_then(EntityKey::of_reference)
			})
			.collect()
	}

	/// `entity` and every entity its removal takes, by each relation linked
	/// by spawn ([`linked_relations`](Self::linked_relations)), so a removed
	/// element takes its children, its attributes and its actions.
	fn subtree(&self, entity: &EntityKey) -> Vec<EntityKey> {
		let relations = self.linked_relations();
		let mut subtree = vec![entity.clone()];
		// a child may precede its parent in file order, so sweep until no
		// entity joins
		loop {
			let joined = self
				.body
				.entities
				.keys()
				.filter(|key| !subtree.contains(key))
				.filter(|key| {
					self.owners_of(key, &relations)
						.iter()
						.any(|owner| subtree.contains(owner))
				})
				.cloned()
				.collect::<Vec<_>>();
			if joined.is_empty() {
				return subtree;
			}
			subtree.extend(joined);
		}
	}

	/// The index after the last entity of `entity`'s subtree.
	fn subtree_end(&self, entity: &EntityKey) -> usize {
		self.subtree(entity)
			.iter()
			.filter_map(|key| self.body.entities.get_index_of(key))
			.max()
			.map_or(self.body.entities.len(), |index| index + 1)
	}
}

/// One [`ResolvedScene`] set merged into its component against the
/// component's schema.
struct SetMerge<'a, 'r> {
	resolver: SchemaResolver<'r>,
	/// The fields set that the schema no longer has.
	orphans: &'a mut Vec<FieldPath>,
	/// The fields set into a value stored whole.
	stored_whole: &'a mut Vec<FieldPath>,
}

impl SetMerge<'_, '_> {
	/// Merge `value` into `target` at `path`: a struct by field and a map by
	/// key, recursively, anything else replaced whole. A field `schema`'s
	/// struct lacks is recorded as an orphan and left out, and a struct or
	/// map stored as no map, ie a `Vec3` as `[x, y, z]`, is entered by no
	/// field: recorded and left as stored.
	fn merge(
		&mut self,
		target: &mut Value,
		value: Value,
		schema: Option<&ValueSchema>,
		path: &mut FieldPath,
		hops: usize,
	) {
		let schema = match schema {
			Some(ValueSchema::Ref(_)) if hops >= MAX_REFERENCE_HOPS => None,
			Some(schema @ ValueSchema::Ref(_)) => {
				match schema.resolve(self.resolver) {
					Ok(resolved) => {
						return self.merge(
							target,
							value,
							Some(&resolved),
							path,
							hops + 1,
						);
					}
					Err(_) => None,
				}
			}
			schema => schema,
		};
		let Value::Map(fields) = value else {
			*target = value;
			return;
		};
		let merges = matches!(
			schema,
			Some(
				ValueSchema::Struct(_) | ValueSchema::Map(_) | ValueSchema::Any
			) | None
		);
		let keyed = matches!(
			schema,
			Some(ValueSchema::Struct(_) | ValueSchema::Map(_))
		);
		match target {
			Value::Map(_) => {}
			Value::Null if merges => *target = Value::Map(default()),
			// stored whole, so its fields are no place to set
			_ if keyed => {
				self.stored_whole.push(path.clone());
				return;
			}
			_ if merges => *target = Value::Map(default()),
			_ => {}
		}
		match schema {
			Some(ValueSchema::Optional(inner)) => {
				self.merge(target, Value::Map(fields), Some(inner), path, hops)
			}
			Some(ValueSchema::Struct(schema)) => {
				for (key, value) in fields.0 {
					path.push(key.clone());
					match schema.fields.iter().find(|field| field.key == key) {
						Some(field) => self.merge_field(
							target,
							&key,
							value,
							Some(&field.schema),
							path,
							hops,
						),
						None if schema.allow_additional => self
							.merge_field(target, &key, value, None, path, hops),
						None => self.orphans.push(path.clone()),
					}
					path.pop();
				}
			}
			Some(ValueSchema::Map(map_schema)) => {
				for (key, value) in fields.0 {
					let schema = match map_schema {
						MapSchema::Uniform { value } => Some((**value).clone()),
						MapSchema::Keyed => DefId::parse(&key)
							.ok()
							.and_then(|def| self.resolver.def_schema(&def).ok())
							.map(Cow::into_owned),
					};
					path.push(key.clone());
					self.merge_field(
						target,
						&key,
						value,
						schema.as_ref(),
						path,
						hops,
					);
					path.pop();
				}
			}
			Some(ValueSchema::Any) | None => {
				for (key, value) in fields.0 {
					path.push(key.clone());
					self.merge_field(target, &key, value, None, path, hops);
					path.pop();
				}
			}
			Some(_) => *target = Value::Map(fields),
		}
	}

	/// Merge `value` into the entry `key` of `target`, a map.
	fn merge_field(
		&mut self,
		target: &mut Value,
		key: &SmolStr,
		value: Value,
		schema: Option<&ValueSchema>,
		path: &mut FieldPath,
		hops: usize,
	) {
		let Value::Map(map) = target else {
			unreachable!("a merging target is made a map first")
		};
		let entry = map.0.entry(key.clone()).or_insert(Value::Null);
		self.merge(entry, value, schema, path, hops);
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use bevy::reflect::TypeRegistry;

	#[derive(Reflect)]
	#[allow(dead_code)]
	struct Tint {
		hue: u32,
		contrast: u32,
		mode: TintMode,
	}

	#[derive(Reflect)]
	#[allow(dead_code)]
	enum TintMode {
		Light,
		Dark { depth: u32 },
		Dim { level: u32 },
	}

	#[derive(Reflect)]
	#[allow(dead_code)]
	struct Spot {
		scale: Vec3,
		label: u32,
	}

	const TINT: &str = "org.beet.scene#tint";
	const SPOT: &str = "org.beet.scene#spot";
	const THEME: &str = "org.beet.ui#theme";
	const INSERTED: &str = "0/ul.0/+3lf2a7kq3xc2a";

	fn registry() -> SchemaRegistry {
		let mut registry = SchemaRegistry::new();
		registry.register_type::<Tint>();
		registry.register_type::<TintMode>();
		registry.register_type::<Spot>();
		registry
	}

	fn key(text: &str) -> EntityKey { EntityKey::parse(text).unwrap() }

	/// An entity under `parent` holding `components`.
	fn child(parent: &str, components: Value) -> EntityBody {
		let mut body = EntityBody::from(components.as_map().unwrap().clone());
		body.insert(DefId::of::<ChildOf>().as_str(), key(parent).reference());
		body
	}

	/// A list of `items` under a root, the first item tinted.
	fn list(items: &[&str]) -> SceneBody {
		let mut body = SceneBody::root(default());
		body.entities.insert(key("0/ul.0"), child("0", value!({})));
		for (index, item) in items.iter().enumerate() {
			let components = match index {
				0 => value!({ TINT: {
					"hue": 1, "contrast": 2, "mode": { "Dark": { "depth": 1 } }
				} }),
				_ => value!({}),
			};
			body.entities.insert(key(item), child("0/ul.0", components));
		}
		body
	}

	fn patch(target: &str, op: PatchOp) -> ScenePatch {
		ScenePatch::parse(&format!("routes/index.md#{target}"), op).unwrap()
	}

	fn set(target: &str, value: Value) -> ScenePatch {
		patch(target, PatchOp::Set(value))
	}

	/// The relations a removal follows beside `ChildOf`.
	fn types() -> TypeRegistry {
		let mut types = TypeRegistry::new();
		types.register::<AttributeOf>();
		types
	}

	fn resolve(body: SceneBody, layers: &[Vec<ScenePatch>]) -> ResolvedScene {
		let (registry, types) = (registry(), types());
		ResolvedScene::resolve(
			body,
			layers,
			SchemaResolver::default()
				.with_schemas(&registry)
				.with_types(&types),
		)
	}

	fn keys(resolved: &ResolvedScene) -> Vec<&str> {
		resolved
			.body()
			.entities
			.keys()
			.map(EntityKey::as_str)
			.collect()
	}

	fn tint(resolved: &ResolvedScene, entity: &str) -> Value {
		resolved.body().entities[&key(entity)]
			.get(TINT)
			.unwrap()
			.clone()
	}

	#[beet_core::test]
	fn sets_by_field_and_replaces_an_enum_whole() {
		let resolved = resolve(list(&["0/ul.0/li.0"]), &[vec![set(
			&format!("0/ul.0/li.0/{TINT}"),
			value!({ "hue": 300, "mode": { "Dim": { "level": 2 } } }),
		)]]);
		resolved.statuses()[0][0]
			.clone()
			.xpect_eq(PatchStatus::Applied);
		// another variant replaces the enum, never merging beside it
		tint(&resolved, "0/ul.0/li.0").xpect_eq(value!({
			"hue": 300, "contrast": 2, "mode": { "Dim": { "level": 2 } }
		}));
		// a later layer wins field by field, the enum replaced again
		resolve(list(&["0/ul.0/li.0"]), &[
			vec![set(
				&format!("0/ul.0/li.0/{TINT}"),
				value!({ "hue": 300, "contrast": 5 }),
			)],
			vec![set(&format!("0/ul.0/li.0/{TINT}.hue"), value!(200))],
		])
		.xmap(|resolved| tint(&resolved, "0/ul.0/li.0"))
		.xpect_eq(value!({
			"hue": 200, "contrast": 5, "mode": { "Dark": { "depth": 1 } }
		}));
	}

	/// A struct stored as a list, a `Vec3` as `[x, y, z]`, is set whole and
	/// never entered by its fields.
	#[beet_core::test]
	fn a_value_stored_whole_is_set_whole() {
		let spot = || {
			let mut body = SceneBody::root(default());
			body.entities.insert(
				key("0/ul.0"),
				child(
					"0",
					value!({ SPOT: {
					"scale": [1.0, 1.0, 1.0], "label": 1
				} }),
				),
			);
			body
		};
		let spot_of = |resolved: &ResolvedScene| {
			resolved.body().entities[&key("0/ul.0")]
				.get(SPOT)
				.unwrap()
				.clone()
		};
		let resolved = resolve(spot(), &[vec![set(
			&format!("0/ul.0/{SPOT}"),
			value!({ "scale": { "x": 2.0 }, "label": 2 }),
		)]]);
		resolved.statuses()[0][0]
			.clone()
			.xpect_eq(PatchStatus::Orphaned(Orphan::StoredWhole(vec![
				FieldPath::parse("scale"),
			])));
		// the rest applied, the stored list untouched
		spot_of(&resolved)
			.xpect_eq(value!({ "scale": [1.0, 1.0, 1.0], "label": 2 }));
		// a target entering it the same
		resolve(spot(), &[vec![set(
			&format!("0/ul.0/{SPOT}.scale.x"),
			value!(2.0),
		)]])
		.statuses()[0][0]
			.clone()
			.xpect_eq(PatchStatus::Orphaned(Orphan::StoredWhole(vec![
				FieldPath::parse("scale"),
			])));
		// set whole, it applies
		let resolved = resolve(spot(), &[vec![set(
			&format!("0/ul.0/{SPOT}.scale"),
			value!([2.0, 1.0, 1.0]),
		)]]);
		resolved.statuses()[0][0]
			.clone()
			.xpect_eq(PatchStatus::Applied);
		spot_of(&resolved)
			.xpect_eq(value!({ "scale": [2.0, 1.0, 1.0], "label": 1 }));
	}

	#[beet_core::test]
	fn a_set_adds_an_absent_component() {
		let resolved =
			resolve(list(&["0/ul.0/li.0", "0/ul.0/li.1"]), &[vec![set(
				&format!("0/ul.0/li.1/{TINT}"),
				value!({ "hue": 9 }),
			)]]);
		// completed over its type's default as it spawns
		tint(&resolved, "0/ul.0/li.1").xpect_eq(value!({ "hue": 9 }));
	}

	#[beet_core::test]
	fn removes_a_component_and_an_entity_with_its_subtree() {
		let resolved = resolve(list(&["0/ul.0/li.0", "0/ul.0/li.1"]), &[vec![
			patch(&format!("0/ul.0/li.0/{TINT}"), PatchOp::Remove),
			patch("0/ul.0/li.1", PatchOp::Remove),
		]]);
		resolved.unapplied().count().xpect_eq(0);
		resolved.body().entities[&key("0/ul.0/li.0")]
			.contains(TINT)
			.xpect_false();
		keys(&resolved).xpect_eq(vec!["0", "0/ul.0", "0/ul.0/li.0"]);
		resolve(list(&["0/ul.0/li.0"]), &[vec![patch(
			"0/ul.0",
			PatchOp::Remove,
		)]])
		.xmap(|resolved| keys(&resolved).len())
		.xpect_eq(1);
	}

	/// An element removed takes its attribute entities, which it owns by
	/// `AttributeOf` rather than `ChildOf`.
	#[beet_core::test]
	fn removes_an_element_with_its_attributes() {
		let mut body = list(&["0/ul.0/li.0"]);
		body.insert_attribute(
			&key("0/ul.0/li.0"),
			"class",
			EntityBody::default()
				.with_typed(&Value::str("ripe"))
				.unwrap(),
		)
		.unwrap();
		resolve(body, &[vec![patch("0/ul.0/li.0", PatchOp::Remove)]])
			.xmap(|resolved| keys(&resolved).join(" "))
			.xpect_eq("0 0/ul.0");
	}

	#[beet_core::test]
	fn inserts_after_a_sibling_and_first() {
		let items = ["0/ul.0/li.0", "0/ul.0/li.1"];
		let insert = |after: Option<&str>| {
			resolve(list(&items), &[vec![patch(INSERTED, PatchOp::Insert {
				after: after.map(key),
				components: default(),
			})]])
		};
		let resolved = insert(Some("0/ul.0/li.0"));
		keys(&resolved).xpect_eq(vec![
			"0",
			"0/ul.0",
			"0/ul.0/li.0",
			INSERTED,
			"0/ul.0/li.1",
		]);
		resolved.body().entities[&key(INSERTED)]
			.get(DefId::of::<ChildOf>().as_str())
			.unwrap()
			.clone()
			.xpect_eq(value!("0/ul.0"));
		keys(&insert(None))[2].xpect_eq(INSERTED);
	}

	#[beet_core::test]
	fn moves_a_subtree_to_a_new_parent() {
		let mut body = list(&["0/ul.0/li.0", "0/ul.0/li.1"]);
		body.entities
			.insert(key("0/ul.0/li.0/b.0"), child("0/ul.0/li.0", value!({})));
		body.entities.insert(key("0/p.0"), child("0", value!({})));
		let resolved =
			resolve(body, &[vec![patch("0/ul.0/li.0", PatchOp::Move {
				parent: Some(key("0/p.0")),
				after: None,
			})]]);
		keys(&resolved).xpect_eq(vec![
			"0",
			"0/ul.0",
			"0/ul.0/li.1",
			"0/p.0",
			"0/ul.0/li.0",
			"0/ul.0/li.0/b.0",
		]);
		// a reorder keeps the parent
		resolve(list(&["0/ul.0/li.0", "0/ul.0/li.1"]), &[vec![patch(
			"0/ul.0/li.0",
			PatchOp::Move {
				parent: None,
				after: Some(key("0/ul.0/li.1")),
			},
		)]])
		.xmap(|resolved| keys(&resolved)[2..].join(" "))
		.xpect_eq("0/ul.0/li.1 0/ul.0/li.0");
		resolve(list(&["0/ul.0/li.0"]), &[vec![patch(
			"0/ul.0",
			PatchOp::Move {
				parent: Some(key("0/ul.0/li.0")),
				after: None,
			},
		)]])
		.statuses()[0][0]
			.clone()
			.xpect_eq(PatchStatus::Orphaned(Orphan::Cycle(key("0/ul.0/li.0"))));
	}

	/// Inserts apply before sets in a layer, so a set on an inserted entity
	/// given first still lands, and a remove of an entity last, so a set
	/// beneath it given after it is shadowed.
	#[beet_core::test]
	fn two_patches_on_one_entity_in_layer_order() {
		let resolved = resolve(list(&["0/ul.0/li.0"]), &[vec![
			set(&format!("{INSERTED}/{TINT}"), value!({ "hue": 4 })),
			patch(INSERTED, PatchOp::Insert {
				after: None,
				components: default(),
			}),
		]]);
		resolved.unapplied().count().xpect_eq(0);
		tint(&resolved, INSERTED).xpect_eq(value!({ "hue": 4 }));

		let resolved = resolve(list(&["0/ul.0/li.0"]), &[vec![
			patch("0/ul.0/li.0", PatchOp::Remove),
			set(&format!("0/ul.0/li.0/{TINT}"), value!({ "hue": 4 })),
		]]);
		resolved.statuses()[0]
			.clone()
			.xpect_eq(vec![PatchStatus::Applied, PatchStatus::Shadowed]);
	}

	/// An author's next release adds the next authored key, which can never
	/// be an inserted one, so the insert keeps its place beside it.
	#[beet_core::test]
	fn an_insert_survives_a_release_adding_a_sibling() {
		let insert = vec![patch(INSERTED, PatchOp::Insert {
			after: Some(key("0/ul.0/li.1")),
			components: default(),
		})];
		let release = list(&["0/ul.0/li.0", "0/ul.0/li.1", "0/ul.0/li.2"]);
		let resolved = resolve(release, &[insert]);
		resolved.unapplied().count().xpect_eq(0);
		keys(&resolved)[2..].join(" ").xpect_eq(format!(
			"0/ul.0/li.0 0/ul.0/li.1 {INSERTED} 0/ul.0/li.2"
		));
	}

	/// What the scene no longer has orphans a patch, kept with its status,
	/// and the same patch applies again once a release restores it.
	#[beet_core::test]
	fn orphans_apply_again_when_their_target_returns() {
		let tint_at = |entity: &str| format!("{entity}/{TINT}");
		// a layer holds one patch per target, so the remove and the set of
		// `li.0`'s tint are two layers'
		let layers = vec![
			vec![
				set(&tint_at("0/ul.0/li.1"), value!({ "hue": 7 })),
				patch(INSERTED, PatchOp::Insert {
					after: Some(key("0/ul.0/li.9")),
					components: default(),
				}),
			],
			vec![patch(&tint_at("0/ul.0/li.0"), PatchOp::Remove)],
			vec![set(
				&tint_at("0/ul.0/li.0"),
				value!({ "shade": 3, "hue": 2 }),
			)],
		];
		let mut gone = list(&["0/ul.0/li.0"]);
		gone.entities[&key("0/ul.0/li.0")].remove(TINT);
		let resolved = resolve(gone, &layers);
		resolved.statuses().clone().xpect_eq(vec![
			vec![
				PatchStatus::Orphaned(Orphan::Entity(key("0/ul.0/li.1"))),
				PatchStatus::Orphaned(Orphan::Sibling(key("0/ul.0/li.9"))),
			],
			vec![PatchStatus::Orphaned(Orphan::Component(
				DefId::parse(TINT).unwrap(),
			))],
			vec![PatchStatus::Orphaned(Orphan::Fields(vec![
				FieldPath::parse("shade"),
			]))],
		]);
		// the insert lands last, and the field the type still has applies
		keys(&resolved).last().unwrap().xpect_eq(INSERTED);
		tint(&resolved, "0/ul.0/li.0").xpect_eq(value!({ "hue": 2 }));

		let restored = list(&["0/ul.0/li.0", "0/ul.0/li.1"]);
		let resolved = resolve(restored, &layers);
		resolved.statuses()[0][0]
			.clone()
			.xpect_eq(PatchStatus::Applied);
		tint(&resolved, "0/ul.0/li.1").xpect_eq(value!({ "hue": 7 }));
	}

	#[beet_core::test]
	fn a_later_layers_remove_shadows_and_a_later_set_adds_again() {
		let tint_at = format!("0/ul.0/li.0/{TINT}");
		let resolved = resolve(list(&["0/ul.0/li.0"]), &[
			vec![set(&tint_at, value!({ "hue": 4 }))],
			vec![patch("0/ul.0", PatchOp::Remove)],
		]);
		resolved.statuses()[0][0]
			.clone()
			.xpect_eq(PatchStatus::Shadowed);
		resolve(list(&["0/ul.0/li.0"]), &[
			vec![set(&tint_at, value!({ "hue": 4 }))],
			vec![patch(&tint_at, PatchOp::Remove)],
		])
		.statuses()[0][0]
			.clone()
			.xpect_eq(PatchStatus::Shadowed);
		// a later set over an earlier remove adds it again from its default
		resolve(list(&["0/ul.0/li.0"]), &[
			vec![patch(&tint_at, PatchOp::Remove)],
			vec![set(&tint_at, value!({ "hue": 4 }))],
		])
		.xmap(|resolved| tint(&resolved, "0/ul.0/li.0"))
		.xpect_eq(value!({ "hue": 4 }));
	}

	/// A component with no place is one of the scene's resources (design
	/// item 153), and an unknown type merges its maps by key.
	#[beet_core::test]
	fn patches_a_resource_with_no_place() {
		let mut body = list(&[]);
		body.resources
			.insert(THEME, value!({ "hue": 10, "tones": { "primary": 1 } }));
		let resolved = resolve(body, &[vec![
			set(THEME, value!({ "tones": { "accent": 2 } })),
			patch("org.beet.ui#themeTones", PatchOp::Remove),
		]]);
		resolved
			.body()
			.resources
			.get(THEME)
			.unwrap()
			.clone()
			.xpect_eq(
				value!({ "hue": 10, "tones": { "primary": 1, "accent": 2 } }),
			);
		resolved.statuses()[0][1]
			.clone()
			.xpect_eq(PatchStatus::Orphaned(Orphan::Component(
				DefId::parse("org.beet.ui#themeTones").unwrap(),
			)));
	}

	/// An inline record sets fields of its value, never replacing it.
	#[beet_core::test]
	fn an_inline_record_sets_fields_of_its_value() {
		let mut body = SceneBody::root(default());
		body.entities[&EntityKey::ROOT]
			.insert("org.beet.core#value", value!({ "count": 1, "step": 2 }));
		resolve(body, &[vec![patch(
			"0/org.beet.core#value",
			PatchOp::Set(value!({ "count": 5 })),
		)]])
		.body()
		.entities[&EntityKey::ROOT]
			.get("org.beet.core#value")
			.unwrap()
			.clone()
			.xpect_eq(value!({ "count": 5, "step": 2 }));
	}
}
