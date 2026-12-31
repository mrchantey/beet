//! [`TableWrites`]: a signal after each write of one store.
use crate::prelude::*;
use async_channel::Receiver;
use async_channel::Sender;
use async_channel::WeakSender;
use beet_core::prelude::*;

/// What tells one waiter that a store was written, whoever wrote it through
/// whichever clone, so work following a user's writes, ie syncing them, is
/// parked until there is one.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// let (store, writes) = TableWrites::of(TableStore::new(InMemoryTableStore::new()));
/// let row = |key: &str| StoredRow::new(key, Row::from_value(value!({ "done": true }))?);
/// store.put("todos", row("water")?, Precondition::Any).await?;
/// store.put("todos", row("weed")?, Precondition::Any).await?;
/// // two writes nobody waited for are one
/// writes.next().await.xpect_true();
/// drop(store);
/// writes.next().await.xpect_false();
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
#[derive(Debug, Clone)]
pub struct TableWrites {
	written: Receiver<()>,
	/// Whoever waits, told with no write.
	woken: WeakSender<()>,
}

impl TableWrites {
	/// `store` as one whose writes are told of, and what is told. A write
	/// through `store` itself, or in another process, is not.
	pub fn of(store: TableStore) -> (TableStore, Self) {
		let (sender, written) = async_channel::bounded(1);
		let woken = sender.downgrade();
		(
			TableStore::new(LayeredTables(ToldTables {
				inner: store,
				written: sender,
			})),
			Self { written, woken },
		)
	}

	/// Wait for a write, answering `true`, those landed since the last wait
	/// being one, or `false` once nothing holds the store any more.
	pub async fn next(&self) -> bool { self.written.recv().await.is_ok() }

	/// Whether a write landed that nobody has waited for yet.
	pub fn is_told(&self) -> bool { !self.written.is_empty() }

	/// Wake whoever waits as a write would, ie to look again at what a sign in
	/// changed.
	pub fn wake(&self) {
		if let Some(woken) = self.woken.upgrade() {
			// full, it is told already
			woken.try_send(()).ok();
		}
	}
}

/// Tables telling of each write that landed.
#[derive(Clone)]
struct ToldTables {
	inner: TableStore,
	written: Sender<()>,
}

impl TableLayer for ToldTables {
	fn inner(&self) -> &TableStore { &self.inner }
	fn partition(&self, id: &PartitionId) -> Result<Self> {
		Self {
			inner: self.inner.partition(id.as_str())?,
			written: self.written.clone(),
		}
		.xok()
	}
	fn land(&self, writes: Vec<TableWrite>) -> SendBoxedFuture<Result> {
		let layer = self.clone();
		Box::pin(async move {
			layer.inner.apply(writes).await?;
			// full, it is told already
			layer.written.try_send(()).ok();
			OK
		})
	}
}
