//! [`AccountTables`]: each account's records on one device, apart from every
//! other's.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// On a [`UserTableStore`] or a [`HomeTableStore`] while an account is signed
/// in ([`UserAccount`]): the entity's [`TableStore`] is that account's own
/// partition of the tables declared there, so two people of one device read,
/// write and sync nothing of each other's.
///
/// - **A visitor's** are the declared tables themselves, shown again once
///   the account signs out.
/// - **What a visitor made** of a package's goes with them as they sign in,
///   moved to the account's tables, so signing in to keep some work keeps it.
///   A row the account already holds otherwise stays the visitor's. What
///   nobody's home holds applies everywhere, so it is offered instead
///   ([`HomeOffer`]), and never taken unasked.
/// - **An account's home** is synced with the one the account keeps
///   ([`HomeSync`]).
/// - **Tables that keep no partitions** are an account's already, ie a
///   [`PackageSpaceStore`]'s, and are left as they are.
///
/// A runtime of many people's, ie a server, signs nobody in and so never has
/// one.
#[derive(Debug, Clone, Component)]
pub(crate) struct AccountTables {
	/// The tables declared, a visitor's.
	visitor: TableStore,
	/// The partition of them the account's are kept in.
	account: TableStore,
}

impl AccountTables {
	/// Observer: keep tables designated by a `Designation`, a
	/// [`UserTableStore`] or a [`HomeTableStore`], for whoever is signed in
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
		entity.remove::<(HomeSync, HomeOffer)>();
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
		let account =
			did.map(|did| visitor.partition(Self::partition_id(&did)));
		match account {
			Some(Ok(local)) if entity.contains::<HomeTableStore>() => {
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
						HomeOffer::new(visitor, account),
						local,
						writes,
						upstream,
					);
				}
			}
			Some(Ok(account)) => {
				entity.insert((
					Self {
						visitor: visitor.clone(),
						account: account.clone(),
					},
					account.clone(),
				));
				entity.run_async(async move |entity: AsyncEntity| -> Result {
					if Self::bring(&visitor, &account).await? {
						RecordsChannel::announce();
						entity.world().with(SpaceVerbs::read_again).await;
					}
					OK
				});
			}
			// an account's repo, which has no visitor's rows to keep apart
			Some(Err(err)) => {
				debug!("the user's tables are kept as declared: {err}")
			}
			None if store.same(&visitor) => {}
			None => {
				entity.insert(visitor);
			}
		}
	}

	/// The partition `did`'s records are kept in, the one character of a did
	/// no partition's name has spelled by one no did has.
	fn partition_id(did: &Did) -> String { did.as_str().replace('%', "~") }

	/// Move the rows of `visitor` to `account`, answering whether any was,
	/// one the account holds another version of left where it is.
	pub(crate) async fn bring(
		visitor: &TableStore,
		account: &TableStore,
	) -> Result<bool> {
		let mut is_moved = false;
		for table in visitor.tables().await? {
			for row in visitor.scan_all(table.as_str(), default()).await? {
				let (key, cid) = (row.key().clone(), row.cid().clone());
				// what a visitor last synced says nothing of an account's sync,
				// and kept would read the rows moved as rows removed
				if table != LayerSync::BASE {
					match account
						.put(table.as_str(), row, Precondition::Absent)
						.await
					{
						Ok(_) => is_moved = true,
						Err(err) if TableError::is_conflict(&err) => {
							let held = account
								.get(table.as_str(), key.clone())
								.await?;
							if held.is_none_or(|held| held.cid() != &cid) {
								continue;
							}
						}
						Err(err) => return Err(err),
					}
				}
				// another tab signed in at once may have taken it already
				match visitor
					.remove(table.as_str(), key, Precondition::Matches(cid))
					.await
				{
					Err(err) if !TableError::is_conflict(&err) => {
						return Err(err);
					}
					_ => {}
				}
			}
		}
		is_moved.xok()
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

	/// Every did names a partition, a port's escape included.
	#[beet_core::test]
	fn names_a_partition_of_any_did() {
		for did in [
			"did:plc:xfhml5eyathkdgloyiresv4d",
			"did:web:127.0.0.1%3A8337",
		] {
			store()
				.partition(AccountTables::partition_id(
					&Did::parse(did).unwrap(),
				))
				.unwrap();
		}
	}
}
