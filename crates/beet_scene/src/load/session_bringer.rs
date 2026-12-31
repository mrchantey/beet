//! [`SessionBringer`]: what somebody connected saved before signing in, on its
//! way to their account.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// What a [`ConnectedUser`] saved to their session, on its way to the account
/// they signed in to on their surface: from the sign in on, each save still
/// being written then included, until nothing holds the session's tables any
/// more.
///
/// An entity of its own, so what is on its way arrives though they disconnect
/// meanwhile, and a runtime that exits waits for it
/// ([`have_landed`](Self::have_landed)). What was not taken is told to them,
/// going as they disconnect.
#[derive(Debug, Component)]
pub(crate) struct SessionBringer {
	/// Their surface, gone once they disconnect.
	surface: Entity,
	/// The account they are signed in to there, or were as they disconnected,
	/// `None` once they signed out.
	account: Option<SessionAccount>,
	/// What is told of each save to the session.
	writes: TableWrites,
	/// Whether what the session holds is being taken.
	is_bringing: bool,
}

/// The account the user of a surface is signed in to.
#[derive(Debug, Clone)]
struct SessionAccount {
	did: Did,
	/// The package they signed in to, by the key of its space.
	package: Rkey,
	/// Where their records of it are kept.
	tables: TableStore,
}

impl SessionBringer {
	/// Follow the account the user of `surface` is now signed in to, or that
	/// they are signed out, taking what their session holds to it.
	pub(crate) fn follow(world: &mut World, surface: Entity) {
		let account = SessionAccount::of(world, surface);
		let followed = world
			.query::<&mut Self>()
			.iter_mut(world)
			.find(|bringer| bringer.surface == surface);
		if let Some(mut bringer) = followed {
			bringer.account = account;
			bringer.writes.wake();
			return;
		}
		let session = world
			.get::<SurfaceUserTables>(surface)
			.map(SurfaceUserTables::follow);
		// a visitor's go with them
		let (Some(_), Some((session, writes))) = (&account, session) else {
			return;
		};
		world
			.spawn(Self {
				surface,
				account,
				writes: writes.clone(),
				is_bringing: true,
			})
			.run_async_local(async move |bringer: AsyncEntity| -> Result {
				loop {
					Self::bring(&bringer, &session).await?;
					Self::set_bringing(&bringer, false).await?;
					if !AsyncSpawner::idle(Box::pin(writes.next())).await {
						return bringer.despawn().await;
					}
					Self::set_bringing(&bringer, true).await?;
				}
			});
	}

	/// Whether everything saved to a session whose user signed in has been
	/// taken to their account, or refused there.
	#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
	pub(crate) fn have_landed(world: &mut World) -> bool {
		world
			.query::<&Self>()
			.iter(world)
			.all(|bringer| !bringer.is_bringing && !bringer.writes.is_told())
	}

	async fn set_bringing(bringer: &AsyncEntity, is_bringing: bool) -> Result {
		bringer
			.with(move |mut entity: EntityWorldMut| {
				if let Some(mut bringer) = entity.get_mut::<Self>() {
					bringer.is_bringing = is_bringing;
				}
			})
			.await
	}

	/// Take what `session` holds to the account its user is signed in to,
	/// nothing where they are signed out, then show it wherever they are signed
	/// in to it, ie connected again since.
	async fn bring(bringer: &AsyncEntity, session: &TableStore) -> Result {
		let (surface, account) = bringer.with_world(Self::ask_account).await?;
		let Some(account) = account else {
			return OK;
		};
		let is_signed_in = {
			let did = account.did.clone();
			async move || {
				let did = did.clone();
				bringer
					.with_world(move |world, bringer| {
						Self::ask_account(world, bringer)
							.1
							.is_some_and(|account| account.did == did)
					})
					.await
					.unwrap_or(false)
			}
		};
		let brought =
			AccountTables::bring_while(session, &account.tables, is_signed_in)
				.await;
		let failure = match brought {
			Ok(false) => return OK,
			Ok(true) => None,
			Err(err) => {
				let failure = SmolStr::from(format!(
					"some of what you saved before signing in was not taken \
					 to your account and goes as you disconnect: {err}"
				));
				warn!("{failure}");
				Some(failure)
			}
		};
		bringer
			.world()
			.with(move |world: &mut World| {
				if let Some(failure) = failure
					&& let Some(mut account) =
						world.get_mut::<UserAccount>(surface)
				{
					account.failure = Some(failure);
				}
				// theirs too where they signed out meanwhile
				let mut shown = account.surfaces(world);
				if !shown.contains(&surface) {
					shown.push(surface);
				}
				for surface in shown {
					SpaceVerbs::read_again_of(world, surface);
				}
			})
			.await;
		OK
	}

	/// The surface of the one on `bringer`, and the account to take what it
	/// holds to: asked of the surface again while it is there, its page perhaps
	/// linking its package since they signed in.
	fn ask_account(
		world: &mut World,
		bringer: Entity,
	) -> (Entity, Option<SessionAccount>) {
		let Some(surface) =
			world.get::<Self>(bringer).map(|bringer| bringer.surface)
		else {
			return (bringer, None);
		};
		if world.get_entity(surface).is_ok() {
			let account = SessionAccount::of(world, surface);
			if let Some(mut bringer) = world.get_mut::<Self>(bringer) {
				bringer.account = account;
			}
		}
		let account = world
			.get::<Self>(bringer)
			.and_then(|bringer| bringer.account.clone());
		(surface, account)
	}
}

impl SessionAccount {
	/// The account the user of `surface` is signed in to, `None` where they
	/// are signed out.
	fn of(world: &mut World, surface: Entity) -> Option<Self> {
		let did = world.get::<UserAccount>(surface)?.did.clone()?;
		let space = world.get::<AccountSpaceTables>(surface)?.clone();
		// their space, and the runtime's tables beside it where it is the one
		// they are connected to
		let tables = world
			.with_state::<(RecordsQuery, LinkedPackageQuery), _>(
				|(records, linked)| {
					let collections = linked
						.get(surface)
						.ok()?
						.package()
						.body()
						.try_get::<Collections>()
						.ok()??;
					records
						.of(surface)?
						.with_collections(&collections)
						.account_tables()
						.cloned()
				},
			)
			.unwrap_or(space.tables);
		Self {
			did,
			package: space.package,
			tables,
		}
		.xsome()
	}

	/// Each surface signed in to it for the package.
	fn surfaces(&self, world: &mut World) -> Vec<Entity> {
		world
			.query::<(Entity, &UserAccount, &AccountSpaceTables)>()
			.iter(world)
			.filter(|(_, account, space)| {
				account.did.as_ref() == Some(&self.did)
					&& space.package == self.package
			})
			.map(|(surface, ..)| surface)
			.collect()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	const NOTE: &str = "org.beet.beetmania.note";

	/// Save a note under `key`.
	async fn note(tables: &TableStore, key: &str) {
		let row = value!({ "$type": NOTE, "title": key });
		tables
			.put(
				NOTE,
				StoredRow::new(key, Row::from_value(row).unwrap()).unwrap(),
				Precondition::Any,
			)
			.await
			.unwrap();
	}

	/// The keys of the notes `tables` hold.
	async fn notes(tables: &TableStore) -> Vec<String> {
		tables
			.scan_all(NOTE, default())
			.await
			.unwrap()
			.into_iter()
			.map(|row| row.key().to_string())
			.collect()
	}

	/// Update `world` until `is_met`, what is held meanwhile keeping it from
	/// settling.
	async fn turns(world: &mut World, is_met: impl Fn(&mut World) -> bool) {
		poll_ext::poll_result_with(
			|| {
				world.update_local();
				is_met(world)
					.then_some(())
					.ok_or_else(|| bevyhow!("not met yet"))
			},
			Duration::from_secs(20),
			Duration::from_millis(1),
		)
		.await
		.unwrap();
	}

	async fn settle(world: &mut World) {
		for _ in 0..4 {
			AsyncRunner::settle_async_tasks(world).await;
			world.update_local();
		}
	}

	/// A server somebody is connected to, their surface and what it keeps
	/// while they are signed out.
	fn connected() -> (World, Entity, TableStore) {
		let mut world = (
			AsyncPlugin,
			RecordPlugin,
			StorePlugin,
			SceneStorePlugin,
			AtprotoPlugin,
		)
			.into_world();
		let surface = world.spawn(ConnectedUser).id();
		let session = world
			.get::<SurfaceUserTables>(surface)
			.unwrap()
			.tables()
			.clone();
		(world, surface, session)
	}

	/// Sign the user of `surface` in to an account keeping what they save in
	/// `space`.
	fn sign_in(world: &mut World, surface: Entity, space: TableStore) {
		let account = UserAccount {
			did: Did::parse("did:plc:xfhml5eyathkdgloyiresv4d")
				.unwrap()
				.xsome(),
			..default()
		};
		world
			.entity_mut(surface)
			.insert((account, AccountSpaceTables {
				package: Rkey::parse("garden").unwrap(),
				tables: space,
			}))
			.trigger(|entity| UserAccountChanged { entity });
		world.flush();
	}

	/// What somebody saved reaches the account they signed in to though they
	/// hang up as it is on its way, what was still being saved then too.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn arrives_after_they_hang_up() {
		let (mut world, surface, session) = connected();
		note(&session, "water").await;
		let space = FaultyTableStore::new(InMemoryTableStore::new());
		let held = space.hold();
		sign_in(&mut world, surface, TableStore::new(space.clone()));
		// parked asking what the account holds of it already
		turns(&mut world, |_| space.calls(TableOp::Get) > 0).await;
		// REGRESSION: it was a task of their surface's, so went with them
		world.despawn(surface);
		note(&session, "weed").await;
		drop((held, session));
		settle(&mut world).await;
		notes(&TableStore::new(space))
			.await
			.xpect_eq(vec!["water", "weed"]);
		world.query_once::<&SessionBringer>().len().xpect_eq(0);
	}

	/// A runtime that exits waits for what is on its way.
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test(timeout_ms = 60_000)]
	async fn an_exit_waits_for_it() {
		let (mut world, surface, session) = connected();
		SessionBringer::have_landed(&mut world).xpect_true();
		note(&session, "water").await;
		let space = FaultyTableStore::new(InMemoryTableStore::new());
		let held = space.hold();
		sign_in(&mut world, surface, TableStore::new(space.clone()));
		turns(&mut world, |_| space.calls(TableOp::Get) > 0).await;
		SessionBringer::have_landed(&mut world).xpect_false();
		drop(held);
		settle(&mut world).await;
		SessionBringer::have_landed(&mut world).xpect_true();
		// told of a save, which nothing has taken up yet
		note(&session, "weed").await;
		SessionBringer::have_landed(&mut world).xpect_false();
		settle(&mut world).await;
		SessionBringer::have_landed(&mut world).xpect_true();
		notes(&TableStore::new(space))
			.await
			.xpect_eq(vec!["water", "weed"]);
	}

	/// What somebody saves once they signed out goes to nobody's account,
	/// though they hang up straight after.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn brings_nothing_saved_signed_out() {
		let (mut world, surface, session) = connected();
		note(&session, "water").await;
		let space = TableStore::new(InMemoryTableStore::new());
		sign_in(&mut world, surface, space.clone());
		settle(&mut world).await;
		notes(&space).await.xpect_eq(vec!["water"]);

		world
			.entity_mut(surface)
			.remove::<AccountSpaceTables>()
			.insert(UserAccount::default())
			.trigger(|entity| UserAccountChanged { entity });
		world.flush();
		note(&session, "weed").await;
		world.despawn(surface);
		drop(session);
		settle(&mut world).await;
		notes(&space).await.xpect_eq(vec!["water"]);
	}
}
