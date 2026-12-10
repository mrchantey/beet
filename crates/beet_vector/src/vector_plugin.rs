//! [`VectorPlugin`], registering what this crate animates.
use crate::prelude::*;

/// Registers this crate's types, and how bevy's own are interpolated
/// ([`ReflectInterpolate`]): `f32`, the float vectors, rotations, [`Color`]
/// and every color space bevy interpolates alone. The others, ie `Hsla`,
/// interpolate only as a [`Color`].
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
			f32, Vec2, Vec3, Vec4, Quat, Rot2, Color, Srgba, LinearRgba, Laba,
			Oklaba, Okhsla, Xyza,
		);
		app.register_type::<Fraction>().register_type::<Paint>();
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
