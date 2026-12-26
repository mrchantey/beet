//! [`LayerRaces`]: what a [`LayerSync`] does about a write it was never
//! answered for, and one its upstream let past a precondition.
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::platform::sync::OnceLock;

/// What a [`LayerSync`] keeps of each write it makes upstream until it knows
/// what became of it: whether one it stopped after landed, and the races it
/// repairs where its upstream may write over a version nobody read
/// ([`TableProvider::write_log`]).
///
/// Each write lands in one batch with a [`WriteReceipt`], where upstream takes
/// batches, so one that landed is told from another device's leaving the same
/// content. Where there is a log, it is read after a device writes. Where a
/// write of its replaced a version it never read, it leaves a [`ReplacedMark`]
/// upstream, naming that version and holding the one the write was made from. A
/// device still holding the version replaced, the one that wrote it above all,
/// merges it back into what is there now and removes the mark in one batch, so
/// it is merged back once however many hold it.
///
/// This serves the hosts whose space writes take no `swapRecord`, which
/// [the proposal to add it](https://github.com/bluesky-social/proposals/issues/148)
/// follows.
///
/// What a device keeps for this lies beside its records
/// ([`tables`](Self::tables)): each write until the log has been read of it,
/// and each version it replaced here, for [`KEPT`](Self::KEPT).
pub(super) struct LayerRaces {
	local: TableStore,
	upstream: TableStore,
	/// The log of the writes made upstream, `None` where each precondition
	/// holds as a write lands.
	log: Option<Box<dyn TableWriteLog>>,
	/// Where the log was before this sync wrote, asked once it does.
	place: OnceLock<SmolStr>,
}

impl LayerRaces {
	/// How long a device holds a version it has replaced here, which a mark
	/// may yet name.
	const KEPT: Duration = Duration::from_secs(30 * 24 * 60 * 60);
	/// How long a mark waits for a device holding the version it names.
	const MARKED: Duration = Duration::from_secs(180 * 24 * 60 * 60);
	/// How long a record's older marks wait for its newer.
	const NEWER: Duration = Duration::from_secs(7 * 24 * 60 * 60);

	/// The races of `local` with `upstream`.
	pub fn new(local: &TableStore, upstream: &TableStore) -> Self {
		Self {
			local: local.clone(),
			upstream: upstream.clone(),
			log: upstream.write_log(),
			place: default(),
		}
	}

	/// The tables of the local store this keeps.
	pub fn tables() -> [SmolStr; 3] {
		[
			UpstreamWrite::table_name(),
			ReplacedRow::table_name(),
			SyncDevice::table_name(),
		]
	}

	/// The tables of the upstream store this keeps, no part of what a sync
	/// brings here.
	pub fn upstream_tables() -> [SmolStr; 2] {
		[ReplacedMark::table_name(), WriteReceipt::table_name()]
	}

	/// Note the write about to be made upstream of `row` at `key`, over
	/// `read`, this device's own record already it where `is_held`, answering
	/// the receipt to land with it where upstream takes the two as one.
	pub async fn note(
		&self,
		table: &str,
		key: &TableKey,
		row: Option<&StoredRow>,
		read: Option<&StoredRow>,
		is_held: bool,
	) -> Result<Option<TableWrite>> {
		let place = match (&self.log, self.place.get()) {
			(None, _) => default(),
			(Some(_), Some(place)) => place.clone(),
			(Some(log), None) => {
				let place = log.place().await?;
				self.place.get_or_init(|| place).clone()
			}
		};
		let receipt = match self.upstream.supports(Capability::AtomicApply) {
			true => self
				.upstream
				.table::<WriteReceipt>()
				.stored(WriteReceipt::new(self.device().await?))?
				.xsome(),
			false => None,
		};
		self.local
			.table()
			.put(UpstreamWrite {
				table: table.into(),
				record: key.clone(),
				read: read.map(|row| row.row().clone()),
				wrote: row.map(|row| row.row().clone()),
				is_held,
				place,
				receipt: receipt.as_ref().map(|row| row.cid().clone()),
			})
			.await?;
		receipt
			.map(|row| TableWrite::Put {
				table: WriteReceipt::table_name().into(),
				row,
				precondition: Precondition::Any,
			})
			.xok()
	}

	/// The write forgetting that of `key` noted, now answered, `None` where a
	/// log has yet to be read of it.
	pub fn answered(&self, table: &str, key: &TableKey) -> Option<TableWrite> {
		self.log.is_none().then(|| {
			self.local.table::<UpstreamWrite>().remove_write(
				UpstreamWrite::place_of(table, key),
				Precondition::Any,
			)
		})
	}

	/// Forget the write of `key` noted, which upstream refused.
	pub async fn refused(&self, table: &str, key: &TableKey) -> Result {
		self.local
			.table::<UpstreamWrite>()
			.remove(UpstreamWrite::place_of(table, key))
			.await
	}

	/// The name this device's receipts go by, made up as it first writes.
	async fn device(&self) -> Result<Uuid> {
		let devices = self.local.table::<SyncDevice>();
		match devices.get(SyncDevice::KEY).await? {
			Some(device) => device.id,
			None => {
				let id = uuid_ext::now_v7();
				devices.put(SyncDevice { id }).await?;
				id
			}
		}
		.xok()
	}

	/// The version of the receipt upstream holds of this device's last write.
	async fn receipt(&self) -> Result<Option<Cid>> {
		let device = TableKey::from(self.device().await?.to_string());
		self.upstream
			.get(WriteReceipt::table_name().as_str(), device)
			.await?
			.map(|row| row.cid().clone())
			.xok()
	}

	/// Find what became of every write noted, leaving a mark for each that
	/// replaced a version it was not made from, and `sync` knowing each that
	/// landed as last synced, so one it stopped after is not taken for a
	/// change made since.
	pub async fn settle(&self, sync: &LayerSync) -> Result {
		let noted = self.local.table::<UpstreamWrite>();
		let writes = noted.get_all().await?;
		let Some(place) = writes.iter().map(|write| &write.place).min() else {
			return OK;
		};
		let log = match &self.log {
			Some(log) => log.since(place.clone()).await?,
			None => Vec::new(),
		};
		let marks = self.upstream.table::<ReplacedMark>();
		for write in writes {
			let wrote = write.wrote()?;
			let landed = match (&self.log, &write.receipt) {
				(Some(_), _) => write.landed(&log)?,
				// a device writes nothing more until it has settled this, so
				// its receipt there is this one's only where it landed
				(None, Some(receipt)) => self
					.receipt()
					.await?
					.is_some_and(|there| there == *receipt)
					.then(|| LandedWrite::over(&write))
					.transpose()?,
				// the precondition held, so with this there and nothing noted
				// since, it was this device's
				(None, None) => {
					let there = self
						.upstream
						.get(write.table.as_str(), write.record.clone())
						.await?;
					(there.as_ref().map(StoredRow::cid)
						== wrote.as_ref().map(StoredRow::cid))
					.then(|| LandedWrite::over(&write))
					.transpose()?
				}
			};
			match (&landed, &wrote) {
				(Some(_), _) if write.is_held => {
					sync.landed(
						self,
						&write.table,
						&write.record,
						wrote.as_ref(),
					)
					.await?;
				}
				// in no other copy until it is next read
				(Some(_), Some(wrote)) => {
					self.hold(&write.table, wrote).await?;
				}
				_ => {}
			}
			if let Some(mark) =
				landed.map(|landed| write.mark(landed)).transpose()?.flatten()
				// left already, by a sync that stopped before it forgot the
				// write, and maybe merged since
				&& !log.iter().any(|logged| {
					logged.table == ReplacedMark::table_name()
						&& logged.key == mark.key()
				}) {
				marks.put(mark).await?;
			}
			noted.remove(write.key()).await?;
		}
		OK
	}

	/// The marks upstream, the newest first, each with its row's version. One
	/// nobody answered in time is removed.
	pub async fn marks(&self) -> Result<Vec<(Cid, ReplacedMark)>> {
		if self.log.is_none() {
			return Ok(Vec::new());
		}
		let table = self.upstream.table::<ReplacedMark>();
		let expired = Timestamp::now() - Self::MARKED;
		let mut marks = Vec::new();
		for row in table.scan_stored(Scan::default()).await? {
			let (key, cid, row) = row.into_parts();
			let mark = ReplacedMark::from_row(&key, row)?;
			match mark.created_at < expired {
				true => table.remove(key).await?,
				false => marks.push((cid, mark)),
			}
		}
		marks.sort_by(|(_, one), (_, other)| other.place.cmp(&one.place));
		marks.xok()
	}

	/// Whether `mark` has waited long enough that the older ones of its
	/// record are answered without it.
	pub fn is_passed_over(mark: &ReplacedMark) -> bool {
		mark.created_at < Timestamp::now() - Self::NEWER
	}

	/// The version `mark` names where this device replaced it here.
	pub async fn replaced(
		&self,
		mark: &ReplacedMark,
	) -> Result<Option<StoredRow>> {
		self.local
			.table::<ReplacedRow>()
			.get(ReplacedRow::key_of(
				mark.collection.as_str(),
				&mark.record,
				&mark.cid,
			))
			.await?
			.map(|replaced| StoredRow::new(replaced.record, replaced.row))
			.transpose()
	}

	/// Hold `row` of `table`, replaced here as it last synced.
	pub async fn hold(&self, table: &str, row: &StoredRow) -> Result {
		if self.log.is_none() {
			return OK;
		}
		self.local
			.table()
			.put(ReplacedRow {
				table: table.into(),
				record: row.key().clone(),
				cid: row.cid().clone(),
				row: row.row().clone(),
				replaced: Timestamp::now(),
			})
			.await?;
		OK
	}

	/// Let go of every version replaced too long ago for a mark to name.
	pub async fn release(&self) -> Result {
		if self.log.is_none() {
			return OK;
		}
		let table = self.local.table::<ReplacedRow>();
		let expired = Timestamp::now() - Self::KEPT;
		for held in table.get_all().await? {
			if held.replaced < expired {
				table.remove(held.key()).await?;
			}
		}
		OK
	}

	/// Whether another device answered the mark that was `mark`.
	pub async fn is_answered(
		&self,
		(cid, mark): &(Cid, ReplacedMark),
	) -> Result<bool> {
		self.upstream
			.get(ReplacedMark::table_name().as_str(), mark.key())
			.await?
			.is_none_or(|row| row.cid() != cid)
			.xok()
	}

	/// Write `merged` in place of `there`, the record `mark` names upstream,
	/// and remove the mark that was `mark`, all or neither, answering whether
	/// the record was written. Where the blobs it names are gone with the
	/// version replaced, the mark alone.
	pub async fn answer(
		&self,
		(cid, mark): &(Cid, ReplacedMark),
		merged: Option<&StoredRow>,
		there: Option<&StoredRow>,
	) -> Result<bool> {
		let marks = self.upstream.table::<ReplacedMark>();
		let answered =
			marks.remove_write(mark.key(), Precondition::Matches(cid.clone()));
		if there.map(StoredRow::cid) == merged.map(StoredRow::cid) {
			self.upstream.apply(vec![answered]).await?;
			return Ok(false);
		}
		let (table, key) = (mark.collection.as_str(), &mark.record);
		let receipt = self.note(table, key, merged, there, false).await?;
		let write = LayerSync::write(table, key, merged, there);
		let writes = [write, answered.clone()].into_iter().chain(receipt);
		match self.upstream.apply(writes.collect()).await {
			Err(err) if RecordBlobMissing::of(&err).is_some() => {
				warn!(
					"a change to {table}/{key} two devices raced to make is \
					 lost with the files it named: {err}"
				);
				self.upstream.apply(vec![answered]).await?;
				Ok(false)
			}
			applied => applied.map(|_| true),
		}
	}
}

/// `org.beet.core.replaced`, a version of a record another device's write
/// replaced without having read it, kept in the space beside the record until
/// a device still holding that version merges it back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
#[serde(rename_all = "camelCase")]
pub(super) struct ReplacedMark {
	/// The record's collection.
	pub collection: Nsid,
	/// Its key there.
	pub record: TableKey,
	/// The version replaced.
	pub cid: Cid,
	/// The version the write replacing it was made from, its row as json
	/// text, so a file it names is not one this record names. `None` where it
	/// was made from nothing.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub base: Option<String>,
	/// The place in the space's log of the write that replaced it.
	pub place: SmolStr,
	/// When this was left.
	#[serde(with = "timestamp_iso8601")]
	pub created_at: Timestamp,
}

impl TableStoreRow for ReplacedMark {
	fn table_name() -> SmolStr { "org.beet.core.replaced".into() }
	/// One of each write, so a mark left again is the same one.
	fn key(&self) -> TableKey {
		let write =
			format!("{}/{}/{}", self.place, self.collection, self.record);
		TableKey::from(Cid::raw(write.as_bytes()).as_str())
	}
}

impl ReplacedMark {
	/// The version the write replacing it was made from.
	pub fn base(&self) -> Result<Option<StoredRow>> {
		self.base
			.as_ref()
			.map(|text| {
				StoredRow::new(self.record.clone(), Row::parse_json(text)?)
			})
			.transpose()
	}
}

/// A write made upstream, noted before it and forgotten once the log has been
/// read of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
struct UpstreamWrite {
	table: SmolStr,
	record: TableKey,
	/// The row it was made from.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	read: Option<Row>,
	/// The row it leaves, `None` for a removal.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	wrote: Option<Row>,
	/// Whether this device held that row as it wrote it.
	is_held: bool,
	/// Where the log was before it.
	place: SmolStr,
	/// The [`WriteReceipt`] it was sent with, `None` where upstream takes no
	/// batch.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	receipt: Option<Cid>,
}

/// What became of an [`UpstreamWrite`] that landed.
struct LandedWrite {
	/// Its place in the log.
	place: SmolStr,
	/// The version it replaced.
	replaced: Option<Cid>,
}

impl LandedWrite {
	/// `write` landed over what it was made from.
	fn over(write: &UpstreamWrite) -> Result<Self> {
		Self {
			place: write.place.clone(),
			replaced: write.read.as_ref().map(Row::cid).transpose()?,
		}
		.xok()
	}
}

/// The name this device writes its receipts under, the one row of its table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
struct SyncDevice {
	id: Uuid,
}

impl SyncDevice {
	const KEY: &'static str = "device";
}

impl TableStoreRow for SyncDevice {
	fn table_name() -> SmolStr { "sync-device".into() }
	fn key(&self) -> TableKey { Self::KEY.into() }
}

/// `org.beet.core.receipt`, a device's last write to a space, one record of
/// each device landing in one batch with whatever it writes, so the space's
/// log says whose each write is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub(super) struct WriteReceipt {
	#[serde(rename = "$type")]
	collection: SmolStr,
	/// The device.
	device: Uuid,
	/// The write, one no other has.
	write: Uuid,
}

impl WriteReceipt {
	/// The receipt of `device`'s next write.
	fn new(device: Uuid) -> Self {
		Self {
			collection: Self::table_name(),
			device,
			write: uuid_ext::now_v7(),
		}
	}
}

impl TableStoreRow for WriteReceipt {
	fn table_name() -> SmolStr { "org.beet.core.receipt".into() }
	fn key(&self) -> TableKey { self.device.to_string().into() }
}

impl TableStoreRow for UpstreamWrite {
	fn table_name() -> SmolStr { "sync-written".into() }
	fn key(&self) -> TableKey {
		// one record may be repaired, by each of its marks, and then changed
		// in one sync
		let place = Self::place_of(&self.table, &self.record);
		match (self.is_held, &self.receipt) {
			(false, Some(receipt)) => format!("{place}/{receipt}").into(),
			_ => place,
		}
	}
}

impl UpstreamWrite {
	/// The key of the write at `record` of `table`.
	fn place_of(table: &str, record: &TableKey) -> TableKey {
		format!("{table}/{record}").into()
	}

	/// The row it leaves, `None` for a removal.
	fn wrote(&self) -> Result<Option<StoredRow>> {
		self.wrote
			.clone()
			.map(|row| StoredRow::new(self.record.clone(), row))
			.transpose()
	}

	/// This write as `log` has it, `None` where it never landed.
	fn landed(&self, log: &[LoggedTableWrite]) -> Result<Option<LandedWrite>> {
		let Some(receipt) = log.iter().find(|logged| {
			logged.table == WriteReceipt::table_name()
				&& logged.cid.is_some()
				&& logged.cid == self.receipt
		}) else {
			return Ok(None);
		};
		let place = receipt.place.clone();
		let replaced = match log.iter().find(|logged| {
			logged.place == place
				&& logged.table == self.table
				&& logged.key == self.record
		}) {
			Some(logged) => logged.replaced.clone(),
			// a write leaving what was there already may go unsaid
			None => self.wrote.as_ref().map(Row::cid).transpose()?,
		};
		LandedWrite { place, replaced }.xsome().xok()
	}

	/// The mark this leaves, having `landed`, `None` where it replaced what
	/// it was made from or nothing.
	fn mark(&self, landed: LandedWrite) -> Result<Option<ReplacedMark>> {
		let read = self.read.as_ref().map(Row::cid).transpose()?;
		let Some(cid) =
			landed.replaced.filter(|cid| Some(cid) != read.as_ref())
		else {
			return Ok(None);
		};
		ReplacedMark {
			collection: Nsid::parse(&self.table)?,
			record: self.record.clone(),
			cid,
			base: self.read.as_ref().map(Row::to_json_string),
			place: landed.place,
			created_at: Timestamp::now(),
		}
		.xsome()
		.xok()
	}
}

/// A version of a record replaced on this device since it last synced.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
struct ReplacedRow {
	table: SmolStr,
	record: TableKey,
	cid: Cid,
	row: Row,
	/// When it was.
	replaced: Timestamp,
}

impl TableStoreRow for ReplacedRow {
	fn table_name() -> SmolStr { "sync-replaced".into() }
	fn key(&self) -> TableKey {
		Self::key_of(&self.table, &self.record, &self.cid)
	}
}

impl ReplacedRow {
	/// The key of the version `cid` of the record at `record` of `table`.
	fn key_of(table: &str, record: &TableKey, cid: &Cid) -> TableKey {
		format!("{table}/{record}/{cid}").into()
	}
}
