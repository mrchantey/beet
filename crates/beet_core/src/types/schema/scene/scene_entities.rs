//! [`SceneEntities`]: a scene document's entities read as a relation graph,
//! and [`SceneEntitiesMut`], the vocabulary an edit to them needs.
use crate::prelude::*;
use bevy_reflect::TypeRegistry;

/// The `entities` of a scene document (a value of [`ValueSchema::scene`]), read
/// straight off the value as the graph each relation component draws.
///
/// The whole-document twin of the schema walk, which validates one component
/// at a time and so cannot see that a `ChildOf` leads back to its own entity.
/// Consumed twice: the document layer rejects a violating write
/// ([`assert_acyclic`](Self::assert_acyclic)) and an entity picker filters
/// the candidates that would violate it ([`would_cycle`](Self::would_cycle)).
///
/// The one place the entity shape is spelled: every reader goes through this
/// view and every writer through [`SceneEntitiesMut`], so the format can
/// change under them.
#[derive(Debug, Clone, Copy)]
pub struct SceneEntities<'a> {
	entities: &'a Map,
}

impl<'a> SceneEntities<'a> {
	/// The scene's `resources` field.
	pub const RESOURCES: &'static str = "resources";
	/// The scene's `entities` field.
	pub const ENTITIES: &'static str = "entities";

	/// The entities of `scene`.
	pub fn of(scene: &'a Value) -> Result<Self> {
		scene
			.as_map()?
			.get(Self::ENTITIES)?
			.as_map()?
			.xmap(|entities| Self { entities })
			.xok()
	}

	/// The entities of `scene`, to edit.
	pub fn of_mut(scene: &'a mut Value) -> Result<SceneEntitiesMut<'a>> {
		scene
			.as_map_mut()?
			.0
			.get_mut(Self::ENTITIES)
			.ok_or_else(|| bevyhow!("the scene holds no entities"))?
			.as_map_mut()?
			.xmap(|entities| SceneEntitiesMut { entities })
			.xok()
	}

	/// A scene document holding `entities`, each exactly its component map, in
	/// the given order, and no resources: the fixture every scene test starts
	/// from.
	pub fn scene<K: Into<EntityKey>>(
		entities: impl IntoIterator<Item = (K, Map)>,
	) -> Value {
		let mut scene = Value::map();
		scene.insert(Self::RESOURCES, Map::default()).unwrap();
		scene.insert(Self::ENTITIES, Map::default()).unwrap();
		let mut view = SceneEntities::of_mut(&mut scene).unwrap();
		for (key, components) in entities {
			view.insert_entity(key, components);
		}
		scene
	}

	/// The raw entity at `key` in a deserialized scene: what a conformance
	/// probe indexes, straight off the bytes rather than through this view, so
	/// the format is pinned independently of how it is read. `None` where there
	/// is none.
	pub fn entity_value(
		scene: &Value,
		key: impl Into<EntityKey>,
	) -> Option<&Value> {
		scene.get(Self::ENTITIES)?.get(key.into().as_str())
	}

	/// The path of the entity at `key` within its scene document: its
	/// component map, what a form over it binds.
	pub fn entity_path(key: impl Into<EntityKey>) -> FieldPath {
		FieldPath::new([
			FieldSegment::key(Self::ENTITIES),
			FieldSegment::key(key.into().as_str()),
		])
	}

	/// The scene address a field path into a scene document names: the
	/// file key of the entity, the def id of the component it descends into
	/// and the field below it, so `entities.3.org.beet.vnd.bevyecs#childOf`
	/// is `3/org.beet.vnd.bevyecs#childOf`. `None` for a path into anything
	/// else, which an entity picker takes to mean no relation to filter by.
	pub fn position(path: &[FieldSegment]) -> Option<SceneAddress> {
		match path {
			[
				FieldSegment::ObjectKey(entities),
				FieldSegment::ObjectKey(key),
				FieldSegment::ObjectKey(component),
				field @ ..,
			] if entities == Self::ENTITIES => {
				SceneAddress::of_component(DefId::parse(component).ok()?)
					.with_place([EntityKey::parse(key).ok()?])
					.with_field(field.into())
					.xsome()
			}
			_ => None,
		}
	}

	/// The file key of every entity, in **document order**, which is child
	/// order: the build path applies each `ChildOf` in this order, so a parent's
	/// `Children` come out in it.
	pub fn keys(&self) -> Result<Vec<EntityKey>> {
		self.entities
			.0
			.keys()
			.map(|key| EntityKey::parse(key))
			.collect()
	}

	/// The key a new entity takes: minted above every minted key the scene
	/// holds, so it collides with none.
	pub fn mint(&self) -> Result<EntityKey> {
		self.keys()?
			.iter()
			.filter_map(EntityKey::index)
			.max()
			.map(|index| index.saturating_add(1))
			.unwrap_or_default()
			.xmap(EntityKey::minted)
			.xok()
	}

	/// The file keys of the entities whose `relation` targets `parent`, in
	/// document order: for `ChildOf`, the `Children` the document describes.
	pub fn related(
		&self,
		relation: &DefId,
		parent: impl Into<EntityKey>,
	) -> Result<Vec<EntityKey>> {
		let parent = Some(parent.into());
		self.keys()?
			.into_iter()
			.filter(|key| self.target(key, relation) == parent)
			.collect::<Vec<_>>()
			.xok()
	}

	/// Whether the scene holds an entity at `key`.
	pub fn contains(&self, key: impl Into<EntityKey>) -> bool {
		self.entities.contains(key.into().as_str())
	}

	/// The components of the entity at `key`, which is the entity itself, if
	/// the scene holds one.
	pub fn components(&self, key: impl Into<EntityKey>) -> Option<&'a Map> {
		self.entities.0.get(key.into().as_str())?.as_map().ok()
	}

	/// The component keyed `component` of the entity at `key`, if it holds one.
	pub fn component(
		&self,
		key: impl Into<EntityKey>,
		component: &DefId,
	) -> Option<&'a Value> {
		self.components(key)?.0.get(component.as_str())
	}

	/// The entity `key`'s target under `relation` (a component's key), when
	/// it holds one.
	pub fn target(
		&self,
		key: impl Into<EntityKey>,
		relation: &DefId,
	) -> Option<EntityKey> {
		self.component(key, relation)
			.and_then(EntityKey::of_reference)
	}

	/// Whether pointing `source`'s `relation` at `target` would form a cycle:
	/// the target is the source, or reaches it through the same relation.
	///
	/// What an entity picker filters its candidates by, so a `ChildOf` dropdown
	/// never offers the entity's own descendants.
	pub fn would_cycle(
		&self,
		relation: &DefId,
		source: impl Into<EntityKey>,
		target: impl Into<EntityKey>,
	) -> bool {
		let (source, mut current) = (source.into(), target.into());
		// a chain longer than the entity count is already a cycle elsewhere
		for _ in 0..=self.entities.0.len() {
			if current == source {
				return true;
			}
			match self.target(&current, relation) {
				Some(next) => current = next,
				None => return false,
			}
		}
		true
	}

	/// The entities the relation at `position` (an entity and a relation
	/// component, ie [`position`](Self::position)) may target without
	/// violating the [`RelationMeta`] `types` registered for it, in document
	/// order: every entity for a relation free to cycle, else every one that
	/// does not lead back to the entity. An entity picker's options, and the first is the zero
	/// an added reference starts as, so a component added through a picker is
	/// valid before its target is chosen.
	pub fn candidates(
		&self,
		types: &TypeRegistry,
		def_ids: &DefIds,
		position: &SceneAddress,
	) -> Result<Vec<EntityKey>> {
		let (Some(source), Some(relation)) =
			(position.entity(), position.def())
		else {
			bevybail!(
				"`{position}` names no entity's component, so no relation"
			);
		};
		let acyclic = RelationMeta::of(types, def_ids, relation.as_str())?
			.is_some_and(|meta| meta.acyclic);
		self.keys()?
			.into_iter()
			.filter(|target| {
				!acyclic || !self.would_cycle(relation, source, target)
			})
			.collect::<Vec<_>>()
			.xok()
	}

	/// What the entity at `key` is called: its [`Name`] when it has one, else
	/// its file key and what it most is, ie `#3 div` for an element, `#4 @class`
	/// for an attribute, `#5 "hi"` for a text node, else the first component it
	/// holds that is not an owner relation, so a tag like `<Badge/>` reads as
	/// one.
	pub fn label(&self, key: impl Into<EntityKey>) -> String {
		let key = key.into();
		let Some(components) = self.components(&key) else {
			return format!("#{key}");
		};
		let text = |component: &str| {
			components
				.0
				.get(component)
				.and_then(|value| value.as_str().ok())
				.map(str::to_string)
		};
		// a name reads alone, unless it is the empty one a freshly added `Name`
		// starts as, which names nothing yet
		if let Some(name) =
			text(DefId::of::<Name>().as_str()).filter(|name| !name.is_empty())
		{
			return name;
		}
		let kind = if let Some(tag) = text(DefId::of::<Element>().as_str()) {
			tag
		} else if let Some(attribute) = text(DefId::of::<Attribute>().as_str())
		{
			format!("@{attribute}")
		} else if let Some(value) = text(DefId::of::<Value>().as_str()) {
			// a text node reads by its opening words, ended with an ellipsis
			// where they were cut, so a paragraph still fits a tree's rail
			let mut preview = value.chars().take(18).collect::<String>();
			if value.chars().count() > 18 {
				preview.push('…');
			}
			format!("{preview:?}")
		} else {
			let owners = [DefId::of::<ChildOf>(), DefId::of::<AttributeOf>()];
			components
				.0
				.keys()
				.find(|key| !owners.iter().any(|def| def.as_str() == *key))
				.map(|key| EntityBody::type_label(key).to_string())
				.unwrap_or_default()
		};
		match kind.is_empty() {
			true => format!("#{key}"),
			false => format!("#{key} {kind}"),
		}
	}

	/// Every relation `types` marks [`acyclic`](RelationMeta::acyclic) holds,
	/// else an error naming the relation and both entities of the edge that
	/// closes the cycle.
	///
	/// The document layer's check on a relation write: the world would only
	/// discover the cycle by panicking, so the document refuses it first.
	pub fn assert_acyclic(
		&self,
		types: &TypeRegistry,
		def_ids: &DefIds,
	) -> Result {
		for key in self.keys()? {
			let Some(components) = self.components(&key) else {
				continue;
			};
			for (relation, value) in components.0.iter() {
				// every fact the meta carries is read here, so a new one fails to
				// compile until this check says what it means
				let Some(RelationMeta { acyclic }) =
					RelationMeta::of(types, def_ids, relation)?.copied()
				else {
					continue;
				};
				let Some(target) = EntityKey::of_reference(value) else {
					continue;
				};
				// a key the registry resolved is a def id
				let relation = DefId::parse(relation)?;
				if acyclic && self.would_cycle(&relation, &key, &target) {
					match target == key {
						true => bevybail!(
							"relation `{relation}` on entity #{key} targets itself"
						),
						false => bevybail!(
							"relation `{relation}` from entity #{key} to #{target} \
							would cycle: #{target} already leads back to #{key}"
						),
					}
				}
			}
		}
		OK
	}
}

/// The writing twin of [`SceneEntities`]: the edits a scene document takes,
/// each landing in the shape the view reads, so no editor spells it.
#[derive(Debug)]
pub struct SceneEntitiesMut<'a> {
	entities: &'a mut Map,
}

impl<'a> SceneEntitiesMut<'a> {
	/// Insert an entity holding `components` at `key`, last in document order
	/// (so last among its siblings), replacing any entity there.
	pub fn insert_entity(
		&mut self,
		key: impl Into<EntityKey>,
		components: Map,
	) {
		self.entities.insert(key.into().as_str(), components);
	}

	/// Remove the entity at `key`, answering whether the scene held one. What
	/// it owned stays: an editor removes a subtree by walking the view first.
	pub fn remove_entity(&mut self, key: impl Into<EntityKey>) -> bool {
		self.entities.remove(key.into().as_str()).is_some()
	}

	/// Move the entity at `key` to document position `index`, the edit a
	/// reorder makes: document order is child order.
	pub fn move_entity(
		&mut self,
		key: impl Into<EntityKey>,
		index: usize,
	) -> Result {
		let key = key.into();
		let from = self
			.entities
			.0
			.get_index_of(key.as_str())
			.ok_or_else(|| bevyhow!("the scene holds no entity #{key}"))?;
		self.entities.0.move_index(from, index);
		OK
	}

	/// The components of the entity at `key`, to edit.
	pub fn components_mut(
		&mut self,
		key: impl Into<EntityKey>,
	) -> Option<&mut Map> {
		self.entities
			.0
			.get_mut(key.into().as_str())?
			.as_map_mut()
			.ok()
	}

	/// The component keyed `component` of the entity at `key`, to edit.
	pub fn component_mut(
		&mut self,
		key: impl Into<EntityKey>,
		component: &DefId,
	) -> Option<&mut Value> {
		self.components_mut(key)?.0.get_mut(component.as_str())
	}

	/// Set the component keyed `component` of the entity at `key`, adding it last
	/// if the entity lacks one; an error for an entity the scene lacks.
	pub fn insert_component(
		&mut self,
		key: impl Into<EntityKey>,
		component: &DefId,
		value: impl Into<Value>,
	) -> Result {
		let key = key.into();
		self.components_mut(&key)
			.ok_or_else(|| bevyhow!("the scene holds no entity #{key}"))?
			.insert(component.as_str(), value);
		OK
	}

	/// Remove the component keyed `component` from the entity at `key`, answering
	/// it if there was one.
	pub fn remove_component(
		&mut self,
		key: impl Into<EntityKey>,
		component: &DefId,
	) -> Option<Value> {
		self.components_mut(key)?.remove(component.as_str())
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use bevy_reflect::TypeRegistry;

	const CHILD_OF: DefId = def_id!("org.beet.vnd.bevyecs#childOf");

	/// The `ChildOf` of the entity keyed `key`.
	fn child_of_at(key: u32) -> SceneAddress {
		SceneAddress::of_component(CHILD_OF).with_place([key])
	}
	const NAME: DefId = def_id!("org.beet.vnd.bevyecs#name");
	const ELEMENT: DefId = def_id!("org.beet.core#element");
	const ATTRIBUTE: DefId = def_id!("org.beet.core#attribute");
	const VALUE: DefId = def_id!("org.beet.core#value");

	fn types() -> TypeRegistry {
		let mut types = TypeRegistry::default();
		RelationMeta::acyclic().register::<ChildOf>(&mut types);
		types
	}

	/// The components of a child of `parent`.
	fn child(parent: u32) -> Map {
		Map::new([(CHILD_OF.as_str(), EntityKey::from(parent).reference())])
	}

	/// A root with a chain of two children: `0 <- 1 <- 2`.
	fn scene() -> Value {
		SceneEntities::scene([
			(0, Map::default()),
			(1, child(0)),
			(2, child(1)),
		])
	}

	/// Set entity `key`'s parent, the write an editor's `ChildOf` picker lands.
	fn reparent(scene: &mut Value, key: u32, parent: u32) {
		SceneEntities::of_mut(scene)
			.unwrap()
			.insert_component(
				key,
				&CHILD_OF,
				EntityKey::from(parent).reference(),
			)
			.unwrap();
	}

	#[crate::test]
	fn a_tree_is_acyclic() {
		let scene = scene();
		let entities = SceneEntities::of(&scene).unwrap();
		entities.assert_acyclic(&types(), &default()).unwrap();
		entities.keys().unwrap().xpect_eq(vec![0, 1, 2]);
		entities.mint().unwrap().xpect_eq(3);
		entities.target(2, &CHILD_OF).unwrap().xpect_eq(1);
		entities.target(0, &CHILD_OF).xpect_none();
	}

	/// The edits land in the shape the view reads, and in document order: an
	/// inserted entity comes last, a moved one where it was put, a removed
	/// component is gone and a removed entity with it.
	#[crate::test]
	fn edits_round_trip_through_the_view() {
		let mut scene = scene();
		let mut entities = SceneEntities::of_mut(&mut scene).unwrap();
		entities.insert_entity(3, child(0));
		entities.insert_component(3, &NAME, "c").unwrap();
		entities.insert_component(9, &NAME, "nobody").unwrap_err();
		*entities.component_mut(3, &NAME).unwrap() = Value::str("d");
		entities.move_entity(3, 1).unwrap();
		entities.move_entity(9, 0).unwrap_err();
		entities.remove_component(1, &CHILD_OF).unwrap();
		entities.remove_entity(2).xpect_true();
		entities.remove_entity(2).xpect_false();
		let entities = SceneEntities::of(&scene).unwrap();
		entities.keys().unwrap().xpect_eq(vec![0, 3, 1]);
		entities
			.component(3, &NAME)
			.unwrap()
			.as_str()
			.unwrap()
			.xpect_eq("d");
		entities.target(3, &CHILD_OF).unwrap().xpect_eq(0);
		entities.target(1, &CHILD_OF).xpect_none();
		entities.components(1).unwrap().0.len().xpect_eq(0);
		entities.related(&CHILD_OF, 0).unwrap().xpect_eq(vec![3]);
	}

	/// Reparenting the root under its grandchild is rejected naming the
	/// relation and both entities of the write.
	#[crate::test]
	fn a_cyclic_write_is_rejected() {
		let mut scene = scene();
		reparent(&mut scene, 0, 2);
		SceneEntities::of(&scene)
			.unwrap()
			.assert_acyclic(&types(), &default())
			.unwrap_err()
			.to_string()
			.xpect_contains(&CHILD_OF)
			.xpect_contains("#0")
			.xpect_contains("#2");
	}

	#[crate::test]
	fn a_self_reference_is_rejected() {
		let mut scene = scene();
		reparent(&mut scene, 1, 1);
		SceneEntities::of(&scene)
			.unwrap()
			.assert_acyclic(&types(), &default())
			.unwrap_err()
			.to_string()
			.xpect_contains(&CHILD_OF)
			.xpect_contains("#1 targets itself");
	}

	/// The picker's question: which candidates would a reparent of `1` cycle
	/// on? Its own subtree and itself, never its parent or a sibling.
	#[crate::test]
	fn a_picker_filters_the_subtree() {
		let mut scene = scene();
		SceneEntities::of_mut(&mut scene)
			.unwrap()
			.insert_entity(3, child(0));
		let entities = SceneEntities::of(&scene).unwrap();
		entities.would_cycle(&CHILD_OF, 1, 1).xpect_true();
		entities.would_cycle(&CHILD_OF, 1, 2).xpect_true();
		entities.would_cycle(&CHILD_OF, 1, 0).xpect_false();
		entities.would_cycle(&CHILD_OF, 1, 3).xpect_false();
	}

	/// The picker's options for a reparent of `1`: every entity but itself and
	/// its subtree, the first of which is the zero an added `ChildOf` starts
	/// as; an unmarked relation offers every entity.
	#[crate::test]
	fn candidates_honor_the_relation_meta() {
		let mut scene = scene();
		SceneEntities::of_mut(&mut scene)
			.unwrap()
			.insert_entity(3, child(0));
		let entities = SceneEntities::of(&scene).unwrap();
		entities
			.candidates(&types(), &default(), &child_of_at(1))
			.unwrap()
			.xpect_eq(vec![0, 3]);
		entities
			.candidates(&TypeRegistry::default(), &default(), &child_of_at(1))
			.unwrap()
			.xpect_eq(vec![0, 1, 2, 3]);
	}

	/// An entity is called by its name, else by its key and what it most is.
	#[crate::test]
	fn labels_say_what_an_entity_is() {
		let scene = SceneEntities::scene([
			(0, Map::new([(NAME.as_str(), "root")])),
			(
				1,
				Map::new([
					(ELEMENT.as_str(), Value::str("div")),
					(CHILD_OF.as_str(), EntityKey::from(0).reference()),
				]),
			),
			(
				2,
				Map::new([
					(ATTRIBUTE.as_str(), "class"),
					(VALUE.as_str(), "card"),
				]),
			),
			(3, Map::new([(VALUE.as_str(), "hello")])),
			(
				6,
				Map::new([(VALUE.as_str(), "a paragraph long enough to cut")]),
			),
			(
				4,
				Map::new([
					(CHILD_OF.as_str(), EntityKey::from(0).reference()),
					("com.example.widgets#toggle", Value::map()),
				]),
			),
			(
				7,
				Map::new([
					(CHILD_OF.as_str(), EntityKey::from(0).reference()),
					("Held", Value::map()),
				]),
			),
			(5, Map::default()),
		]);
		let entities = SceneEntities::of(&scene).unwrap();
		entities.label(0).xpect_eq("root");
		entities.label(1).xpect_eq("#1 div");
		let mut unnamed = scene.clone();
		SceneEntities::of_mut(&mut unnamed)
			.unwrap()
			.insert_component(1, &NAME, "")
			.unwrap();
		SceneEntities::of(&unnamed)
			.unwrap()
			.label(1)
			.xpect_eq("#1 div");
		entities.label(2).xpect_eq("#2 @class");
		entities.label(3).xpect_eq("#3 \"hello\"");
		entities.label(6).xpect_eq("#6 \"a paragraph long e…\"");
		entities.label(4).xpect_eq("#4 Toggle");
		entities.label(7).xpect_eq("#7 Held");
		entities.label(5).xpect_eq("#5");
		entities.label(9).xpect_eq("#9");
	}

	/// An unmarked relation stays free to cycle: the meta is opt-in.
	#[crate::test]
	fn an_unmarked_relation_may_cycle() {
		let mut scene = scene();
		reparent(&mut scene, 0, 2);
		SceneEntities::of(&scene)
			.unwrap()
			.assert_acyclic(&TypeRegistry::default(), &default())
			.unwrap();
	}

	#[crate::test]
	fn position_is_an_address() {
		let path =
			FieldPath::new(["entities", "3", CHILD_OF.as_str(), "target"]);
		SceneEntities::position(&path)
			.unwrap()
			.to_string()
			.xpect_eq("3/org.beet.vnd.bevyecs#childOf.target");
		SceneEntities::position(&FieldPath::new([
			"resources",
			"3",
			CHILD_OF.as_str(),
		]))
		.xpect_none();
	}
}
