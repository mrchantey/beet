//! [`PaintFields`]: the fields of a component a page shows its user's value of
//! before any runtime boots.
use bevy::reflect::CreateTypeData;

/// A component some of whose fields a page shows as its user set them with no
/// runtime at all, ie a theme's color scheme, which a script in the head
/// lays. Registered as type data (`#[reflect(PaintFields)]`).
///
/// A user's patch setting these alone needs nobody to render the page anew, so
/// it marks no browser as holding records of its own.
pub trait PaintFields {
	/// The fields by name, each with everything within it.
	const PAINTED: &'static [&'static str];
}

/// The type data of [`PaintFields`].
#[derive(Debug, Clone, Copy)]
pub struct ReflectPaintFields {
	painted: &'static [&'static str],
}

impl ReflectPaintFields {
	/// The type's [`PaintFields::PAINTED`].
	pub fn painted(&self) -> &'static [&'static str] { self.painted }
}

impl<T: PaintFields> CreateTypeData<T> for ReflectPaintFields {
	fn create_type_data(_input: ()) -> Self {
		Self {
			painted: T::PAINTED,
		}
	}
}
