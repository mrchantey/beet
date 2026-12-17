//! [`TweenField`], the value a tween changes on its entity, and
//! [`LiveAddress`], a running document's key for it.
use crate::prelude::*;
use bevy::reflect::TypeRegistry;
use core::fmt;

/// The value a tween changes on its entity: the part of a [`SceneAddress`]
/// after its place, a component, an optional field and an optional view
/// part, ie `Transform.scale` or `Transform.rotation:z`, or an attribute, ie
/// `@fill`. Its component is named as markup names it or by def id.
///
/// Validated as the document builds, so one naming a place or nothing at all
/// is refused there. Whether its type and field exist is found as its tween
/// starts.
///
/// ```
/// # use beet_vector::prelude::*;
/// # use beet_core::prelude::*;
/// TweenField::parse("Transform.scale").unwrap().to_string().xpect_eq("Transform.scale");
/// TweenField::parse("@fill").unwrap().attribute().unwrap().xpect_eq("fill");
/// TweenField::parse("Transform.rotation:z").unwrap().view_part().unwrap().xpect_eq("z");
/// TweenField::parse("bottom/@fill")
/// 	.unwrap_err()
/// 	.to_string()
/// 	.xpect_contains("names the place `bottom`");
/// ```
#[derive(Debug, Default, Clone, PartialEq, Eq, Hash, Reflect)]
#[reflect(opaque)]
#[reflect(Debug, Default, Clone, PartialEq, Hash, Serialize, Deserialize)]
pub struct TweenField(SceneAddress);

/// A running document's key for one value a tween changes: the live entity
/// and its [`TweenField`]. A finished bake maps each to the
/// [`SceneAddress`] its document keys it by.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LiveAddress {
	/// The entity changed.
	pub entity: Entity,
	/// The value changed on it.
	pub field: TweenField,
}

impl TweenField {
	/// Parses `text` as the part of an address after its place.
	///
	/// # Errors
	/// Errors where `text` is no address, names a document or a place, or
	/// names neither a component nor an attribute.
	pub fn parse(text: &str) -> Result<Self> {
		let address = SceneAddress::parse(text, AddressRoot::Entities)
			.map_err(|err| bevyhow!("the tween field `{text}`: {err}"))?;
		if let Some(place) = address.entity() {
			bevybail!(
				"the tween field `{text}` names the place `{place}`, where the \
				 tween's entity is its `ActionOf`, ie `{}`",
				text.rsplit_once('/').map_or(text, |(_, field)| field)
			);
		}
		if address.attribute().is_none() && address.component().is_none() {
			bevybail!(
				"the tween field `{text}` names no component or attribute, ie \
				 `Transform.scale` or `@fill`"
			);
		}
		Self(address).xok()
	}

	/// Whether this names nothing, a tween's field left unauthored.
	pub fn is_empty(&self) -> bool { self.0 == SceneAddress::default() }

	/// The attribute named, if this names one.
	pub fn attribute(&self) -> Option<&SmolStr> { self.0.attribute().as_ref() }

	/// The view part named, if this names one.
	pub fn view_part(&self) -> Option<&SmolStr> { self.0.view_part().as_ref() }

	/// This field whole, its view part dropped.
	pub fn whole(&self) -> Self { Self(self.0.clone().without_view_part()) }

	/// Where the whole value this names lives on `entity`, a view part's
	/// field included.
	pub fn target(&self, world: &mut World, entity: Entity) -> AddressTarget {
		match (self.0.attribute(), self.0.component()) {
			(Some(name), _) => AttributeTarget::of(world, entity, name.clone())
				.xmap(AddressTarget::Attribute),
			(None, component) => AddressTarget::Component {
				entity,
				component: component.clone().unwrap_or_else(|| {
					unreachable!("a parsed tween field names a component")
				}),
				field: self.0.field().clone(),
			},
		}
	}

	/// This field at the entity of `place`, its component by def id as a
	/// stored timeline holds it.
	///
	/// # Errors
	/// Errors where its component is registered by nothing.
	pub fn at_place(
		&self,
		place: &SceneAddress,
		registry: &TypeRegistry,
		def_ids: &DefIds,
	) -> Result<SceneAddress> {
		let place = place.place().clone();
		match (self.0.attribute(), self.0.component()) {
			(Some(name), _) => {
				SceneAddress::of_attribute(name.clone()).with_place(place)
			}
			(None, Some(component)) => {
				let registration =
					AddressTarget::registration(component, registry, def_ids)?;
				let address =
					SceneAddress::of_component(AddressComponent::Def(
						def_ids.of(registry, registration.type_id())?,
					))
					.with_place(place)
					.with_field(self.0.field().clone());
				match self.0.view_part() {
					Some(part) => address.with_view_part(part.clone()),
					None => address,
				}
			}
			(None, None) => bevybail!("an empty tween field has no address"),
		}
		.xok()
	}
}

impl fmt::Display for TweenField {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "{}", self.0)
	}
}

/// The field text, which [`TweenField::parse`] reads back.
impl serde::Serialize for TweenField {
	fn serialize<S: serde::Serializer>(
		&self,
		serializer: S,
	) -> Result<S::Ok, S::Error> {
		serializer.collect_str(self)
	}
}

impl<'de> serde::Deserialize<'de> for TweenField {
	fn deserialize<D: serde::Deserializer<'de>>(
		deserializer: D,
	) -> Result<Self, D::Error> {
		let text = <SmolStr as serde::Deserialize>::deserialize(deserializer)?;
		Self::parse(&text).map_err(serde::de::Error::custom)
	}
}

impl fmt::Display for LiveAddress {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "{}/{}", self.entity, self.field)
	}
}

impl TimelineKey for LiveAddress {
	fn whole(&self) -> Self {
		Self {
			entity: self.entity,
			field: self.field.whole(),
		}
	}

	fn view_part(&self) -> Option<&SmolStr> { self.field.view_part() }
}

impl TimelineAddress for LiveAddress {
	fn target(
		&self,
		registry: &TypeRegistry,
		def_ids: &DefIds,
	) -> Result<TimelineTarget> {
		match (self.field.0.attribute(), self.field.0.component()) {
			(Some(_), _) => TimelineTarget::Attribute.xok(),
			(None, Some(component)) => {
				let registration =
					AddressTarget::registration(component, registry, def_ids)?;
				TimelineTarget::of_field(
					registration.type_info(),
					self.field.0.field(),
					self.field.0.view_part().as_ref(),
					registry,
				)
			}
			(None, None) => bevybail!("names no component or attribute"),
		}
	}
}
