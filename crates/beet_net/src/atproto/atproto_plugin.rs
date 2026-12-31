use crate::prelude::*;
use beet_core::prelude::*;

/// Registers the account declarations every build loads, and under the
/// `atproto` feature the attach that lands each account's [`Pds`], the
/// [`AppView`] a subtree reads Bluesky through, the OAuth verbs and
/// routes (`<AtprotoRoutes/>`, `<AtprotoClientRoutes/>`), and a space
/// syncer's routes (`<SpaceSyncRoutes/>`), and what a page asks about its
/// user's groups ([`UserGroupsPlugin`]); under `pds_host` a PDS of this
/// runtime's own ([`PdsService`], `<ServePds/>`, `<PdsVerbs/>`), and a
/// person's own commands over their account (`<AccountVerbs/>`).
#[derive(Default)]
pub struct AtprotoPlugin;

impl Plugin for AtprotoPlugin {
	fn build(&self, app: &mut App) {
		app.register_type::<AtprotoAccount>()
			.register_type::<AtprotoIdentity>()
			.register_type::<AccountRef>()
			.register_type::<UserAccount>()
			.register_type::<IdentityChange>()
			.register_type::<Did>();
		#[cfg(feature = "atproto")]
		app.install_types::<(
			AtprotoRoutes,
			AtprotoClientRoutes,
			SpaceSyncRoutes,
			UserGroupsPlugin,
		)>()
		.register_type::<AppView>()
		.register_type::<SignInPaste>()
		.add_observer(IdentityChange::accept)
		.add_observer(super::atproto_account::attach_account);
		#[cfg(all(feature = "atproto", not(target_arch = "wasm32")))]
		app.add_systems(PreUpdate, UserSignIn::follow_changes);
		#[cfg(feature = "pds_host")]
		app.install_types::<(ServePds, PdsVerbs, AccountVerbs)>()
			.register_type::<PersonAccount>()
			.register_type::<PdsService>()
			.register_type::<GroupHost>();
		#[cfg(all(
			feature = "pds_host",
			feature = "server",
			not(target_arch = "wasm32")
		))]
		app.add_observer(PdsService::tend_while_listening);
	}
}
