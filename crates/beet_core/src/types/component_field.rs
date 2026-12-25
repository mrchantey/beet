//! [`ComponentField`], a component's value or a field of it named as text,
//! and [`ComponentReader`], what reads it off many entities.
use crate::prelude::*;
use bevy::ecs::component::ComponentId;
use core::fmt;

/// A component, or a field within it, read off whichever entity holds it:
/// `Name`, `Tie.since`, or a component declared from data,
/// `com.example.garden#plot.row`.
///
/// What a view of many entities is told to read of each, ie the label of a
/// network's nodes, where a [`SceneAddress`] names one entity's value.
///
/// ```
/// # use beet_core::prelude::*;
/// let field = ComponentField::parse("Tie.since").unwrap();
/// field.to_string().xpect_eq("Tie.since");
/// field.words().xpect_eq("since");
/// ComponentField::parse("Name").unwrap().words().xpect_eq("name");
/// ComponentField::parse("bottom/Tie.since")
/// 	.unwrap_err()
/// 	.to_string()
/// 	.xpect_contains("names the entity `bottom`");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash, Reflect)]
#[reflect(opaque)]
#[reflect(Debug, Clone, PartialEq, Hash, Serialize, Deserialize)]
pub struct ComponentField(SceneAddress);

/// A [`ComponentField`] resolved in a world, so reading it off each of many
/// entities looks nothing up again.
#[derive(Clone)]
pub struct ComponentReader {
	id: ComponentId,
	/// How it reads by reflection, `None` for a component declared from
	/// data, whose value is a [`Value`] already.
	reflect: Option<ReflectComponent>,
	field: Vec<FieldSegment>,
	/// [`Self::field`] as reflection walks it.
	access: String,
}

impl ComponentField {
	/// Parses `text` as a component and an optional field within it.
	///
	/// # Errors
	/// Errors where `text` names an entity, an attribute or no component.
	pub fn parse(text: &str) -> Result<Self> {
		let address = SceneAddress::parse(text, AddressRoot::Entities)?;
		if address.component().is_none() {
			bevybail!(
				"`{text}` names no component, ie `Person` or `Person.name`"
			);
		}
		if let Some(entity) = address.entity() {
			bevybail!(
				"`{text}` names the entity `{entity}`, where every entity \
				 holding the component is read"
			);
		}
		Self(address).xok()
	}

	/// The component named.
	fn component(&self) -> &AddressComponent {
		self.0.component().as_ref().unwrap_or_else(|| {
			unreachable!("a parsed component field names a component")
		})
	}

	/// What this names as a person reads it: its field's last key, else its
	/// component's name, ie `since` of `Tie.since` and `street` of
	/// `Street.0`.
	pub fn words(&self) -> SmolStr {
		let field = self.0.field().iter().rev().find_map(|segment| {
			match segment {
				// a tuple's field is numbered, which names nothing
				FieldSegment::ObjectKey(key)
					if key.parse::<usize>().is_err() =>
				{
					Some(key.clone())
				}
				_ => None,
			}
		});
		let name = match (field, self.component()) {
			(Some(field), _) => field,
			(None, AddressComponent::Named(name)) => {
				ReflectName::new(name.clone()).short()
			}
			(None, AddressComponent::Def(def)) => {
				let text = def.to_string();
				text.rsplit(['#', '.']).next().unwrap_or(&text).into()
			}
		};
		field_name_ext::words(&name)
	}

	/// What reads this off an entity of `world`.
	///
	/// # Errors
	/// Errors where nothing registers the component.
	pub fn reader(&self, world: &mut World) -> Result<ComponentReader> {
		let reader = |id, reflect| ComponentReader {
			id,
			reflect,
			field: self.0.field().clone().into_inner(),
			access: reflect_value_ext::field_access(
				&self.0.field().to_string(),
			),
		};
		// a component declared from data is named by its def id
		if let AddressComponent::Def(def) = self.component()
			&& let Some(id) = DynamicComponents::get(world, &def.to_string())
		{
			return reader(id, None).xok();
		}
		let types = world.resource::<AppTypeRegistry>().clone();
		let registry = types.read();
		let registration = match self.component() {
			AddressComponent::Def(def) => {
				world.resource::<DefIds>().registration(&registry, def)?
			}
			AddressComponent::Named(name) => {
				ReflectName::new(name.clone()).carried_registration(&registry)
			}
		}
		.ok_or_else(|| {
			bevyhow!("`{self}` names a component nothing registers")
		})?;
		let reflect =
			registration.data::<ReflectComponent>().ok_or_else(|| {
				bevyhow!("`{self}` names a type that is no component")
			})?;
		reader(reflect.register_component(world), Some(reflect.clone())).xok()
	}
}

impl ComponentReader {
	/// The component read.
	pub fn id(&self) -> ComponentId { self.id }

	/// What `entity` holds, in its type's stored form, `None` where it holds
	/// no such component, field or value.
	pub fn read(&self, world: &World, entity: EntityRef) -> Option<Value> {
		let Some(reflect) = &self.reflect else {
			return DynamicComponents::value(world, entity, self.id)?
				.get_path(&self.field)
				.filter(|value| !value.is_null())
				.cloned();
		};
		let registry = world.resource::<AppTypeRegistry>().read();
		let component = reflect.reflect(entity)?;
		let store = |value: &dyn bevy::reflect::PartialReflect| {
			reflect_value_ext::reflect_to_value(value, &registry)
		};
		match component.reflect_path(self.access.as_str()) {
			Ok(value) => store(value),
			// a field beneath a [`Value`], which reflection sees whole
			Err(_) => store(component.as_partial_reflect())?
				.get_path(&self.field)
				.cloned(),
		}
		.filter(|value| !value.is_null())
	}
}

impl fmt::Display for ComponentField {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "{}", self.0)
	}
}

/// The field text, which [`ComponentField::parse`] reads back.
impl serde::Serialize for ComponentField {
	fn serialize<S: serde::Serializer>(
		&self,
		serializer: S,
	) -> Result<S::Ok, S::Error> {
		serializer.collect_str(self)
	}
}

impl<'de> serde::Deserialize<'de> for ComponentField {
	fn deserialize<D: serde::Deserializer<'de>>(
		deserializer: D,
	) -> Result<Self, D::Error> {
		let text = <SmolStr as serde::Deserialize>::deserialize(deserializer)?;
		Self::parse(&text).map_err(serde::de::Error::custom)
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// How well two people know each other.
	#[derive(Default, Component, Reflect)]
	#[reflect(Component, Default)]
	struct Tie {
		since: Option<u32>,
		note: Value,
	}

	/// A world knowing [`Tie`].
	fn world() -> World {
		let world = CorePlugin.into_world();
		world
			.resource::<AppTypeRegistry>()
			.write()
			.register::<Tie>();
		world
	}

	/// What `field` reads of `entity`.
	fn read(world: &mut World, field: &str, entity: Entity) -> Option<Value> {
		ComponentField::parse(field)
			.unwrap()
			.reader(world)
			.unwrap()
			.read(world, world.entity(entity))
	}

	#[crate::test]
	fn reads_a_field() {
		let mut world = world();
		let tie = world
			.spawn(Tie {
				since: Some(1987),
				note: value!({ "place": "the harbor" }),
			})
			.id();
		let bare = world.spawn(Tie::default()).id();
		read(&mut world, "Tie.since", tie).xpect_eq(Some(Value::from(1987u32)));
		read(&mut world, "Tie.note.place", tie)
			.xpect_eq(Some(Value::str("the harbor")));
		read(&mut world, "Tie.since", bare).xpect_none();
		read(&mut world, "Tie.missing", tie).xpect_none();
		ComponentField::parse("Rumor.since")
			.unwrap()
			.reader(&mut world)
			.err()
			.unwrap()
			.to_string()
			.xpect_contains("nothing registers");
	}

	/// A component declared from data reads as a typed one does.
	#[crate::test]
	fn reads_a_component_declared_from_data() {
		let mut world = world();
		let id = DynamicComponents::register(
			&mut world,
			"com.example.garden#plot",
			ValueSchema::Any,
		)
		.unwrap();
		let mut plot = world.spawn_empty();
		DynamicComponents::insert_value(&mut plot, id, value!({ "row": 3 }));
		let plot = plot.id();
		read(&mut world, "com.example.garden#plot.row", plot)
			.unwrap()
			.as_i64()
			.unwrap()
			.xpect_eq(3);
	}
}
