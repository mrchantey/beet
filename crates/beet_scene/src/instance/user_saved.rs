//! [`UserSaved`]: what a user saved landed where their runtime keeps it.
use beet_core::prelude::*;
use beet_net::prelude::*;

/// What `entity`'s user saved landed at `place`, which a page tells them, a
/// package designating no [`UserTableStore`] having said nothing of where
/// that is. Never triggered of a designated store, the package's own choice,
/// nor of an edit waiting in a [`Draft`](crate::prelude::Draft).
#[derive(Debug, Clone, Copy, Event)]
pub struct UserSaved {
	/// The entity that saved, on the surface it was saved from.
	pub entity: Entity,
	/// Where it is kept.
	pub place: SavePlace,
}

impl UserSaved {
	/// Say `entity` saved to `place`, nothing said of `None`.
	pub(crate) async fn tell(entity: &AsyncEntity, place: Option<SavePlace>) {
		let Some(place) = place else {
			return;
		};
		let entity_id = entity.id();
		entity
			.world()
			.with(move |world: &mut World| {
				world.trigger(Self {
					entity: entity_id,
					place,
				});
			})
			.await;
	}
}
