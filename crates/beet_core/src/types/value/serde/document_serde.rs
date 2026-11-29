//! [`DocumentSerde`]: the reflect serde processor every [`Value`] bridge
//! runs, for the types whose document form is not their serde form.
use crate::prelude::*;
use bevy::reflect::PartialReflect;
use bevy::reflect::TypeRegistration;
use bevy::reflect::TypeRegistry;
use bevy::reflect::serde::ReflectDeserializerProcessor;
use bevy::reflect::serde::ReflectSerializerProcessor;
use bevy::reflect::serde::TypedReflectDeserializer;
use serde::de::DeserializeSeed;

/// Writes and reads the forms a document holds where a type's own serde
/// says something else, at any depth of a reflected value.
///
/// A bevy `Color` is the one today: its serde form is the colour space enum
/// it reflects as (`{"Srgba": {"red": 1.0, ..}}`), while a document, like
/// markup, holds a hex string (`"#FF0000"`), so its schema is a string
/// carrying [`StringConstraint::HexColor`] and a form edits it with a colour
/// picker. Written as its sRGB hex, eight bits a channel and the alpha only
/// when translucent, so a colour of another space or more precision reads
/// back as the nearest sRGB one. Read from a hex string, or from the
/// structural form, so a document written before either still loads.
///
/// Pass it to a `TypedReflectSerializer` or `TypedReflectDeserializer`
/// through `with_processor`. The read side buffers the colour's input as a
/// [`Value`], so it serves self-describing formats, which every [`Value`]
/// bridge is.
#[derive(Debug, Default, Clone, Copy)]
pub struct DocumentSerde;

impl ReflectSerializerProcessor for DocumentSerde {
	fn try_serialize<S>(
		&self,
		value: &dyn PartialReflect,
		_registry: &TypeRegistry,
		serializer: S,
	) -> Result<Result<S::Ok, S>, S::Error>
	where
		S: serde::Serializer,
	{
		#[cfg(feature = "bevy_color")]
		if let Some(color) = value.try_downcast_ref::<bevy::color::Color>() {
			return serializer
				.serialize_str(&color.to_srgba().to_hex())
				.map(Ok);
		}
		let _ = value;
		Ok(Err(serializer))
	}
}

impl ReflectDeserializerProcessor for DocumentSerde {
	fn try_deserialize<'de, D>(
		&mut self,
		registration: &TypeRegistration,
		registry: &TypeRegistry,
		deserializer: D,
	) -> Result<Result<Box<dyn PartialReflect>, D>, D::Error>
	where
		D: serde::Deserializer<'de>,
	{
		#[cfg(feature = "bevy_color")]
		if registration.type_id()
			== core::any::TypeId::of::<bevy::color::Color>()
		{
			use serde::Deserialize;
			use serde::de::Error;
			let value = Value::deserialize(deserializer)?;
			let color: Box<dyn PartialReflect> = match &value {
				Value::Str(hex) => bevy::color::Srgba::hex(hex.as_str())
					.map(|srgba| Box::new(bevy::color::Color::Srgba(srgba)))
					.map_err(|_| {
						D::Error::custom(format!(
							"invalid color {hex:?}: expected a hex string like \"#006c4f\""
						))
					})?,
				_ => TypedReflectDeserializer::new(registration, registry)
					.deserialize(ValueDeserializer::new(value))
					.map_err(D::Error::custom)?,
			};
			return Ok(Ok(color));
		}
		let _ = (registration, registry);
		Ok(Err(deserializer))
	}
}

#[cfg(all(test, feature = "bevy_color"))]
mod test {
	use crate::prelude::*;
	use bevy::color::Color;
	use bevy::reflect::FromReflect;
	use bevy::reflect::TypeRegistry;
	use bevy::reflect::serde::TypedReflectDeserializer;
	use bevy::reflect::serde::TypedReflectSerializer;
	use serde::de::DeserializeSeed;

	#[derive(Debug, PartialEq, Reflect)]
	struct Swatch {
		color: Color,
		accent: Option<Color>,
	}

	fn registry() -> TypeRegistry {
		let mut registry = TypeRegistry::default();
		registry.register::<Swatch>();
		registry
	}

	fn write(swatch: &Swatch, registry: &TypeRegistry) -> Value {
		Value::from_serde(TypedReflectSerializer::with_processor(
			swatch,
			registry,
			&DocumentSerde,
		))
		.unwrap()
	}

	fn read(value: Value, registry: &TypeRegistry) -> Swatch {
		let registration =
			registry.get(core::any::TypeId::of::<Swatch>()).unwrap();
		TypedReflectDeserializer::with_processor(
			registration,
			registry,
			&mut DocumentSerde,
		)
		.deserialize(ValueDeserializer::new(value))
		.map(|reflected| Swatch::from_reflect(reflected.as_ref()).unwrap())
		.unwrap()
	}

	/// A colour at any depth is its hex string, and reads back from one.
	#[crate::test]
	fn a_color_round_trips_as_hex() {
		let registry = registry();
		let swatch = Swatch {
			color: Color::srgb_u8(0, 108, 79),
			accent: Some(Color::srgba_u8(255, 0, 0, 128)),
		};
		let value = write(&swatch, &registry);
		value.clone().xpect_eq(value!({
			"color": "#006C4F",
			"accent": "#FF000080"
		}));
		read(value, &registry).xpect_eq(swatch);
	}

	/// The structural form still reads, and a malformed hex is refused.
	#[crate::test]
	fn reads_the_structural_form() {
		let registry = registry();
		read(
			value!({
				"color": { "Srgba": { "red": 1.0, "green": 0.0, "blue": 0.0, "alpha": 1.0 } },
				"accent": null
			}),
			&registry,
		)
		.xpect_eq(Swatch {
			color: Color::srgb(1., 0., 0.),
			accent: None,
		});
		let registration =
			registry.get(core::any::TypeId::of::<Swatch>()).unwrap();
		TypedReflectDeserializer::with_processor(
			registration,
			&registry,
			&mut DocumentSerde,
		)
		.deserialize(ValueDeserializer::new(
			value!({ "color": "beetroot", "accent": null }),
		))
		.xpect_err();
	}
}
