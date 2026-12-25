//! [`RuntimePart`]: an account's records leaving one runtime for another.
use super::record_feed::FeedHead;
use super::record_feed::FeedVersion;
use super::runtime_records::DeviceCursor;
use crate::prelude::*;
use beet_core::prelude::*;
use serde::Deserialize;
use serde::Serialize;

/// Part of everything a runtime keeps for one account: what changed after one
/// place up to another, in order, so parts read one after the last are the
/// whole of it, and a transfer cut short goes on from the last it had.
///
/// The parts up to one that [`is_whole`](Self::is_whole) are everything there
/// was at one moment, with what is kept beside the records: the last call heard
/// of each device, so none is made twice wherever it is made again, and what
/// actions asked to be woken for.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// # let tables = || TableStore::new(InMemoryTableStore::new());
/// # let collections = Collections::default();
/// let from = RuntimeRecords::new(tables(), &collections);
/// let to = RuntimeRecords::new(tables(), &collections);
/// let mut place = 0;
/// loop {
/// 	let part = from.part(place).await?;
/// 	place = part.place();
/// 	let is_whole = part.is_whole();
/// 	to.load(2, part).await?;
/// 	if is_whole {
/// 		break;
/// 	}
/// }
/// to.open(2, false).await?.state.xpect_eq(RuntimeState::Open);
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuntimePart {
	/// The place it is of what came after.
	after: u64,
	/// The place it comes to.
	place: u64,
	/// Each record changed between the two, as it is now.
	records: Vec<PartRecord>,
	/// What ends it where nothing followed.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	whole: Option<WholePart>,
}

/// One record of a [`RuntimePart`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct PartRecord {
	/// The record.
	pub record: RuntimeRecord,
	/// The versions of it kept from lines since cut.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub versions: Vec<FeedVersion>,
}

/// What is kept beside an account's records.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct WholePart {
	/// Where the feed had come to.
	pub head: FeedHead,
	/// The last heard of each device.
	pub devices: Vec<DeviceCursor>,
	/// What waits to be woken.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub wakes: Vec<Wake>,
}

impl RuntimePart {
	/// The bytes of records a part ends at, one record larger than those by
	/// itself.
	const BYTES: u64 = 512 * 1024;
	/// How many records are written at once.
	const BATCH: usize = 25;
	/// The longest body one is sent in: a part's worth of records and the
	/// longest one after them.
	pub const MAX_BODY: usize = 4 * 1024 * 1024;

	/// The place it is of what came after.
	pub fn after(&self) -> u64 { self.after }
	/// The place it comes to.
	pub fn place(&self) -> u64 { self.place }
	/// Whether nothing followed it.
	pub fn is_whole(&self) -> bool { self.whole.is_some() }
	/// Each record in it.
	pub fn records(&self) -> impl Iterator<Item = &RuntimeRecord> {
		self.records.iter().map(|part| &part.record)
	}
	/// The bytes of records in it, as an account's are counted.
	pub fn bytes(&self) -> Result<u64> {
		self.records().try_fold(0, |bytes, record| {
			(bytes + RecordFeed::bytes_of(record.stored()?.as_ref())?).xok()
		})
	}

	pub(super) fn whole(&self) -> Option<&WholePart> { self.whole.as_ref() }
}

impl RuntimeRecords {
	/// What this partition keeps after `after`, zero for the first part: as
	/// much as a part holds, whole where that is all there is.
	///
	/// ## Errors
	/// Errors where the tables cannot be read, and where they change faster
	/// than they are.
	pub async fn part(&self, after: u64) -> Result<RuntimePart> {
		let feed = self.feed();
		let is_cut = feed.is_cut().await?;
		let mut records = Vec::new();
		let (mut place, mut bytes) = (after, 0);
		for _ in 0..Self::MOST_LOOKS {
			// what was last there before this look at it
			let before = feed.head().await?.0;
			let page = feed.after(place, Self::PAGE).await?;
			for change in page.changes {
				bytes += RecordFeed::bytes_of(change.row.as_ref())?;
				place = change.place;
				records.push(PartRecord {
					versions: match is_cut {
						true => {
							feed.versions(&change.table, &change.key).await?
						}
						false => Vec::new(),
					},
					record: RuntimeRecord::of(change)?,
				});
				if bytes >= RuntimePart::BYTES {
					return RuntimePart {
						after,
						place,
						records,
						whole: None,
					}
					.xok();
				}
			}
			if page.more {
				continue;
			}
			let tables = feed.tables();
			let whole = WholePart {
				devices: tables
					.table::<DeviceCursor>()
					.scan_all(default())
					.await?,
				wakes: self.wakes().await?,
				head: feed.head().await?.0,
			};
			// nothing changed while it was read, so it is of one moment
			if whole.head.seq == before.seq {
				return RuntimePart {
					after,
					place: whole.head.seq,
					records,
					whole: Some(whole),
				}
				.xok();
			}
		}
		bevybail!(
			"the records of `{}` change faster than they are copied",
			feed.tables().describe()
		)
	}

	/// What waits to be woken, here or for as long as this is closed.
	async fn wakes(&self) -> Result<Vec<Wake>> {
		let (head, _) = self.feed().head().await?;
		match head.standing().state {
			RuntimeState::Closed { .. } => head.wakes.xok(),
			_ => {
				self.feed()
					.tables()
					.table::<Wake>()
					.scan_all(default())
					.await
			}
		}
	}

	/// How often what follows the last page is looked for before giving up.
	const MOST_LOOKS: usize = 10_000;

	/// Land the records of `part` in this partition as they were where they
	/// came from, each write resting on `head` as it is here, so one whose
	/// place another took lands no more.
	pub(super) async fn land_part(
		&self,
		part: &RuntimePart,
		(head, precondition): &(FeedHead, Precondition),
	) -> Result {
		let tables = self.feed().tables();
		let heads = tables.table::<FeedHead>();
		let mut batches = Vec::new();
		for records in part.records.chunks(RuntimePart::BATCH) {
			let mut writes = Vec::new();
			for PartRecord { record, versions } in records {
				writes.extend(self.feed().restored(record)?);
				for version in versions {
					writes.push(self.feed().keep_version(version.clone())?);
				}
			}
			batches.push(writes);
		}
		let devices = tables.table::<DeviceCursor>();
		for cursors in part
			.whole()
			.into_iter()
			.flat_map(|whole| whole.devices.chunks(RuntimePart::BATCH))
		{
			batches.push(
				cursors
					.iter()
					.map(|cursor| {
						devices.put_write(cursor.clone(), Precondition::Any)
					})
					.collect::<Result<Vec<_>>>()?,
			);
		}
		for mut writes in batches {
			writes.push(heads.put_write(head.clone(), precondition.clone())?);
			tables.apply(writes).await?;
		}
		OK
	}
}
