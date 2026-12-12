//! [`AddressTarget`]: what a [`SceneAddress`] names in a world.
use crate::prelude::*;

/// What a [`SceneAddress`] names in a world, found through the
/// [`TemplateEntityMap`] of the document its place is in: an entity, an
/// attribute of an element, or a component or a field within one.
///
/// ```
/// # use beet_core::prelude::*;
/// let mut world = World::new();
/// let rect = world.spawn(Element::new("rect")).id();
/// let keys = TemplateEntityMap::from_pairs([(EntityKey::parse("bottom").unwrap(), rect)]);
/// let address = SceneAddress::parse("bottom/@fill", AddressRoot::Compiled).unwrap();
/// // an attribute not there yet names its element and its name
/// address
/// 	.resolve(&mut world, &keys)
/// 	.unwrap()
/// 	.xpect_eq(AddressTarget::Attribute(AttributeTarget {
/// 		element: rect,
/// 		name: "fill".into(),
/// 		entity: None,
/// 	}));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddressTarget {
	/// An entity, named by a place alone.
	Entity(Entity),
	/// An attribute of an element.
	Attribute(AttributeTarget),
	/// A component of an entity, or a field within it.
	Component {
		/// The entity holding it, or that would.
		entity: Entity,
		/// The component, as the address names it.
		component: AddressComponent,
		/// The field within it, empty for the whole component.
		field: FieldPath,
	},
}

/// An attribute an address names, there or not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttributeTarget {
	/// The element it is an attribute of.
	pub element: Entity,
	/// Its name on the element, `class` for a numbered duplicate addressed
	/// `@class.1`.
	pub name: SmolStr,
	/// Its own entity, `None` for one not there yet, which writing adds.
	pub entity: Option<Entity>,
}

impl SceneAddress {
	/// What this names in `world`, its place a key of `keys`, the document
	/// it is relative to. An attribute is found by name on its element, else
	/// by its own key, as markup keys a numbered duplicate (`0/p.0/@class.1`),
	/// and one in neither is absent, named by its element and its name.
	///
	/// # Errors
	/// Errors naming this address where it names no place, enters an
	/// instance, which keys its own entities, names a key `keys` holds no
	/// live entity for, or a field with no component.
	pub fn resolve(
		&self,
		world: &mut World,
		keys: &TemplateEntityMap,
	) -> Result<AddressTarget> {
		let key = match self.place().as_slice() {
			[key] => key,
			[] => bevybail!(
				"`{self}` names no place, so no entity of the document"
			),
			_ => bevybail!(
				"`{self}` enters an instance, whose scene keys its own \
				 entities"
			),
		};
		let Some(entity) = keys
			.world(key)
			.filter(|entity| world.get_entity(*entity).is_ok())
		else {
			bevybail!("`{self}` names `{key}`, which keys no entity here");
		};
		match (self.attribute(), self.component()) {
			(Some(name), _) => {
				Self::attribute_target(world, keys, key, entity, name)
					.xmap(AddressTarget::Attribute)
					.xok()
			}
			(None, Some(component)) => AddressTarget::Component {
				entity,
				component: component.clone(),
				field: self.field().clone(),
			}
			.xok(),
			(None, None) if self.field().is_empty() => {
				AddressTarget::Entity(entity).xok()
			}
			(None, None) => {
				bevybail!("`{self}` names a field of no component")
			}
		}
	}

	/// The attribute `name` of the element `entity` keyed `key`.
	fn attribute_target(
		world: &mut World,
		keys: &TemplateEntityMap,
		key: &EntityKey,
		element: Entity,
		name: &SmolStr,
	) -> AttributeTarget {
		let by_name = ElementWorldMut::new(world.entity_mut(element))
			.attribute_entity(name);
		// a numbered duplicate is keyed, never named, `class.1`
		let by_key = || {
			let attribute = EntityKey::parse(&format!("{key}/@{name}"))
				.ok()
				.and_then(|key| keys.world(key))?;
			(**world.get::<AttributeOf>(attribute)? == element)
				.then_some(attribute)
		};
		match by_name.or_else(by_key) {
			Some(attribute) => AttributeTarget {
				element,
				name: world
					.get::<Attribute>(attribute)
					.map(|attribute| (**attribute).clone())
					.unwrap_or_else(|| name.clone()),
				entity: Some(attribute),
			},
			None => AttributeTarget {
				element,
				name: name.clone(),
				entity: None,
			},
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	fn key(text: &str) -> EntityKey { EntityKey::parse(text).unwrap() }

	fn address(text: &str) -> SceneAddress {
		SceneAddress::parse(text, AddressRoot::Compiled).unwrap()
	}

	/// A `<p class="a" class="b">` keyed `0/p.0`, its second class keyed as
	/// markup keys a duplicate.
	fn paragraph() -> (World, Entity, [Entity; 2], TemplateEntityMap) {
		let mut world = World::new();
		let element = world.spawn(Element::new("p")).id();
		let first = world
			.spawn((
				AttributeOf::new(element),
				Attribute::new("class"),
				Value::str("a"),
			))
			.id();
		let second = world
			.spawn((
				AttributeOf::new(element),
				Attribute::new("class"),
				Value::str("b"),
			))
			.id();
		let keys = TemplateEntityMap::from_pairs([
			(key("0/p.0"), element),
			(key("0/p.0/@class"), first),
			(key("0/p.0/@class.1"), second),
		]);
		(world, element, [first, second], keys)
	}

	#[crate::test]
	fn finds_an_attribute_by_name_then_by_key() {
		let (mut world, element, [first, second], keys) = paragraph();
		address("0/p.0/@class")
			.resolve(&mut world, &keys)
			.unwrap()
			.xpect_eq(AddressTarget::Attribute(AttributeTarget {
				element,
				name: "class".into(),
				entity: Some(first),
			}));
		address("0/p.0/@class.1")
			.resolve(&mut world, &keys)
			.unwrap()
			.xpect_eq(AddressTarget::Attribute(AttributeTarget {
				element,
				name: "class".into(),
				entity: Some(second),
			}));
	}

	#[crate::test]
	fn names_an_entity_and_a_field() {
		let (mut world, element, _, keys) = paragraph();
		address("0/p.0")
			.resolve(&mut world, &keys)
			.unwrap()
			.xpect_eq(AddressTarget::Entity(element));
		let field = address("0/p.0/org.beet.core#value.count");
		field.resolve(&mut world, &keys).unwrap().xpect_eq(
			AddressTarget::Component {
				entity: element,
				component: field.component().clone().unwrap(),
				field: FieldPath::new(["count"]),
			},
		);
	}

	#[crate::test]
	fn refuses_what_names_no_entity() {
		let (mut world, _, _, keys) = paragraph();
		let mut refusal = |text: &str| {
			address(text)
				.resolve(&mut world, &keys)
				.unwrap_err()
				.to_string()
		};
		refusal("bottom/@fill").xpect_contains("keys no entity here");
		refusal("0/Instance.0>0/@fill").xpect_contains("enters an instance");
		SceneAddress::of_attribute("fill")
			.resolve(&mut world, &keys)
			.unwrap_err()
			.to_string()
			.xpect_contains("names no place");
	}
}
