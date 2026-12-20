//! [`PackageSpaceStore`]: a package's records kept in an account's repo in
//! its space.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Declares the tables of an account's repo in the running package's space,
/// as atproto keeps them: a table a collection, a row a record
/// ([`PdsStore`]'s table half). The repo is the account's the declaration
/// resolves ([`PdsQuery`], an `<AtprotoAccount/>` above it or one it names
/// with `AccountRef`), its space of the package created as it lands so the
/// first write never waits on it; where none resolves, the repo the package
/// was read from ([`LinkedPackage`]), so a launch of a source directory
/// keeps them in its `.beet/pds/` beside the compiled package, and a tab in
/// its own fork of that store.
///
/// Designated [`UserTableStore`] it keeps the users' records there, and
/// designated [`SyncTableStore`] over the signed-in account a page's
/// `sync_space()` uploads what the user wrote on this device to their
/// account, which every other device signed in to it syncs:
///
/// ```html
/// <PackageSpaceStore {UserTableStore}/>
/// <PackageSpaceStore {(SyncTableStore, AccountRef($entity:me))}/>
/// ```
///
/// A launch from a published release reads a repo nobody writes, so a write
/// there is refused by the repo, and an account's tables land once its space
/// is created, a sync refused naming the store until then.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = hook_ext::entity_hook(PackageSpaceStore::land))]
pub struct PackageSpaceStore;

impl PackageSpaceStore {
	/// Land the tables of the account `entity` resolves, else of the repo
	/// the package above it was read from.
	fn land(entity: &mut EntityCommands) {
		entity.queue_silenced(|mut entity: EntityWorldMut| {
			let id = entity.id();
			// an account named by relation lands its PDS as it builds, so
			// it is resolved once the store's task runs
			let (account, linked) = entity.world_scope(|world| {
				(
					world.entity(id).contains::<AccountRef>()
						|| world
							.with_state::<PdsQuery, _>(|query| query.get(id))
							.is_ok(),
					world.with_state::<LinkedPackageQuery, _>(|query| {
						query.get(id)
					}),
				)
			});
			let linked = match linked {
				Ok(linked) => linked,
				Err(err) => {
					return entity.world_scope(|world| {
						world.handle_command_error::<PackageSpaceStore>(err)
					});
				}
			};
			let name = linked.package().package().name.clone();
			let variant = linked.package().variant().clone();
			if account {
				entity.run_async(async move |entity: AsyncEntity| -> Result {
					let pds = entity.with_world(PdsQuery::resolve).await??;
					let space = pds.space(SpaceRef::package(
						pds.did().clone(),
						name.as_str(),
					)?)?;
					space.create_space().await?;
					let store =
						TableStore::new(PdsStore::new(space, name, variant));
					entity
						.with(move |mut entity: EntityWorldMut| {
							store.land(&mut entity)
						})
						.await
				});
			} else {
				TableStore::new(PdsStore::new(
					linked.loader().pds().clone(),
					name,
					variant,
				))
				.land(&mut entity);
			}
		});
	}
}
