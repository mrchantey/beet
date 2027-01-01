//! [`TableLayer`]: something a partition's writes pass through.
use crate::prelude::*;
use beet_core::prelude::*;

/// Something every write of a partition passes through on its way to the
/// tables beneath, and every read waits on, ie a [`TableRollup`]. Served as a
/// [`TableProvider`] by a [`LayeredTables`].
pub(crate) trait TableLayer: 'static + Send + Sync + Clone {
	/// The tables beneath.
	fn inner(&self) -> &TableStore;
	/// This layer over the partition `id` of the tables beneath.
	fn partition(&self, id: &PartitionId) -> Result<Self>;
	/// Whatever must be done before the tables beneath are read.
	fn ready(&self) -> SendBoxedFuture<Result> { Box::pin(async { OK }) }
	/// Land `writes`, every one or none, on the tables beneath.
	fn land(&self, writes: Vec<TableWrite>) -> SendBoxedFuture<Result>;
	/// [`TableProvider::kept`].
	fn kept(&self) -> SendBoxedFuture<Result> {
		let inner = self.inner().clone();
		Box::pin(async move { inner.kept().await })
	}
	/// [`TableProvider::compact`].
	fn compact(&self) -> SendBoxedFuture<Result> {
		let inner = self.inner().clone();
		Box::pin(async move { inner.compact().await })
	}
	/// [`TableProvider::take`].
	fn take(&self) -> SendBoxedFuture<Result> {
		let inner = self.inner().clone();
		Box::pin(async move { inner.take().await })
	}
	/// [`StoreBackend::store_remove`].
	fn remove(&self) -> SendBoxedFuture<Result> {
		let inner = self.inner().clone();
		Box::pin(async move { inner.store_remove().await })
	}
	/// [`TableProvider::painted`]: the tables beneath where they copy what is
	/// written, every write of this layer passing them.
	#[cfg(feature = "json")]
	fn painted(&self) -> Option<PaintedTableStore> {
		self.inner().provider().painted()
	}
	/// Whether the table `name` is this layer's own, listed to nobody.
	fn hides(&self, name: &str) -> bool {
		let _ = name;
		false
	}
}

/// The tables a [`TableLayer`] lies over, as a provider: every write one
/// [`TableLayer::land`] and every read the tables' own, once it is ready.
#[derive(Clone)]
pub(crate) struct LayeredTables<L>(pub L);

impl<L: TableLayer> LayeredTables<L> {
	/// `read` of the tables beneath, once the layer is ready.
	fn read<T: 'static + Send>(
		&self,
		read: impl 'static
		+ Send
		+ FnOnce(&dyn TableProvider) -> SendBoxedFuture<Result<T>>,
	) -> SendBoxedFuture<Result<T>> {
		let layer = self.0.clone();
		Box::pin(async move {
			layer.ready().await?;
			let answer = read(layer.inner().provider());
			answer.await
		})
	}
}

impl<L: TableLayer> StoreBackend for LayeredTables<L> {
	fn id(&self) -> &'static str { self.0.inner().provider().id() }
	fn describe(&self) -> String { self.0.inner().describe() }
	fn browser_database(&self) -> Option<SmolStr> {
		self.0.inner().provider().browser_database()
	}
	fn region(&self) -> Option<String> { self.0.inner().provider().region() }
	fn store_exists(&self) -> SendBoxedFuture<Result<bool>> {
		self.0.inner().provider().store_exists()
	}
	fn store_create(&self) -> SendBoxedFuture<Result> {
		self.0.inner().provider().store_create()
	}
	fn store_remove(&self) -> SendBoxedFuture<Result> { self.0.remove() }
}

impl<L: TableLayer> TableProvider for LayeredTables<L> {
	fn box_clone_table(&self) -> Box<dyn TableProvider> {
		Box::new(self.clone())
	}
	fn partition(&self, id: &PartitionId) -> Result<Box<dyn TableProvider>> {
		Ok(Box::new(Self(self.0.partition(id)?)))
	}
	#[cfg(feature = "json")]
	fn painted(&self) -> Option<PaintedTableStore> { self.0.painted() }
	#[cfg(all(feature = "json", feature = "postcard"))]
	fn document_blobs(&self) -> Option<DocBlobs> {
		self.0.inner().provider().document_blobs()
	}

	/// Whatever the tables beneath do, but for sql, whose writes would pass
	/// the layer by.
	fn supports(&self, capability: Capability) -> bool {
		capability != Capability::Sql && self.0.inner().supports(capability)
	}
	fn get_row(
		&self,
		table: &TableSpec,
		key: &TableKey,
	) -> SendBoxedFuture<Result<Option<StoredRow>>> {
		let (table, key) = (table.clone(), key.clone());
		self.read(move |inner| inner.get_row(&table, &key))
	}
	fn put_row(
		&self,
		table: &TableSpec,
		row: StoredRow,
		precondition: Precondition,
	) -> SendBoxedFuture<Result> {
		self.0.land(vec![TableWrite::Put {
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
		self.0.land(vec![TableWrite::Remove {
			table: table.clone(),
			key: key.clone(),
			precondition,
		}])
	}
	fn tables(&self) -> SendBoxedFuture<Result<Vec<SmolStr>>> {
		let layer = self.0.clone();
		let tables = self.read(|inner| inner.tables());
		Box::pin(async move {
			tables
				.await?
				.into_iter()
				.filter(|name| !layer.hides(name))
				.collect::<Vec<_>>()
				.xok()
		})
	}
	fn scan_rows(
		&self,
		table: &TableSpec,
		scan: Scan,
	) -> SendBoxedFuture<Result<ScanPage>> {
		let table = table.clone();
		self.read(move |inner| inner.scan_rows(&table, scan))
	}
	fn apply(&self, writes: Vec<TableWrite>) -> SendBoxedFuture<Result> {
		self.0.land(writes)
	}
	fn call(&self, request: Request) -> SendBoxedFuture<Result<Response>> {
		self.read(move |inner| inner.call(request))
	}
	fn kept(&self) -> SendBoxedFuture<Result> { self.0.kept() }
	fn compact(&self) -> SendBoxedFuture<Result> { self.0.compact() }
	fn take(&self) -> SendBoxedFuture<Result> { self.0.take() }
	fn is_records_only(&self) -> bool { self.0.inner().is_records_only() }
	fn keeps_runtime_records(&self) -> bool {
		self.0.inner().keeps_runtime_records()
	}

	fn write_log(&self) -> Option<Box<dyn TableWriteLog>> {
		self.0.inner().write_log()
	}
	fn holds_blob(&self, event: &BlobEvent) -> bool {
		self.0.inner().holds_blob(event)
	}
	fn watch_paths(&self) -> Vec<AbsPath> { self.0.inner().watch_paths() }
	fn scan_index(
		&self,
		table: &TableSpec,
		index: &TableIndex,
		scan: IndexScan,
	) -> SendBoxedFuture<Result<ScanPage>> {
		let (table, index) = (table.clone(), index.clone());
		self.read(move |inner| inner.scan_index(&table, &index, scan))
	}
}
