//! [`RuntimePart`]: an account's records leaving one runtime for another.
use super::record_feed::FeedHead;
use super::record_feed::FeedRemade;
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
/// for index in 0.. {
/// 	let part = from.part(place).await?;
/// 	place = part.place();
/// 	let is_whole = part.is_whole();
/// 	to.load(2, "the first", index, part).await?;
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
	/// The lines the places are of.
	lines: FeedLines,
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
	/// What each device's first call in a new line moved of it.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub remade: Vec<FeedRemade>,
	/// Whether some of those versions were dropped for being too much.
	#[serde(default, skip_serializing_if = "core::ops::Not::not")]
	pub is_trimmed: bool,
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
	/// The most wakes one brings.
	pub(super) const MOST_WAKES: usize = 1000;
	/// The most parts a partition is read in, past any an account's records
	/// take, so one answering without end is given up.
	#[cfg(feature = "atproto")]
	pub(super) const MOST: usize = 20_000;
	/// The longest body one is sent in: a part's worth of records and the
	/// longest one after them with the versions kept of it.
	pub const MAX_BODY: usize = 4 * 1024 * 1024;

	/// The place it is of what came after.
	pub fn after(&self) -> u64 { self.after }
	/// The place it comes to.
	pub fn place(&self) -> u64 { self.place }
	/// The lines the places are of.
	pub fn lines(&self) -> &FeedLines { &self.lines }
	/// Whether nothing followed it.
	pub fn is_whole(&self) -> bool { self.whole.is_some() }
	/// Each record in it.
	pub fn records(&self) -> impl Iterator<Item = &RuntimeRecord> {
		self.records.iter().map(|part| &part.record)
	}
	/// The bytes of records in it, with what is kept beside them, as an
	/// account's are counted.
	pub fn bytes(&self) -> Result<u64> {
		self.records
			.iter()
			.try_fold(0, |bytes, part| (bytes + part.bytes()?).xok())
	}

	/// Leave out each wake it brings that `is_kept` refuses, ie one of an
	/// action the runtime taking it never runs for an account.
	pub fn retain_wakes(&mut self, is_kept: impl FnMut(&Wake) -> bool) {
		if let Some(whole) = &mut self.whole {
			whole.wakes.retain(is_kept);
		}
	}

	pub(super) fn whole(&self) -> Option<&WholePart> { self.whole.as_ref() }
}

impl PartRecord {
	/// The bytes it takes.
	fn bytes(&self) -> Result<u64> {
		let record = RecordFeed::bytes_of(self.record.stored()?.as_ref())?;
		self.versions
			.iter()
			.try_fold(record, |bytes, version| (bytes + version.bytes()?).xok())
	}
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
		let mut records = Vec::new();
		let (mut place, mut bytes) = (after, 0);
		for _ in 0..Self::MOST_LOOKS {
			// what was last there before this look at it
			let before = feed.head().await?.0;
			let page = feed.after(place, Self::PAGE).await?;
			for change in page.changes {
				place = change.place.seq;
				let record = feed.part_record(change).await?;
				bytes += record.bytes()?;
				records.push(record);
				if bytes >= RuntimePart::BYTES {
					return RuntimePart {
						after,
						place,
						lines: page.lines,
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
					lines: whole.head.lines.clone(),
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

	/// Land what `part` holds in this partition as it was where it came from,
	/// each batch counted in `head` and resting on it as it is here, so one
	/// whose place another took lands no more. Answers the head it leaves.
	///
	/// ## Errors
	/// Errors where it comes to more than `most` bytes.
	pub(super) async fn land_part(
		&self,
		part: &RuntimePart,
		(mut head, mut precondition): (FeedHead, Precondition),
		most: u64,
	) -> Result<(FeedHead, Precondition)> {
		let tables = self.feed().tables();
		let heads = tables.table::<FeedHead>();
		let devices = tables.table::<DeviceCursor>();
		let cursors = part.whole().map(|whole| whole.devices.as_slice());
		let records = part.records.chunks(RuntimePart::BATCH).map(Ok);
		let cursors = cursors
			.unwrap_or_default()
			.chunks(RuntimePart::BATCH)
			.map(Err);
		for batch in records.chain(cursors) {
			let mut writes = Vec::new();
			let mut growth = 0;
			match batch {
				Ok(records) => {
					for record in records {
						let (restored, more) =
							self.feed().restored(record).await?;
						writes.extend(restored);
						growth += more;
					}
				}
				Err(cursors) => {
					for cursor in cursors {
						let held = devices.get(cursor.key()).await?.is_some();
						if !held {
							growth += cursor.bytes()?;
						}
						writes.push(
							devices
								.put_write(cursor.clone(), Precondition::Any)?,
						);
					}
				}
			}
			head.bytes = head.bytes.saturating_add_signed(growth);
			if head.bytes > most {
				bevybail!("{}", Self::too_many(most));
			}
			let row = heads.stored(head.clone())?;
			let next = Precondition::Matches(row.cid().clone());
			writes.push(heads.put_write(head.clone(), precondition)?);
			tables.apply(writes).await?;
			precondition = next;
		}
		if head.bytes > most {
			bevybail!("{}", Self::too_many(most));
		}
		(head, precondition).xok()
	}

	fn too_many(most: u64) -> String {
		format!(
			"these records take over {most} bytes, more than an account may \
			 keep here"
		)
	}
}
