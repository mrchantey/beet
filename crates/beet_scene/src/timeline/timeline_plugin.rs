//! [`TimelinePlugin`], what a runtime sampling timelines registers.
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::math::TryStableInterpolate;
use bevy::reflect::GetTypeRegistration;

/// Registers what a timeline samples by: how the math types are
/// interpolated ([`ReflectInterpolate`]), `f32`, the float vectors, a list
/// of points, `Quat` and `Rot2`, each alone and as an option, and a `Quat`
/// seen as three angles ([`EulerDegrees`]) through its [`FieldView`].
///
/// Installed by what samples a timeline, never by [`ScenePlugin`], so a
/// runtime sampling none registers none; a plugin animating more types,
/// ie colors, registers theirs beside it ([`ReflectInterpolate::register`]).
#[derive(Default)]
pub struct TimelinePlugin;

impl Plugin for TimelinePlugin {
	fn build(&self, app: &mut App) {
		ReflectInterpolate::register::<f32>(app);
		ReflectInterpolate::register::<Vec2>(app);
		ReflectInterpolate::register::<Vec3>(app);
		ReflectInterpolate::register::<Vec4>(app);
		ReflectInterpolate::register::<Vec<Vec2>>(app);
		ReflectInterpolate::register::<Quat>(app);
		ReflectInterpolate::register::<Rot2>(app);
		app.init_resource::<DefIds>()
			.register_type::<EulerDegrees>()
			.register_type_data::<Quat, ReflectFieldView>();
	}
}

impl ReflectInterpolate {
	/// Registers `T`, and `Option<T>`, each interpolated: two values of the
	/// option ease as `T` does ([`Self::optional`]).
	pub fn register<T>(app: &mut App)
	where
		T: Clone
			+ TryStableInterpolate
			+ Reflect
			+ TypePath
			+ GetTypeRegistration,
		Option<T>: Reflect + TypePath + GetTypeRegistration,
	{
		app.register_type::<T>()
			.register_type_data::<T, ReflectInterpolate>()
			.register_type::<Option<T>>();
		app.world()
			.resource::<AppTypeRegistry>()
			.write()
			.get_mut(core::any::TypeId::of::<Option<T>>())
			.expect("just registered")
			.insert(Self::optional::<T>());
	}
}
