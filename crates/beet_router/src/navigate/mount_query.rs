//! [`MountQuery`], where the site each surface shows is served.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_ui::prelude::*;
use bevy::ecs::system::SystemParam;

/// The mount of the site each surface shows, what a page built within one is
/// told its urls under.
#[derive(SystemParam)]
pub(crate) struct MountQuery<'w, 's> {
	surfaces: SurfaceQuery<'w, 's>,
	navigators: Query<'w, 's, &'static Navigator>,
}

impl MountQuery<'_, '_> {
	/// The mount of the surface `entity` is on, `None` for a site served at
	/// the root of its host.
	pub fn of(&self, entity: Entity) -> Option<&UrlMount> {
		let surface = self.surfaces.surface_of(entity)?;
		self.navigators.get(surface).ok()?.mount()
	}
}
