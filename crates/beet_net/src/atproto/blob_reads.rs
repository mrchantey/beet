//! [`BlobReads`]: the day each blob of a [`BlobCache`] was last read.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use bytes::Bytes;

/// The day each blob a [`BlobCache`] keeps was last read, by any runtime
/// sharing its store, and so which of them go.
///
/// A blob goes once it is unread for [`KEPT_DAYS`](Self::KEPT_DAYS), as the
/// first read of a day looks for, and where the store has no room for another
/// the longest unread go first ([`free`](Self::free)). What a blob belongs to
/// is not asked, so a second tab on an older release, and another package in
/// one store, keep what they read.
///
/// A read is noted by an empty object at `read/<day>/<cid>`, the day counted
/// from the Unix epoch in UTC: one list answers for every blob, and runtimes
/// noting one blob at once write the same object. A note a later one stands
/// for is removed the next time they are listed, so a read costs one write at
/// most. Only a blob's own object,
/// named by its cid at the store's root, and these notes are ever removed.
#[derive(Debug, Clone)]
pub(super) struct BlobReads {
	store: BlobStore,
	noted: Arc<async_lock::Mutex<NotedReads>>,
	/// Which day it is.
	today: fn() -> i64,
}

/// What a runtime knows of the notes without listing them.
#[derive(Debug, Default)]
struct NotedReads {
	/// The day `noted` is of, `None` before the runtime's first read.
	day: Option<i64>,
	/// The blobs noted that day, by any runtime.
	noted: HashSet<Cid>,
	/// The blobs this runtime has read on any day. Noted again each day it
	/// reads anything, so a page left open keeps what it runs on.
	read: HashSet<Cid>,
}

/// The objects of a store, as one list told them.
struct KeptBlobs {
	/// Each blob and the day of its last note, `None` where it has none, as
	/// one kept before reads were noted, or as the store filled.
	blobs: HashMap<Cid, Option<i64>>,
	/// The notes a later one stands for, and those of a blob gone.
	stale: Vec<FwdPath>,
}

impl BlobReads {
	/// How many days a blob is kept unread, so how long after a visit a page
	/// still opens with no network.
	///
	/// A blob dropped is fetched again, unless the repo has pruned the last
	/// release naming it, which a repo does only when told to. A page left
	/// open on such a release keeps what it has read for as long as it reads
	/// anything within these days.
	const KEPT_DAYS: i64 = 30;

	pub(super) fn new(store: BlobStore) -> Self {
		Self {
			store,
			noted: default(),
			today: || Timestamp::now().secs().div_euclid(24 * 60 * 60),
		}
	}

	fn note_path(day: i64, cid: &Cid) -> Result<FwdPath> {
		FwdPath::new(format!("read/{day}/{cid}"))
	}

	/// The day and blob the object at `path` notes, `None` where it is no
	/// note.
	fn parse_note(path: &FwdPath) -> Option<(i64, Cid)> {
		let (day, cid) =
			path.as_str().strip_prefix("read/")?.split_once('/')?;
		Some((day.parse().ok()?, Cid::parse(cid).ok()?))
	}

	/// Note that the blob `cid` was read, the first read of a day dropping the
	/// blobs unread for too long. A store refusing any of it is warned of, the
	/// read being answered all the same.
	pub(super) async fn note(&self, cid: &Cid) {
		let today = (self.today)();
		let mut reads = self.noted.lock().await;
		reads.read.insert(cid.clone());
		if reads.day != Some(today) {
			let kept = match self.list(today).await {
				Ok(kept) => kept,
				Err(err) => return self.warn(&err),
			};
			reads.day = Some(today);
			reads.noted = kept
				.blobs
				.iter()
				.filter(|(_, last)| **last == Some(today))
				.map(|(cid, _)| cid.clone())
				.collect();
			// a blob with no note counts from today
			let unnoted = kept
				.blobs
				.iter()
				.filter(|(cid, last)| {
					last.is_none() || reads.read.contains(*cid)
				})
				.map(|(cid, _)| cid.clone())
				.filter(|cid| !reads.noted.contains(cid))
				.collect::<Vec<_>>();
			reads.noted.extend(unnoted.iter().cloned());
			let unread = kept
				.blobs
				.iter()
				.filter(|(cid, last)| {
					last.is_some_and(|last| today - last > Self::KEPT_DAYS)
						&& !reads.read.contains(*cid)
				})
				.map(|(cid, last)| (cid.clone(), *last))
				.collect::<Vec<_>>();
			// other readers go on as this one writes
			drop(reads);
			async_ext::join_all(
				unnoted.iter().map(|cid| self.write_note(today, cid)),
			)
			.await;
			async_ext::join_all(
				unread.iter().map(|(cid, last)| self.drop_blob(cid, *last)),
			)
			.await;
			async_ext::join_all(
				kept.stale.iter().map(|path| self.remove(path)),
			)
			.await;
			return;
		}
		if reads.noted.insert(cid.clone()) {
			drop(reads);
			self.write_note(today, cid).await;
		}
	}

	/// Drop the blobs longest unread, all those of one day, answering whether
	/// any went: never one read today or yesterday, by any runtime, which a
	/// page open past midnight may still be reading.
	pub(super) async fn free(&self) -> bool {
		let today = (self.today)();
		let kept = match self.list(today).await {
			Ok(kept) => kept,
			Err(err) => {
				self.warn(&err);
				return false;
			}
		};
		let reads = self.noted.lock().await;
		let mut unread = kept
			.blobs
			.into_iter()
			.filter(|(cid, last)| {
				last.is_none_or(|last| last < today - 1)
					&& !reads.read.contains(cid)
			})
			.collect::<Vec<_>>();
		drop(reads);
		let Some(longest) = unread.iter().map(|(_, last)| *last).min() else {
			return false;
		};
		unread.retain(|(_, last)| *last == longest);
		async_ext::join_all(
			unread.iter().map(|(cid, last)| self.drop_blob(cid, *last)),
		)
		.await
		.into_iter()
		.any(|dropped| dropped)
	}

	/// What the store holds, a note dated after `today` being a clock's
	/// mistake and so stale.
	async fn list(&self, today: i64) -> Result<KeptBlobs> {
		let paths = self.store.list().await?;
		let mut blobs = paths
			.iter()
			.filter_map(|path| Cid::parse(path.as_str()).ok())
			.map(|cid| (cid, None))
			.collect::<HashMap<_, _>>();
		let notes = paths
			.into_iter()
			.filter_map(|path| Self::parse_note(&path).map(|note| (path, note)))
			.collect::<Vec<_>>();
		for (_, (day, cid)) in &notes {
			if *day <= today
				&& let Some(last) = blobs.get_mut(cid)
			{
				*last = (*last).max(Some(*day));
			}
		}
		let stale = notes
			.into_iter()
			.filter(|(_, (day, cid))| {
				blobs.get(cid).copied().flatten() != Some(*day)
			})
			.map(|(path, _)| path)
			.collect();
		KeptBlobs { blobs, stale }.xok()
	}

	async fn write_note(&self, day: i64, cid: &Cid) {
		let written = async {
			let path = Self::note_path(day, cid)?;
			self.store.insert(&path, Bytes::new()).await
		};
		if let Err(err) = written.await {
			self.warn(&err);
		}
	}

	/// Drop the blob `cid`, last read on the day `last` as this runtime listed
	/// it, answering whether it went: not where another runtime has read it
	/// since.
	async fn drop_blob(&self, cid: &Cid, last: Option<i64>) -> bool {
		let Ok(noted) = Self::note_path((self.today)(), cid) else {
			return false;
		};
		if self.store.exists(&noted).await.unwrap_or(true) {
			return false;
		}
		let dropped = self.remove(&FwdPath::from(cid)).await;
		if let Some(last) = last
			&& let Ok(note) = Self::note_path(last, cid)
		{
			self.remove(&note).await;
		}
		dropped
	}

	/// Remove the object at `path`, answering whether it is gone, another
	/// runtime having removed it included.
	async fn remove(&self, path: &FwdPath) -> bool {
		match self.store.remove(path).await {
			Err(err) if !BlobStore::is_not_found(&err) => {
				self.warn(&err);
				false
			}
			_ => true,
		}
	}

	fn warn(&self, err: &BevyError) {
		warn!(
			"the reads of {} were not kept: {err}",
			self.store.describe()
		);
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// The day each case runs on, whatever a clock says.
	const TODAY: i64 = 20_000;

	/// A repo of `texts`, each a blob, and a cache over `store` as a browser's.
	async fn repo(
		store: impl BlobProvider,
		texts: &[&str],
	) -> (Pds, BlobStore, BlobCache, Vec<Cid>) {
		let pds = Pds::temp();
		let mut cids = Vec::new();
		for text in texts {
			let blob = pds
				.upload_blob(text.as_bytes().to_vec(), MediaType::Text)
				.await
				.unwrap();
			cids.push(blob.cid);
		}
		let store = BlobStore::new(store);
		let cache = open(&store);
		(pds, store, cache, cids)
	}

	/// The cache of another page opened over `store`.
	fn open(store: &BlobStore) -> BlobCache {
		let mut cache = BlobCache::new(store.clone()).dropping_unread();
		cache.reads_mut().unwrap().today = || TODAY;
		cache
	}

	/// The blob of `text` kept in `store` and last read `days` ago.
	async fn keep(store: &BlobStore, text: &str, cid: &Cid, days: i64) {
		store
			.insert(&FwdPath::from(cid), text.to_string())
			.await
			.unwrap();
		store.insert(&note(cid, days), Bytes::new()).await.unwrap();
	}

	fn note(cid: &Cid, days: i64) -> FwdPath {
		BlobReads::note_path(TODAY - days, cid).unwrap()
	}

	async fn holds(store: &BlobStore, cid: &Cid) -> bool {
		store.exists(&FwdPath::from(cid)).await.unwrap()
	}

	/// A blob goes once it is unread for longer than it is kept, one still
	/// within its days, one never noted and the one being read all staying,
	/// and one that went is fetched again.
	#[beet_core::test]
	async fn drops_the_long_unread() {
		let texts = ["read", "recent", "old", "unnoted"];
		let (pds, store, cache, cids) =
			repo(InMemoryBlobStore::new(), &texts).await;
		let [read, recent, old, unnoted] = &cids[..] else {
			unreachable!()
		};
		keep(&store, "read", read, 400).await;
		keep(&store, "recent", recent, BlobReads::KEPT_DAYS).await;
		keep(&store, "old", old, BlobReads::KEPT_DAYS + 1).await;
		store
			.insert(&FwdPath::from(unnoted), "unnoted")
			.await
			.unwrap();

		cache.get(&pds, read).await.unwrap().fetched.xpect_false();
		let sorted = |mut paths: Vec<FwdPath>| {
			paths.sort();
			paths
		};
		let kept = vec![
			FwdPath::from(read),
			FwdPath::from(recent),
			FwdPath::from(unnoted),
			note(read, 0),
			note(recent, BlobReads::KEPT_DAYS),
			note(unnoted, 0),
		];
		// the note a later one stands for goes as the next page opens
		let earlier = [kept.clone(), vec![note(read, 400)]].concat();
		sorted(store.list().await.unwrap()).xpect_eq(sorted(earlier));
		open(&store).get(&pds, read).await.unwrap();
		sorted(store.list().await.unwrap()).xpect_eq(sorted(kept));

		cache.get(&pds, old).await.unwrap().fetched.xpect_true();
		holds(&store, old).await.xpect_true();
	}

	/// What a user keeps in the same store is never a blob to drop, however
	/// long unread and however full the store: records, drafts, and a file of
	/// theirs a note names.
	#[beet_core::test]
	async fn never_drops_what_was_not_fetched() {
		let texts = ["old", "new"];
		let room = CountingBlobStore::new(InMemoryBlobStore::new());
		let (pds, store, cache, cids) = repo(room.with_room(40), &texts).await;
		let users = [
			fwd_path!("todos/org.beet.record/3kabc"),
			fwd_path!("drafts/note.json"),
			fwd_path!("read/me.txt"),
			fwd_path!("read/20000/me.txt"),
		];
		for path in &users {
			store.insert(path, "a user's").await.unwrap();
		}
		keep(&store, "old", &cids[0], 90).await;
		cache.get(&pds, &cids[1]).await.unwrap();
		// 32 bytes are the user's, so no room is left by dropping the rest
		pds.upload_blob(b"too long to fit".to_vec(), MediaType::Text)
			.await
			.unwrap()
			.cid
			.xmap(async |cid| cache.get(&pds, &cid).await.unwrap())
			.await;
		holds(&store, &cids[0]).await.xpect_false();
		for path in &users {
			store.get(path).await.unwrap().xpect_eq("a user's");
		}
	}

	/// A store out of room drops the longest unread for another blob, as many
	/// days' as it takes and no more, and never today's or yesterday's: with
	/// nothing else to drop, the blob is held in memory.
	#[beet_core::test]
	async fn makes_room_from_the_longest_unread() {
		let texts = ["day9", "day5", "day2", "day1", "eight888", "eight999"];
		let room = CountingBlobStore::new(InMemoryBlobStore::new());
		let (pds, store, cache, cids) = repo(room.with_room(16), &texts).await;
		for (index, days) in [9, 5, 2, 1].into_iter().enumerate() {
			keep(&store, texts[index], &cids[index], days).await;
		}
		let held = async || {
			let mut held = Vec::new();
			for (text, cid) in texts.iter().zip(&cids) {
				if holds(&store, cid).await {
					held.push(*text);
				}
			}
			held
		};
		cache
			.get(&pds, &cids[4])
			.await
			.unwrap()
			.fetched
			.xpect_true();
		held().await.xpect_eq(vec!["day2", "day1", "eight888"]);
		cache
			.get(&pds, &cids[5])
			.await
			.unwrap()
			.fetched
			.xpect_true();
		held().await.xpect_eq(vec!["day1", "eight888"]);
		// held in memory, so still not fetched again
		cache
			.get(&pds, &cids[5])
			.await
			.unwrap()
			.fetched
			.xpect_false();
	}

	/// A blob longer than a part, which is never held, has room made for it the
	/// same, and is fetched twice at most however many days must go.
	#[beet_core::test]
	async fn makes_room_for_a_long_blob() {
		let long = vec![7; BlobSource::PART_SIZE as usize + 9];
		let texts = ["day9", "day5", "day1"];
		let room = CountingBlobStore::new(InMemoryBlobStore::new())
			.with_room(long.len() as u64 + 4);
		let (pds, store, cache, cids) = repo(room.clone(), &texts).await;
		for (index, days) in [9, 5, 1].into_iter().enumerate() {
			keep(&store, texts[index], &cids[index], days).await;
		}
		let blob = pds.upload_blob(long, MediaType::Bytes).await.unwrap();
		cache.open(&pds, &blob).await.unwrap();
		holds(&store, &blob.cid).await.xpect_true();
		holds(&store, &cids[1]).await.xpect_false();
		holds(&store, &cids[2]).await.xpect_true();
		room.calls(BlobOp::InsertFrom).xpect_eq(2);
	}

	/// A runtime open past midnight notes all it has read again with its next
	/// read, so another's look for the long unread leaves them.
	#[beet_core::test]
	async fn an_open_runtime_keeps_what_it_read() {
		let texts = ["first", "second"];
		let (pds, store, mut cache, cids) =
			repo(InMemoryBlobStore::new(), &texts).await;
		cache.get(&pds, &cids[0]).await.unwrap();
		// as it stands on a day long after
		store.remove(&note(&cids[0], 0)).await.unwrap();
		store
			.insert(&note(&cids[0], 90), Bytes::new())
			.await
			.unwrap();
		cache.reads_mut().unwrap().noted.lock().await.day = Some(0);
		cache.get(&pds, &cids[1]).await.unwrap();
		open(&store).get(&pds, &cids[1]).await.unwrap();
		holds(&store, &cids[0]).await.xpect_true();
	}

	/// A visit's later reads cost no more than the reads: one list as it
	/// starts, and one note for each blob each day.
	#[beet_core::test]
	async fn notes_a_blob_once_a_day() {
		let counting = CountingBlobStore::new(InMemoryBlobStore::new());
		let (pds, store, cache, cids) = repo(counting.clone(), &["a"]).await;
		cache.get(&pds, &cids[0]).await.unwrap();
		let again = open(&store);
		for _ in 0..3 {
			again.get(&pds, &cids[0]).await.unwrap();
		}
		// the blob and its note
		counting.calls(BlobOp::Insert).xpect_eq(2);
		counting.calls(BlobOp::List).xpect_eq(2);
		counting.calls(BlobOp::Remove).xpect_eq(0);
	}

	/// A browser out of room drops the longest unread of this store for the
	/// next blob, and nothing of the user's own database beside it.
	#[cfg(target_arch = "wasm32")]
	#[beet_core::test(browser)]
	async fn a_full_browser_makes_room() {
		let user = BlobStore::new(IndexedDbStore::new("test-full-user"));
		let record = fwd_path!("todos/org.beet.record/3kabc");
		user.store_create().await.unwrap();
		user.insert(&record, "a user's").await.unwrap();
		// a tab's tests share its prototypes, so only this database has room
		// for one blob alone, refused as Chromium does once the put succeeded
		js_sys::eval(
			"(() => { const store = IDBObjectStore.prototype; \
			 const put = store.put; \
			 store.put = function (...args) { \
			 const request = put.apply(this, args); \
			 const { transaction } = this; \
			 if (transaction.db.name === 'test-full') { \
			 const keys = this.getAllKeys(); \
			 keys.addEventListener('success', () => { \
			 if (keys.result.filter(key => !key.startsWith('read/')).length < 2) \
			 return; \
			 Object.defineProperty(transaction, 'error', \
			 { value: new DOMException('', 'QuotaExceededError') }); \
			 transaction.abort(); }); } \
			 return request; }; })()",
		)
		.unwrap();
		let (pds, store, cache, cids) =
			repo(IndexedDbStore::new("test-full"), &["old", "new"]).await;
		store.store_create().await.unwrap();
		keep(&store, "old", &cids[0], 9).await;
		store
			.insert(&FwdPath::from(&cids[1]), "new")
			.await
			.unwrap_err()
			.xref()
			.xmap(BlobStoreFull::is)
			.xpect_true();
		cache
			.get(&pds, &cids[1])
			.await
			.unwrap()
			.fetched
			.xpect_true();
		holds(&store, &cids[0]).await.xpect_false();
		holds(&store, &cids[1]).await.xpect_true();
		user.get(&record).await.unwrap().xpect_eq("a user's");
	}
}
