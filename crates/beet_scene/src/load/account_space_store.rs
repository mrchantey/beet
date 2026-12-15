//! [`AccountSpaceStore`]: the tables of the user's own account in the
//! running package's space, which a page uploads the user's space into.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Declares the tables of the user's own account's repo in the running
/// package's space, as atproto keeps them ([`PdsStore`]'s table half): the
/// account the declaration resolves ([`PdsQuery`], ie the signed-in
/// `<AtprotoAccount/>`), its space of the package created as it lands, so
/// the first write never waits on it. Designated [`SyncTableStore`], a
/// page's `sync_space()` uploads what the user wrote on this device to their
/// account, and every other device signed in to it syncs the same records:
///
/// ```html
/// <AccountSpaceStore {(SyncTableStore, AccountRef($entity:me))}/>
/// ```
///
/// It lands for the account resolved as it is added; until then, or where
/// none resolves, a sync is refused naming the store.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = hook_ext::entity_hook(AccountSpaceStore::land))]
pub struct AccountSpaceStore;

impl AccountSpaceStore {
	/// Create the account's space of the package above `entity`, then land
	/// its tables.
	fn land(entity: &mut EntityCommands) {
		entity.queue_silenced(|mut entity: EntityWorldMut| {
			entity.run_async(async move |entity: AsyncEntity| -> Result {
				let pds = entity.with_world(PdsQuery::resolve).await??;
				let linked = entity
					.with_state::<LinkedPackageQuery, _>(|id, query| {
						query.get(id)
					})
					.await??;
				let name = linked.package().package().name.clone();
				let space = pds.space(SpaceRef::package(
					pds.did().clone(),
					name.as_str(),
				)?)?;
				space.create_space().await?;
				let store = TableStore::new(PdsStore::new(
					space,
					name,
					linked.package().variant().clone(),
				));
				entity
					.with(move |mut entity: EntityWorldMut| {
						store.land(&mut entity)
					})
					.await
			});
		});
	}
}
