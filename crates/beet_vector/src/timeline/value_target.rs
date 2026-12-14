//! [`ValueTarget`], where one value a timeline changes lives in a world.
use crate::prelude::*;
use beet_core::prelude::reflect_value_ext;
use bevy::reflect::TypeRegistration;
use bevy::reflect::TypeRegistry;

/// Where one value a timeline changes lives in a world: an attribute of an
/// element, or a component or a field within one. A sample is written here
/// ([`write`](Self::write)) and a run reads the value there as a change
/// starts ([`read`](Self::read)).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValueTarget {
	/// An element's attribute, there or not.
	Attribute {
		/// The element.
		element: Entity,
		/// Its name on the element.
		name: SmolStr,
		/// Its own entity, `None` for one not there yet.
		entity: Option<Entity>,
	},
	/// A component of an entity, or a field within it.
	Component {
		/// The entity holding it, or that would.
		entity: Entity,
		/// The component, by def id or as markup names it.
		component: AddressComponent,
		/// The field within it, empty for the whole component.
		field: FieldPath,
	},
}

impl ValueTarget {
	/// The attribute `name` of `element`, found by name.
	pub fn attribute(
		world: &mut World,
		element: Entity,
		name: impl Into<SmolStr>,
	) -> Self {
		let name = name.into();
		let entity = ElementWorldMut::new(world.entity_mut(element))
			.attribute_entity(&name);
		Self::Attribute {
			element,
			name,
			entity,
		}
	}

	/// The registration of the component `component` names.
	///
	/// # Errors
	/// Errors where nothing registers it.
	pub fn registration<'a>(
		component: &AddressComponent,
		registry: &'a TypeRegistry,
		def_ids: &DefIds,
	) -> Result<&'a TypeRegistration> {
		match component {
			AddressComponent::Def(def) => {
				def_ids.registration(registry, def)?
			}
			AddressComponent::Named(name) => {
				ReflectName::new(name.clone()).carried_registration(registry)
			}
		}
		.ok_or_else(|| bevyhow!("names a component nothing registers"))
	}

	/// The value here now, `None` for an attribute not there.
	///
	/// # Errors
	/// Errors where the component is unregistered or absent, it has no such
	/// field, or its value has no serde form.
	pub fn read(&self, world: &World) -> Result<Option<TimelineValue>> {
		match self {
			Self::Attribute { entity, .. } => entity
				.and_then(|entity| world.get::<Value>(entity))
				.cloned()
				.map(TimelineValue::Value)
				.xok(),
			Self::Component {
				entity,
				component,
				field,
			} => {
				let registry = world.resource::<AppTypeRegistry>().read();
				let registration = Self::registration(
					component,
					&registry,
					world.resource::<DefIds>(),
				)?;
				let Some(reflect) = registration.data::<ReflectComponent>()
				else {
					bevybail!("names a type that is no component");
				};
				let Some(value) = reflect.reflect(world.entity(*entity)) else {
					bevybail!("names a component the entity lacks");
				};
				let access =
					reflect_value_ext::field_access(&field.to_string());
				let Ok(value) = value.reflect_path(access.as_str()) else {
					bevybail!("names `{field}`, which the component has not");
				};
				reflect_value_ext::reflect_to_value(value, &registry)
					.ok_or_else(|| {
						bevyhow!("holds a value with no serde form")
					})?
					.xmap(TimelineValue::Value)
					.xsome()
					.xok()
			}
		}
	}

	/// Writes `value` here: an attribute set, added where absent and removed
	/// where `value` is absent, and a component or a field within one applied
	/// by reflection, a whole component inserted where the entity lacks it.
	///
	/// # Errors
	/// Errors where the component is unregistered, a field's component is
	/// absent, it has no such field, or `value` is of another kind than its
	/// target.
	pub fn write(&self, world: &mut World, value: SampledValue) -> Result {
		match (self, value) {
			(
				Self::Attribute {
					element,
					name,
					entity,
				},
				SampledValue::Attribute(value),
			) => {
				match entity.filter(|entity| world.get_entity(*entity).is_ok())
				{
					Some(entity) => {
						if let Some(mut current) =
							world.get_mut::<Value>(entity)
						{
							current.set_if_neq(value);
						}
					}
					None => {
						ElementWorldMut::new(world.entity_mut(*element))
							.set_attribute(name.clone(), value);
					}
				}
			}
			(Self::Attribute { entity, .. }, SampledValue::Absent) => {
				if let Some(entity) = entity
					&& let Ok(attribute) = world.get_entity_mut(*entity)
				{
					attribute.despawn();
				}
			}
			(
				Self::Component {
					entity,
					component,
					field,
				},
				SampledValue::Field(value),
			) => {
				let registry = world.resource::<AppTypeRegistry>().clone();
				let registry = registry.read();
				let registration = Self::registration(
					component,
					&registry,
					world.resource::<DefIds>(),
				)?;
				let Some(reflect) = registration.data::<ReflectComponent>()
				else {
					bevybail!("names a type that is no component");
				};
				let mut entity = world.entity_mut(*entity);
				let value = value.as_ref().as_partial_reflect();
				match (field.is_empty(), reflect.reflect_mut(&mut entity)) {
					(true, Some(mut component)) => {
						component.try_apply(value)?
					}
					(true, None) => {
						reflect.insert(&mut entity, value, &registry)
					}
					(false, Some(mut component)) => {
						let access =
							reflect_value_ext::field_access(&field.to_string());
						let Ok(field_mut) =
							component.reflect_path_mut(access.as_str())
						else {
							bevybail!(
								"names `{field}`, which the component has not"
							);
						};
						field_mut.try_apply(value)?;
					}
					(false, None) => {
						bevybail!(
							"names a field of a component the entity lacks"
						)
					}
				}
			}
			(target, value) => {
				bevybail!("cannot write {value:?} at {target:?}")
			}
		}
		Ok(())
	}
}
