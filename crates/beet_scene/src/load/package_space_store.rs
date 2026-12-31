//! [`PackageSpaceStore`]: a package's records kept in an account's repo in
//! its space.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Declares the tables of an account's repo in the running package's space,
/// as atproto keeps them: a table a collection, a row a record
/// ([`PdsTableStore`]). The repo is the account's the declaration
/// resolves ([`PdsQuery`], an `<AtprotoAccount/>` above it, one it names
/// with `AccountRef`, or the one the runtime's user is signed in as), its
/// space for the package ([`UpstreamRecord::space_of`]) created as it lands
/// so the first write never waits on it; where none resolves, the repo the package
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
/// is created, a sync refused naming the store until then. A user whose
/// account's server keeps no spaces is told so and what still works
/// ([`UserAccount::lacks`]): their records are on the device as ever, or where
/// this is the only place for them nothing they make is saved. Where the account
/// is the signed-in user's, the tables follow them as they sign in or out
/// ([`UserAccountChanged`]).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = hook_ext::entity_hook(PackageSpaceStore::land))]
pub struct PackageSpaceStore;

impl PackageSpaceStore {
	/// Land the tables of the account `entity` resolves, else of the repo
	/// the package above it was read from.
	fn land(entity: &mut EntityCommands) {
		entity.queue_silenced(|mut entity: EntityWorldMut| {
			if let Err(err) = Self::try_land(&mut entity, |_| {}) {
				entity.world_scope(|world| {
					world.handle_command_error::<PackageSpaceStore>(err)
				});
			}
		});
	}

	/// Observer: land each declaration that is the signed-in user's again, now
	/// that they are another account or none, and open their own of the tables
	/// kept on this device ([`AccountTables`]), then show what is stored
	/// there. A [`ConnectedUser`] has none of either: what they saved goes
	/// with them to their own space ([`SessionBringer`]).
	pub(crate) fn user_account_changed(
		ev: On<UserAccountChanged>,
		stores: Query<Entity, With<PackageSpaceStore>>,
		device: Query<
			Entity,
			(
				Or<(
					With<UserTableStore>,
					With<DeviceTablesOf>,
					With<HomeTableStore>,
				)>,
				Without<PackageSpaceStore>,
			),
		>,
		accounts: PdsQuery,
		global: GlobalEntity,
		mut commands: Commands,
	) {
		if ev.entity != global.entity() {
			commands.entity(ev.entity).queue_silenced(
				|mut surface: EntityWorldMut| {
					let user = surface.id();
					surface.world_scope(|world| {
						SpaceVerbs::read_again_of(world, user);
						SessionBringer::follow(world, user);
					});
				},
			);
			return;
		}
		for entity in stores.iter().filter(|store| accounts.is_user(*store)) {
			commands.entity(entity).remove::<TableStore>().queue(
				|mut entity: EntityWorldMut| {
					Self::try_land(&mut entity, SpaceVerbs::read_again)
				},
			);
		}
		for entity in &device {
			commands.entity(entity).queue_silenced(AccountTables::open);
		}
		// a collection of their public repo is read through no store of the
		// package's
		commands.queue(SpaceVerbs::read_again);
	}

	/// Tell the user `did` their account's server keeps no private spaces,
	/// where the account of `entity` is theirs.
	async fn tell_spaceless(entity: &AsyncEntity, did: Did) -> Result {
		let (is_user, is_only) = entity
			.with_state::<(PdsQuery, Query<(), With<UserTableStore>>), _>(
				|entity, (accounts, stores)| {
					(accounts.is_user(entity), stores.contains(entity))
				},
			)
			.await?;
		if !is_user {
			bevybail!("{}", UserAccount::NO_SPACE);
		}
		entity
			.world()
			.with(move |world: &mut World| {
				let mut global = world.global_mut();
				// another may have signed in as this was asked
				if let Some(mut account) = global.get_mut::<UserAccount>()
					&& account.did.as_ref() == Some(&did)
				{
					account.lacks = Some(match is_only {
						true => UserAccount::NO_STORE.into(),
						false => UserAccount::NO_SPACE.into(),
					});
				}
			})
			.await;
		OK
	}

	/// Land the tables on `entity`, `landed` run once they are.
	fn try_land(
		entity: &mut EntityWorldMut,
		landed: impl 'static + Send + FnOnce(&mut World),
	) -> Result {
		let id = entity.id();
		// an account named by relation lands its PDS as it builds, so
		// it is resolved once the store's task runs
		let (account, linked) = entity.world_scope(|world| {
			(
				world.entity(id).contains::<AccountRef>()
					|| world
						.with_state::<PdsQuery, _>(|query| query.get(id))
						.is_ok(),
				world
					.with_state::<LinkedPackageQuery, _>(|query| query.get(id)),
			)
		});
		let linked = linked?;
		if !account {
			TableStore::new(PdsTableStore::new(linked.loader().pds().clone()))
				.land(entity);
			entity.world_scope(landed);
			return OK;
		}
		let upstream = linked.upstream()?;
		entity.run_async(async move |entity: AsyncEntity| -> Result {
			let pds = entity.with_world(PdsQuery::resolve).await??;
			let space = pds.space(upstream.space_of(pds.did().clone())?)?;
			let created = match pds.keeps_spaces() {
				true => space.create_space().await.map(|_| true),
				false => false.xok(),
			};
			match created {
				Ok(true) => {}
				// the user is told, since a sync refused for want of a store
				// says nothing of why
				Err(err) if !Pds::is_spaceless(&err) => return Err(err),
				_ => {
					let did = pds.did().clone();
					return Self::tell_spaceless(&entity, did).await;
				}
			}
			let store = TableStore::new(PdsTableStore::new(space));
			entity
				.with(move |mut entity: EntityWorldMut| {
					store.land(&mut entity);
					entity.world_scope(landed);
				})
				.await
		});
		OK
	}
}
