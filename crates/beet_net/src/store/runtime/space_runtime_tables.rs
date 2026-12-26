//! [`SpaceRuntimeTables`]: an account's own space for a package and what the
//! package's runtime keeps for it, read and written as one store.
use crate::prelude::*;
use beet_core::prelude::*;

/// The records of somebody whose server is their package's runtime, ie one
/// connected over ssh ([`ConnectedUser`]): those of each collection
/// `kept="runtime"` in their partition of the runtime's own tables, every
/// device of theirs told of each write, and every other in their space. No
/// copy lies between the two, so none is synced. Where their account keeps them
/// with another runtime by now, each read and write of those is refused saying
/// so ([`RuntimeKeeper`]), what was left here being out of date.
#[derive(Clone)]
pub(crate) struct SpaceRuntimeTables {
	/// Their own space.
	space: TableStore,
	/// Their partition of the runtime's tables ([`RuntimeRecords::store`]).
	runtime: TableStore,
	/// Whether they are kept here.
	keeper: RuntimeKeeper,
}

impl SpaceRuntimeTables {
	/// `space` with what `keeper`'s runtime keeps, one store with `space` by
	/// its [`identity`](TableStore::identity).
	pub fn over(space: TableStore, keeper: RuntimeKeeper) -> TableStore {
		space.clone().with_provider(Self {
			space,
			runtime: keeper.records().store(),
			keeper,
		})
	}

	/// The collections the runtime keeps.
	fn collections(&self) -> &Collections {
		self.keeper.records().collections()
	}

	/// What `read` answers of the side a row is on, the runtime's only while
	/// it keeps them.
	fn read<T: 'static + Send>(
		&self,
		is_kept: bool,
		read: impl FnOnce(&dyn TableProvider) -> SendBoxedFuture<Result<T>>,
	) -> SendBoxedFuture<Result<T>> {
		if !is_kept {
			return read(self.space.provider());
		}
		let keeper = self.keeper.clone();
		let answer = read(self.runtime.provider());
		Box::pin(async move {
			keeper.assert_here().await?;
			answer.await
		})
	}
}

impl StoreBackend for SpaceRuntimeTables {
	fn id(&self) -> &'static str { self.space.provider().id() }
	fn describe(&self) -> String { self.space.describe() }
	fn region(&self) -> Option<String> { self.space.provider().region() }
	fn store_exists(&self) -> SendBoxedFuture<Result<bool>> {
		self.space.provider().store_exists()
	}
	fn store_create(&self) -> SendBoxedFuture<Result> {
		self.space.provider().store_create()
	}
	/// The space alone: the runtime's tables are every account's.
	fn store_remove(&self) -> SendBoxedFuture<Result> {
		self.space.provider().store_remove()
	}
}

impl TableProvider for SpaceRuntimeTables {
	fn box_clone_table(&self) -> Box<dyn TableProvider> {
		Box::new(self.clone())
	}
	fn partition(&self, id: &PartitionId) -> Result<Box<dyn TableProvider>> {
		self.space.provider().partition(id)
	}
	fn supports(&self, capability: Capability) -> bool {
		self.space.supports(capability) && self.runtime.supports(capability)
	}
	fn is_records_only(&self) -> bool { true }
	fn keeps_runtime_records(&self) -> bool { true }
	fn get_row(
		&self,
		table: &TableSpec,
		key: &TableKey,
	) -> SendBoxedFuture<Result<Option<StoredRow>>> {
		self.read(
			RuntimeSync::is_kept(self.collections(), &table.name, key),
			|tables| tables.get_row(table, key),
		)
	}
	fn put_row(
		&self,
		table: &TableSpec,
		row: StoredRow,
		precondition: Precondition,
	) -> SendBoxedFuture<Result> {
		self.apply(vec![TableWrite::Put {
			table: table.clone(),
			row,
			precondition,
		}])
	}
	fn remove_row(
		&self,
		table: &TableSpec,
		key: &TableKey,
		precondition: Precondition,
	) -> SendBoxedFuture<Result> {
		self.apply(vec![TableWrite::Remove {
			table: table.clone(),
			key: key.clone(),
			precondition,
		}])
	}
	fn tables(&self) -> SendBoxedFuture<Result<Vec<SmolStr>>> {
		let space = self.space.clone();
		let kept = self.read(true, |tables| tables.tables());
		Box::pin(async move {
			let mut tables = space.tables().await?;
			tables.extend(kept.await?);
			tables.sort();
			tables.dedup();
			tables.xok()
		})
	}
	fn scan_rows(
		&self,
		table: &TableSpec,
		scan: Scan,
	) -> SendBoxedFuture<Result<ScanPage>> {
		let is_kept = self
			.collections()
			.0
			.iter()
			.any(|decl| decl.name.as_str() == table.name.as_str());
		self.read(is_kept, |tables| tables.scan_rows(table, scan))
	}
	/// Every write or none, so all of them of one side.
	fn apply(&self, writes: Vec<TableWrite>) -> SendBoxedFuture<Result> {
		let kept = writes
			.iter()
			.filter(|write| {
				RuntimeSync::is_kept(
					self.collections(),
					&write.table().name,
					write.key(),
				)
			})
			.count();
		let tables = match kept {
			0 => self.space.clone(),
			kept if kept == writes.len() => self.runtime.clone(),
			_ => {
				return Box::pin(async {
					bevybail!(
						"one apply writes one place, and some of these \
						 records are kept by their package's runtime and the \
						 rest in the user's own space"
					)
				});
			}
		};
		let keeper = self.keeper.clone();
		Box::pin(async move {
			if kept > 0 {
				keeper.assert_here().await?;
				writes.iter().try_for_each(RuntimeRecords::check_size)?;
			}
			tables.apply(writes).await
		})
	}
	fn kept(&self) -> SendBoxedFuture<Result> {
		let (space, runtime) = (self.space.clone(), self.runtime.clone());
		Box::pin(async move {
			space.kept().await?;
			runtime.kept().await
		})
	}
	fn write_log(&self) -> Option<Box<dyn TableWriteLog>> {
		self.space.write_log()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	const NOTE: Nsid = nsid!("org.beet.beetmania.note");
	const BED: Nsid = nsid!("org.beet.beetmania.bed");

	fn tables() -> TableStore { TableStore::new(InMemoryTableStore::new()) }

	fn collections() -> Collections {
		let decl = |name: Nsid, kept: RecordsKept| CollectionDecl {
			owner: Owner::User,
			kept,
			..CollectionDecl::table(name, RecordKeyKind::Any, ValueSchema::Any)
		};
		Collections(vec![
			decl(BED, default()),
			decl(NOTE, RecordsKept::Runtime),
		])
	}

	/// Each record lands on its own side, the runtime's told to the person's
	/// other devices, its seed's mark with it, and one write never spans both.
	#[beet_core::test]
	async fn keeps_each_record_where_it_belongs() {
		let space = TableStore::new(PdsTableStore::new(Pds::temp()));
		let partition = tables();
		let collections = collections();
		let store = SpaceRuntimeTables::over(
			space.clone(),
			ConnectedPartition::new(partition.clone(), 1_000_000, default())
				.keeper(&collections),
		);
		store.same(&space).xpect_true();
		let records = Records::user(store.clone())
			.with_collections(&collections)
			.with_seed(&NOTE, Seed::new("cid", value!({})).unwrap())
			.unwrap();
		let id = |collection: Nsid| RecordId::named(collection, Rkey::SELF);
		for collection in [BED, NOTE] {
			records
				.put(&id(collection.clone()), value!({ "title": "beets" }))
				.await
				.unwrap();
			records.list(&collection).await.unwrap().len().xpect_eq(1);
		}
		let is_held = async |store: &TableStore, collection: Nsid| {
			store
				.get(collection.as_str(), "self")
				.await
				.unwrap()
				.is_some()
		};
		is_held(&space, BED).await.xpect_true();
		is_held(&space, NOTE).await.xpect_false();
		is_held(&partition, NOTE).await.xpect_true();
		is_held(&partition, BED).await.xpect_false();
		RecordFeed::of(partition, &collections)
			.after(0, 10)
			.await
			.unwrap()
			.changes
			.len()
			.xpect_eq(2);
		store
			.apply(
				[BED, NOTE]
					.map(|collection| TableWrite::Remove {
						table: SmolStr::from(collection.as_str()).into(),
						key: "self".into(),
						precondition: Precondition::Any,
					})
					.into(),
			)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("one apply writes one place");
	}
}
