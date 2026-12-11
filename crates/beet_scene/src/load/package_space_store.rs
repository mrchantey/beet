//! [`PackageSpaceStore`]: a package's records kept in the running account's
//! own repo in its space.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Declares the tables of the running account's own repo in its package's
/// space, as atproto keeps them: a table a collection, a row a record
/// ([`PdsStore`]'s table half). The repo is the one the package was read
/// from ([`LinkedPackage`]), so a launch of a source directory keeps them in
/// its `.beet/pds/` beside the compiled package, and a tab in its own fork of
/// that store. Designate it to keep the users' records there:
///
/// ```html
/// <PackageSpaceStore {UserTableStore}/>
/// ```
///
/// A launch from a published release reads a repo nobody writes, so a write
/// there is refused by the repo.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = hook_ext::entity_hook(PackageSpaceStore::land))]
pub struct PackageSpaceStore;

impl PackageSpaceStore {
	/// Land the tables of the repo the package above `entity` was read from.
	fn land(entity: &mut EntityCommands) {
		entity.queue_silenced(|mut entity: EntityWorldMut| {
			let id = entity.id();
			let linked = entity.world_scope(|world| {
				world.with_state::<LinkedPackageQuery, _>(|query| query.get(id))
			});
			match linked {
				Ok(linked) => TableStore::new(PdsStore::new(
					linked.loader().pds().clone(),
					linked.package().package().name.clone(),
					linked.package().variant().clone(),
				))
				.land(&mut entity),
				Err(err) => entity.world_scope(|world| {
					world.handle_command_error::<PackageSpaceStore>(err)
				}),
			}
		});
	}
}
