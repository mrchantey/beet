//! An element's attributes read and written by name, from the element's
//! side: [`ElementQueryMut`] in a system, [`ElementWorldMut`] with a world.
use crate::prelude::*;
use bevy::ecs::query::QueryEntityError;
use bevy::ecs::system::SystemParam;

/// The mutable twin of [`ElementQuery`], an element's attributes read and
/// written by name: `elements.get_mut(entity)?.set_attribute("fill", "red")`,
/// and read with [`Self::get`] in the same system.
#[derive(SystemParam)]
pub struct ElementQueryMut<'w, 's> {
	elements: Query<'w, 's, Option<&'static Attributes>, With<Element>>,
	attributes: Query<'w, 's, (&'static Attribute, &'static mut Value)>,
	commands: Commands<'w, 's>,
}

impl<'w, 's> ElementQueryMut<'w, 's> {
	/// The element `entity` to read, an error for an entity with no
	/// [`Element`].
	pub fn get(
		&self,
		entity: Entity,
	) -> Result<ElementRef<'_, 'w, 's>, QueryEntityError> {
		self.elements.get(entity)?;
		ElementRef {
			entity,
			query: self,
		}
		.xok()
	}

	/// The element `entity` to write, an error for an entity with no
	/// [`Element`].
	pub fn get_mut(
		&mut self,
		entity: Entity,
	) -> Result<ElementMut<'_, 'w, 's>, QueryEntityError> {
		self.elements.get(entity)?;
		ElementMut {
			entity,
			query: self,
		}
		.xok()
	}
}

impl ElementQueryMut<'_, '_> {
	/// The entity of `element`'s attribute `key`, the first of that name.
	fn find(&self, element: Entity, key: &str) -> Option<Entity> {
		self.elements
			.get(element)
			.ok()
			.flatten()?
			.iter()
			.find(|attribute| {
				self.attributes
					.get(*attribute)
					.is_ok_and(|(name, _)| name.as_str() == key)
			})
	}

	/// The value of `element`'s attribute `key`.
	fn value(&self, element: Entity, key: &str) -> Option<&Value> {
		self.attributes
			.get(self.find(element, key)?)
			.ok()
			.map(|(_, value)| value)
	}
}

/// One element's attributes, read by name, from [`ElementQueryMut::get`].
pub struct ElementRef<'a, 'w, 's> {
	entity: Entity,
	query: &'a ElementQueryMut<'w, 's>,
}

impl<'a> ElementRef<'a, '_, '_> {
	/// The element's entity.
	pub fn entity(&self) -> Entity { self.entity }

	/// The value of the attribute `key`.
	pub fn attribute(&self, key: &str) -> Option<&'a Value> {
		self.query.value(self.entity, key)
	}

	/// The attribute `key` where it holds a string.
	pub fn attribute_str(&self, key: &str) -> Option<&'a str> {
		self.attribute(key).and_then(|value| value.as_str().ok())
	}

	/// Whether the element has the attribute `key`.
	pub fn contains_attribute(&self, key: &str) -> bool {
		self.query.find(self.entity, key).is_some()
	}
}

/// One element's attributes, read and written by name, from
/// [`ElementQueryMut::get_mut`]. A write to an attribute already there lands
/// at once, marking nothing changed when the value is the same; adding one is
/// a command, so it is visible next flush.
pub struct ElementMut<'a, 'w, 's> {
	entity: Entity,
	query: &'a mut ElementQueryMut<'w, 's>,
}

impl ElementMut<'_, '_, '_> {
	/// The element's entity.
	pub fn entity(&self) -> Entity { self.entity }

	/// The value of the attribute `key`.
	pub fn attribute(&self, key: &str) -> Option<&Value> {
		self.query.value(self.entity, key)
	}

	/// The attribute `key` where it holds a string.
	pub fn attribute_str(&self, key: &str) -> Option<&str> {
		self.attribute(key).and_then(|value| value.as_str().ok())
	}

	/// Whether the element has the attribute `key`.
	pub fn contains_attribute(&self, key: &str) -> bool {
		self.query.find(self.entity, key).is_some()
	}

	/// Set the attribute `key` to `value`, adding it where absent.
	pub fn set_attribute(
		&mut self,
		key: impl Into<SmolStr>,
		value: impl Into<Value>,
	) -> &mut Self {
		self.set_attribute_with(key, value, ())
	}

	/// Set the attribute `key` to `value`, adding it with `extra` where
	/// absent, ie [`Derived`] for an attribute something else writes.
	pub fn set_attribute_with(
		&mut self,
		key: impl Into<SmolStr>,
		value: impl Into<Value>,
		extra: impl 'static + Send + Bundle,
	) -> &mut Self {
		let (key, value) = (key.into(), value.into());
		match self
			.query
			.find(self.entity, &key)
			.and_then(|entity| self.query.attributes.get_mut(entity).ok())
		{
			Some((_, mut current)) => {
				current.set_if_neq(value);
			}
			// found again as the command applies, so two writes add one
			None => {
				let element = self.entity;
				self.query.commands.queue(move |world: &mut World| {
					if let Ok(entity) = world.get_entity_mut(element) {
						ElementWorldMut::new(entity)
							.set_attribute_with(key, value, extra);
					}
				});
			}
		}
		self
	}

	/// Remove the attribute `key`, answering whether there was one.
	pub fn remove_attribute(&mut self, key: &str) -> bool {
		let existing = self.query.find(self.entity, key);
		if let Some(entity) = existing {
			self.query.commands.entity(entity).try_despawn();
		}
		existing.is_some()
	}

	/// Remove the attribute `key` where present, else add it, as html reads a
	/// boolean attribute, ie `open`, answering whether it is now present.
	pub fn toggle_attribute(&mut self, key: &str) -> bool {
		let removed = self.remove_attribute(key);
		if !removed {
			self.set_attribute(key, true);
		}
		!removed
	}
}

/// An element of a world, its attributes read and written by name, as
/// [`EntityWorldMut`] reads and writes components.
///
/// ```
/// # use beet_core::prelude::*;
/// let mut world = World::new();
/// let rect = world.spawn(Element::new("rect"));
/// let mut rect = ElementWorldMut::new(rect);
/// rect.set_attribute("fill", "red").set_attribute("fill", "blue");
/// rect.attribute("fill").unwrap().xpect_eq(Value::str("blue"));
/// rect.remove_attribute("fill").xpect_true();
/// rect.attribute("fill").xpect_none();
/// ```
pub struct ElementWorldMut<'w>(EntityWorldMut<'w>);

impl<'w> ElementWorldMut<'w> {
	/// The element `entity` is.
	pub fn new(entity: EntityWorldMut<'w>) -> Self { Self(entity) }

	/// The element's entity.
	pub fn id(&self) -> Entity { self.0.id() }

	/// The entity of the attribute `key`, the first of that name.
	pub fn attribute_entity(&self, key: &str) -> Option<Entity> {
		self.0.get::<Attributes>()?.iter().find(|attribute| {
			self.0
				.world()
				.get::<Attribute>(*attribute)
				.is_some_and(|name| name.as_str() == key)
		})
	}

	/// The value of the attribute `key`.
	pub fn attribute(&self, key: &str) -> Option<&Value> {
		self.0.world().get::<Value>(self.attribute_entity(key)?)
	}

	/// Set the attribute `key` to `value`, adding it where absent and marking
	/// nothing changed where it is already `value`.
	pub fn set_attribute(
		&mut self,
		key: impl Into<SmolStr>,
		value: impl Into<Value>,
	) -> &mut Self {
		self.set_attribute_with(key, value, ())
	}

	/// Set the attribute `key` to `value`, adding it with `extra` where
	/// absent, ie [`Derived`] for an attribute something else writes.
	pub fn set_attribute_with(
		&mut self,
		key: impl Into<SmolStr>,
		value: impl Into<Value>,
		extra: impl Bundle,
	) -> &mut Self {
		let (key, value) = (key.into(), value.into());
		let existing = self.attribute_entity(&key);
		let element = self.0.id();
		self.0.world_scope(|world| match existing {
			Some(entity) => {
				if let Some(mut current) = world.get_mut::<Value>(entity) {
					current.set_if_neq(value);
				}
			}
			None => {
				world.spawn((
					AttributeOf::new(element),
					Attribute::new(key),
					value,
					extra,
				));
			}
		});
		self
	}

	/// Remove the attribute `key`, answering whether there was one.
	pub fn remove_attribute(&mut self, key: &str) -> bool {
		let existing = self.attribute_entity(key);
		if let Some(entity) = existing {
			self.0.world_scope(|world| world.despawn(entity));
		}
		existing.is_some()
	}

	/// The entity this element is.
	pub fn into_inner(self) -> EntityWorldMut<'w> { self.0 }
}

impl<'w> From<EntityWorldMut<'w>> for ElementWorldMut<'w> {
	fn from(entity: EntityWorldMut<'w>) -> Self { Self::new(entity) }
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use bevy::ecs::system::SystemState;

	/// The values of `element`'s attributes, by name.
	fn attributes(world: &mut World, element: Entity) -> Vec<(String, Value)> {
		world.with_state::<ElementQuery, _>(|elements| {
			elements
				.get(element)
				.unwrap()
				.attributes
				.iter()
				.map(|attr| (attr.key().to_string(), attr.value.clone()))
				.collect()
		})
	}

	/// An absent attribute is added once however many writes find it absent,
	/// one present is written in place, and one removed is absent again.
	#[crate::test]
	fn writes_by_name() {
		let mut world = World::new();
		let rect = world.spawn(Element::new("rect")).id();
		world.with_state::<ElementQueryMut, _>(|mut elements| {
			let mut rect = elements.get_mut(rect).unwrap();
			rect.contains_attribute("fill").xpect_false();
			rect.set_attribute("fill", "red")
				.set_attribute("fill", "green");
		});
		world.flush();
		attributes(&mut world, rect)
			.xpect_eq(vec![("fill".into(), Value::str("green"))]);

		world.with_state::<ElementQueryMut, _>(|mut elements| {
			let mut rect = elements.get_mut(rect).unwrap();
			rect.set_attribute("fill", "blue");
			rect.attribute("fill").unwrap().xpect_eq(Value::str("blue"));
			rect.remove_attribute("stroke").xpect_false();
			rect.toggle_attribute("open").xpect_true();
		});
		world.flush();
		attributes(&mut world, rect).len().xpect_eq(2);

		world.with_state::<ElementQueryMut, _>(|mut elements| {
			let mut rect = elements.get_mut(rect).unwrap();
			rect.toggle_attribute("open").xpect_false();
			rect.remove_attribute("fill").xpect_true();
		});
		world.flush();
		attributes(&mut world, rect).len().xpect_eq(0);
	}

	/// A write to an element despawned before it applies adds nothing.
	#[crate::test]
	fn a_write_tolerates_a_despawned_element() {
		let mut world = World::new();
		let rect = world.spawn(Element::new("rect")).id();
		let mut state = SystemState::<ElementQueryMut>::new(&mut world);
		state
			.get_mut(&mut world)
			.unwrap()
			.get_mut(rect)
			.unwrap()
			.set_attribute("fill", "red");
		world.despawn(rect);
		state.apply(&mut world);
		world.query_once::<&Attribute>().len().xpect_eq(0);
	}
}
