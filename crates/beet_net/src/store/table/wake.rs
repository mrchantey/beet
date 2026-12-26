//! [`Wake`]: a partition action run at a time.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use serde::Deserialize;
use serde::Serialize;

/// An action of a partition to run at a time, asked for in the transaction
/// that needs it: one row a partition's host looks for
/// ([`Capability::Wakes`]), so what is owed later is never lost between a
/// write and a timer, and travels with the partition wherever it is copied.
///
/// An action asks with [`PartitionScope::wake`]. When its time comes the host
/// posts the action an empty request under the partition's lock, the row gone
/// in the same transaction as the action's own writes, so an action may ask
/// to be woken again. One that fails, or takes more than five minutes, is
/// tried again, later each time and never given up on, so an action runs at
/// least once: a host stopped amid it runs it again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct Wake {
	/// The action's path, as [`TableStore::call`] takes it, and the row's
	/// key: a partition waits on an action once.
	pub action: SmolStr,
	/// When to run it.
	pub due: Timestamp,
	/// How many runs failed since it was asked for.
	#[serde(default)]
	pub tries: u32,
	/// When it was due, where it waits for its account to let the package work
	/// while its devices are off ([`Background`]).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub held: Option<Timestamp>,
}

/// An account's action asked to be woken for one that let nothing be done
/// while its devices are off ([`Background`]).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
	"this account has not let the package work while its devices are off, so \
	 nothing is run for it then: ask it to first (`<Background reason=\"..\"/>`)"
)]
pub struct BackgroundUnasked;

impl TableStoreRow for Wake {
	fn table_name() -> SmolStr { Self::TABLE.into() }
	fn key(&self) -> TableKey { self.action.as_str().into() }
	fn indexes() -> Vec<TableIndex> {
		vec![TableIndex::new(Self::DUE, ["due"])]
	}
}

impl Wake {
	/// The table wakes are kept in, in the partition they wake.
	pub const TABLE: &'static str = "wakes";
	/// The index the next is found by.
	const DUE: &'static str = "due";
	/// The due of one held, the last of the year 9999.
	const NEVER: Timestamp = Timestamp::from_secs(253_402_300_799);

	/// The action at `action` run once `due` has come.
	pub fn new(action: impl Into<SmolStr>, due: Timestamp) -> Self {
		Self {
			action: action.into(),
			due,
			tries: 0,
			held: None,
		}
	}

	/// This wake, never due until [`released`](Self::released).
	pub fn hold(self) -> Self {
		Self {
			due: Self::NEVER,
			held: Some(self.held.unwrap_or(self.due)),
			..self
		}
	}

	/// This wake, due when it was before it was [held](Self::hold).
	pub fn released(self) -> Self {
		Self {
			due: self.held.unwrap_or(self.due),
			held: None,
			..self
		}
	}

	/// When the first of `store`'s wakes is due, `None` with none waiting.
	pub async fn next(store: &TableStore) -> Result<Option<Timestamp>> {
		store
			.table::<Self>()
			.scan_index(Self::DUE, IndexScan::default().limit(1))
			.await?
			.rows
			.first()
			.filter(|wake| wake.held.is_none())
			.map(|wake| wake.due)
			.xok()
	}
}

/// The running of them, for a store hosting partitions.
#[cfg(any(
	feature = "sqlite",
	all(target_arch = "wasm32", feature = "cloudflare")
))]
impl Wake {
	/// How long after a first failure a wake is tried again, doubling each
	/// time.
	pub(crate) const RETRY: Duration = Duration::from_secs(1);
	/// The longest a failing wake waits.
	const RETRY_MOST: Duration = Duration::from_secs(60 * 60);

	/// The earliest a batch of `writes` asks to be woken.
	#[cfg(feature = "sqlite")]
	pub(crate) fn asked(writes: &[TableWrite]) -> Result<Option<Timestamp>> {
		let mut earliest = None;
		for write in writes {
			if let TableWrite::Put { table, row, .. } = write
				&& table.name == Self::TABLE
			{
				let due = Self::from_row(row.key(), row.row().clone())?.due;
				earliest = Some(
					earliest.map_or(due, |first: Timestamp| first.min(due)),
				);
			}
		}
		earliest.xok()
	}

	/// Run every wake of the partition `id` of `inner` due by `now`, each
	/// one transaction, answering when the next is due. The caller holds the
	/// partition, as it does for a request. `address` marks each request as
	/// the host's own do.
	pub(crate) async fn run_due(
		inner: Arc<dyn TableProvider>,
		id: Option<PartitionId>,
		handler: &PartitionHandler,
		now: Timestamp,
		address: impl Fn(&mut Request),
	) -> Result<Option<Timestamp>> {
		let store = TableStore::from_box(inner.box_clone_table());
		let table = store.table::<Self>();
		let due = table
			.scan_index(
				Self::DUE,
				IndexScan::default().through([Value::from_serde(&now)?]),
			)
			.await?
			.rows;
		for wake in due {
			// one before it in this turn may have changed or forgotten it
			if table.get(wake.action.as_str()).await?.as_ref() != Some(&wake) {
				continue;
			}
			let scope = PartitionScope::over(inner.clone(), id.clone());
			scope
				.store()
				.table::<Self>()
				.remove(wake.action.as_str())
				.await?;
			let mut request =
				Request::post(format!("/{}", wake.action.trim_matches('/')));
			address(&mut request);
			// what tells it from the same action called by a device
			request.extensions.insert(wake.clone());
			let answer = TableWire::run_action(&scope, handler, request).await;
			if answer.status().is_success() {
				continue;
			}
			let status = answer.status();
			error!(
				"the wake `{}` of `{}` answered {status}, tried again later: {}",
				wake.action,
				store.describe(),
				answer.text().await.unwrap_or_default()
			);
			table.put(wake.retried(now)).await?;
		}
		Self::next(&store).await
	}

	/// This wake once a run of it failed at `now`.
	fn retried(self, now: Timestamp) -> Self {
		let wait = Self::RETRY
			.saturating_mul(1 << self.tries.min(16))
			.min(Self::RETRY_MOST);
		Self {
			due: now + wait,
			tries: self.tries.saturating_add(1),
			..self
		}
	}
}

/// What a host in this process does by the clock, ie a [`PartitionHost`]
/// running its partitions' [wakes](Wake): landed beside the [`TableStore`] of
/// a declaration hosted here, and run while a server of its world listens, so
/// a command that opens the tables and exits runs none.
#[derive(Clone, Component)]
#[cfg_attr(not(feature = "action"), expect(dead_code))]
pub struct PartitionClock {
	/// Begin what is due.
	look: Arc<dyn Fn() -> SendBoxedFuture<Result<PartitionLook>> + Send + Sync>,
	/// Whether it is running.
	started: Arc<core::sync::atomic::AtomicBool>,
}

/// What came of one look of a [`PartitionClock`].
#[cfg_attr(not(feature = "action"), expect(dead_code))]
pub struct PartitionLook {
	/// What is due, each run to its end beside the looks after this one.
	pub begun: Vec<SendBoxedFuture<()>>,
	/// How long until the next look.
	pub again: Duration,
}

impl PartitionClock {
	/// The clock calling `look` until its entity is gone, which runs whatever
	/// each begins.
	pub fn new<Fut>(look: impl 'static + Send + Sync + Fn() -> Fut) -> Self
	where
		Fut: 'static + Send + Future<Output = Result<PartitionLook>>,
	{
		Self {
			look: Arc::new(move || Box::pin(look())),
			started: default(),
		}
	}

	/// Start every clock of a world as a server of it listens.
	#[cfg(feature = "action")]
	pub(crate) fn start_while_listening(
		_ev: On<Insert<Listening>>,
		clocks: Query<(Entity, &Self)>,
		mut commands: Commands,
	) {
		for (entity, clock) in &clocks {
			if clock
				.started
				.swap(true, core::sync::atomic::Ordering::Relaxed)
			{
				continue;
			}
			let clock = clock.clone();
			commands.entity(entity).queue_async_local(
				async move |declared: AsyncEntity| -> Result {
					while declared.is_alive().await {
						let look = (clock.look)().await.unwrap_or_else(|err| {
							error!("a partition host's clock: {err}");
							PartitionLook {
								begun: Vec::new(),
								again: Duration::from_secs(1),
							}
						});
						for begun in look.begun {
							declared
								.run_async_local(async move |_| begun.await)
								.await?;
						}
						time_ext::sleep(look.again).await;
					}
					OK
				},
			);
		}
	}
}
