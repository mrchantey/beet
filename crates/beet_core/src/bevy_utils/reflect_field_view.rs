//! [`FieldView`] and [`ReflectFieldView`]: a field's value seen as named
//! parts, so one part is read or changed alone while the field itself is
//! only ever stored, patched and merged whole.
use crate::prelude::*;
use bevy::math::EulerRot;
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
	type Parts: Struct + Typed;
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
	pub x: f32,
	/// Yaw, about Y.
	pub y: f32,
	/// Roll, about Z.
	pub z: f32,
}

impl FieldView for Quat {
	type Parts = EulerDegrees;

	fn parts(&self) -> EulerDegrees {
		let (yaw, pitch, roll) = self.to_euler(EulerRot::YXZ);
		EulerDegrees {
			x: pitch.to_degrees(),
			y: yaw.to_degrees(),
			z: roll.to_degrees(),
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

/// Reflect type data for a type with a [`FieldView`], found by whatever
/// knows a field only by name, ie a timeline changing one part of it.
///
/// A type is marked where it is declared, `#[reflect(FieldView)]`, or for a
/// foreign type by the plugin reading it, ie `beet_vector`'s for `Quat`,
/// with `app.register_type_data::<Quat, ReflectFieldView>()`, so a runtime
/// reading no field view registers none.
#[derive(Clone, Copy)]
pub struct ReflectFieldView {
	info: &'static StructInfo,
	part: fn(&dyn Reflect, usize) -> Option<Box<dyn Reflect>>,
	compose:
		fn(&dyn Reflect, &[Option<&dyn Reflect>]) -> Option<Box<dyn Reflect>>,
}

impl ReflectFieldView {
	/// The parts, each a field by its name and type.
	pub fn info(&self) -> &'static StructInfo { self.info }

	/// Each part's name, in order.
	pub fn part_names(&self) -> &'static [&'static str] {
		self.info.field_names()
	}

	/// The index of the part named `name`, `None` where the view has none.
	pub fn part_index(&self, name: &str) -> Option<usize> {
		self.info.index_of(name)
	}

	/// The type of the part at `index`.
	pub fn part_type(&self, index: usize) -> Option<TypeId> {
		self.info.field_at(index).map(|field| field.type_id())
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
}

impl<T: FieldView> CreateTypeData<T> for ReflectFieldView {
	fn create_type_data(_input: ()) -> Self {
		Self {
			info: T::Parts::type_info()
				.as_struct()
				.expect("a field view's parts are a struct"),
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
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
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
