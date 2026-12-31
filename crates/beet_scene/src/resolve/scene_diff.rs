//! [`SceneDiff`]: two scene bodies compared by key.
use crate::prelude::*;
use beet_core::prelude::*;

/// Two scene bodies compared by [`EntityKey`], every [`SceneChange`]
/// between them in the second body's order: the resources' changes, then
/// each entity's as the second body holds it, then each entity it dropped.
/// Pure and target agnostic, the one diff the editor's plan and a review
/// read.
///
/// An entity is added, removed or moved, a move being a new parent or a
/// sibling reorder, the fewest siblings that keep their order staying put.
/// A component is added, removed or changed on an entity or among the
/// scene's resources, keyed as the body keys it, a def id or the name a
/// source wrote. `ChildOf` is structure, so it changes as a move and never
/// as a component.
///
/// It is not a patch set: [`patches`](Self::patches) answers the changes a
/// layer can spell, and what none spells is reported beside them.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_scene::prelude::*;
/// let before = SceneBody::root(EntityBody::from(value!({ "org.beet.ui#theme": { "hue": 1 } }).as_map().unwrap().clone()));
/// let after = SceneBody::root(EntityBody::from(value!({ "org.beet.ui#theme": { "hue": 2 } }).as_map().unwrap().clone()));
/// let diff = SceneDiff::new(&before, &after);
/// diff.changes().len().xpect_eq(1);
/// diff.changes()[0].to_string().xpect_eq("changed `hue` of `org.beet.ui#theme` on `0`");
/// ```
#[derive(Debug, Default, Clone, PartialEq, Get)]
pub struct SceneDiff {
	/// Every change, in the order the type's docs give.
	changes: Vec<SceneChange>,
	/// The sibling each added entity's insert follows: the nearest before
	/// it that no move places, since a layer applies inserts before moves.
	#[get(skip)]
	anchors: HashMap<EntityKey, Option<EntityKey>>,
}

/// One change a [`SceneDiff`] found. An `entity` of `None` is the scene's
/// resources.
#[derive(Debug, Clone, PartialEq)]
pub enum SceneChange {
	/// An entity only the second body holds, its components as it holds
	/// them, `ChildOf` among them.
	Inserted {
		/// Its key.
		entity: EntityKey,
		/// Its parent, or the element it is an attribute of, `None` for a root.
		parent: Option<EntityKey>,
		/// The sibling it follows, `None` when first.
		after: Option<EntityKey>,
		/// Its components.
		components: EntityBody,
	},
	/// An entity only the first body holds.
	Removed {
		/// Its key.
		entity: EntityKey,
		/// Its parent in the first body, `None` for a root.
		parent: Option<EntityKey>,
	},
	/// An entity both hold under another parent, or out of order among its
	/// siblings.
	Moved {
		/// Its key.
		entity: EntityKey,
		/// Its new parent where it changed, `Some(None)` for a root.
		parent: Option<Option<EntityKey>>,
		/// The sibling it now follows, `None` when first.
		after: Option<EntityKey>,
	},
	/// A component only the second body holds.
	ComponentAdded {
		/// The entity holding it.
		entity: Option<EntityKey>,
		/// Its key, a def id or a name a source wrote.
		key: SmolStr,
		/// Its value.
		value: Value,
	},
	/// A component only the first body holds.
	ComponentRemoved {
		/// The entity that held it.
		entity: Option<EntityKey>,
		/// Its key.
		key: SmolStr,
	},
	/// A component both hold with another value.
	ComponentChanged {
		/// The entity holding it.
		entity: Option<EntityKey>,
		/// Its key.
		key: SmolStr,
		/// Its value in the first body.
		before: Value,
		/// Its value in the second.
		after: Value,
		/// What the second sets over the first by field ([`Value::diff`]),
		/// the whole value where either is no map, an empty map where it
		/// only unsets.
		fields: Value,
		/// Each field path the first holds and the second drops, dotted.
		unset: Vec<SmolStr>,
	},
}

/// The patches a [`SceneDiff`] spells, and what it could not.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct DiffPatches {
	/// One layer's patches, in the order the changes came.
	pub patches: Vec<ScenePatch>,
	/// Each change no patch spells, with the reason.
	pub unspellable: Vec<(SceneChange, String)>,
}

impl SceneDiff {
	/// Compare `before` with `after`.
	pub fn new(before: &SceneBody, after: &SceneBody) -> Self {
		let child_of = DefId::of::<ChildOf>();
		let (old, new) = (Tree::of(before), Tree::of(after));
		let moved = Self::moved(&old, &new);
		let mut changes = Self::components(
			None,
			&before.resources,
			&after.resources,
			child_of.as_str(),
		);
		// an attribute comes and goes with the element it is of
		let attribute_of = |components: &EntityBody| {
			components
				.get(DefId::of::<AttributeOf>().as_str())
				.ok()
				.and_then(EntityKey::of_reference)
		};
		let mut anchors = HashMap::default();
		for (key, components) in &after.entities {
			let Some(previous) = before.entities.get(key) else {
				anchors.insert(
					key.clone(),
					new.preceding(key, |sibling| !moved.contains(sibling)),
				);
				changes.push(SceneChange::Inserted {
					entity: key.clone(),
					parent: new
						.parent(key)
						.or_else(|| attribute_of(components)),
					after: new.preceding(key, |_| true),
					components: components.clone(),
				});
				continue;
			};
			if moved.contains(key) {
				let parent = new.parent(key);
				changes.push(SceneChange::Moved {
					entity: key.clone(),
					parent: (old.parent(key) != parent).then_some(parent),
					after: new.preceding(key, |_| true),
				});
			}
			changes.extend(Self::components(
				Some(key),
				previous,
				components,
				child_of.as_str(),
			));
		}
		changes.extend(
			before
				.entities
				.keys()
				.filter(|key| !after.entities.contains_key(*key))
				.map(|key| SceneChange::Removed {
					entity: key.clone(),
					parent: old
						.parent(key)
						.or_else(|| attribute_of(&before.entities[key])),
				}),
		);
		Self { changes, anchors }
	}

	/// Whether the bodies are the same scene.
	pub fn is_empty(&self) -> bool { self.changes.is_empty() }

	/// The changes of one entity's or the resources' components, `ChildOf`
	/// aside.
	fn components(
		entity: Option<&EntityKey>,
		before: &EntityBody,
		after: &EntityBody,
		child_of: &str,
	) -> Vec<SceneChange> {
		let entity = || entity.cloned();
		let mut changes = Vec::new();
		for (key, value) in after.iter().filter(|(key, _)| *key != child_of) {
			match before.get(key) {
				Ok(previous) if previous == value => {}
				Ok(previous) => changes.push(SceneChange::ComponentChanged {
					entity: entity(),
					key: key.clone(),
					before: previous.clone(),
					after: value.clone(),
					fields: value
						.diff(previous)
						.unwrap_or_else(|| Value::Map(default())),
					unset: Self::unset(previous, value),
				}),
				Err(_) => changes.push(SceneChange::ComponentAdded {
					entity: entity(),
					key: key.clone(),
					value: value.clone(),
				}),
			}
		}
		changes.extend(
			before
				.iter()
				.filter(|(key, _)| *key != child_of && !after.contains(key))
				.map(|(key, _)| SceneChange::ComponentRemoved {
					entity: entity(),
					key: key.clone(),
				}),
		);
		changes
	}

	/// Every entity both bodies hold that moved: under another parent, or
	/// out of the longest run of siblings keeping their order.
	fn moved(old: &Tree, new: &Tree) -> HashSet<EntityKey> {
		let common = |key: &EntityKey| old.contains(key) && new.contains(key);
		let reparented = new
			.keys
			.iter()
			.filter(|key| common(key) && old.parent(key) != new.parent(key))
			.cloned()
			.collect::<HashSet<_>>();
		let stayed = |key: &EntityKey| common(key) && !reparented.contains(key);
		let mut moved = reparented.clone();
		for parent in new.parents() {
			let (first, second) = (
				old.children(parent.as_ref())
					.filter(|key| stayed(key))
					.collect::<Vec<_>>(),
				new.children(parent.as_ref())
					.filter(|key| stayed(key))
					.collect::<Vec<_>>(),
			);
			// the longest run kept in order stayed, every other sibling moved
			let kept = diff_ext::common(&first, &second)
				.into_iter()
				.map(|(_, j)| j)
				.collect::<HashSet<_>>();
			moved.extend(
				second
					.into_iter()
					.enumerate()
					.filter(|(j, _)| !kept.contains(j))
					.map(|(_, key)| key.clone()),
			);
		}
		moved
	}

	/// The patches of one layer that turn the first body into the second
	/// wherever a patch spells the change, `scene` the document they are
	/// rooted at, ie `main.bsx`, and what none spells: a component a
	/// source named and no def id keys, a set unsetting a map key, an
	/// added entity whose key no device mints, a move to the root.
	///
	/// An insert follows the nearest sibling already placed or inserted
	/// before it, and a move its sibling as the second body orders them,
	/// so a layer applying inserts then moves lands each where the second
	/// body holds it.
	pub fn patches(&self, scene: &str) -> DiffPatches {
		let removed = self
			.changes
			.iter()
			.filter_map(|change| match change {
				SceneChange::Removed { entity, .. } => Some(entity),
				_ => None,
			})
			.collect::<HashSet<_>>();
		let mut out = DiffPatches::default();
		for change in &self.changes {
			match self.patch(scene, change, &removed) {
				Ok(Some(patch)) => out.patches.push(patch),
				Ok(None) => {}
				Err(reason) => {
					out.unspellable.push((change.clone(), reason.to_string()))
				}
			}
		}
		out
	}

	/// The patch spelling `change`, `None` for a change another patch makes
	/// (an entity removed with its parent).
	fn patch(
		&self,
		scene: &str,
		change: &SceneChange,
		removed: &HashSet<&EntityKey>,
	) -> Result<Option<ScenePatch>> {
		let target =
			|entity: &Option<EntityKey>, key: &str| -> Result<String> {
				DefId::parse(key).map_err(|_| {
					bevyhow!(
						"`{key}` is held by the name a source wrote, where a patch \
					 names a def id"
					)
				})?;
				match entity {
					Some(entity) => format!("{scene}#{entity}/{key}"),
					None => format!("{scene}#{key}"),
				}
				.xok()
			};
		let patch = match change {
			SceneChange::ComponentAdded { entity, key, value } => {
				ScenePatch::parse(
					&target(entity, key)?,
					PatchOp::Set(value.clone()),
				)?
			}
			SceneChange::ComponentChanged {
				entity,
				key,
				fields,
				unset,
				..
			} => {
				if let Some(path) = unset.first() {
					bevybail!(
						"unsets `{path}`, which a set merging by key cannot"
					);
				}
				ScenePatch::parse(
					&target(entity, key)?,
					PatchOp::Set(fields.clone()),
				)?
			}
			SceneChange::ComponentRemoved { entity, key } => {
				ScenePatch::parse(&target(entity, key)?, PatchOp::Remove)?
			}
			SceneChange::Removed { parent, .. }
				if parent
					.as_ref()
					.is_some_and(|parent| removed.contains(parent)) =>
			{
				return Ok(None);
			}
			SceneChange::Removed { entity, .. } => {
				let target = format!("{scene}#{entity}");
				let address = SceneAddress::parse(&target, AddressRoot::Scene)?;
				// an attribute is removed by the component naming it
				let target = match address.attribute() {
					Some(_) => format!("{target}/{}", DefId::of::<Attribute>()),
					None => target,
				};
				ScenePatch::parse(&target, PatchOp::Remove)?
			}
			SceneChange::Inserted {
				entity,
				parent,
				components,
				..
			} => {
				if parent.is_none()
					|| ScenePatch::inserted_parent(entity) != *parent
				{
					bevybail!(
						"adds an entity whose key names no parent, `/+` and a \
						 tid, the key a device mints"
					);
				}
				let mut components = components.clone();
				components.remove(DefId::of::<ChildOf>().as_str());
				ScenePatch::parse(
					&format!("{scene}#{entity}"),
					PatchOp::Insert {
						after: self.anchors.get(entity).cloned().flatten(),
						components,
					},
				)?
			}
			SceneChange::Moved {
				entity,
				parent,
				after,
			} => {
				let parent = match parent {
					Some(None) => {
						bevybail!("moves to the root, which a move cannot name")
					}
					Some(Some(parent)) => Some(parent.clone()),
					None => None,
				};
				ScenePatch::parse(
					&format!("{scene}#{entity}"),
					PatchOp::Move {
						parent,
						after: after.clone(),
					},
				)?
			}
		};
		Ok(Some(patch))
	}

	/// `after` with each entity `before` lacks keyed as an insert keys one,
	/// its parent's key, `/+` and a fresh [`Tid`], where it holds a key a
	/// release could mint: an edit made as text, whose added entities a
	/// parser keyed by their structure, spelled as patches can spell it.
	/// A parent is keyed before its children, so a child takes its parent's
	/// new key, and every `ChildOf` and `AttributeOf` naming a rekeyed
	/// entity follows it. File order is kept.
	pub fn insert_keys(before: &SceneBody, after: SceneBody) -> SceneBody {
		let relations = [DefId::of::<ChildOf>(), DefId::of::<AttributeOf>()];
		let parent_of = |components: &EntityBody| {
			relations.iter().find_map(|relation| {
				components
					.get(relation.as_str())
					.ok()
					.and_then(EntityKey::of_reference)
			})
		};
		let mut renamed = HashMap::<EntityKey, EntityKey>::default();
		// file order puts a parent before its children
		for (key, components) in &after.entities {
			if before.entities.contains_key(key) || ScenePatch::is_inserted(key)
			{
				continue;
			}
			let Some(parent) = parent_of(components) else {
				continue;
			};
			let parent = renamed.get(&parent).cloned().unwrap_or(parent);
			renamed.insert(key.clone(), ScenePatch::insert_key(&parent));
		}
		if renamed.is_empty() {
			return after;
		}
		let entities = after
			.entities
			.into_iter()
			.map(|(key, mut components)| {
				for relation in &relations {
					if let Ok(target) = components.get(relation.as_str())
						&& let Some(target) = EntityKey::of_reference(target)
						&& let Some(next) = renamed.get(&target)
					{
						components.insert(relation.as_str(), next.reference());
					}
				}
				(renamed.get(&key).cloned().unwrap_or(key), components)
			})
			.collect();
		SceneBody {
			resources: after.resources,
			entities,
		}
	}

	/// Each field `after` drops that `before` holds, where both are maps,
	/// so a set merging by key would keep it, dotted.
	fn unset(before: &Value, after: &Value) -> Vec<SmolStr> {
		let (Value::Map(before), Value::Map(after)) = (before, after) else {
			return Vec::new();
		};
		let mut paths = Vec::new();
		for (key, value) in before.iter() {
			match after.get(key) {
				Err(_) => paths.push(key.clone()),
				Ok(next) => paths.extend(
					Self::unset(value, next)
						.into_iter()
						.map(|path| SmolStr::new(format!("{key}.{path}"))),
				),
			}
		}
		paths
	}
}

/// One body's structure: each entity's parent and its siblings in order.
struct Tree {
	keys: Vec<EntityKey>,
	parents: HashMap<EntityKey, Option<EntityKey>>,
}

impl Tree {
	fn of(body: &SceneBody) -> Self {
		let child_of = DefId::of::<ChildOf>();
		Self {
			keys: body.entities.keys().cloned().collect(),
			parents: body
				.entities
				.iter()
				.map(|(key, components)| {
					(
						key.clone(),
						components
							.get(child_of.as_str())
							.ok()
							.and_then(EntityKey::of_reference),
					)
				})
				.collect(),
		}
	}

	fn contains(&self, key: &EntityKey) -> bool {
		self.parents.contains_key(key)
	}

	fn parent(&self, key: &EntityKey) -> Option<EntityKey> {
		self.parents.get(key).cloned().flatten()
	}

	/// Every parent among the entities, `None` for the roots, in order.
	fn parents(&self) -> Vec<Option<EntityKey>> {
		let mut parents = vec![None];
		for key in &self.keys {
			let parent = self.parent(key);
			if !parents.contains(&parent) {
				parents.push(parent);
			}
		}
		parents
	}

	/// The children of `parent` in order, the roots for `None`.
	fn children<'a>(
		&'a self,
		parent: Option<&'a EntityKey>,
	) -> impl Iterator<Item = &'a EntityKey> {
		self.keys
			.iter()
			.filter(move |key| self.parent(key).as_ref() == parent)
	}

	/// The sibling before `key` that `keep` keeps, `None` when none is.
	fn preceding(
		&self,
		key: &EntityKey,
		keep: impl Fn(&EntityKey) -> bool,
	) -> Option<EntityKey> {
		let parent = self.parent(key);
		self.children(parent.as_ref())
			.take_while(|sibling| *sibling != key)
			.filter(|sibling| keep(sibling))
			.last()
			.cloned()
	}
}

impl core::fmt::Display for SceneChange {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		let on = |entity: &Option<EntityKey>| match entity {
			Some(entity) => format!("on `{entity}`"),
			None => "among the resources".to_string(),
		};
		match self {
			Self::Inserted { entity, .. } => write!(f, "inserted `{entity}`"),
			Self::Removed { entity, .. } => write!(f, "removed `{entity}`"),
			Self::Moved {
				entity,
				parent: Some(Some(parent)),
				..
			} => write!(f, "moved `{entity}` under `{parent}`"),
			Self::Moved {
				entity,
				parent: Some(None),
				..
			} => write!(f, "moved `{entity}` to the root"),
			Self::Moved { entity, .. } => {
				write!(f, "moved `{entity}` among its siblings")
			}
			Self::ComponentAdded { entity, key, .. } => {
				write!(f, "added `{key}` {}", on(entity))
			}
			Self::ComponentRemoved { entity, key } => {
				write!(f, "removed `{key}` {}", on(entity))
			}
			Self::ComponentChanged {
				entity,
				key,
				fields,
				unset,
				..
			} => {
				let quoted = |paths: &[SmolStr]| {
					paths
						.iter()
						.map(|path| format!("`{path}`"))
						.collect::<Vec<_>>()
						.join(", ")
				};
				let set = Self::leaves(fields);
				match (set.is_empty(), unset.is_empty()) {
					// a value that is no map changed whole
					(true, true) => write!(f, "changed `{key}` {}", on(entity)),
					(false, true) => write!(
						f,
						"changed {} of `{key}` {}",
						quoted(&set),
						on(entity)
					),
					(true, false) => write!(
						f,
						"unset {} of `{key}` {}",
						quoted(unset),
						on(entity)
					),
					(false, false) => write!(
						f,
						"changed {} and unset {} of `{key}` {}",
						quoted(&set),
						quoted(unset),
						on(entity)
					),
				}
			}
		}
	}
}

impl SceneChange {
	/// The dotted path of each value a change's fields set, none for a
	/// value set whole.
	fn leaves(fields: &Value) -> Vec<SmolStr> {
		let Value::Map(map) = fields else {
			return Vec::new();
		};
		let mut paths = Vec::new();
		for (key, value) in map.iter() {
			match Self::leaves(value) {
				nested if nested.is_empty() => paths.push(key.clone()),
				nested => paths.extend(
					nested
						.into_iter()
						.map(|path| SmolStr::new(format!("{key}.{path}"))),
				),
			}
		}
		paths
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	const TINT: &str = "org.beet.scene#tint";
	const MARK: &str = "org.beet.scene#mark";
	const THEME: &str = "org.beet.ui#theme";

	fn key(text: &str) -> EntityKey { EntityKey::parse(text).unwrap() }

	/// One entity of a generated scene, its children in order.
	#[derive(Debug, Clone)]
	struct Node {
		key: EntityKey,
		components: EntityBody,
		children: Vec<Node>,
	}

	impl Node {
		fn new(text: &str, components: Value) -> Self {
			Self {
				key: key(text),
				components: EntityBody::from(
					components.as_map().unwrap().clone(),
				),
				children: Vec::new(),
			}
		}

		fn with(mut self, children: impl IntoIterator<Item = Node>) -> Self {
			self.children.extend(children);
			self
		}

		/// The body this tree is, in file order, each child after its
		/// parent and before its parent's next sibling.
		fn body(&self, resources: Value) -> SceneBody {
			let mut body = SceneBody {
				resources: EntityBody::from(
					resources.as_map().unwrap().clone(),
				),
				entities: default(),
			};
			self.write(None, &mut body);
			body
		}

		fn write(&self, parent: Option<&EntityKey>, body: &mut SceneBody) {
			let mut components = self.components.clone();
			if let Some(parent) = parent {
				components.insert(
					DefId::of::<ChildOf>().as_str(),
					parent.reference(),
				);
			}
			body.entities.insert(self.key.clone(), components);
			for child in &self.children {
				child.write(Some(&self.key), body);
			}
		}

		/// Every node's index path below this one, itself first.
		fn paths(&self) -> Vec<Vec<usize>> {
			let mut paths = vec![Vec::new()];
			for (index, child) in self.children.iter().enumerate() {
				paths.extend(child.paths().into_iter().map(|mut path| {
					path.insert(0, index);
					path
				}));
			}
			paths
		}

		fn node(&mut self, path: &[usize]) -> &mut Node {
			path.iter()
				.fold(self, |node, index| &mut node.children[*index])
		}
	}

	fn page() -> Node {
		Node::new("0", value!({})).with([
			Node::new("0/h1.0", value!({ TINT: { "hue": 1, "rows": [1, 2] } })),
			Node::new("0/ul.0", value!({})).with([
				Node::new("0/ul.0/li.0", value!({ MARK: { "n": 0 } })),
				Node::new("0/ul.0/li.1", value!({})),
				Node::new("0/ul.0/li.2", value!({})),
			]),
			Node::new("0/p.0", value!({})),
		])
	}

	fn diff(before: &Node, after: &Node) -> SceneDiff {
		SceneDiff::new(&before.body(value!({})), &after.body(value!({})))
	}

	fn described(diff: &SceneDiff) -> Vec<String> {
		diff.changes().iter().map(ToString::to_string).collect()
	}

	/// Resolve `before` with the patches `diff` spells, the keys of the
	/// result and the result.
	fn resolve(before: &SceneBody, diff: &SceneDiff) -> SceneBody {
		let patches = diff.patches("main.bsx");
		patches.unspellable.xpect_empty();
		let resolved = ResolvedScene::resolve(
			before.clone(),
			&[patches.patches],
			default(),
		);
		resolved
			.statuses()
			.iter()
			.flatten()
			.all(|status| *status == PatchStatus::Applied)
			.xpect_true();
		resolved.body().clone()
	}

	/// The bodies equal, their entities in the same order.
	fn same(body: &SceneBody, other: &SceneBody) {
		body.entities
			.keys()
			.collect::<Vec<_>>()
			.xpect_eq(other.entities.keys().collect::<Vec<_>>());
		body.xpect_eq(other.clone());
	}

	#[beet_core::test]
	fn finds_each_component_change() {
		let before = page();
		let mut after = page();
		after
			.node(&[0])
			.components
			.insert(TINT, value!({ "hue": 2, "rows": [1, 2] }));
		after.node(&[2]).components.insert(MARK, value!({ "n": 1 }));
		after.node(&[1, 0]).components.remove(MARK);
		let diff = SceneDiff::new(
			&before.body(value!({ THEME: { "hue": 1 } })),
			&after.body(value!({ THEME: { "hue": 2 } })),
		);
		described(&diff).xpect_eq(vec![
			"changed `hue` of `org.beet.ui#theme` among the resources"
				.to_string(),
			"changed `hue` of `org.beet.scene#tint` on `0/h1.0`".into(),
			"removed `org.beet.scene#mark` on `0/ul.0/li.0`".into(),
			"added `org.beet.scene#mark` on `0/p.0`".into(),
		]);
		SceneDiff::new(&before.body(value!({})), &before.body(value!({})))
			.is_empty()
			.xpect_true();
	}

	#[beet_core::test]
	fn finds_each_entity_change() {
		let before = page();
		let mut after = page();
		// li.2 moves under the root, p.0 goes, a minted item lands first
		let moved = after.node(&[1]).children.remove(2);
		after.children.push(moved);
		after.children.remove(2);
		after.node(&[1]).children.insert(
			0,
			Node::new("0/ul.0/+3lf2a7kq3xc2a", value!({ MARK: { "n": 9 } })),
		);
		described(&diff(&before, &after)).xpect_eq(vec![
			"inserted `0/ul.0/+3lf2a7kq3xc2a`".to_string(),
			"moved `0/ul.0/li.2` under `0`".into(),
			"removed `0/p.0`".into(),
		]);
	}

	/// A reorder moves the fewest siblings that put them in order.
	#[beet_core::test]
	fn reads_a_reorder_as_moves() {
		let before = page();
		let mut after = page();
		after.node(&[1]).children.rotate_left(1);
		let diff = diff(&before, &after);
		described(&diff).xpect_eq(vec![
			"moved `0/ul.0/li.0` among its siblings".to_string(),
		]);
		same(
			&resolve(&before.body(value!({})), &diff),
			&after.body(value!({})),
		);
	}

	/// A list is set whole, so a set of the component reproduces it.
	#[beet_core::test]
	fn sets_a_list_whole() {
		let before = page();
		let mut after = page();
		after
			.node(&[0])
			.components
			.insert(TINT, value!({ "hue": 1, "rows": [3] }));
		let diff = diff(&before, &after);
		same(
			&resolve(&before.body(value!({})), &diff),
			&after.body(value!({})),
		);
	}

	/// A changed component names its fields, and its patch sets those
	/// alone, so a later layer's set of another field keeps both.
	#[beet_core::test]
	fn sets_only_the_fields_that_changed() {
		let before = page();
		let mut after = page();
		after.node(&[0]).components.insert(
			TINT,
			value!({ "hue": 1, "rows": [3], "edge": { "width": 2 } }),
		);
		after.node(&[1, 0]).components.insert(MARK, value!({}));
		let diff = diff(&before, &after);
		described(&diff).xpect_eq(vec![
			"changed `rows`, `edge.width` of `org.beet.scene#tint` on `0/h1.0`"
				.to_string(),
			"unset `n` of `org.beet.scene#mark` on `0/ul.0/li.0`".into(),
		]);
		let patches = diff.patches("main.bsx");
		patches.patches[0].op().clone().xpect_eq(PatchOp::Set(
			value!({ "rows": [3], "edge": { "width": 2 } }),
		));
		patches.unspellable[0]
			.1
			.as_str()
			.xpect_contains("unsets `n`");
	}

	/// What no patch spells is reported beside the patches.
	#[beet_core::test]
	fn reports_what_no_patch_spells() {
		let before = page();
		let mut after = page();
		after
			.node(&[0])
			.components
			.insert(TINT, value!({ "hue": 1 }));
		after.children.push(Node::new("0/p.1", value!({})));
		after.node(&[2]).components.insert("Spinner", value!({}));
		let reasons = diff(&before, &after)
			.patches("main.bsx")
			.unspellable
			.into_iter()
			.map(|(_, reason)| reason)
			.collect::<Vec<_>>();
		reasons.len().xpect_eq(3);
		reasons[0].as_str().xpect_contains("unsets `rows`");
		reasons[1]
			.as_str()
			.xpect_contains("the name a source wrote");
		reasons[2].as_str().xpect_contains("the key a device mints");
	}

	/// An element removed takes its attribute, no patch of its own spelling
	/// it, and an attribute removed alone is a patch that resolves.
	///
	/// REGRESSION: either removal diffed the attribute as `@class` on its
	/// element, which a patch is refused for naming.
	#[beet_core::test]
	fn removes_an_attribute_with_or_without_its_element() {
		let mut before = page().body(value!({}));
		let class = before
			.insert_attribute(
				&EntityKey::parse("0/p.0").unwrap(),
				"class",
				EntityBody::default()
					.with_typed(&Attribute::new("class"))
					.unwrap()
					.with_typed(&Value::str("lead"))
					.unwrap(),
			)
			.unwrap();
		let mut alone = before.clone();
		alone.entities.shift_remove(&class);
		same(&resolve(&before, &SceneDiff::new(&before, &alone)), &alone);

		let mut both = alone.clone();
		both.entities
			.shift_remove(&EntityKey::parse("0/p.0").unwrap());
		let diff = SceneDiff::new(&before, &both);
		let patches = diff.patches("main.bsx");
		patches.unspellable.xpect_empty();
		patches.patches.len().xpect_eq(1);
	}

	/// A deterministic stream of choices.
	struct Choices(u64);

	impl Choices {
		fn next(&mut self, bound: usize) -> usize {
			self.0 = self
				.0
				.wrapping_mul(6364136223846793005)
				.wrapping_add(1442695040888963407);
			((self.0 >> 33) as usize) % bound.max(1)
		}
	}

	/// One spellable change made to `tree` at random.
	fn mutate(tree: &mut Node, choices: &mut Choices, minted: &mut u64) {
		let paths = tree.paths();
		let path = paths[choices.next(paths.len())].clone();
		let value = choices.next(100) as i64;
		match choices.next(7) {
			0 => {
				tree.node(&path)
					.components
					.insert(TINT, value!({ "hue": value, "rows": [value] }));
			}
			1 => {
				tree.node(&path)
					.components
					.insert(MARK, value!({ "n": value }));
			}
			2 => {
				tree.node(&path).components.remove(MARK);
			}
			3 if !path.is_empty() => {
				let (index, parent) = path.split_last().unwrap();
				tree.node(parent).children.remove(*index);
			}
			4 => {
				*minted += 1;
				let node = tree.node(&path);
				let child = Node::new(
					&format!("{}/+{}", node.key, Tid::from_parts(*minted, 0)),
					value!({ MARK: { "n": value } }),
				);
				let index = choices.next(node.children.len() + 1);
				node.children.insert(index, child);
			}
			// a minted key names its parent, so only an authored one moves
			5 if !path.is_empty()
				&& !tree.node(&path).key.as_str().contains("/+") =>
			{
				let (index, parent) = path.split_last().unwrap();
				let moved = tree.node(parent).children.remove(*index);
				// a new parent outside what moved
				let targets = tree.paths();
				let target = targets[choices.next(targets.len())].clone();
				let node = tree.node(&target);
				let index = choices.next(node.children.len() + 1);
				node.children.insert(index, moved);
			}
			_ => {
				let node = tree.node(&path);
				if node.children.len() > 1 {
					let (first, second) = (
						choices.next(node.children.len()),
						choices.next(node.children.len()),
					);
					node.children.swap(first, second);
				}
			}
		}
	}

	/// Resolving a body with the patches of its diff from another gives the
	/// other, its entities in the same order, over generated cases.
	#[beet_core::test]
	fn patches_resolve_to_the_other_body() {
		let mut choices = Choices(7);
		let mut minted = 0;
		let mut seen =
			HashSet::<core::mem::Discriminant<SceneChange>>::default();
		for _ in 0..300 {
			let before = page();
			let mut after = page();
			for _ in 0..=choices.next(4) {
				mutate(&mut after, &mut choices, &mut minted);
			}
			let theme = value!({ THEME: { "hue": (choices.next(3) as i64) } });
			let (before, after) = (
				before.body(value!({ THEME: { "hue": 0 } })),
				after.body(theme),
			);
			let diff = SceneDiff::new(&before, &after);
			seen.extend(diff.changes().iter().map(core::mem::discriminant));
			same(&resolve(&before, &diff), &after);
		}
		// every kind of change was made
		seen.len().xpect_eq(6);
	}
}
