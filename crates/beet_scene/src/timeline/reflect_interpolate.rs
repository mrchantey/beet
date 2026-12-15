use beet_core::prelude::*;
use bevy::math::TryStableInterpolate;
use bevy::reflect::CreateTypeData;

/// Reflect type data for a type with values between its values, found by a
/// timeline to ease a field it knows only by name.
///
/// Declared where a type is, by anything bevy can interpolate:
///
/// ```
/// # use beet_scene::prelude::*;
/// # use beet_core::prelude::*;
/// # use bevy::math::StableInterpolate;
/// #[derive(Clone, Reflect)]
/// #[reflect(Interpolate)]
/// struct Ripeness(f32);
///
/// impl StableInterpolate for Ripeness {
/// 	fn interpolate_stable(&self, other: &Self, share: f32) -> Self {
/// 		Self(self.0.interpolate_stable(&other.0, share))
/// 	}
/// }
/// ```
///
/// A foreign type is marked at registration instead, as
/// [`TimelinePlugin`](crate::prelude::TimelinePlugin) does for bevy's, with
/// `app.register_type_data::<Vec3, ReflectInterpolate>()`. A type with
/// neither steps, an integer, a flag or a word among them.
#[derive(Clone, Copy)]
pub struct ReflectInterpolate {
	interpolate:
		fn(&dyn Reflect, &dyn Reflect, f32) -> Option<Box<dyn Reflect>>,
}

impl ReflectInterpolate {
	/// The value at `share` of the way between two of this type, `None`
	/// where there is none, ie lengths of different units, or where either
	/// is of another type.
	pub fn interpolate(
		&self,
		from: &dyn Reflect,
		to: &dyn Reflect,
		share: f32,
	) -> Option<Box<dyn Reflect>> {
		(self.interpolate)(from, to, share)
	}
}

impl ReflectInterpolate {
	/// The interpolation of an `Option<T>`: two values ease as `T` does, and
	/// one set or unset steps, so a field holding a value only where it is
	/// set, ie `Fill.paint`, eases between two. [`Self::register`] registers
	/// it for the option of every type it registers.
	pub fn optional<T>() -> Self
	where
		T: Clone + TryStableInterpolate,
		Option<T>: Reflect,
	{
		Self {
			interpolate: |from, to, share| {
				let to = to.downcast_ref::<Option<T>>()?;
				match (from.downcast_ref::<Option<T>>()?, to) {
					(Some(from), Some(to)) => {
						from.try_interpolate_stable(to, share).ok().map(Some)
					}
					_ => Some(to.clone()),
				}
				.map(|value| Box::new(value) as Box<dyn Reflect>)
			},
		}
	}
}

impl<T: Reflect + TryStableInterpolate> CreateTypeData<T>
	for ReflectInterpolate
{
	fn create_type_data(_input: ()) -> Self {
		Self {
			interpolate: |from, to, share| {
				from.downcast_ref::<T>()?
					.try_interpolate_stable(to.downcast_ref::<T>()?, share)
					.ok()
					.map(|value| Box::new(value) as Box<dyn Reflect>)
			},
		}
	}
}
