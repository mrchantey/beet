//! [`VectorPlugin`], registering what this crate animates.
use crate::prelude::*;
use bevy::math::TryStableInterpolate;

/// Registers this crate's types, the typed shapes keeping their elements in
/// sync (`ui`), and how bevy's own are interpolated ([`ReflectInterpolate`]):
/// `f32`, the float vectors and lists of points, rotations, [`Color`] and
/// every color space bevy interpolates alone, and `beet_ui`'s `Paint`
/// (`ui`), each alone and as an option ([`ReflectInterpolate::optional`]).
/// The others, ie `Hsla`, interpolate only as a [`Color`]. A `Quat` is seen
/// as three angles ([`EulerDegrees`]) through its [`FieldView`]. With
/// `raster` it answers `image/png` with a picture's frames ([`PngRenderer`]), and with `action` plays every
/// [`Tween`] on its clock ([`TimelinePlayer`]).
#[derive(Default)]
pub struct VectorPlugin;

impl Plugin for VectorPlugin {
	fn build(&self, app: &mut App) {
		/// Registers each type and its option with their interpolation.
		macro_rules! interpolate {
			($($ty:ty),* $(,)?) => {
				$(app
					.register_type::<$ty>()
					.register_type_data::<$ty, ReflectInterpolate>();
				Self::register_optional::<$ty>(app);)*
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
		app.register_type::<EulerDegrees>()
			.register_type_data::<Quat, ReflectFieldView>();
		Self::register_text("path data, ie `M0 0L1 1Z`", PathData::parse);
		app.register_type::<Fraction>().register_type::<PathData>();
		#[cfg(feature = "ui")]
		Self::register_optional::<Paint>(
			app.install_types::<StylePlugin>()
				.register_type_data::<Paint, ReflectInterpolate>(),
		);
		#[cfg(feature = "ui")]
		app.install_types::<(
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
		// tweens, played live on their clock
		#[cfg(feature = "action")]
		{
			Self::register_text(
				"a tween field, ie `Transform.scale`, `Transform.rotation:z` \
				 or `@fill`",
				TweenField::parse,
			);
			app.install_types::<beet_action::prelude::ActionPlugin>()
				.register_type::<TweenField>()
				.register_type::<EaseFunction>()
				.register_type::<Option<Value>>()
				.add_plugins(Tween::register)
				.add_systems(
					Update,
					TimelinePlayer::play
						.after(beet_action::prelude::RunClockSet),
				);
		}
		// a picture answered as `image/png`
		#[cfg(feature = "raster")]
		app.install(PngRenderer);
	}
}

impl VectorPlugin {
	/// Registers `Option<T>` with [`ReflectInterpolate::optional`].
	fn register_optional<T>(app: &mut App)
	where
		T: Clone + TryStableInterpolate,
		Option<T>: Reflect + bevy::reflect::GetTypeRegistration,
	{
		app.register_type::<Option<T>>();
		app.world()
			.resource::<AppTypeRegistry>()
			.write()
			.get_mut(core::any::TypeId::of::<Option<T>>())
			.expect("just registered")
			.insert(ReflectInterpolate::optional::<T>());
	}

	/// Teaches every authoring seam that `T` is written as text, read by
	/// `parse`, ie a path authored `data="M0 0L1 1Z"`.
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
