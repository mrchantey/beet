//! [`SavePlaceTold`]: where a surface's user was last told their saves go.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

/// On a surface whose user was told where the runtime keeps what they save
/// ([`UserSaved`]), so each is told once and again only where it changes, ie
/// a terminal's device let go of as its process serves others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component)]
pub struct SavePlaceTold(pub SavePlace);

impl SavePlaceTold {
	/// Observer: tell the user of the surface a save was made on where it
	/// went.
	pub(super) fn tell(
		ev: On<UserSaved>,
		surfaces: SurfaceQuery,
		told: Query<&Self>,
		pastes: Query<(), With<SignInPaste>>,
		mut commands: Commands,
	) {
		let Some(surface) = surfaces.surface_of(ev.entity).filter(|surface| {
			!told.get(*surface).is_ok_and(|told| told.0 == ev.place)
		}) else {
			return;
		};
		commands.entity(surface).try_insert(Self(ev.place));
		Toast::show(&mut commands, surface, match ev.place {
			SavePlace::Device => "Saved on this device",
			SavePlace::Surface if pastes.contains(surface) => {
				"Saved until you disconnect, sign in to keep it"
			}
			SavePlace::Surface | SavePlace::SurfaceAlone => {
				"Saved until this session ends"
			}
		});
	}
}
