//! [`RollupFolder`]: one partition's rollup as it lies in a bucket.
use crate::prelude::*;
use alloc::collections::VecDeque;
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
	/// The epochs it was taken from, the last first: what this owner carries
	/// on from is the first of them holding anything.
	#[serde(default)]
	pub after: Vec<EpochName>,
}

/// One owner's epoch as its folder is named, by its number and whose it is: two
/// machines taking a partition at once from a bucket whose condition does not
/// hold them apart never write in one folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct EpochName(SmolStr);

impl RollupOwner {
	/// How many epochs an owner remembers, more than there are takes between
	/// two bases, each owner beginning with one.
	const MOST_AFTER: usize = 8;

	/// The epoch it writes in.
	pub fn name(&self) -> EpochName {
		EpochName(format!("{:010}-{}", self.epoch, self.holder).into())
	}

	/// Its epoch and those before it, the last first.
	pub fn epochs(&self) -> Vec<EpochName> {
		[self.name()]
			.into_iter()
			.chain(self.after.iter().cloned())
			.take(Self::MOST_AFTER)
			.collect()
	}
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

/// Which of a partition's batches a run of files stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum RollupSpan {
	/// Every row there was as of the batch `seq`, zero before any.
	Base {
		/// The number of the last batch in it.
		seq: u64,
		/// When it was begun.
		made: Timestamp,
	},
	/// The writes leaving the rows as the batches `from` to `to` did, a later
	/// write of a row standing for the earlier.
	Segment {
		/// The number of the first batch in it.
		from: u64,
		/// The number of the last.
		to: u64,
		/// How many times it was merged from others.
		level: u32,
	},
}

impl RollupSpan {
	/// The first batch it holds.
	pub fn from(&self) -> u64 {
		match self {
			Self::Base { .. } => 0,
			Self::Segment { from, .. } => *from,
		}
	}

	/// The last batch it holds.
	pub fn to(&self) -> u64 {
		match self {
			Self::Base { seq, .. } => *seq,
			Self::Segment { to, .. } => *to,
		}
	}

	/// The file of its part `part`, the `is_last` of them or not.
	fn path(
		&self,
		epoch: &EpochName,
		part: u32,
		is_last: bool,
	) -> Result<FwdPath> {
		let end = if is_last { "-end" } else { "" };
		let name = match self {
			Self::Base { seq, made } => {
				format!("base-{seq:020}-{}", made.millis())
			}
			Self::Segment { from, to, level } => {
				format!("{from:020}-{to:020}-{level}")
			}
		};
		FwdPath::new(format!("{}/{name}-{part:06}{end}.json", epoch.0))
	}

	/// The span, the part and whether it is the last that the file `file` of
	/// an epoch's folder holds, `None` for no part of a rollup.
	fn parse(file: &str) -> Option<(Self, u32, bool)> {
		let name = file.strip_suffix(".json")?;
		let (name, is_last) = match name.strip_suffix("-end") {
			Some(name) => (name, true),
			None => (name, false),
		};
		let (name, part) = name.rsplit_once('-')?;
		let span = match name.strip_prefix("base-") {
			Some(name) => {
				let (seq, made) = name.split_once('-')?;
				Self::Base {
					seq: seq.parse().ok()?,
					made: Timestamp::from_millis(made.parse().ok()?),
				}
			}
			None => {
				let mut numbers = name.splitn(3, '-');
				Self::Segment {
					from: numbers.next()?.parse().ok()?,
					to: numbers.next()?.parse().ok()?,
					level: numbers.next()?.parse().ok()?,
				}
			}
		};
		(span, part.parse().ok()?, is_last).xsome()
	}
}

/// The files standing for one span, its writes in the order of their table and
/// key, a part of them in each so no reader or writer holds them all. It
/// counts for nothing until its last part is there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RollupRun {
	pub span: RollupSpan,
	/// How many parts it is in.
	pub parts: u32,
}

impl RollupRun {
	/// The files of a run whole.
	pub fn paths(&self, epoch: &EpochName) -> Result<Vec<FwdPath>> {
		(0..self.parts)
			.map(|part| self.path(epoch, part))
			.collect()
	}

	fn path(&self, epoch: &EpochName, part: u32) -> Result<FwdPath> {
		self.span.path(epoch, part, part + 1 == self.parts)
	}
}

/// What an epoch's folder holds.
#[derive(Debug, Default, Clone)]
pub(crate) struct RollupEpoch {
	pub base: Option<RollupRun>,
	/// The segments after the base in order, without gap or overlap.
	pub segments: Vec<RollupRun>,
	/// A base later than [`base`](Self::base) cut short, the parts there are.
	pub begun: Option<RollupRun>,
	/// Files a later base or a wider segment stands for.
	pub spent: Vec<FwdPath>,
}

impl RollupEpoch {
	/// The last batch it holds.
	pub fn seq(&self) -> u64 {
		self.runs().last().map_or(0, |run| run.span.to())
	}

	/// Whether it holds nothing whole.
	pub fn is_empty(&self) -> bool { self.runs().next().is_none() }

	/// Everything it holds, the oldest first.
	pub fn runs(&self) -> impl Iterator<Item = &RollupRun> {
		self.base.iter().chain(&self.segments)
	}

	/// When its base was begun.
	pub fn made(&self) -> Option<Timestamp> {
		match self.base?.span {
			RollupSpan::Base { made, .. } => Some(made),
			RollupSpan::Segment { .. } => None,
		}
	}

	/// Whether its last `fan` segments are all of one level, so are one of the
	/// next.
	pub fn is_gathered(&self, fan: usize) -> bool {
		let level = |run: &RollupRun| match run.span {
			RollupSpan::Segment { level, .. } => level,
			RollupSpan::Base { .. } => 0,
		};
		let Some(first) = self.segments.len().checked_sub(fan) else {
			return false;
		};
		self.segments[first..]
			.iter()
			.map(level)
			.collect::<BTreeSet<_>>()
			.len() == 1
	}

	/// What it holds up to the batch `seq`, `None` where that falls within a
	/// segment.
	fn until(&self, seq: u64) -> Option<Self> {
		let held = Self {
			base: self.base,
			segments: self
				.segments
				.iter()
				.filter(|run| run.span.to() <= seq)
				.copied()
				.collect(),
			..default()
		};
		(held.seq() == seq).then_some(held)
	}
}

/// The rollup of one partition in a bucket:
///
/// | Object | What it is |
/// |:--|:--|
/// | `owner.json` | the [`RollupOwner`] |
/// | `<epoch>-<holder>/base-<seq>-<made>-<part>.json` | the rows as of batch `seq` |
/// | `<epoch>-<holder>/<from>-<to>-<level>-<part>.json` | those batches' writes |
///
/// Each is in parts of [`PART`](Self::PART) bytes, the last named `-end`.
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
				after: found
					.as_ref()
					.map(|(owner, _)| owner.epochs())
					.unwrap_or_default(),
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

	/// What `epoch` holds: its last base and the fewest segments carrying on
	/// from it.
	///
	/// ## Errors
	/// Errors when a segment is missing between two others.
	pub async fn epoch(&self, epoch: &EpochName) -> Result<RollupEpoch> {
		let folder = FwdPath::new(&epoch.0)?;
		// each span's parts, and how many there are once its last is there
		let mut found =
			BTreeMap::<RollupSpan, (BTreeSet<u32>, Option<u32>)>::default();
		for file in self.bucket.list_folder(&folder).await?.files {
			let (span, part, is_last) =
				RollupSpan::parse(&file).ok_or_else(|| {
					bevyhow!(
						"`{folder}/{file}` in {} is no part of a rollup",
						self.describe()
					)
				})?;
			let (parts, whole) = found.entry(span).or_default();
			match is_last {
				true => *whole = Some(part + 1),
				false => {
					parts.insert(part);
				}
			}
		}
		let mut held = RollupEpoch::default();
		let (mut segments, mut begun) = (Vec::new(), Vec::new());
		for (span, (parts, whole)) in found {
			let first = (0..).take_while(|part| parts.contains(part)).count();
			let run = RollupRun {
				span,
				parts: whole.unwrap_or(first as u32),
			};
			let is_whole = whole.is_some_and(|whole| first as u32 + 1 == whole);
			match (is_whole, span) {
				(false, _) => begun.push((run, parts)),
				(true, RollupSpan::Segment { .. }) => segments.push(run),
				// in the order they were made, so the last found is the last
				(true, RollupSpan::Base { .. }) => {
					if let Some(before) = held.base.replace(run) {
						held.spent.extend(before.paths(epoch)?);
					}
				}
			}
		}
		// by where each starts, the widest first
		segments.sort_by_key(|run| {
			(run.span.from(), core::cmp::Reverse(run.span.to()))
		});
		for run in segments {
			let last = held.seq();
			if run.span.to() <= last {
				held.spent.extend(run.paths(epoch)?);
			} else if run.span.from() <= last + 1 {
				held.segments.push(run);
			} else {
				bevybail!(
					"the rollup in {} lacks batches {} to {} of epoch {}",
					self.describe(),
					last + 1,
					run.span.from() - 1,
					epoch.0
				);
			}
		}
		// one another process may be writing yet is left until a base stands
		// for it whether it is finished or not
		let based = held.base.map(|base| base.span.to());
		for (run, parts) in begun {
			let is_spent = based.is_some_and(|seq| run.span.to() <= seq);
			let is_base = matches!(run.span, RollupSpan::Base { .. });
			if is_spent {
				for part in parts {
					held.spent.push(run.span.path(epoch, part, false)?);
				}
				held.spent.push(run.path(epoch, run.parts.max(1) - 1)?);
			} else if is_base && run.parts > 0 && parts.len() as u32 == run.parts
			{
				held.begun = Some(run);
			}
		}
		held.xok()
	}

	/// The first of `epochs` holding anything, `None` where none does.
	pub async fn first_held(
		&self,
		epochs: Vec<EpochName>,
	) -> Result<Option<(EpochName, RollupEpoch)>> {
		for epoch in epochs {
			let held = self.epoch(&epoch).await?;
			if !held.is_empty() {
				return Ok(Some((epoch, held)));
			}
		}
		Ok(None)
	}

	/// Remove every epoch `owner` came after, and any other of its number.
	pub async fn forget_before(&self, owner: &RollupOwner) -> Result {
		let own = owner.name();
		for folder in self.bucket.list_folder(&FwdPath::default()).await?.folders
		{
			let is_before = folder
				.split_once('-')
				.and_then(|(epoch, _)| epoch.parse::<u64>().ok())
				.is_some_and(|epoch| epoch <= owner.epoch);
			if is_before && *folder != own.0 {
				self.bucket.remove_folder(&FwdPath::new(&folder)?).await?;
			}
		}
		OK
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

	/// A writer of the run `span` of `epoch`.
	pub fn write(&self, epoch: &EpochName, span: RollupSpan) -> RollupWriter {
		RollupWriter {
			folder: self.clone(),
			epoch: epoch.clone(),
			run: RollupRun { span, parts: 0 },
			part: Vec::new(),
			size: 0,
		}
	}

	/// The writes leaving the rows as `held` of `epoch` does, a part of each
	/// run in memory at a time.
	pub fn read(&self, epoch: &EpochName, held: &RollupEpoch) -> RollupReader {
		RollupReader {
			runs: held
				.runs()
				.map(|run| RunReader {
					folder: self.clone(),
					epoch: epoch.clone(),
					run: *run,
					next: 0,
					part: default(),
				})
				.collect(),
		}
	}

	/// Write the last `count` segments `held` as one, those it stands for
	/// spent.
	pub async fn merge(
		&self,
		epoch: &EpochName,
		held: &mut RollupEpoch,
		count: usize,
	) -> Result {
		let first = held.segments.len().saturating_sub(count);
		let merged = RollupEpoch {
			segments: held.segments[first..].to_vec(),
			..default()
		};
		let (Some(from), Some(to)) =
			(merged.segments.first(), merged.segments.last())
		else {
			return OK;
		};
		let level = merged
			.segments
			.iter()
			.map(|run| match run.span {
				RollupSpan::Segment { level, .. } => level + 1,
				RollupSpan::Base { .. } => 0,
			})
			.max()
			.unwrap_or(0);
		let mut writer = self.write(epoch, RollupSpan::Segment {
			from: from.span.from(),
			to: to.span.to(),
			level,
		});
		let mut writes = self.read(epoch, &merged);
		while let Some(write) = writes.next().await? {
			writer.push(write).await?;
		}
		let run = writer.finish().await?;
		for run in held.segments.drain(first..) {
			held.spent.extend(run.paths(epoch)?);
		}
		held.segments.push(run);
		OK
	}

	/// Write everything `held` of `epoch` as one base of the epoch `to`, what it
	/// stands for spent, or where one was cut short there the rest of that.
	/// Segments are merged first until few enough are read at once.
	pub async fn rebase(
		&self,
		epoch: &EpochName,
		held: &mut RollupEpoch,
		to: &EpochName,
	) -> Result<RollupRun> {
		// what a base cut short is of, where that can still be read alone
		let begun = held
			.begun
			.filter(|_| epoch == to)
			.and_then(|run| (run, held.until(run.span.to())?).xsome());
		if let (None, Some(run)) = (&begun, held.begun) {
			for part in 0..run.parts {
				held.spent.push(run.span.path(epoch, part, false)?);
			}
		}
		let (mut writer, mut source, mut resume) = match begun {
			Some((run, source)) => {
				let mut writer = self.write(to, run.span);
				let last = self.part(to, &run.span, run.parts - 1, false);
				let resume = last
					.await?
					.last()
					.map(MergedWrites::place);
				writer.run.parts = run.parts;
				(writer, source, resume)
			}
			None => {
				let writer = self.write(to, RollupSpan::Base {
					seq: held.seq(),
					made: Timestamp::now(),
				});
				let source = RollupEpoch {
					base: held.base,
					segments: held.segments.clone(),
					..default()
				};
				(writer, source, None)
			}
		};
		while source.segments.len() > Self::MOST_READ {
			self.merge(epoch, &mut source, Self::MOST_READ).await?;
		}
		held.spent.append(&mut source.spent);
		let mut writes = self.read(epoch, &source);
		while let Some(write) = writes.next().await? {
			let is_written = resume
				.as_ref()
				.is_some_and(|resume| MergedWrites::place(&write) <= *resume);
			if is_written || matches!(write, TableWrite::Remove { .. }) {
				continue;
			}
			resume = None;
			writer.push(write).await?;
		}
		for run in &source.segments {
			held.spent.extend(run.paths(epoch)?);
		}
		writer.finish().await
	}

	/// The writes in one part of `span`.
	async fn part(
		&self,
		epoch: &EpochName,
		span: &RollupSpan,
		part: u32,
		is_last: bool,
	) -> Result<Vec<TableWrite>> {
		let path = span.path(epoch, part, is_last)?;
		MediaType::Json.deserialize(&self.bucket.get(&path).await?)
	}

	/// The most bytes of a part, but for one of a single row larger.
	pub const PART: usize = 1 << 20;
	/// The most segments read at once, a part of each in memory.
	const MOST_READ: usize = 16;
}

/// Writes a [`RollupRun`] a part at a time, in the order of its writes' table
/// and key.
pub(crate) struct RollupWriter {
	folder: RollupFolder,
	epoch: EpochName,
	/// What is written of it yet.
	run: RollupRun,
	/// The writes of the next part, each its json.
	part: Vec<Vec<u8>>,
	size: usize,
}

impl RollupWriter {
	pub async fn push(&mut self, write: TableWrite) -> Result {
		let write = MediaType::Json.serialize(&write)?;
		if !self.part.is_empty()
			&& self.size + write.len() > RollupFolder::PART
		{
			self.put(false).await?;
		}
		self.size += write.len() + 1;
		self.part.push(write);
		OK
	}

	/// The run, its last part written.
	pub async fn finish(mut self) -> Result<RollupRun> {
		self.put(true).await?;
		self.run.xok()
	}

	async fn put(&mut self, is_last: bool) -> Result {
		let mut body = Vec::with_capacity(self.size + 2);
		body.push(b'[');
		for (idx, write) in self.part.drain(..).enumerate() {
			if idx > 0 {
				body.push(b',');
			}
			body.extend(write);
		}
		body.push(b']');
		self.size = 0;
		let path = self.run.span.path(&self.epoch, self.run.parts, is_last)?;
		self.folder.bucket.insert(&path, Bytes::from(body)).await?;
		self.run.parts += 1;
		OK
	}
}

/// Reads several [`RollupRun`]s as one, the last write of each row in the
/// order of their table and key.
pub(crate) struct RollupReader {
	/// The runs, the oldest first.
	runs: Vec<RunReader>,
}

/// One run as it is read.
struct RunReader {
	folder: RollupFolder,
	epoch: EpochName,
	run: RollupRun,
	/// The part to read next.
	next: u32,
	/// What is left of the part read last.
	part: VecDeque<TableWrite>,
}

impl RollupReader {
	/// The next write.
	pub async fn next(&mut self) -> Result<Option<TableWrite>> {
		let mut first = None;
		for run in &mut self.runs {
			run.fill().await?;
			let place = run.part.front().map(MergedWrites::place);
			first = match (first, place) {
				(Some(first), Some(place)) => Some(place.min(first)),
				(first, place) => first.or(place),
			};
		}
		let Some(first) = first else {
			return Ok(None);
		};
		let mut write = None;
		for run in &mut self.runs {
			if run.part.front().map(MergedWrites::place).as_ref()
				== Some(&first)
			{
				write = run.part.pop_front();
			}
		}
		write.xok()
	}

	/// At most `limit` more writes, few enough of them to land as one batch.
	pub async fn page(&mut self, limit: usize) -> Result<Vec<TableWrite>> {
		let mut page = Vec::new();
		let mut size = 0;
		while page.len() < limit && size < RollupFolder::PART {
			let Some(write) = self.next().await? else {
				break;
			};
			if let TableWrite::Put { row, .. } = &write {
				size += MediaType::Json.serialize(row.row())?.len();
			}
			page.push(write);
		}
		page.xok()
	}
}

impl RunReader {
	/// Read the next part once the last is spent.
	async fn fill(&mut self) -> Result {
		while self.part.is_empty() && self.next < self.run.parts {
			self.part = self
				.folder
				.part(
					&self.epoch,
					&self.run.span,
					self.next,
					self.next + 1 == self.run.parts,
				)
				.await?
				.into();
			self.next += 1;
		}
		OK
	}
}

/// The writes of several batches as the fewest leaving the same rows, the last
/// of each row, in the order of their table and key.
#[derive(Default)]
pub(crate) struct MergedWrites(BTreeMap<(SmolStr, TableKey), TableWrite>);

impl MergedWrites {
	/// Where `write` lands, which a run is in the order of.
	pub fn place(write: &TableWrite) -> (SmolStr, TableKey) {
		(write.table().name.clone(), write.key().clone())
	}

	pub fn extend(&mut self, writes: Vec<TableWrite>) {
		self.0.extend(
			writes.into_iter().map(|write| (Self::place(&write), write)),
		);
	}

	pub fn into_writes(self) -> impl Iterator<Item = TableWrite> {
		self.0.into_values()
	}
}
