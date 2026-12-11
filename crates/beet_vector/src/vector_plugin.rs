//! [`VectorPlugin`], registering what this crate animates.
use crate::prelude::*;

/// Registers this crate's types, the typed shapes keeping their elements in
/// sync, and how bevy's own are interpolated ([`ReflectInterpolate`]): `f32`,
/// the float vectors and lists of points, rotations, [`Color`] and every
/// color space bevy interpolates alone. The others, ie `Hsla`, interpolate
/// only as a [`Color`].
#[derive(Default)]
pub struct VectorPlugin;

impl Plugin for VectorPlugin {
	fn build(&self, app: &mut App) {
		/// Registers each type with its interpolation.
		macro_rules! interpolate {
			($($ty:ty),* $(,)?) => {
				$(app
					.register_type::<$ty>()
					.register_type_data::<$ty, ReflectInterpolate>();)*
			};
		}
		interpolate!(
			f32,
			Vec2,
			Vec3,
			Vec4,
			Vec<Vec2>,
			Quat,
			Rot2,
			Color,
			Srgba,
			LinearRgba,
			Laba,
			Oklaba,
			Okhsla,
			Xyza,
		);
		Self::register_text(
			"a paint, ie `#006C4F` or `var(--name)`",
			Paint::parse,
		);
		Self::register_text("path data, ie `M0 0L1 1Z`", PathData::parse);
		app.register_type::<Fraction>()
			.register_type::<Paint>()
			.register_type::<PathData>()
			.install_types::<(
				ShapeView,
				GroupShape,
				RectShape,
				CircleShape,
				EllipseShape,
				LineShape,
				PolylineShape,
				PolygonShape,
				PathShape,
				TextShape,
			)>();
	}
}

impl VectorPlugin {
	/// Teaches every authoring seam that `T` is written as text, read by
	/// `parse`, ie a fill authored `paint="var(--leaf)"`.
	fn register_text<T: 'static + Send + Sync + PartialReflect>(
		hint: &'static str,
		parse: fn(&str) -> Result<T>,
	) {
		LiteralParser::register::<T>(
			LiteralParser::new(move |value: &Value| match value {
				Value::Str(text) => parse(text).map(Some),
				_ => Ok(None),
			})
			.with_hint(hint),
		);
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// Every type this crate's plugins register is named by a def id of its
	/// own.
	#[beet_core::test]
	fn names_every_stored_type_apart() {
		test_ext::def_ids_apart((MinimalPlugins, VectorPlugin)).unwrap();
	}
}
