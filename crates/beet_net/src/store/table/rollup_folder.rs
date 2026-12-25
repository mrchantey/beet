//! [`RollupFolder`]: one partition's rollup as it lies in a bucket.
use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;
use serde::Deserialize;
use serde::Serialize;

/// Who may write a partition's rollup, the object `owner.json` beside its
/// epochs: changed only by a conditional write, so of two machines wanting a
/// partition one has it and the other learns so.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct RollupOwner {
	/// Counts the owners, each writing beneath its own number.
	pub epoch: u64,
	/// The database holding the partition, a name it made up.
	pub holder: SmolStr,
	/// When it took the partition.
	pub since: Timestamp,
}

/// A partition's rollup is no longer this machine's to write: another took it
/// ([`TableRollup`]), or its record is gone. Nothing written here since is in
/// it, and nothing more is written here.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error(
	"the partition `{partition}` belongs to another machine, which restored it \
	 from {bucket}: this one's copy ended at epoch {epoch} and takes no more \
	 writes. To bring the partition back here, take it with \
	 `TableStore::take`, or remove this copy and it is restored"
)]
pub struct RollupLost {
	/// The partition, `/` for the declaration's own.
	pub partition: SmolStr,
	/// The bucket.
	pub bucket: SmolStr,
	/// This machine's epoch.
	pub epoch: u64,
}

/// One run of a partition's batches, as the writes that leave the rows as they
/// did: a later write of a row stands for the earlier.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct RollupSegment {
	/// The number of the first batch in it.
	pub from: u64,
	/// The number of the last.
	pub to: u64,
	/// How many times it was merged from others.
	pub level: u32,
}

/// The whole partition as of one batch, a SQLite file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct RollupBase {
	/// The number of the last batch in it, zero before any.
	pub seq: u64,
	/// When it was made.
	pub made: Timestamp,
}

/// What an epoch's folder holds.
#[derive(Debug, Default, Clone)]
pub(crate) struct RollupEpoch {
	pub base: Option<RollupBase>,
	/// The segments after the base in order, without gap or overlap.
	pub segments: Vec<RollupSegment>,
	/// Files the base or a wider segment stands for.
	pub spent: Vec<FwdPath>,
}

impl RollupEpoch {
	/// The last batch it holds.
	pub fn seq(&self) -> u64 {
		self.segments
			.last()
			.map(|segment| segment.to)
			.or(self.base.map(|base| base.seq))
			.unwrap_or(0)
	}

	/// The segment to merge the last `fan` into, once so many of one level
	/// follow each other.
	pub fn gathered(&self, fan: usize) -> Option<RollupSegment> {
		let last = self.segments.last()?;
		let first = self.segments.len().checked_sub(fan)?;
		self.segments[first..]
			.iter()
			.all(|segment| segment.level == last.level)
			.then(|| RollupSegment {
				from: self.segments[first].from,
				to: last.to,
				level: last.level + 1,
			})
	}
}

/// The rollup of one partition in a bucket:
///
/// | Object | What it is |
/// |:--|:--|
/// | `owner.json` | the [`RollupOwner`] |
/// | `<epoch>/base-<seq>-<made>.db` | the partition as of batch `seq` |
/// | `<epoch>/<from>-<to>-<level>.json` | those batches' writes |
#[derive(Clone)]
pub(crate) struct RollupFolder {
	/// The partition's own folder.
	bucket: BlobStore,
}

impl RollupFolder {
	/// The segment every partition's rollup lies beneath, which no
	/// [`PartitionId`] spells, so a partition's own never meet one's nested
	/// beneath it.
	const DIR: &'static str = "+rollup";

	/// The rollup of the partition `id` in `bucket`.
	pub fn new(bucket: &BlobStore, id: Option<&PartitionId>) -> Result<Self> {
		Self {
			bucket: bucket.with_subfolder(
				Self::partition_folder(id)?.join(&FwdPath::new(Self::DIR)?),
			),
		}
		.xok()
	}

	/// The folder of the partition `id` and every one nested in it.
	pub fn partition_folder(id: Option<&PartitionId>) -> Result<FwdPath> {
		id.map(|id| FwdPath::new(id.as_str()))
			.transpose()?
			.unwrap_or_default()
			.xok()
	}

	pub fn describe(&self) -> String { self.bucket.describe() }

	/// Who has the partition, and the version that says so.
	pub async fn owner(&self) -> Result<Option<(RollupOwner, BlobVersion)>> {
		let Some((bytes, version)) =
			self.bucket.get_versioned(&fwd_path!("owner.json")).await?
		else {
			return Ok(None);
		};
		let owner = MediaType::Json.deserialize::<RollupOwner>(&bytes)?;
		(owner, version).xsome().xok()
	}

	/// Take the partition for `holder` in the epoch after the last, whoever
	/// has it.
	pub async fn claim(&self, holder: SmolStr) -> Result<RollupOwner> {
		loop {
			let found = self.owner().await?;
			let owner = RollupOwner {
				epoch: found.as_ref().map_or(0, |(owner, _)| owner.epoch) + 1,
				holder: holder.clone(),
				since: Timestamp::now(),
			};
			let condition = found
				.map_or(BlobCondition::Absent, |(_, version)| {
					BlobCondition::Matches(version)
				});
			let body = MediaType::Json.serialize(&owner)?;
			match self
				.bucket
				.insert_if(&fwd_path!("owner.json"), body.into(), condition)
				.await
			{
				Ok(_) => return Ok(owner),
				Err(err) if err.downcast_ref::<BlobConflict>().is_some() => {}
				Err(err) => return Err(err),
			}
		}
	}

	/// Whether `owner` has the partition still.
	pub async fn is_owner(&self, owner: &RollupOwner) -> Result<bool> {
		self.owner()
			.await?
			.is_some_and(|(found, _)| {
				found.epoch == owner.epoch && found.holder == owner.holder
			})
			.xok()
	}

	fn epoch_folder(epoch: u64) -> Result<FwdPath> {
		FwdPath::new(format!("{epoch:010}"))
	}

	/// The file of `segment`.
	pub fn segment_path(
		epoch: u64,
		segment: &RollupSegment,
	) -> Result<FwdPath> {
		let RollupSegment { from, to, level } = segment;
		FwdPath::new(format!("{epoch:010}/{from:020}-{to:020}-{level}.json"))
	}

	/// The file of `base`.
	pub fn base_path(epoch: u64, base: &RollupBase) -> Result<FwdPath> {
		FwdPath::new(format!(
			"{epoch:010}/base-{:020}-{}.db",
			base.seq,
			base.made.millis()
		))
	}

	/// What `epoch` holds: its last base and the fewest segments carrying on
	/// from it.
	///
	/// ## Errors
	/// Errors when a segment is missing between two others.
	pub async fn epoch(&self, epoch: u64) -> Result<RollupEpoch> {
		let folder = Self::epoch_folder(epoch)?;
		let mut bases = Vec::new();
		let mut segments = Vec::new();
		for file in self.bucket.list_folder(&folder).await?.files {
			let parsed = Self::parse(&file).ok_or_else(|| {
				bevyhow!(
					"`{folder}/{file}` in {} is no part of a rollup",
					self.describe()
				)
			})?;
			match parsed {
				Parsed::Base(base) => bases.push(base),
				Parsed::Segment(segment) => segments.push(segment),
			}
		}
		bases.sort();
		let base = bases.pop();
		let mut held = RollupEpoch {
			base,
			spent: bases
				.iter()
				.map(|base| Self::base_path(epoch, base))
				.collect::<Result<_>>()?,
			..default()
		};
		// by where each starts, the widest first
		segments.sort_by_key(|segment| {
			(segment.from, core::cmp::Reverse(segment.to))
		});
		for segment in segments {
			let last = held.seq();
			if segment.to <= last {
				held.spent.push(Self::segment_path(epoch, &segment)?);
			} else if segment.from <= last + 1 {
				held.segments.push(segment);
			} else {
				bevybail!(
					"the rollup in {} lacks batches {} to {} of epoch {epoch}",
					self.describe(),
					last + 1,
					segment.from - 1
				);
			}
		}
		held.xok()
	}

	/// The last epoch before `epoch` holding anything, `None` where none
	/// does.
	pub async fn before(
		&self,
		epoch: u64,
	) -> Result<Option<(u64, RollupEpoch)>> {
		for earlier in self.epochs().await?.into_iter().rev() {
			if earlier < epoch {
				let held = self.epoch(earlier).await?;
				if held.base.is_some() || !held.segments.is_empty() {
					return Ok(Some((earlier, held)));
				}
			}
		}
		Ok(None)
	}

	async fn epochs(&self) -> Result<Vec<u64>> {
		let mut epochs = self
			.bucket
			.list_folder(&FwdPath::default())
			.await?
			.folders
			.iter()
			.filter_map(|folder| folder.parse().ok())
			.collect::<Vec<u64>>();
		epochs.sort();
		epochs.xok()
	}

	/// Remove every epoch before `epoch`.
	pub async fn forget_before(&self, epoch: u64) -> Result {
		for earlier in self.epochs().await? {
			if earlier < epoch {
				self.bucket
					.remove_folder(&Self::epoch_folder(earlier)?)
					.await?;
			}
		}
		OK
	}

	pub async fn put_segment(
		&self,
		epoch: u64,
		segment: &RollupSegment,
		writes: &[TableWrite],
	) -> Result<usize> {
		let body = Bytes::from(MediaType::Json.serialize(&writes)?);
		let size = body.len();
		self.bucket
			.insert(&Self::segment_path(epoch, segment)?, body)
			.await?;
		size.xok()
	}

	pub async fn segment(
		&self,
		epoch: u64,
		segment: &RollupSegment,
	) -> Result<Vec<TableWrite>> {
		let path = Self::segment_path(epoch, segment)?;
		MediaType::Json.deserialize(&self.bucket.get(&path).await?)
	}

	pub async fn put_base(
		&self,
		epoch: u64,
		base: &RollupBase,
		file: Vec<u8>,
	) -> Result {
		self.bucket
			.insert(&Self::base_path(epoch, base)?, Bytes::from(file))
			.await
	}

	/// Remove the files `paths`, one already gone being no error.
	pub async fn remove(&self, paths: &[FwdPath]) -> Result {
		for path in paths {
			if self.bucket.exists(path).await? {
				self.bucket.remove(path).await?;
			}
		}
		OK
	}

	/// The partition as `held` leaves it, built in memory: the base, then
	/// every segment after it. The caller removes it.
	pub async fn build(
		&self,
		epoch: u64,
		held: &RollupEpoch,
	) -> Result<SqliteStore> {
		let built = Self::scratch();
		let tables = TableStore::new(built.clone());
		if let Some(base) = &held.base {
			let bytes = self.bucket.get(&Self::base_path(epoch, base)?).await?;
			let file =
				SqliteStore::from_bytes(Self::scratch_name(), bytes.to_vec())
					.await?;
			let copied =
				TableCopy::new(TableStore::new(file.clone()), tables.clone())
					.run()
					.await;
			file.store_remove().await?;
			copied?;
		}
		for segment in &held.segments {
			tables.apply(self.segment(epoch, segment).await?).await?;
		}
		built.xok()
	}

	/// An empty database held in memory.
	pub fn scratch() -> SqliteStore {
		SqliteStore::memory(Self::scratch_name())
	}

	fn scratch_name() -> String {
		format!("table-rollup-{}", FastRandom::default().random::<u64>())
	}

	fn parse(file: &str) -> Option<Parsed> {
		if let Some(base) = file.strip_prefix("base-") {
			let (seq, made) = base.strip_suffix(".db")?.split_once('-')?;
			return Parsed::Base(RollupBase {
				seq: seq.parse().ok()?,
				made: Timestamp::from_millis(made.parse().ok()?),
			})
			.xsome();
		}
		let mut parts = file.strip_suffix(".json")?.splitn(3, '-');
		Parsed::Segment(RollupSegment {
			from: parts.next()?.parse().ok()?,
			to: parts.next()?.parse().ok()?,
			level: parts.next()?.parse().ok()?,
		})
		.xsome()
	}
}

/// What a file's name says it is.
enum Parsed {
	Base(RollupBase),
	Segment(RollupSegment),
}
