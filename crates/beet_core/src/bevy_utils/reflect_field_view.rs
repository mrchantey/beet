//! [`FieldView`] and [`ReflectFieldView`]: a field's value seen as named
//! parts, so one part is read or changed alone while the field itself is
//! only ever stored, patched and merged whole.
use crate::prelude::*;
use bevy::math::EulerRot;
#[cfg(feature = "serde")]
use bevy::prelude::ReflectDefault;
use bevy::reflect::FromReflect;
use bevy::reflect::PartialReflect;
#[cfg(feature = "serde")]
use bevy::reflect::ReflectFromReflect;
use bevy::reflect::TypeInfo;
#[cfg(feature = "serde")]
use bevy::reflect::TypeRegistry;
use bevy::reflect::Typed;
use bevy::reflect::structs::StructInfo;
use bevy_reflect::CreateTypeData;
use core::any::TypeId;

/// A value seen as named parts, the fields of [`Self::Parts`], so one part of
/// a value whose stored form has none is changed alone, ie a rotation's angle
/// about Z, addressed `Transform.rotation:z`.
///
/// A view never reaches storage: a change of a part composes a new whole
/// value, which is what a patch, an edit history or a sync sees. Reading a
/// part back after writing it need not answer what was written, ie an angle
/// past a half turn reads back within one, so whatever eases or edits a part
/// holds its own value of it.
///
/// ```
/// # use beet_core::prelude::*;
/// let turned = Quat::from_rotation_z(30f32.to_radians());
/// turned.parts().z.xpect_close_within(30., 1e-3);
/// Quat::IDENTITY
/// 	.with_parts(EulerDegrees { x: 0., y: 0., z: 30. })
/// 	.angle_between(turned)
/// 	.xpect_close_within(0., 1e-3);
/// ```
pub trait FieldView: Reflect + Sized {
	/// The value as parts, each field one part by its name and type.
	type Parts: Struct + Typed + FromReflect;
	/// This value as its parts.
	fn parts(&self) -> Self::Parts;
	/// This value with its parts as `parts`.
	fn with_parts(&self, parts: Self::Parts) -> Self;
}

/// A rotation as three angles in degrees, in [`EulerRot::YXZ`]: yaw about Y,
/// then pitch about X, then roll about Z, the order a game editor's
/// inspector shows. Each reads in (-180, 180], pitch in [-90, 90], and any
/// angle is written, so a turn past a full one is a part eased past 360.
#[derive(Debug, Default, Clone, Copy, PartialEq, Reflect)]
#[reflect(Debug, Default, Clone, PartialEq)]
pub struct EulerDegrees {
	/// Pitch, about X.
	#[reflect(@FieldLabel("Pitch"))]
	pub x: f32,
	/// Yaw, about Y.
	#[reflect(@FieldLabel("Yaw"))]
	pub y: f32,
	/// Roll, about Z.
	#[reflect(@FieldLabel("Roll"))]
	pub z: f32,
}

impl FieldView for Quat {
	type Parts = EulerDegrees;

	fn parts(&self) -> EulerDegrees {
		let (yaw, pitch, roll) = self.to_euler(EulerRot::YXZ);
		// adding zero reads a negative zero as zero, so a part never shows `-0`
		let degrees = |radians: f32| radians.to_degrees() + 0.;
		EulerDegrees {
			x: degrees(pitch),
			y: degrees(yaw),
			z: degrees(roll),
		}
	}

	fn with_parts(&self, parts: EulerDegrees) -> Self {
		Quat::from_euler(
			EulerRot::YXZ,
			parts.y.to_radians(),
			parts.x.to_radians(),
			parts.z.to_radians(),
		)
	}
}

/// A color as its perceptual parts, its [`Oklcha`](bevy::color::Oklcha):
/// `lightness`, `chroma`, `hue` in degrees and `alpha`, so a hue eased past
/// 360 passes the wheel at an even lightness. Composed back into the color
/// space the color was in, so a color stays the variant it was authored as.
#[cfg(feature = "bevy_color")]
impl FieldView for bevy::color::Color {
	type Parts = bevy::color::Oklcha;

	fn parts(&self) -> bevy::color::Oklcha { (*self).into() }

	fn with_parts(&self, parts: bevy::color::Oklcha) -> Self {
		use bevy::color::Color;
		let color = Color::from(parts);
		match self {
			Color::Srgba(_) => Color::Srgba(color.into()),
			Color::LinearRgba(_) => Color::LinearRgba(color.into()),
			Color::Hsla(_) => Color::Hsla(color.into()),
			Color::Hsva(_) => Color::Hsva(color.into()),
			Color::Hwba(_) => Color::Hwba(color.into()),
			Color::Laba(_) => Color::Laba(color.into()),
			Color::Lcha(_) => Color::Lcha(color.into()),
			Color::Oklaba(_) => Color::Oklaba(color.into()),
			Color::Oklcha(_) => color,
			Color::Okhsla(_) => Color::Okhsla(color.into()),
			Color::Okhsva(_) => Color::Okhsva(color.into()),
			Color::Okhwba(_) => Color::Okhwba(color.into()),
			Color::Xyza(_) => Color::Xyza(color.into()),
		}
	}
}

/// Reflect type data for a type with a [`FieldView`], found by whatever
/// knows a field only by name, ie a timeline changing one part of it.
///
/// A type is marked where it is declared, `#[reflect(FieldView)]`, or for a
/// foreign type by the plugin reading it, ie `beet_vector`'s for `Quat`,
/// with `app.register_type_data::<Quat, ReflectFieldView>()`, so a runtime
/// reading no field view registers none.
#[derive(Clone, Copy)]
pub struct ReflectFieldView {
	/// The type seen as parts.
	type_id: TypeId,
	/// The parts struct's type.
	info: &'static TypeInfo,
	parts: fn(&dyn Reflect) -> Option<Box<dyn Reflect>>,
	part: fn(&dyn Reflect, usize) -> Option<Box<dyn Reflect>>,
	compose:
		fn(&dyn Reflect, &[Option<&dyn Reflect>]) -> Option<Box<dyn Reflect>>,
	compose_parts:
		fn(&dyn Reflect, &dyn PartialReflect) -> Option<Box<dyn Reflect>>,
}

impl ReflectFieldView {
	/// The type seen as parts.
	pub fn type_id(&self) -> TypeId { self.type_id }

	/// The parts, each a field by its name and type.
	pub fn info(&self) -> &'static StructInfo {
		self.info
			.as_struct()
			.expect("a field view's parts are a struct")
	}

	/// The parts struct's type, what a form over the parts is generated from.
	pub fn parts_type_info(&self) -> &'static TypeInfo { self.info }

	/// Every part of `value` at once, the view's parts struct, `None` where
	/// `value` is of another type.
	pub fn parts(&self, value: &dyn Reflect) -> Option<Box<dyn Reflect>> {
		(self.parts)(value)
	}

	/// Each part's name, in order.
	pub fn part_names(&self) -> &'static [&'static str] {
		self.info().field_names()
	}

	/// The index of the part named `name`, `None` where the view has none.
	pub fn part_index(&self, name: &str) -> Option<usize> {
		self.info().index_of(name)
	}

	/// The type of the part at `index`.
	pub fn part_type(&self, index: usize) -> Option<TypeId> {
		self.info().field_at(index).map(|field| field.type_id())
	}

	/// The part at `index` of `value`, `None` where `value` is of another
	/// type or the view has no such part.
	pub fn part(
		&self,
		value: &dyn Reflect,
		index: usize,
	) -> Option<Box<dyn Reflect>> {
		(self.part)(value, index)
	}

	/// `value` with each part given in `parts` in its place, by index, the
	/// rest as `value` holds them, `None` where any is of another type.
	pub fn compose(
		&self,
		value: &dyn Reflect,
		parts: &[Option<&dyn Reflect>],
	) -> Option<Box<dyn Reflect>> {
		(self.compose)(value, parts)
	}

	/// `value` with every part as `parts` holds it, a parts struct, `None`
	/// where either is of another type.
	pub fn compose_parts(
		&self,
		value: &dyn Reflect,
		parts: &dyn PartialReflect,
	) -> Option<Box<dyn Reflect>> {
		(self.compose_parts)(value, parts)
	}
}

/// A field view over values in their stored form.
#[cfg(feature = "serde")]
impl ReflectFieldView {
	/// The parts of `whole`, a value of the type in its stored form, in the
	/// parts struct's stored form, `whole` read as the type's default where
	/// it is null, ie a field a component's stored form leaves out.
	///
	/// ## Errors
	/// Errors where `whole` does not read as the type, or the type or its
	/// parts are not registered in `registry`.
	pub fn parts_value(
		&self,
		whole: &Value,
		registry: &TypeRegistry,
	) -> Result<Value> {
		let whole = self.read_whole(whole, registry)?;
		let parts = self.parts(whole.as_ref()).ok_or_else(|| {
			bevyhow!("a field view read parts of another type")
		})?;
		reflect_value_ext::reflect_to_value(
			parts.as_partial_reflect(),
			registry,
		)
		.ok_or_else(|| {
			bevyhow!(
				"`{}` has no stored form, register it",
				self.info.type_path()
			)
		})
	}

	/// `whole` with every part as `parts` holds them, each in its stored
	/// form, answered in the type's stored form: the one write a change of
	/// parts makes.
	///
	/// ## Errors
	/// Errors where either does not read as its type, or the type or its
	/// parts are not registered in `registry`.
	pub fn compose_value(
		&self,
		whole: &Value,
		parts: &Value,
		registry: &TypeRegistry,
	) -> Result<Value> {
		let whole = self.read_whole(whole, registry)?;
		let parts = reflect_value_ext::value_to_reflect(
			parts,
			Some(self.info.type_id()),
			registry,
		)?
		.ok_or_else(|| {
			bevyhow!("`{parts}` does not read as `{}`", self.info.type_path())
		})?;
		let composed = self
			.compose_parts(whole.as_ref(), parts.as_ref())
			.ok_or_else(|| {
				bevyhow!(
					"`{parts:?}` does not read as `{}`",
					self.info.type_path()
				)
			})?;
		reflect_value_ext::reflect_to_value(
			composed.as_partial_reflect(),
			registry,
		)
		.ok_or_else(|| bevyhow!("a composed value has no stored form"))
	}

	/// `whole` read as the type, its default where null.
	fn read_whole(
		&self,
		whole: &Value,
		registry: &TypeRegistry,
	) -> Result<Box<dyn Reflect>> {
		let registration = registry
			.get(self.type_id)
			.ok_or_else(|| bevyhow!("a field view's type is not registered"))?;
		let path = registration.type_info().type_path();
		if whole.is_null() {
			return registration
				.data::<ReflectDefault>()
				.map(ReflectDefault::default)
				.ok_or_else(|| bevyhow!("`{path}` has no default to read"));
		}
		let read = reflect_value_ext::value_to_reflect(
			whole,
			Some(self.type_id),
			registry,
		)?
		.ok_or_else(|| bevyhow!("`{whole}` does not read as `{path}`"))?;
		registration
			.data::<ReflectFromReflect>()
			.and_then(|from| from.from_reflect(read.as_ref()))
			.ok_or_else(|| bevyhow!("`{whole}` does not read as `{path}`"))
	}
}

impl<T: FieldView> CreateTypeData<T> for ReflectFieldView {
	fn create_type_data(_input: ()) -> Self {
		Self {
			type_id: TypeId::of::<T>(),
			info: {
				let info = T::Parts::type_info();
				info.as_struct().expect("a field view's parts are a struct");
				info
			},
			parts: |value| {
				Some(Box::new(value.downcast_ref::<T>()?.parts())
					as Box<dyn Reflect>)
			},
			part: |value, index| {
				value
					.downcast_ref::<T>()?
					.parts()
					.field_at(index)?
					.reflect_clone()
					.ok()
			},
			compose: |value, parts| {
				let value = value.downcast_ref::<T>()?;
				let mut whole = value.parts();
				for (index, part) in parts
					.iter()
					.enumerate()
					.filter_map(|(index, part)| Some((index, (*part)?)))
				{
					// a part of another type fails to apply
					whole
						.field_at_mut(index)?
						.try_apply(part.as_partial_reflect())
						.ok()?;
				}
				Some(Box::new(value.with_parts(whole)) as Box<dyn Reflect>)
			},
			compose_parts: |value, parts| {
				let value = value.downcast_ref::<T>()?;
				let parts = T::Parts::from_reflect(parts)?;
				Some(Box::new(value.with_parts(parts)) as Box<dyn Reflect>)
			},
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use bevy::reflect::FromReflect;
	use bevy_reflect::CreateTypeData;

	fn view_of<T: FieldView>() -> ReflectFieldView {
		<ReflectFieldView as CreateTypeData<T>>::create_type_data(())
	}

	#[crate::test]
	fn reads_each_angle_within_a_half_turn() {
		let parts = Quat::from_euler(
			EulerRot::YXZ,
			200f32.to_radians(),
			10f32.to_radians(),
			-170f32.to_radians(),
		)
		.parts();
		parts.x.xpect_close_within(10., 1e-3);
		parts.y.xpect_close_within(-160., 1e-3);
		parts.z.xpect_close_within(-170., 1e-3);
	}

	#[crate::test]
	fn composes_a_part_over_the_rest() {
		let tilted = Quat::from_rotation_x(20f32.to_radians());
		let turned = view_of::<Quat>()
			.compose(&tilted, &[None, None, Some(&45f32)])
			.unwrap()
			.downcast_ref::<Quat>()
			.copied()
			.unwrap()
			.parts();
		turned.x.xpect_close_within(20., 1e-3);
		turned.z.xpect_close_within(45., 1e-3);
	}

	/// A color's parts are its oklch, read back within tolerance and
	/// composed into the space it was in.
	#[cfg(feature = "bevy_color")]
	#[crate::test]
	fn a_color_round_trips_its_parts() {
		let color = Color::srgba(0.8, 0.3, 0.1, 0.9);
		let parts = color.parts();
		parts.alpha.xpect_close_within(0.9, 1e-4);
		let back = color.with_parts(parts);
		let Color::Srgba(back) = back else {
			panic!("composed into another space: {back:?}");
		};
		let color = color.to_srgba();
		for (read, written) in [
			(back.red, color.red),
			(back.green, color.green),
			(back.blue, color.blue),
			(back.alpha, color.alpha),
		] {
			read.xpect_close_within(written, 1e-4);
		}
	}

	/// A value's parts in their stored form, composed back into its stored
	/// form, a null whole read as the type's default.
	#[cfg(feature = "serde")]
	#[crate::test]
	fn stored_parts_compose_the_whole() {
		let mut registry = bevy::reflect::TypeRegistry::default();
		registry.register::<Quat>();
		registry.register::<EulerDegrees>();
		registry.register::<f32>();
		let view = view_of::<Quat>();
		let tilted = reflect_value_ext::reflect_to_value(
			&Quat::from_rotation_x(20f32.to_radians()),
			&registry,
		)
		.unwrap();
		let parts = view.parts_value(&tilted, &registry).unwrap();
		parts
			.get("x")
			.unwrap()
			.as_f64()
			.unwrap()
			.xpect_close_within(20., 1e-3);
		let turned = view
			.compose_value(
				&Value::Null,
				&value!({"x": 0., "y": 0., "z": 90.}),
				&registry,
			)
			.unwrap();
		let turned = reflect_value_ext::value_to_reflect(
			&turned,
			Some(core::any::TypeId::of::<Quat>()),
			&registry,
		)
		.unwrap()
		.and_then(|quat| Quat::from_reflect(quat.as_ref()))
		.unwrap();
		turned
			.angle_between(Quat::from_rotation_z(90f32.to_radians()))
			.xpect_close_within(0., 1e-3);
	}

	/// A length seen as its number and its unit, parts of two types.
	#[derive(Debug, Clone, PartialEq, Reflect)]
	struct Length(String);

	#[derive(Debug, Clone, Copy, PartialEq, Reflect)]
	enum Unit {
		Px,
		Percent,
	}

	#[derive(Reflect)]
	struct LengthParts {
		number: f32,
		unit: Unit,
	}

	impl FieldView for Length {
		type Parts = LengthParts;
		fn parts(&self) -> LengthParts {
			match self.0.strip_suffix('%') {
				Some(number) => LengthParts {
					number: number.parse().unwrap(),
					unit: Unit::Percent,
				},
				None => LengthParts {
					number: self.0.trim_end_matches("px").parse().unwrap(),
					unit: Unit::Px,
				},
			}
		}
		fn with_parts(&self, parts: LengthParts) -> Self {
			match parts.unit {
				Unit::Px => Self(format!("{}px", parts.number).into()),
				Unit::Percent => Self(format!("{}%", parts.number).into()),
			}
		}
	}

	#[crate::test]
	fn parts_have_their_own_types() {
		let view = view_of::<Length>();
		let width = Length("12px".into());
		view.part_index("unit").xpect_eq(Some(1));
		view.part_type(1)
			.xpect_eq(Some(core::any::TypeId::of::<Unit>()));
		view.part(&width, 0)
			.unwrap()
			.downcast_ref::<f32>()
			.copied()
			.xpect_eq(Some(12.));
		view.compose(&width, &[None, Some(&Unit::Percent)])
			.unwrap()
			.downcast_ref::<Length>()
			.cloned()
			.xpect_eq(Some(Length("12%".into())));
		// a part of another type composes nothing
		view.compose(&width, &[Some(&Unit::Percent)]).xpect_none();
	}
}
