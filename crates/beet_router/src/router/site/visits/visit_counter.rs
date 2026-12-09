//! [`VisitCounter`]: a site's page-load count, one key-value entry advanced
//! with a receipt per load.
use beet_core::prelude::*;
use beet_net::prelude::*;

/// The page loads a site has recorded, kept as the `u64` entry
/// [`Self::KEY`] of its package's [`PackageKvStore`], each load leaving a
/// receipt so the same load sent twice counts once.
///
/// It counts accepted page-load signals, a refresh among them, and nothing
/// more: not people, not sessions ([`AnalyticsSummary::visits`] counts
/// those), and anyone can advance it by loading a page again. A load names
/// itself by a token its page makes as it loads, never cached in the page
/// and never reused for another load, so a request retried for one load
/// answers its first result and a fresh load counts again.
///
/// A receipt is kept for the current and the previous UTC day, so a retry
/// within at least 24 hours finds its load; past that nothing is promised.
/// Each record expires at most [`Self::EXPIRE_PER_VISIT`] older receipts,
/// so the receipts stay bounded without a full scan, and the count itself
/// is one row that never grows.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # use beet_router::prelude::*;
/// # async_ext::block_on(async {
/// let counter = VisitCounter::new(PackageKvStore::new(TableStore::new(
/// 	InMemoryTableStore::new(),
/// )));
/// let load = Uuid::new_v4();
/// counter.record(load).await?.xpect_eq(1);
/// // the same load again answers its first result
/// counter.record(load).await?.xpect_eq(1);
/// counter.record(Uuid::new_v4()).await?.xpect_eq(2);
/// counter.count().await?.xpect_eq(2);
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
#[derive(Debug, Clone, SetWith)]
pub struct VisitCounter {
	/// The key-value store holding the count, whose tables hold the
	/// receipts.
	#[set_with(skip)]
	kv: PackageKvStore,
	/// How a record retries a conflicting write.
	retry: ConflictRetry,
}

impl VisitCounter {
	/// The key the count is kept at.
	pub const KEY: &'static str = "org.beet.home#visitCount";
	/// The most receipts older than the retry window one record expires.
	pub const EXPIRE_PER_VISIT: usize = 16;

	/// The count kept in `kv`.
	pub fn new(kv: PackageKvStore) -> Self {
		Self {
			kv,
			retry: default(),
		}
	}

	/// The count of the package `entity` belongs to, see
	/// [`PackageKvStore::resolve`].
	///
	/// ## Errors
	///
	/// Errors as [`PackageTableStore::resolve`] refuses.
	pub async fn resolve(entity: &AsyncEntity) -> Result<Self> {
		PackageKvStore::resolve(entity).await?.xmap(Self::new).xok()
	}

	/// [`Self::KEY`] as the key it is.
	pub fn key() -> DefId {
		DefId::parse(Self::KEY).expect("the visit count key is a def id")
	}

	/// The page loads recorded, zero before the first.
	///
	/// ## Errors
	///
	/// Errors when the store fails or the entry is not a `u64`, never
	/// answering zero for a count it could not read.
	pub async fn count(&self) -> Result<u64> {
		self.kv
			.get::<u64>(&Self::key())
			.await?
			.unwrap_or_default()
			.xok()
	}

	/// Record the page load `token` names, answering the count it
	/// committed: one more than before, or for a load already recorded in
	/// the retry window the count it committed then.
	///
	/// ## Errors
	///
	/// Errors on a nil token, an entry that is not a `u64`, an overflow, a
	/// failing store, or a conflict on every attempt, nothing written.
	pub async fn record(&self, token: Uuid) -> Result<u64> {
		self.record_on(Date::today(), token).await
	}

	/// [`record`](Self::record) as of the UTC day `today`.
	async fn record_on(&self, today: Date, token: Uuid) -> Result<u64> {
		if token.is_nil() {
			bevybail!("a page load's token must not be nil");
		}
		let key = Self::key();
		let receipts = self.receipts();
		let count = self
			.retry
			.run(|| async {
				// a load already counted answers its count
				for day in [today, today.add_days(-1)] {
					if let Some(receipt) =
						receipts.get(VisitReceipt::key_of(day, token)).await?
					{
						return receipt.count.xok();
					}
				}
				// the count and the receipt land together or not at all
				let (count, precondition) =
					match self.kv.get_with_cid::<u64>(&key).await? {
						Some((count, cid)) => {
							(count, Precondition::Matches(cid))
						}
						None => (0, Precondition::Absent),
					};
				let count = count.checked_add(1).ok_or_else(|| {
					bevyhow!("the visit count {count} cannot advance")
				})?;
				self.kv
					.store()
					.apply(vec![
						PackageKvStore::put_write(&key, &count, precondition)?,
						receipts.put_write(
							VisitReceipt {
								day: today,
								token,
								count,
							},
							Precondition::Absent,
						)?,
					])
					.await?;
				count.xok()
			})
			.await?;
		// the load is counted whatever the cleanup does, and a later record
		// expires what this one could not
		if let Err(err) = self.expire_receipts(today).await {
			warn!("visit receipts were not expired: {err}");
		}
		count.xok()
	}

	/// The receipts, a table beside the count in its partition.
	fn receipts(&self) -> Table<VisitReceipt> {
		self.kv.store().table::<VisitReceipt>()
	}

	/// Expire at most [`Self::EXPIRE_PER_VISIT`] receipts of the days
	/// before yesterday.
	async fn expire_receipts(&self, today: Date) -> Result {
		let receipts = self.receipts();
		let expired = receipts
			.scan(
				Scan::default()
					.before(today.add_days(-1).to_string())
					.limit(Self::EXPIRE_PER_VISIT),
			)
			.await?
			.rows
			.iter()
			.map(TableStoreRow::key)
			.collect::<Vec<_>>();
		if expired.is_empty() {
			return Ok(());
		}
		receipts
			.store()
			.expire(receipts.spec().clone(), expired)
			.await
	}
}

/// The count one page load committed, keyed by its UTC day and token,
/// `<date>:<token>`, a legal record key, so the receipts of a day scan together and the oldest
/// first. The key is the only record of the day and token.
#[derive(Debug, Clone, Serialize, Deserialize, TypePath)]
struct VisitReceipt {
	/// The UTC day the load was recorded.
	#[serde(skip)]
	day: Date,
	/// The load's token.
	#[serde(skip)]
	token: Uuid,
	/// The count the load committed.
	count: u64,
}

impl VisitReceipt {
	/// The key of the receipt `token` left on `day`.
	fn key_of(day: Date, token: Uuid) -> TableKey {
		format!("{day}:{token}").into()
	}
}

impl TableStoreRow for VisitReceipt {
	fn key(&self) -> TableKey { Self::key_of(self.day, self.token) }
	fn from_row(key: &TableKey, mut row: Row) -> Result<Self> {
		row.remove("$type");
		let (day, token) = key.split_once(':').ok_or_else(|| {
			bevyhow!("visit receipt `{key}` is not keyed `<date>:<token>`")
		})?;
		Self {
			day: Date::parse(day)?,
			token: Uuid::parse_str(token)?,
			..row.into_serde()?
		}
		.xok()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	fn counter() -> VisitCounter {
		VisitCounter::new(PackageKvStore::new(TableStore::new(
			InMemoryTableStore::new(),
		)))
	}

	fn today() -> Date { Date::from_civil(2026, 12, 3).unwrap() }

	/// The receipts' keys, in order.
	async fn receipts(counter: &VisitCounter) -> Vec<String> {
		counter
			.receipts()
			.scan_all(Scan::default())
			.await
			.unwrap()
			.iter()
			.map(|receipt| receipt.key().to_string())
			.collect()
	}

	/// A missing count reads zero, each new load advances it by one, and the
	/// same load answers what it committed without advancing it, within
	/// the retry window and beyond it on the next day only.
	#[beet_core::test]
	async fn counts_each_load_once() {
		let counter = counter();
		counter.count().await.unwrap().xpect_eq(0);
		let (first, second) = (Uuid::new_v4(), Uuid::new_v4());
		counter.record_on(today(), first).await.unwrap().xpect_eq(1);
		counter
			.record_on(today(), second)
			.await
			.unwrap()
			.xpect_eq(2);
		counter.record_on(today(), first).await.unwrap().xpect_eq(1);
		// yesterday's receipt is still in the window
		counter
			.record_on(today().add_days(1), second)
			.await
			.unwrap()
			.xpect_eq(2);
		// two days on it is not, so the load counts again
		counter
			.record_on(today().add_days(2), second)
			.await
			.unwrap()
			.xpect_eq(3);
		counter.count().await.unwrap().xpect_eq(3);
	}

	/// The site's local tables are a [`JsonTableStore`], which counts as
	/// the in-memory store does.
	#[beet_core::test]
	async fn counts_on_a_json_table_store() {
		let counter = VisitCounter::new(PackageKvStore::new(
			JsonTableStore::over(BlobStore::temp()).unwrap(),
		));
		counter
			.record_on(today(), Uuid::new_v4())
			.await
			.unwrap()
			.xpect_eq(1);
		counter
			.record_on(today(), Uuid::new_v4())
			.await
			.unwrap()
			.xpect_eq(2);
		counter.count().await.unwrap().xpect_eq(2);
	}

	/// A record expires a bounded batch of the receipts before yesterday,
	/// keeping yesterday's and today's.
	#[beet_core::test]
	async fn expires_old_receipts_in_batches() {
		let counter = counter();
		let yesterday = Uuid::new_v4();
		counter
			.record_on(today().add_days(-1), yesterday)
			.await
			.unwrap();
		let old = today().add_days(-5);
		for _ in 0..VisitCounter::EXPIRE_PER_VISIT + 2 {
			counter.record_on(old, Uuid::new_v4()).await.unwrap();
		}
		counter.record_on(today(), Uuid::new_v4()).await.unwrap();
		let kept = receipts(&counter).await;
		kept.len().xpect_eq(4);
		kept.iter()
			.filter(|key| key.starts_with(&old.to_string()))
			.count()
			.xpect_eq(2);
		kept.iter()
			.any(|key| key.ends_with(&yesterday.to_string()))
			.xpect_true();
		counter.record_on(today(), Uuid::new_v4()).await.unwrap();
		receipts(&counter)
			.await
			.iter()
			.any(|key| key.starts_with(&old.to_string()))
			.xpect_false();
		counter.count().await.unwrap().xpect_eq(21);
	}

	/// A cleanup that fails leaves the load counted and the receipts for a
	/// later record to expire.
	#[beet_core::test]
	async fn a_failed_cleanup_keeps_the_count() {
		let faulty = FaultyTableStore::new(InMemoryTableStore::new())
			.with_fault(TableOp::Expire, TableFault::Unavailable);
		let counter = VisitCounter::new(PackageKvStore::new(TableStore::new(
			faulty.clone(),
		)));
		counter
			.record_on(today().add_days(-3), Uuid::new_v4())
			.await
			.unwrap();
		counter
			.record_on(today(), Uuid::new_v4())
			.await
			.unwrap()
			.xpect_eq(2);
		faulty.calls(TableOp::Expire).xpect_eq(1);
		receipts(&counter).await.len().xpect_eq(2);
	}

	/// Many loads recorded at once through handles built apart over one
	/// blob store, sharing it through its conditional writes alone, each
	/// commit a distinct count, and a load sent twice at once counts once,
	/// both answering its count.
	#[beet_core::test]
	async fn concurrent_loads_never_lose_a_count() {
		let blobs = BlobStore::temp();
		let handle = || {
			VisitCounter::new(PackageKvStore::new(
				JsonTableStore::over(blobs.clone()).unwrap(),
			))
			.with_retry(ConflictRetry::new(
				Backoff::default()
					.with_max_attempts(64)
					.with_min(Duration::from_millis(1))
					.with_max(Duration::from_millis(20)),
			))
		};
		let twice = Uuid::new_v4();
		let counts = (0..12)
			.map(|_| Uuid::new_v4())
			.chain([twice, twice])
			.map(|token| {
				let counter = handle();
				async move { counter.record_on(today(), token).await }
			})
			.xmap(async_ext::try_join_all)
			.await
			.unwrap();
		let (distinct, twins) = counts.split_at(12);
		twins[0].xpect_eq(twins[1]);
		let mut committed = distinct.to_vec();
		committed.push(twins[0]);
		committed.sort();
		committed.xpect_eq((1..=13).collect::<Vec<u64>>());
		handle().count().await.unwrap().xpect_eq(13);
	}

	/// A nil token, a count that is not a `u64` and an overflow are refused,
	/// nothing written.
	#[beet_core::test]
	async fn refuses_what_it_cannot_count() {
		let counter = counter();
		counter
			.record_on(today(), Uuid::nil())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("nil");
		counter
			.kv
			.put(&VisitCounter::key(), &u64::MAX)
			.await
			.unwrap();
		counter
			.record_on(today(), Uuid::new_v4())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("cannot advance");
		counter.kv.put(&VisitCounter::key(), &"many").await.unwrap();
		counter
			.record_on(today(), Uuid::new_v4())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains(format!(
				"not the `{}` asked for",
				DefId::of::<u64>()
			));
		counter.count().await.unwrap_err();
		receipts(&counter).await.xpect_empty();
	}
}
