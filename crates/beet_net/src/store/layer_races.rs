//! [`LayerRaces`]: what a [`LayerSync`] does about a write its upstream let
//! past a precondition.
use crate::prelude::*;
use beet_core::prelude::*;
use std::sync::OnceLock;

/// The races a [`LayerSync`] repairs, where its upstream may write over a
/// version nobody read ([`TableProvider::write_log`]).
///
/// The log is read after a device writes. Where a write of its replaced a
/// version it never read, it leaves a [`ReplacedMark`] upstream, naming that
/// version and holding the one the write was made from. A device still
/// holding the version replaced, the one that wrote it above all, merges it
/// back into what is there now and removes the mark in one batch, so it is
/// merged back once however many hold it.
///
/// What a device keeps for this lies beside its records
/// ([`tables`](Self::tables)): each write until the log has been read of it,
/// and each version it replaced here, for [`KEPT`](Self::KEPT).
pub(super) struct LayerRaces {
	local: TableStore,
	upstream: TableStore,
	log: Box<dyn TableWriteLog>,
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

	/// The races of `local` with `upstream`, `None` where each precondition
	/// holds as a write lands.
	pub fn new(local: &TableStore, upstream: &TableStore) -> Option<Self> {
		upstream.write_log().map(|log| Self {
			local: local.clone(),
			upstream: upstream.clone(),
			log,
			place: default(),
		})
	}

	/// The tables of the local store this keeps.
	pub fn tables() -> [SmolStr; 2] {
		[UpstreamWrite::table_name(), ReplacedRow::table_name()]
	}

	/// Note the write about to be made upstream of `row` at `key`, over
	/// `read`, this device's own record already it where `is_held`.
	pub async fn note(
		&self,
		table: &str,
		key: &TableKey,
		row: Option<&StoredRow>,
		read: Option<&StoredRow>,
		is_held: bool,
	) -> Result {
		let place = match self.place.get() {
			Some(place) => place.clone(),
			None => {
				let place = self.log.place().await?;
				self.place.get_or_init(|| place).clone()
			}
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
			})
			.await?;
		OK
	}

	/// Read the log of every write noted, leaving a mark for each that
	/// replaced a version it was not made from, and `sync` knowing each that
	/// landed as last synced, so one it stopped after is not taken for a
	/// change made since.
	pub async fn settle(&self, sync: &LayerSync) -> Result {
		let noted = self.local.table::<UpstreamWrite>();
		let writes = noted.get_all().await?;
		let Some(place) = writes.iter().map(|write| &write.place).min() else {
			return OK;
		};
		let log = self.log.since(place.clone()).await?;
		let marks = self.upstream.table::<ReplacedMark>();
		for write in writes {
			let wrote = write.wrote()?;
			let landed = write.landed(&log, wrote.as_ref());
			if write.is_held && !landed.is_empty() {
				sync.landed(self, &write.table, &write.record, wrote.as_ref())
					.await?;
			}
			if let Some(mark) = write.mark(landed)?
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
		let table = self.local.table::<ReplacedRow>();
		let expired = Timestamp::now() - Self::KEPT;
		for held in table.get_all().await? {
			if held.replaced < expired {
				table.remove(held.key()).await?;
			}
		}
		OK
	}

	/// Write `merged` in place of `there`, the record at `key` upstream, and
	/// remove the mark that was `mark`, all or neither. Where the blobs the
	/// record names are gone with the version replaced, the mark alone.
	pub async fn answer(
		&self,
		(cid, mark): &(Cid, ReplacedMark),
		merged: &StoredRow,
		there: Option<&StoredRow>,
	) -> Result<bool> {
		let marks = self.upstream.table::<ReplacedMark>();
		let answered =
			marks.remove_write(mark.key(), Precondition::Matches(cid.clone()));
		if there.map(StoredRow::cid) == Some(merged.cid()) {
			self.upstream.apply(vec![answered]).await?;
			return Ok(false);
		}
		let table = mark.collection.as_str();
		self.note(table, merged.key(), Some(merged), there, false)
			.await?;
		let put = TableWrite::Put {
			table: table.into(),
			row: merged.clone(),
			precondition: match there {
				Some(there) => Precondition::Matches(there.cid().clone()),
				None => Precondition::Absent,
			},
		};
		match self.upstream.apply(vec![put, answered.clone()]).await {
			Err(err) if RecordBlobMissing::of(&err).is_some() => {
				warn!(
					"a change to {table}/{} two devices raced to make is \
					 lost with the files it named: {err}",
					merged.key()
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
}

impl TableStoreRow for UpstreamWrite {
	fn table_name() -> SmolStr { "sync-written".into() }
	fn key(&self) -> TableKey {
		// one record may be repaired and then changed in one sync
		let act = match self.is_held {
			true => "changed",
			false => "repaired",
		};
		format!("{}/{}/{act}", self.table, self.record).into()
	}
}

impl UpstreamWrite {
	/// The row it leaves, `None` for a removal.
	fn wrote(&self) -> Result<Option<StoredRow>> {
		self.wrote
			.clone()
			.map(|row| StoredRow::new(self.record.clone(), row))
			.transpose()
	}

	/// The writes of `log` this may be, each leaving `wrote`, none where it
	/// never landed.
	fn landed<'a>(
		&self,
		log: &'a [LoggedTableWrite],
		wrote: Option<&StoredRow>,
	) -> Vec<&'a LoggedTableWrite> {
		log.iter()
			.filter(|logged| {
				logged.place > self.place
					&& logged.table == self.table
					&& logged.key == self.record
					&& logged.cid.as_ref() == wrote.map(StoredRow::cid)
			})
			.collect()
	}

	/// The mark this leaves, having `landed`, `None` where it replaced what
	/// it was made from, itself or nothing.
	fn mark(
		&self,
		mut landed: Vec<&LoggedTableWrite>,
	) -> Result<Option<ReplacedMark>> {
		let read = self.read.as_ref().map(Row::cid).transpose()?;
		// another device may have left the same version, so whose write this
		// is may not be known, and one replaced by the same loses nothing
		if landed.iter().any(|logged| {
			[&None, &read, &logged.cid].contains(&&logged.replaced)
		}) {
			return Ok(None);
		}
		let Some((place, cid)) = landed.pop().and_then(|logged| {
			logged.replaced.clone().map(|cid| (&logged.place, cid))
		}) else {
			return Ok(None);
		};
		ReplacedMark {
			collection: Nsid::parse(&self.table)?,
			record: self.record.clone(),
			cid,
			base: self.read.as_ref().map(Row::to_json_string),
			place: place.clone(),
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
