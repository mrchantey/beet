//! [`AccountTables`]: each account's records on one device, apart from every
//! other's.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// The tables an account has on this device, whether or not it is signed in
/// ([`get`](Self::get)).
#[derive(SystemParam)]
pub struct AccountTablesQuery<'w, 's> {
	designated: UserTableStoreQuery<'w, 's>,
	stores:
		Query<'w, 's, (&'static TableStore, Option<&'static AccountTables>)>,
}

impl AccountTablesQuery<'_, '_> {
	/// Those of `did` for the package `entity` is under, `None` where the
	/// device keeps none.
	pub fn get(&self, entity: Entity, did: &Did) -> Option<TableStore> {
		let declared = self.designated.declaration(entity).ok()?;
		let (store, tables) = self.stores.get(declared).ok()?;
		AccountTables::of_account(store, tables, did)
	}
}

/// On a [`UserTableStore`], a package's [`DeviceTables`] or a
/// [`HomeTableStore`] while an account is signed in ([`UserAccount`]): the
/// entity's [`TableStore`] is that account's own partition of the tables
/// declared there, so two people of one device read, write and sync nothing of
/// each other's.
///
/// - **A visitor's** are the declared tables themselves, shown again once
///   the account signs out.
/// - **What a visitor made** in tables a package designates goes with them as
///   they sign in, moved to the account's tables, so signing in to keep some
///   work keeps it. A row the account already holds otherwise stays the
///   visitor's. What nobody's home holds applies everywhere, and a
///   terminal's device kept what it did without their signing in, so either
///   is offered instead ([`DeviceOffer`]), and never taken unasked.
/// - **An account's home** is synced with the one the account keeps
///   ([`HomeSync`]).
/// - **Tables that keep no partitions** are an account's already, ie a
///   [`PackageSpaceStore`]'s, and are left as they are.
///
/// A runtime of many people's, ie a server, signs each in on their own
/// surface instead ([`ConnectedUser`]) and so never has one.
#[derive(Debug, Clone, Component)]
pub(crate) struct AccountTables {
	/// The tables declared, a visitor's.
	visitor: TableStore,
	/// The partition of them the account's are kept in.
	account: TableStore,
}

/// On the surface of a [`ConnectedUser`] who signed in, while what they save to
/// their session is moved to their account.
#[derive(Debug, Clone, Copy, Component)]
struct SessionBringer;

impl AccountTables {
	/// The tables `did` has on this device of those `store` and `tables`, on
	/// one entity, are of, whoever is signed in, `None` where they are
	/// declared for one account alone.
	fn of_account(
		store: &TableStore,
		tables: Option<&Self>,
		did: &Did,
	) -> Option<TableStore> {
		let visitor = tables.map_or(store, |tables| &tables.visitor);
		PartitionId::of_account(did)
			.and_then(|id| visitor.partition(id))
			.ok()
	}

	/// Observer: keep tables marked by a `Designation`, a [`UserTableStore`],
	/// a [`DeviceTablesOf`] or a [`HomeTableStore`], for whoever is signed in
	/// as they land, ie once a page's package loads or its store is declared
	/// anew.
	pub(crate) fn landed<Designation: Component>(
		ev: On<Insert<(TableStore, Designation)>>,
		stores: Query<(&TableStore, Option<&AccountTables>), With<Designation>>,
		mut commands: Commands,
	) {
		if stores.get(ev.entity).is_ok_and(|(store, tables)| {
			tables.is_none_or(|tables| !store.same(&tables.account))
		}) {
			commands.entity(ev.entity).queue_silenced(Self::open);
		}
	}

	/// Open the tables on `entity` of the account signed in, a visitor's
	/// where none is.
	pub(crate) fn open(mut entity: EntityWorldMut) {
		// tables a page copies from land again as the ones it does
		let Some(store) = entity
			.get::<TableStore>()
			.filter(|store| !PaintedTableStore::is_due(entity.world(), store))
			.cloned()
		else {
			return;
		};
		let visitor = match entity.take::<AccountTables>() {
			Some(tables) if store.same(&tables.account) => tables.visitor,
			_ => store.clone(),
		};
		// the last account's sync and offer end with it
		entity.remove::<(HomeSync, DeviceOffer, KeptRecords, LateRecords)>();
		let (did, pds, upstream) = entity.world_scope(|world| {
			let global = world.global_mut();
			(
				global
					.get::<UserAccount>()
					.and_then(|account| account.did.clone()),
				global.get::<Pds>().cloned(),
				global
					.get::<AccountHomeTables>()
					.map(|tables| tables.0.clone()),
			)
		});
		// what is kept here for nobody, asked about rather than brought
		let held = match (
			entity.contains::<HomeTableStore>(),
			entity.contains::<DeviceTablesOf>(),
		) {
			(true, _) => Some(DeviceHeld::Settings),
			(_, true) => Some(DeviceHeld::Saves),
			_ => None,
		};
		let account = did.map(|did| {
			PartitionId::of_account(&did).and_then(|id| visitor.partition(id))
		});
		match (account, held) {
			(Some(Ok(local)), Some(held)) => {
				let (account, writes) = TableWrites::of(local.clone());
				entity.insert((
					Self {
						visitor: visitor.clone(),
						account: account.clone(),
					},
					account.clone(),
				));
				// a runtime that only recognizes its user, ie a service
				// worker, syncs nothing and asks nothing
				if let Some(pds) = pds {
					HomeSync::start(
						&mut entity,
						pds,
						DeviceOffer::new(held, visitor, account),
						local,
						writes,
						// the home alone is synced as it is kept
						upstream.filter(|_| held == DeviceHeld::Settings),
					);
				}
			}
			(Some(Ok(account)), None) => {
				entity.insert((
					Self {
						visitor: visitor.clone(),
						account: account.clone(),
					},
					account.clone(),
				));
				entity.run_async_local(
					async move |entity: AsyncEntity| -> Result {
						// whoever signs in next takes what the visitor makes then
						let held = account.clone();
						let is_signed_in = async || {
							entity
								.get_cloned::<AccountTables>()
								.await
								.is_ok_and(|tables| tables.account.same(&held))
						};
						if Self::bring_while(&visitor, &account, is_signed_in)
							.await?
						{
							RecordsChannel::announce();
							entity.world().with(SpaceVerbs::read_again).await;
						}
						OK
					},
				);
			}
			// an account's repo, which has no visitor's rows to keep apart
			(Some(Err(err)), _) => {
				debug!("the user's tables are kept as declared: {err}")
			}
			(None, _) if store.same(&visitor) => {}
			(None, _) => {
				entity.insert(visitor);
			}
		}
	}

	/// Move what `surface`'s user, a [`ConnectedUser`], saved signed out to
	/// where their account keeps it, where they have signed in, telling them
	/// what stays behind and goes as they disconnect, then show them what is
	/// theirs. A save still being written as they signed in lands with the
	/// session after, so each written there from then on is moved too
	/// ([`SessionBringer`]).
	pub(crate) fn bring_session(mut surface: EntityWorldMut) {
		let user = surface.id();
		surface.world_scope(|world| SpaceVerbs::read_again_of(world, user));
		let Some(session) = surface.get::<SurfaceUserTables>() else {
			return;
		};
		let (session, writes) = session.follow();
		if surface.contains::<SessionBringer>() {
			writes.wake();
			return;
		}
		surface.insert(SessionBringer);
		surface.run_async(async move |surface: AsyncEntity| -> Result {
			loop {
				Self::bring_once(&surface, &session).await;
				if !AsyncSpawner::idle(Box::pin(writes.next())).await {
					return OK;
				}
			}
		});
	}

	/// System: tell each person connected why the records a runtime keeps for
	/// them are not reached here, ie that they moved them elsewhere.
	pub(crate) fn tell_refusal(
		mut people: Populated<(&SurfaceRuntime, &mut UserAccount)>,
	) {
		for (runtime, mut account) in people.iter_mut() {
			if let Some(refusal) = runtime.take_refusal() {
				account.failure = Some(refusal.to_string().into());
			}
		}
	}

	/// Move what `session` holds to where the account `surface`'s user is
	/// signed in to keeps it, nothing where they are signed out.
	async fn bring_once(surface: &AsyncEntity, session: &TableStore) {
		let Ok(space) = surface.get_cloned::<AccountSpaceTables>().await else {
			return;
		};
		// their space, and the runtime's tables beside it where it is the one
		// they are connected to
		let account = surface
			.with_state::<(RecordsQuery, LinkedPackageQuery), _>(
				|surface, (records, linked)| {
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
			.await
			.ok()
			.flatten()
			.unwrap_or(space.tables);
		let brought = Self::bring(session, &account).await;
		let failure = match brought {
			Ok(false) => return,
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
		let user = surface.id();
		surface
			.world()
			.with(move |world: &mut World| {
				if let Some(failure) = failure
					&& let Some(mut account) =
						world.get_mut::<UserAccount>(user)
				{
					account.failure = Some(failure);
				}
				SpaceVerbs::read_again_of(world, user)
			})
			.await;
	}

	/// Move the rows of `visitor` to `account`, answering whether any was,
	/// one the account holds another version of left where it is.
	///
	/// ## Errors
	/// Errors where a store cannot be read, and once every other row is moved
	/// where one was refused, which stays with the visitor: `account` refused
	/// it, or it is one a package's runtime keeps and `account` a space of the
	/// user's own.
	pub(crate) async fn bring(
		visitor: &TableStore,
		account: &TableStore,
	) -> Result<bool> {
		Self::bring_while(visitor, account, async || true).await
	}

	/// [`bring`](Self::bring) while `is_signed_in`, so nothing made once the
	/// account signed out goes with it.
	async fn bring_while(
		visitor: &TableStore,
		account: &TableStore,
		is_signed_in: impl AsyncFn() -> bool,
	) -> Result<bool> {
		let synced = LayerSync::tables();
		let mut is_moved = false;
		let mut refusal = None;
		let mut refused = HashSet::<SmolStr>::default();
		// what a visitor last synced says nothing of an account's sync, and
		// kept would read the rows moved as rows removed
		#[cfg(feature = "json")]
		let kept = RuntimeSync::tables();
		#[cfg(not(feature = "json"))]
		let kept: [SmolStr; 0] = [];
		// a seed's mark says its every record is there, so it moves after them
		let mut tables = visitor.tables().await?;
		tables.sort_by_key(|table| {
			table.as_str() == SeededMark::COLLECTION.as_str()
		});
		for table in tables {
			if kept.contains(&table) {
				continue;
			}
			let rows = visitor.scan_all(table.as_str(), default()).await?;
			if !is_signed_in().await {
				break;
			}
			for row in rows {
				let (key, cid) = (row.key().clone(), row.cid().clone());
				let is_mark = table.as_str() == SeededMark::COLLECTION.as_str();
				if is_mark && refused.contains(key.as_str()) {
					continue;
				}
				#[cfg(feature = "json")]
				if !account.keeps_runtime_records()
					&& RuntimeSync::is_marked(visitor, &table, &key).await?
				{
					refusal.get_or_insert_with(|| {
						bevyhow!(
							"`{table}` is kept by its package's runtime, \
							 never in an account's own space, and this server \
							 designates no `RuntimeTableStore` to keep it in: \
							 save it in a browser instead"
						)
					});
					continue;
				}
				let mut gone = vec![TableWrite::Remove {
					table: table.clone().into(),
					key: key.clone(),
					precondition: Precondition::Matches(cid.clone()),
				}];
				if !synced.contains(&table) {
					let mut brought = vec![TableWrite::Put {
						table: table.clone().into(),
						row: row.clone(),
						precondition: Precondition::Absent,
					}];
					// with what its runtime has yet to hear of it, so a sync
					// begun meanwhile never takes it for one it had
					#[cfg(feature = "json")]
					{
						brought.extend(
							RuntimeSync::handed_over(
								visitor, account, &table, &row,
							)
							.await?,
						);
						gone.extend(RuntimeSync::forgotten(&table, &key));
					}
					match account.apply(brought).await {
						Ok(_) => is_moved = true,
						Err(err) if TableError::is_conflict(&err) => {
							let held = account
								.get(table.as_str(), key.clone())
								.await?;
							if held.is_none_or(|held| held.cid() != &cid) {
								continue;
							}
						}
						// the rest of what they saved goes all the same
						Err(err) => {
							refused.insert(table.clone());
							refusal.get_or_insert(err);
							continue;
						}
					}
				}
				// another tab signed in at once may have taken it already
				match visitor.apply(gone).await {
					Err(err) if !TableError::is_conflict(&err) => {
						return Err(err);
					}
					_ => {}
				}
			}
		}
		match refusal {
			Some(err) => Err(err),
			None => is_moved.xok(),
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	fn store() -> TableStore { TableStore::new(InMemoryTableStore::new()) }

	fn row(key: &str, title: &str) -> StoredRow {
		StoredRow::new(
			key,
			Row::from_value(value!({ "title": title })).unwrap(),
		)
		.unwrap()
	}

	async fn put(store: &TableStore, table: &str, row: StoredRow) {
		store.put(table, row, Precondition::Any).await.unwrap();
	}

	/// What a visitor made moves to the account, what the account already
	/// holds otherwise stays, and what they last synced is forgotten.
	#[beet_core::test]
	async fn brings_what_a_visitor_made() {
		let visitor = store();
		let account = visitor
			.partition("did:plc:xfhml5eyathkdgloyiresv4d")
			.unwrap();
		put(&visitor, "todos", row("water", "water")).await;
		put(&visitor, "todos", row("plant", "plant")).await;
		put(&visitor, "todos", row("weed", "weed the visitor's way")).await;
		put(&visitor, LayerSync::BASE, row("todos/water", "water")).await;
		put(&account, "todos", row("plant", "plant")).await;
		put(&account, "todos", row("weed", "weed")).await;

		AccountTables::bring(&visitor, &account)
			.await
			.unwrap()
			.xpect_true();
		let keys = async |store: &TableStore, table: &str| {
			store
				.scan_all(table, default())
				.await
				.unwrap()
				.into_iter()
				.map(|row| row.key().to_string())
				.collect::<Vec<_>>()
		};
		keys(&account, "todos")
			.await
			.xpect_eq(vec!["plant", "water", "weed"]);
		keys(&visitor, "todos").await.xpect_eq(vec!["weed"]);
		keys(&visitor, LayerSync::BASE).await.xpect_empty();
		AccountTables::bring(&visitor, &account)
			.await
			.unwrap()
			.xpect_false();
	}

	/// What a visitor made of a collection its runtime keeps is their
	/// account's to tell the runtime of, and the visitor's no longer.
	#[cfg(feature = "json")]
	#[beet_core::test]
	async fn brings_what_a_runtime_has_yet_to_hear() {
		let visitor = store();
		let account = visitor
			.partition("did:plc:xfhml5eyathkdgloyiresv4d")
			.unwrap();
		let note = Nsid::parse("org.beet.beetmania.note").unwrap();
		let mut decl = CollectionDecl::table(
			note.clone(),
			RecordKeyKind::Any,
			ValueSchema::Any,
		);
		decl.owner = Owner::User;
		decl.kept = RecordsKept::Runtime;
		Records::user(visitor.clone())
			.with_collections(&Collections(vec![decl]))
			.put(
				&RecordId::named(note.clone(), Rkey::SELF),
				value!({ "title": "plant" }),
			)
			.await
			.unwrap();
		AccountTables::bring(&visitor, &account)
			.await
			.unwrap()
			.xpect_true();
		for (store, count) in [(&visitor, 0), (&account, 1)] {
			for table in [note.as_str(), "runtime_edits"] {
				store
					.scan_all(table, default())
					.await
					.unwrap()
					.len()
					.xpect_eq(count);
			}
		}
	}

	/// A space of the user's own is given their records and nothing a sync
	/// keeps for itself: one a runtime keeps stays with the visitor, who is
	/// told so before they save it and as they sign in, and is refused there
	/// after.
	#[cfg(feature = "json")]
	#[beet_core::test]
	async fn brings_records_alone_to_a_space() {
		let visitor = store();
		let space = TableStore::new(PdsTableStore::new(Pds::temp()));
		let decl = |name: &str, kept: RecordsKept| {
			let mut decl = CollectionDecl::table(
				Nsid::parse(name).unwrap(),
				RecordKeyKind::Any,
				ValueSchema::Any,
			);
			decl.owner = Owner::User;
			decl.kept = kept;
			decl
		};
		let collections = Collections(vec![
			decl("org.beet.beetmania.bed", default()),
			decl("org.beet.beetmania.note", RecordsKept::Runtime),
		]);
		let [bed, note] = ["bed", "note"].map(|name| {
			RecordId::named(
				Nsid::parse(&format!("org.beet.beetmania.{name}")).unwrap(),
				Rkey::SELF,
			)
		});
		let records_of = |store: &TableStore| {
			Records::user(store.clone()).with_collections(&collections)
		};
		// signed out over ssh, the tables of their surface
		let mut world = (AsyncPlugin, StorePlugin).into_world();
		let surface = world
			.spawn((ConnectedUser, SurfaceUserTables::new(visitor.clone())))
			.id();
		let page = world.spawn(UserSurfaceRef(surface)).id();
		let connected = world
			.with_state::<RecordsQuery, _>(|query| query.of(page))
			.unwrap()
			.with_collections(&collections);
		connected
			.save_place(&bed)
			.xpect_eq(Some(SavePlace::Surface));
		connected
			.save_place(&note)
			.xpect_eq(Some(SavePlace::SurfaceAlone));
		for id in [&bed, &note] {
			connected
				.put(id, value!({ "title": "beets" }))
				.await
				.unwrap();
		}
		AccountTables::bring(&visitor, &space)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`org.beet.beetmania.note` is kept by");
		for (store, held, left) in
			[(&space, "bed", "note"), (&visitor, "note", "bed")]
		{
			for (name, is_held) in [(held, true), (left, false)] {
				store
					.get(format!("org.beet.beetmania.{name}").as_str(), "self")
					.await
					.unwrap()
					.is_some()
					.xpect_eq(is_held);
			}
		}
		records_of(&space)
			.put(&note, value!({ "title": "beets" }))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("kept by its package's runtime");
	}

	/// What a visitor made before the package's runtime kept its collection
	/// reaches the runtime of an account that asked after it already.
	#[cfg(feature = "json")]
	#[beet_core::test]
	async fn brings_what_no_change_was_marked_of() {
		let visitor = store();
		let account = visitor
			.partition("did:plc:xfhml5eyathkdgloyiresv4d")
			.unwrap();
		let note = Nsid::parse("org.beet.beetmania.note").unwrap();
		let mut decl = CollectionDecl::table(
			note.clone(),
			RecordKeyKind::Any,
			ValueSchema::Any,
		);
		decl.owner = Owner::User;
		let id = RecordId::named(note, Rkey::SELF);
		Records::user(visitor.clone())
			.with_collections(&Collections(vec![decl.clone()]))
			.put(&id, value!({ "title": "plant" }))
			.await
			.unwrap();

		decl.kept = RecordsKept::Runtime;
		let collections = Collections(vec![decl]);
		let runtime = RuntimeRecords::new(store(), &collections);
		let client = RecordsClient::new("runtime:test", move |request| {
			let runtime = runtime.clone();
			Box::pin(async move {
				let bytes = request.into_parts().1.into_bytes().await?;
				runtime
					.sync(MediaType::Json.deserialize(&bytes)?)
					.await?
					.xmap(|reply| Response::with_json(&reply))
			})
		});
		let records = Records::user(account.clone())
			.with_collections(&collections)
			.with_runtime(client);
		records.sync_runtime().await.unwrap();
		AccountTables::bring(&visitor, &account)
			.await
			.unwrap()
			.xpect_true();
		records
			.sync_runtime()
			.await
			.unwrap()
			.pushed
			.len()
			.xpect_eq(1);
	}

	/// One record an account refuses costs the visitor no other, and stays
	/// with them.
	#[beet_core::test]
	async fn brings_the_rest_past_a_refusal() {
		const NOTE: &str = "org.beet.beetmania.note";
		let visitor = store();
		let space = TableStore::new(PdsTableStore::new(Pds::temp()));
		// a table that is no collection, which a space refuses
		for table in ["bed", NOTE] {
			let record = value!({ "$type": table, "title": "beets" });
			let row = StoredRow::new("self", Row::from_value(record).unwrap())
				.unwrap();
			put(&visitor, table, row).await;
		}
		AccountTables::bring(&visitor, &space).await.unwrap_err();
		space.get(NOTE, "self").await.unwrap().xpect_some();
		visitor.get(NOTE, "self").await.unwrap().xpect_none();
		visitor.get("bed", "self").await.unwrap().xpect_some();
	}

	/// A seed's mark is brought after the records it says are there, wherever
	/// the bringing stops.
	#[beet_core::test]
	async fn brings_a_seeds_mark_last() {
		const NOTE: &str = "social.beetmania.note";
		let marks = SeededMark::COLLECTION;
		for writes in 0..3 {
			let (visitor, account) = (store(), store());
			for (table, key) in
				[(NOTE, "water"), (NOTE, "plant"), (marks.as_str(), NOTE)]
			{
				let record = value!({ "$type": table, "title": key });
				let row = StoredRow::new(key, Row::from_value(record).unwrap())
					.unwrap();
				put(&visitor, table, row).await;
			}
			let stopping = TableStore::new(
				FaultyTableStore::over(account.clone()).stop_after(writes),
			);
			AccountTables::bring(&visitor, &stopping).await.unwrap_err();
			account
				.scan_all(marks.as_str(), default())
				.await
				.unwrap()
				.xpect_empty();
		}
	}

	/// Every did names a partition, a port's escape included.
	#[beet_core::test]
	fn names_a_partition_of_any_did() {
		for did in [
			"did:plc:xfhml5eyathkdgloyiresv4d",
			"did:web:127.0.0.1%3A8337",
		] {
			store()
				.partition(
					PartitionId::of_account(&Did::parse(did).unwrap()).unwrap(),
				)
				.unwrap();
		}
	}
}
