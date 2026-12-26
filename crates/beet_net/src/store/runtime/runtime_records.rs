//! [`RuntimeRecords`]: an account's records as its package's runtime holds
//! them, each device's changes made once.
use super::record_feed::ChangeMark;
use super::record_feed::DeviceLanding;
use super::record_feed::FeedHead;
use super::record_feed::FeedRemade;
use super::record_feed::FeedVersion;
use super::record_feed::Landing;
use super::record_feed::LostBase;
use crate::prelude::*;
use beet_core::prelude::*;
use serde::Deserialize;
use serde::Serialize;

/// One account's records of one package as the package's runtime holds them,
/// their true copy ([`RecordsKept::Runtime`]), over the partition they have of
/// its [`RuntimeTableStore`].
///
/// A device says in one call what it changed and what it last saw, and is told
/// what became of each change and everything that changed since
/// ([`sync`](Self::sync)). It numbers its calls, and the last number of each
/// device is kept for good beside the records, so a call answered and never
/// heard changes nothing when it is made again, a month later as a second
/// later.
///
/// An increment or a decrement is made of whatever version is here. Every other
/// change says which version of the record it was made of, and where that is
/// not the one here, or a record moved is here no longer, it is not made
/// ([`ChangeOutcome::Overtaken`]): the device has the version it started from,
/// so it is the one that merges the two ([`RuntimeSync`]).
///
/// Nothing is answered before the tables say it is kept
/// ([`TableStore::kept`]), so a machine that dies loses nothing a device was
/// told of.
///
/// ## Brought back
/// A runtime that vanished and was begun again from the copy at the account's
/// PDS lacks what came after it, some of which its devices were told. A device
/// told of more than this partition shares with it is answered so
/// ([`RuntimeSyncReply::cut`]) and sends back what it knows from there on, each
/// record as it was at its place. Those are merged from the last version both
/// came through ([`FeedLines`]), so a change two devices both knew is made
/// once, and one that knew more adds only the rest. Where that version is kept
/// no longer the later written of the two stands.
#[derive(Debug, Clone)]
pub struct RuntimeRecords {
	/// The partition's records, every change of them fed.
	feed: RecordFeed,
	/// The collections kept here.
	collections: Collections,
	/// Why no change is made but one removing something, where none is.
	held: Option<HostRefusal>,
}

/// What a device asks of an account's runtime, the body of its
/// [`RecordsClient::SYNC_RECORDS`] call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeSyncRequest {
	/// The device, a name it made up for its copy.
	pub device: Uuid,
	/// The term of the runtime it takes this for ([`ActiveRuntimeRecord`]).
	pub term: u64,
	/// Which of the device's calls making changes this is, from one, the last
	/// it made where it makes none.
	pub number: u64,
	/// What it changed, each record at most once.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub changes: Vec<DeviceChange>,
	/// The place it last saw ([`RuntimeSyncReply::seq`]), zero for nothing.
	pub since: u64,
	/// The lines of the places it was told of ([`RuntimeSyncReply::lines`]).
	#[serde(default)]
	pub lines: FeedLines,
	/// The furthest place it was ever told of, past [`since`](Self::since)
	/// where it asks for some of it again.
	pub seen: u64,
	/// The place before the first change it made in the line it last made one
	/// in, `None` before any, so a runtime that lost all it heard of the
	/// device knows how far back it was put.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub joined: Option<FeedPlace>,
	/// What it knows past where the runtime's was cut
	/// ([`RuntimeSyncReply::cut`]), each record at most once.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub lost: Vec<RuntimeRecord>,
}

/// One record as a device changed it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceChange {
	/// The collection.
	pub collection: Nsid,
	/// The record's key.
	pub key: Rkey,
	/// The verbs, made as one change.
	pub ops: Vec<RecordOp>,
	/// The version of the record they were made of, `None` where there was
	/// none.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub saw: Option<Cid>,
	/// When the device made them.
	pub written: Timestamp,
}

/// What became of one [`DeviceChange`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeOutcome {
	/// It was made.
	Made,
	/// It was not: the record is no longer the one it was made of, and what it
	/// is now is among those sent back.
	Overtaken,
	/// It was not, the account keeping all it may here
	/// ([`RuntimeTableStore::account_bytes`]) but for this many bytes.
	Full(u64),
	/// It was not, the runtime doing nothing new for the account for now, for
	/// this reason ([`HostRefusal`]).
	Held(SmolStr),
	/// It was not, and as it stands never will be, ie a value its collection's
	/// fields refuse, for this reason.
	Refused(SmolStr),
}

/// What an account's runtime answers a device.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuntimeSyncReply {
	/// What became of each change asked for, in order, or where the runtime
	/// was [`cut`](Self::cut) of each lost record sent back.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub outcomes: Vec<ChangeOutcome>,
	/// The last place both the device and this runtime came through, where
	/// the device was told further: the runtime it knew was lost, so it sends
	/// back what it knows past this place, and then asks again from it.
	/// Nothing else was done.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub cut: Option<u64>,
	/// What the runtime is to the account's records, where it does not keep
	/// them under the term asked. Nothing else was done.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub elsewhere: Option<RuntimeStanding>,
	/// Whether the account erased the records this device was told of, so it
	/// removes its own and begins again. Nothing else was done.
	#[serde(default, skip_serializing_if = "core::ops::Not::not")]
	pub is_erased: bool,
	/// The number of the last call of this device's to make changes.
	pub number: u64,
	/// Each record changed since the place asked after, and each this call
	/// asked to change as it is now, wherever its place.
	pub records: Vec<RuntimeRecord>,
	/// The place these come to.
	pub seq: u64,
	/// The lines the places are of.
	#[serde(default)]
	pub lines: FeedLines,
	/// Whether more follow it.
	#[serde(default, skip_serializing_if = "core::ops::Not::not")]
	pub more: bool,
	/// The bytes of records the account may still keep here.
	pub room: u64,
	/// Why the runtime makes no change of the account's for now but one
	/// removing something, `None` where it makes any.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub held: Option<SmolStr>,
}

impl RuntimeSyncReply {
	/// ## Errors
	/// Errors where it numbers calls or places past any there may be, which
	/// this device would then have to go on from.
	pub(super) fn check(&self) -> Result {
		let is_place = |place: u64| place <= FeedLines::LAST;
		let is_sound = is_place(self.number)
			&& is_place(self.seq)
			&& self.cut.is_none_or(is_place)
			&& self.records.iter().all(|record| is_place(record.place.seq));
		match is_sound {
			true => OK,
			false => bevybail!("the runtime numbers its answer past any end"),
		}
	}
}

/// One record as an account's runtime holds it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuntimeRecord {
	/// The collection.
	pub collection: Nsid,
	/// The record's key.
	pub key: Rkey,
	/// The place of its last change, the default where it never was here.
	pub place: FeedPlace,
	/// When it was last changed.
	pub written: Timestamp,
	/// The devices' calls it is made of.
	#[serde(default, skip_serializing_if = "DeviceCalls::is_empty")]
	pub calls: DeviceCalls,
	/// Its row in the form tables cross the wire in, so its version is the
	/// same on both sides, `None` once removed.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub record: Option<Value>,
}

/// The last a partition heard of one device.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub(super) struct DeviceCursor {
	/// The device.
	device: Uuid,
	/// The number of its last call making changes.
	number: u64,
	/// What that call asked for, digested, so two copies of one device's state
	/// are told apart.
	asked: SmolStr,
	/// What became of each change of that call.
	outcomes: Vec<ChangeOutcome>,
	/// When it was made.
	seen: Timestamp,
	/// The line of places it was made in ([`FeedLine::id`]).
	line: Tid,
	/// The place it came to.
	place: u64,
}

impl TableStoreRow for DeviceCursor {
	fn table_name() -> SmolStr { RuntimeRecords::DEVICES.into() }
	fn key(&self) -> TableKey { self.device.to_string().into() }
}

impl DeviceCursor {
	/// This call's, landed as `head` says.
	pub fn landed(&self, head: &FeedHead) -> Self {
		let line = head.lines.last().map(|line| line.id);
		Self {
			// the first there ever was begins the line it lands in
			line: match self.line == Tid::default() {
				true => line.unwrap_or_default(),
				false => self.line,
			},
			place: head.seq,
			..self.clone()
		}
	}

	/// The bytes it takes, counted among its account's.
	pub fn bytes(&self) -> Result<i64> {
		(MediaType::Json.serialize(self)?.len() as i64).xok()
	}
}

impl RuntimeSyncRequest {
	/// The changes asked for, digested, however a device's store orders the
	/// fields it keeps them in.
	fn digest(&self) -> Result<SmolStr> {
		let mut changes = Value::from_serde(&self.changes)?;
		changes.sort_maps();
		MediaType::Json
			.serialize(&changes)?
			.xmap(|bytes| digest_ext::stable_id(&bytes))
			.xok()
	}
}

impl RuntimeRecord {
	/// The record `change` tells of.
	pub(super) fn of(change: FeedChange) -> Result<Self> {
		Self {
			collection: Nsid::parse(&change.table)?,
			key: Rkey::parse(change.key.as_str())?,
			place: change.place,
			written: change.written,
			calls: change.calls,
			record: change.row.map(|row| row.into_row().into_json_form()),
		}
		.xok()
	}

	/// `records` in calls each of which a runtime takes.
	pub(super) fn batches(records: Vec<Self>) -> Result<Vec<Vec<Self>>> {
		let mut batches = Vec::<Vec<Self>>::new();
		let mut bytes = 0;
		for record in records {
			let size = MediaType::Json.serialize(&record)?.len();
			match batches.last_mut() {
				Some(batch)
					if batch.len() < RuntimeRecords::MAX_CHANGES
						&& bytes + size <= RuntimeRecords::SEND_BYTES =>
				{
					bytes += size;
					batch.push(record);
				}
				_ => {
					bytes = size;
					batches.push(vec![record]);
				}
			}
		}
		batches.xok()
	}

	/// The row it is, `None` once removed.
	pub fn stored(&self) -> Result<Option<StoredRow>> {
		self.record
			.clone()
			.map(|row| {
				StoredRow::new(self.key.as_str(), Row::from_json_form(row)?)
			})
			.transpose()
	}
}

impl RuntimeRecords {
	/// The most records one call changes, each its row and its place in the
	/// feed, so all land in one apply of any backend's.
	pub const MAX_CHANGES: usize = 40;
	/// The most bytes of one record.
	pub const MAX_RECORD: usize = Self::MAX_BYTES - 1024;
	/// The most bytes of changes one call holds.
	pub const MAX_BYTES: usize = 1 << 20;
	/// The most bytes the body of one call holds, what is said of the changes
	/// and of the device beside them.
	pub const MAX_BODY: usize = Self::MAX_BYTES + 64 * 1024;
	/// The most bytes of records one call sends, so a call holding more than
	/// one is never refused for its size.
	pub(super) const SEND_BYTES: usize = Self::MAX_BYTES / 4;
	/// The table keeping the last heard of each device.
	pub(super) const DEVICES: &'static str = "devices";
	/// The most characters of why a change is refused.
	const MAX_REASON: usize = 500;
	/// The most of those kept, for a call made again.
	const KEPT_REASON: usize = 80;
	/// What a device new to an account may take past its limit, so one can
	/// still remove what it has too much of.
	const DEVICE_ROOM: u64 = 1024 * 1024;
	/// The most records one answer holds.
	pub const PAGE: usize = 100;

	/// The records `tables`, an account's partition, holds of each of
	/// `collections` kept by the runtime, at most
	/// [`RuntimeTableStore::ACCOUNT_BYTES`] of them.
	pub fn new(tables: TableStore, collections: &Collections) -> Self {
		Self {
			feed: RecordFeed::of(tables, collections)
				.with_limit(RuntimeTableStore::ACCOUNT_BYTES),
			collections: collections.runtime_kept(),
			held: None,
		}
	}

	/// These records taking no change of a device's but one removing something,
	/// for the reason `held` where it is one, and nothing at all of an account
	/// that never asked to be kept.
	pub fn with_held(mut self, held: Option<HostRefusal>) -> Self {
		self.held = held;
		self
	}

	/// These records at most `bytes` of them
	/// ([`RuntimeTableStore::account_bytes`]).
	pub fn with_limit(mut self, bytes: u64) -> Self {
		self.feed = self.feed.with_limit(bytes);
		self
	}

	/// The collections kept here.
	pub fn collections(&self) -> &Collections { &self.collections }

	/// The partition's tables, a write of any record told to every device.
	pub fn store(&self) -> TableStore { self.feed.store() }

	/// The records in the order they changed.
	pub(super) fn feed(&self) -> &RecordFeed { &self.feed }

	/// Make what a device changed, each of its changes once, and answer what
	/// became of each and what else changed since it last asked.
	///
	/// ## Errors
	/// Errors where the call asks more than one may, where it follows a call
	/// never made here though nothing was lost, and where the tables cannot be
	/// read or written.
	pub async fn sync(
		&self,
		request: RuntimeSyncRequest,
	) -> Result<RuntimeSyncReply> {
		let reply = self.answer(request).await?;
		self.feed.tables().kept().await?;
		reply.xok()
	}

	async fn answer(
		&self,
		request: RuntimeSyncRequest,
	) -> Result<RuntimeSyncReply> {
		let nothing = RuntimeSyncReply {
			outcomes: Vec::new(),
			cut: None,
			elsewhere: None,
			is_erased: false,
			number: request.number,
			records: Vec::new(),
			seq: request.since,
			lines: default(),
			more: false,
			room: 0,
			held: self.held.as_ref().map(HostRefusal::said),
		};
		if let Some(standing) = self.admit(request.term).await? {
			return RuntimeSyncReply {
				elsewhere: Some(standing),
				..nothing
			}
			.xok();
		}
		if self.is_erased(&request.lines).await? {
			return RuntimeSyncReply {
				is_erased: true,
				..nothing
			}
			.xok();
		}
		// where they went, or that they are erased, is told before
		if let Some(held @ HostRefusal::Unasked) = &self.held {
			let held = ChangeOutcome::Held(held.said());
			return RuntimeSyncReply {
				// a call none of which was made leaves its number to the next
				number: match request.changes.is_empty() {
					true => request.number,
					false => request.number.saturating_sub(1),
				},
				outcomes: vec![held; request.changes.len()],
				lines: request.lines,
				..nothing
			}
			.xok();
		}
		if let Some(cut) =
			self.feed.cut_before(&request.lines, request.seen).await?
		{
			return RuntimeSyncReply {
				outcomes: self.take_lost(&request).await?,
				cut: Some(cut),
				lines: self.feed.head().await?.0.lines,
				room: self.feed.room().await?,
				..nothing
			}
			.xok();
		}
		if !request.lost.is_empty() {
			bevybail!(
				"the device {} sends back {} records as lost, and nothing it \
				 was told of here is",
				request.device,
				request.lost.len()
			);
		}
		let changed = match request.changes.is_empty() {
			true => (Vec::new(), request.number).xsome(),
			false => self.change(&request).await?,
		};
		let Some((outcomes, number)) = changed else {
			// told further than this is now known to have come, or as far, so
			// it goes on in the new line
			return Box::pin(self.answer(request)).await;
		};
		let page = self.feed.after(request.since, Self::PAGE).await?;
		let mut records = page
			.changes
			.into_iter()
			.map(RuntimeRecord::of)
			.collect::<Result<Vec<_>>>()?;
		for (change, outcome) in request.changes.iter().zip(&outcomes) {
			let is_told = records.iter().any(|record| {
				record.collection == change.collection
					&& record.key == change.key
			});
			if !is_told
				&& matches!(
					outcome,
					ChangeOutcome::Made | ChangeOutcome::Overtaken
				) {
				records.push(self.record(change).await?);
			}
		}
		RuntimeSyncReply {
			outcomes,
			cut: None,
			elsewhere: None,
			is_erased: false,
			number,
			records,
			seq: page.seq,
			lines: page.lines,
			more: page.more,
			room: self.feed.room().await?,
			held: self.held.as_ref().map(HostRefusal::said),
		}
		.xok()
	}

	/// Take back what `request` says this lost, a removal alone where nothing
	/// new is taken, the rest then its device's to send again.
	async fn take_lost(
		&self,
		request: &RuntimeSyncRequest,
	) -> Result<Vec<ChangeOutcome>> {
		let Some(held) = &self.held else {
			return self.take_back(&request.lost, &request.lines).await;
		};
		let removed = request
			.lost
			.iter()
			.filter(|lost| lost.record.is_none())
			.cloned()
			.collect::<Vec<_>>();
		let mut taken =
			self.take_back(&removed, &request.lines).await?.into_iter();
		request
			.lost
			.iter()
			.map(|lost| match lost.record {
				None => taken.next().unwrap_or(ChangeOutcome::Made),
				Some(_) => ChangeOutcome::Held(held.said()),
			})
			.collect::<Vec<_>>()
			.xok()
	}

	/// The record `change` asks to change, as it is.
	async fn record(&self, change: &DeviceChange) -> Result<RuntimeRecord> {
		let found = self
			.feed
			.record(change.collection.as_str(), &change.key.as_str().into())
			.await?;
		match found {
			Some(found) => RuntimeRecord::of(found),
			None => RuntimeRecord {
				collection: change.collection.clone(),
				key: change.key.clone(),
				place: default(),
				written: change.written,
				calls: default(),
				record: None,
			}
			.xok(),
		}
	}

	/// Make the changes of `request`, answering what became of each and the
	/// last number heard of its device. `None` where it was answered calls this
	/// never heard of: this partition was brought back as it was before them,
	/// and now writes a new line from there.
	async fn change(
		&self,
		request: &RuntimeSyncRequest,
	) -> Result<Option<(Vec<ChangeOutcome>, u64)>> {
		Self::check(request)?;
		let asked = request.digest()?;
		let devices = self.feed.store().table::<DeviceCursor>();
		ConflictRetry::default()
			.run(|| async {
				let held = devices
					.get_with_cid(request.device.to_string().as_str())
					.await?;
				let last = held.as_ref().map_or(0, |(held, _)| held.number);
				if let Some((held, _)) = &held
					&& request.number <= held.number
				{
					// a second copy of the device's state, or a call it has
					// since moved on from: what it asks is merged afresh
					let outcomes = match request.number == held.number
						&& held.asked == asked
					{
						true => held.outcomes.clone(),
						false => vec![
							ChangeOutcome::Overtaken;
							request.changes.len()
						],
					};
					return (outcomes, last).xsome().xok();
				}
				// nothing is written for a call none of which is made
				if let Some(held) = &self.held
					&& !request.changes.iter().any(Self::is_removal)
				{
					let held = ChangeOutcome::Held(held.said());
					let outcomes = vec![held; request.changes.len()];
					// its number is left to the next, never one before what a
					// record of the device's says it was made by
					return (outcomes, request.number - 1).xsome().xok();
				}
				let (head, _) = self.feed.head().await?;
				let line =
					head.lines.last().map(|line| line.id).unwrap_or_default();
				// the calls between were answered, so what they made is
				// among what their device knew, and sends back where it was
				// told further
				if let Some((held, _)) = &held
					&& request.number > last + 1
					&& held.line == line
				{
					self.feed.begin_line_from(held.line, held.place).await?;
					return Ok(None);
				}
				// it joined this line, and nothing here says so
				if held.is_none()
					&& let Some(joined) = request.joined
					&& joined.line == line
					&& line != Tid::default()
				{
					self.feed
						.begin_line_from(line, joined.seq.min(head.seq))
						.await?;
					return Ok(None);
				}
				let call = DeviceCall {
					device: request.device,
					number: request.number,
				};
				// the one call that may be one made before, never answered
				let is_first =
					held.as_ref().is_none_or(|(held, _)| held.line != line);
				let mut outcomes = Vec::with_capacity(request.changes.len());
				let mut writes = Vec::new();
				let mut landing = Landing {
					is_measured: true,
					..default()
				};
				let now = Timestamp::now();
				let mut room = self.feed.spare().await?;
				for change in &request.changes {
					let table = SmolStr::from(change.collection.as_str());
					let key = TableKey::from(change.key.as_str());
					if let Some(held) = &self.held
						&& !Self::is_removal(change)
					{
						outcomes.push(ChangeOutcome::Held(held.said()));
						continue;
					}
					// made before this partition was brought back, its answer
					// never heard, and sent back by another device told of it
					if self.feed.is_made(&table, &key, &call).await? {
						outcomes.push(ChangeOutcome::Made);
						continue;
					}
					let write = match self.make(change).await? {
						Ok(write) => write,
						Err(outcome) => {
							outcomes.push(outcome);
							continue;
						}
					};
					// one never here is removed by saying so
					if matches!(write, TableWrite::Remove { .. })
						&& self.feed.entry(&table, &key).await?.is_none()
					{
						outcomes.push(ChangeOutcome::Made);
						continue;
					}
					let mark = ChangeMark {
						// a clock ahead of this one wins no merge by it
						written: Some(change.written.min(now)),
						calls: DeviceCalls::from_iter([call]),
						version: None,
						remade: (is_first
							&& change.ops.iter().any(RecordOp::is_move))
						.then(|| FeedRemade {
							table: table.clone(),
							record: key.clone(),
							call,
							ops: change
								.ops
								.iter()
								.filter(|op| op.is_move())
								.cloned()
								.collect(),
						}),
					};
					let growth = self.feed.growth(&write, &mark).await?;
					if matches!(write, TableWrite::Put { .. })
						&& growth > 0 && growth > room
					{
						outcomes.push(ChangeOutcome::Full(room.max(0) as u64));
						continue;
					}
					room -= growth;
					landing.marks.insert((table, key), mark);
					writes.push(write);
					outcomes.push(ChangeOutcome::Made);
				}
				let cursor = DeviceCursor {
					device: request.device,
					number: request.number,
					asked: asked.clone(),
					outcomes: outcomes.iter().map(Self::brief).collect(),
					seen: now,
					line,
					// said as it lands, no longer than the last there may be
					place: FeedLines::LAST,
				};
				let before = match &held {
					Some((held, _)) => held.bytes()?,
					None => 0,
				};
				if held.is_none()
					&& cursor.bytes()? > room + Self::DEVICE_ROOM as i64
				{
					bevybail!(
						"this account keeps all it may here, so no other \
						 device can be added until something is removed"
					);
				}
				landing.device = Some(DeviceLanding {
					cursor,
					precondition: Precondition::over(
						held.as_ref().map(|(_, cid)| cid),
					),
					before,
				});
				self.feed.land_marked(writes, landing).await?;
				(outcomes, request.number).xsome().xok()
			})
			.await
	}

	/// Whether `change` leaves no record, whoever has made it.
	fn is_removal(change: &DeviceChange) -> bool {
		matches!(change.ops.last(), Some(RecordOp::Delete))
	}

	/// `outcome` as it is kept for a call made again.
	fn brief(outcome: &ChangeOutcome) -> ChangeOutcome {
		match outcome {
			ChangeOutcome::Refused(reason) => ChangeOutcome::Refused(
				reason
					.chars()
					.take(Self::KEPT_REASON)
					.collect::<String>()
					.into(),
			),
			outcome => outcome.clone(),
		}
	}

	/// Whether records that came through `lines` are among those the account
	/// erased.
	async fn is_erased(&self, lines: &FeedLines) -> Result<bool> {
		let (head, _) = self.feed.head().await?;
		lines.is_any_of(&head.erased).xok()
	}

	/// Take back `lost`, records known to a device or an earlier runtime which
	/// came through `lines`, answering what became of each: each merged into
	/// what is here from the last version both came through, a removal first,
	/// for the room it makes. One the account erased since is done with too.
	pub(super) async fn take_back(
		&self,
		lost: &[RuntimeRecord],
		lines: &FeedLines,
	) -> Result<Vec<ChangeOutcome>> {
		if lost.is_empty() {
			return Vec::new().xok();
		}
		Self::check_records(
			lost.iter().map(|lost| (&lost.collection, &lost.key)),
		)?;
		if self.is_erased(lines).await? {
			return vec![ChangeOutcome::Made; lost.len()].xok();
		}
		let mut order = (0..lost.len()).collect::<Vec<_>>();
		order.sort_by_key(|index| lost[*index].record.is_some());
		ConflictRetry::default()
			.run(|| async {
				let mut outcomes = vec![ChangeOutcome::Made; lost.len()];
				let mut writes = Vec::new();
				let mut landing = Landing {
					is_measured: true,
					branch: Some(lines.clone()),
					..default()
				};
				let mut room = self.feed.spare().await?;
				for index in order.iter().copied() {
					let (write, mut mark) =
						match self.merge_back(&lost[index], lines).await? {
							Ok(Some(merged)) => merged,
							Ok(None) => continue,
							Err(outcome) => {
								outcomes[index] = outcome;
								continue;
							}
						};
					let table = write.table().name.clone();
					let key = write.key().clone();
					let mut growth = self.feed.growth(&write, &mark).await?;
					let is_known =
						self.feed.entry(&table, &key).await?.is_some();
					let is_removal = matches!(write, TableWrite::Remove { .. });
					let is_over = |growth: i64| growth > 0 && growth > room;
					// a removal always lands, and is remembered as this
					// line's own where there is no room to say whose it was
					if is_over(growth) && is_removal && is_known {
						mark.version = None;
						growth = self.feed.growth(&write, &mark).await?;
					} else if is_over(growth) {
						outcomes[index] =
							ChangeOutcome::Full(room.max(0) as u64);
						continue;
					}
					room -= growth;
					landing.marks.insert((table, key), mark);
					writes.push(write);
				}
				if !writes.is_empty() {
					self.feed.land_marked(writes, landing).await?;
				}
				outcomes.xok()
			})
			.await
	}

	/// The write making the record what it is with `lost` merged into it, and
	/// what to say of it, `lost` itself kept beside it, `None` where all of it
	/// was here already, else why it is refused.
	async fn merge_back(
		&self,
		lost: &RuntimeRecord,
		lines: &FeedLines,
	) -> Result<Result<Option<(TableWrite, ChangeMark)>, ChangeOutcome>> {
		let table = SmolStr::from(lost.collection.as_str());
		let key = TableKey::from(lost.key.as_str());
		let decl =
			match Self::decl(&self.collections, &lost.collection, &lost.key) {
				Ok(decl) => decl,
				Err(err) => return Ok(Err(Self::refused(&err))),
			};
		let entry = self.feed.entry(&table, &key).await?;
		let base = self.feed.lost_base(lost, lines, entry.as_ref()).await?;
		let held = self.feed.store().get(table.as_str(), key.clone()).await?;
		let precondition =
			Precondition::over(held.as_ref().map(StoredRow::cid));
		let row = lost.stored()?;
		let is_later = entry
			.as_ref()
			.is_none_or(|entry| lost.written > entry.written);
		let writer =
			RecordWriter::new(self.feed.store(), decl.clone(), Caller::Package);
		let current = held.clone();
		let mut is_merged = false;
		let next = match base {
			LostBase::Known => return Ok(Ok(None)),
			LostBase::Unknown if is_later => row,
			LostBase::Unknown => held,
			LostBase::Version(base) => {
				let calls = base
					.as_ref()
					.map(|base| base.calls.clone())
					.unwrap_or_default();
				let base = base
					.as_ref()
					.map(FeedVersion::stored)
					.transpose()?
					.flatten();
				let is_unchanged = base.as_ref().map(StoredRow::cid)
					== held.as_ref().map(StoredRow::cid);
				match (is_unchanged, row, held) {
					(true, row, _) | (_, row @ Some(_), None) => row,
					// changed since and removed then, so it stays
					(false, None, held) => held,
					(false, Some(row), Some(held)) => {
						let mut base = base
							.map(|row| Self::value_of(&lost.key, row))
							.transpose()?;
						// what a call made in both moved is in both, of a
						// record begun by it as much as of one there before
						for remade in self.feed.remade(&table, &key).await? {
							if lost.calls.includes(&remade.call)
								&& !calls.includes(&remade.call)
							{
								let held =
									base.take().map(|value| StoredRecord {
										key: lost.key.clone(),
										value,
										author: None,
										labels: Vec::new(),
									});
								base = writer
									.make(
										&lost.key,
										&remade.ops,
										held.as_ref(),
									)?
									.map(|made| made.value);
							}
						}
						is_merged = true;
						let merged = RecordOp::merge(
							&decl,
							base.as_ref(),
							&Self::value_of(&lost.key, row)?,
							&Self::value_of(&lost.key, held)?,
							is_later,
						)?;
						StoredRecord {
							key: lost.key.clone(),
							value: merged,
							author: None,
							labels: Vec::new(),
						}
						.into_row(&lost.collection)?
						.xsome()
					}
				}
			}
		};
		// a runtime took each of the two once, whatever its package's fields say
		// by now, so where the two make no record together the later stands
		let next = match next {
			Some(row) if is_merged => {
				let made = StoredRecord {
					key: lost.key.clone(),
					value: Self::value_of(&lost.key, row.clone())?,
					author: None,
					labels: Vec::new(),
				};
				let is_record = Self::size_of(&row)? <= Self::MAX_RECORD
					&& writer.validate(&made, Some(&made)).await.is_ok();
				match (is_record, is_later) {
					(true, _) => Some(row),
					(false, true) => lost.stored()?,
					(false, false) => current,
				}
			}
			next => next,
		};
		if let Some(row) = &next {
			let size = Self::size_of(row)?;
			if size > Self::MAX_RECORD {
				return Ok(Err(Self::refused(&Self::too_large(size))));
			}
		}
		let write = match next {
			Some(row) => TableWrite::Put {
				table: table.as_str().into(),
				row,
				precondition,
			},
			None => TableWrite::Remove {
				table: table.as_str().into(),
				key: key.clone(),
				precondition,
			},
		};
		let mark = ChangeMark {
			written: Some(lost.written.min(Timestamp::now())),
			calls: lost.calls.clone(),
			version: Some(FeedVersion {
				table,
				record: key,
				place: lost.place,
				calls: lost.calls.clone(),
				row: lost.record.clone(),
			}),
			remade: None,
		};
		Ok(Ok(Some((write, mark))))
	}

	/// Refuse a call asking more than one may, or of one record twice.
	fn check(request: &RuntimeSyncRequest) -> Result {
		Self::check_records(
			request
				.changes
				.iter()
				.map(|change| (&change.collection, &change.key)),
		)
	}

	fn check_records<'a>(
		records: impl ExactSizeIterator<Item = (&'a Nsid, &'a Rkey)>,
	) -> Result {
		if records.len() > Self::MAX_CHANGES {
			bevybail!(
				"one call changes at most {} records, and this changes {}",
				Self::MAX_CHANGES,
				records.len()
			);
		}
		let mut found = HashSet::<(&Nsid, &Rkey)>::default();
		for (collection, key) in records {
			if !found.insert((collection, key)) {
				bevybail!("one call changes `{collection}/{key}` twice");
			}
		}
		OK
	}

	/// The refusal `err` is.
	fn refused(err: &BevyError) -> ChangeOutcome {
		let reason = err.to_string();
		let reason = reason.trim().chars().take(Self::MAX_REASON);
		ChangeOutcome::Refused(reason.collect::<String>().into())
	}

	/// The write `change` makes, else why it makes none.
	async fn make(
		&self,
		change: &DeviceChange,
	) -> Result<Result<TableWrite, ChangeOutcome>> {
		let refused = |err: BevyError| Ok(Err(Self::refused(&err)));
		let DeviceChange {
			collection, key, ..
		} = change;
		let decl = match Self::decl(&self.collections, collection, key) {
			Ok(decl) => decl,
			Err(err) => return refused(err),
		};
		if let Err(err) = decl.check_key(key) {
			return refused(err);
		}
		let held = self.feed.store().get(collection.as_str(), key).await?;
		let version = held.as_ref().map(StoredRow::cid).cloned();
		let is_moves =
			!change.ops.is_empty() && change.ops.iter().all(RecordOp::is_move);
		// a move of a record removed since would begin it again as a blank one
		if version != change.saw && !(is_moves && version.is_some()) {
			return Ok(Err(ChangeOutcome::Overtaken));
		}
		let held = held.map(|row| Self::value_of(key, row)).transpose()?.map(
			|value| StoredRecord {
				key: key.clone(),
				value,
				author: None,
				labels: Vec::new(),
			},
		);
		// the account holds every verb of its own records
		let writer =
			RecordWriter::new(self.feed.store(), decl, Caller::Package);
		let made = match writer.make(key, &change.ops, held.as_ref()) {
			Ok(made) => made,
			Err(err) => return refused(err),
		};
		let precondition = match version {
			Some(cid) => Precondition::Matches(cid),
			None => Precondition::Absent,
		};
		let Some(made) = made else {
			return Ok(Ok(TableWrite::Remove {
				table: collection.as_str().into(),
				key: key.as_str().into(),
				precondition,
			}));
		};
		if let Err(err) = writer.validate(&made, held.as_ref()).await {
			return refused(err);
		}
		let size = MediaType::Json.serialize(&made)?.len();
		if size > Self::MAX_RECORD {
			return refused(Self::too_large(size));
		}
		Ok(Ok(TableWrite::Put {
			table: collection.as_str().into(),
			row: made.into_row(collection)?,
			precondition,
		}))
	}

	/// The bytes of the record `write` puts, none where it removes one.
	///
	/// ## Errors
	/// Errors where they are more than one record may be.
	pub(crate) fn check_size(write: &TableWrite) -> Result<usize> {
		let TableWrite::Put { row, .. } = write else {
			return 0.xok();
		};
		match Self::size_of(row)? {
			size if size > Self::MAX_RECORD => Err(Self::too_large(size)),
			size => size.xok(),
		}
	}

	/// How many bytes `row` is as a record.
	fn size_of(row: &StoredRow) -> Result<usize> {
		MediaType::Json.serialize(row.row())?.len().xok()
	}

	/// The refusal of a record of `size` bytes.
	pub(super) fn too_large(size: usize) -> BevyError {
		bevyhow!(
			"it is {size} bytes, and one record is at most {}",
			Self::MAX_RECORD
		)
	}

	/// The declaration a record of `collection` is checked against, a seed's
	/// mark among them.
	pub(super) fn decl(
		collections: &Collections,
		collection: &Nsid,
		key: &Rkey,
	) -> Result<CollectionDecl> {
		let kept = |collection: &Nsid| {
			collections
				.get(collection)
				.filter(|decl| decl.is_runtime_kept())
		};
		if *collection == SeededMark::COLLECTION {
			if Nsid::parse(key.as_str())
				.is_ok_and(|seeded| kept(&seeded).is_some())
			{
				return CollectionDecl::table(
					SeededMark::COLLECTION,
					RecordKeyKind::Any,
					ValueSchema::Struct(StructSchema {
						fields: vec![NamedFieldSchema::new(
							"seed",
							ValueSchema::String(default()),
						)],
						..default()
					}),
				)
				.xok();
			}
		} else if let Some(decl) = kept(collection) {
			return decl.clone().xok();
		}
		bevybail!(
			"this runtime keeps no `{collection}/{key}` for an account: its \
			 package declares it in no `<Collection kept=\"runtime\">`"
		)
	}

	/// The record `row` is, its `$type` dropped.
	pub(super) fn value_of(key: &Rkey, row: StoredRow) -> Result<Value> {
		StoredRecord::from_row(key.clone(), row.into_row().into_json_form())
			.map(|record| record.value)
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// A call is the same one whatever order a device's store gives the
	/// fields it kept back in.
	#[beet_core::test]
	fn a_call_made_again_is_the_same() {
		let call = |value: Value| RuntimeSyncRequest {
			device: Uuid::nil(),
			number: 1,
			changes: vec![DeviceChange {
				collection: nsid!("org.beet.beetmania.note"),
				key: Rkey::SELF,
				ops: vec![RecordOp::Set { value }],
				saw: None,
				written: Timestamp::from_secs(1),
			}],
			term: ActiveRuntimeRecord::FIRST,
			since: 0,
			lines: default(),
			seen: 0,
			joined: None,
			lost: Vec::new(),
		};
		let made = value!({ "title": "plant", "author": null });
		let again = value!({ "author": null, "title": "plant" });
		call(made)
			.digest()
			.unwrap()
			.xpect_eq(call(again).digest().unwrap());
	}

	/// A record a runtime lost comes back as it was, whatever its package made
	/// of the fields since, one removed and one of another type.
	#[beet_core::test]
	async fn a_record_comes_back_whatever_its_fields_are_now() {
		const NOTE: Nsid = nsid!("org.beet.beetmania.note");
		let mut decl = CollectionDecl::table(
			NOTE,
			RecordKeyKind::Any,
			ValueSchema::Struct(StructSchema {
				fields: vec![NamedFieldSchema::new(
					"title",
					ValueSchema::String(default()),
				)],
				..default()
			}),
		);
		decl.owner = Owner::User;
		decl.kept = RecordsKept::Runtime;
		let records = RuntimeRecords::new(
			TableStore::new(InMemoryTableStore::new()),
			&Collections(vec![decl]),
		);
		let term = ActiveRuntimeRecord::FIRST;
		records
			.manage(RuntimeOp::Open {
				term,
				is_copy: false,
				is_partial: true,
			})
			.await
			.unwrap();
		let lost = |key: &str, value: Value| {
			let key = Rkey::parse(key).unwrap();
			let record = StoredRecord {
				key: key.clone(),
				value,
				author: None,
				labels: Vec::new(),
			};
			RuntimeRecord {
				collection: NOTE,
				key,
				place: default(),
				written: Timestamp::from_secs(1),
				calls: default(),
				record: record
					.into_row(&NOTE)
					.unwrap()
					.into_row()
					.into_json_form()
					.xsome(),
			}
		};
		let outcomes = records
			.manage(RuntimeOp::Take {
				term,
				lines: default(),
				records: vec![
					lost("a", value!({ "title": "plant", "mood": "glad" })),
					lost("b", value!({ "title": 3 })),
				],
			})
			.await
			.unwrap()
			.outcomes;
		outcomes.xpect_eq(vec![ChangeOutcome::Made; 2]);
	}

	/// A call none of which is taken for now leaves its number to the next,
	/// though the runtime forgot its device, whose records say they were made
	/// by ones as late.
	#[beet_core::test]
	async fn a_held_call_leaves_its_number() {
		let records = |held: Option<HostRefusal>| {
			RuntimeRecords::new(
				TableStore::new(InMemoryTableStore::new()),
				&default(),
			)
			.with_held(held)
		};
		let suspended = HostRefusal::Suspended(HostSuspension {
			since: Timestamp::from_secs(1),
			reason: "a test".into(),
		});
		let request = RuntimeSyncRequest {
			device: Uuid::nil(),
			number: 6,
			changes: vec![DeviceChange {
				collection: nsid!("org.beet.beetmania.note"),
				key: Rkey::SELF,
				ops: vec![RecordOp::Set {
					value: value!({ "title": "plant" }),
				}],
				saw: None,
				written: Timestamp::from_secs(1),
			}],
			term: ActiveRuntimeRecord::FIRST,
			since: 0,
			lines: default(),
			seen: 0,
			joined: None,
			lost: Vec::new(),
		};
		for held in [HostRefusal::Unasked, suspended] {
			let reply =
				records(Some(held)).sync(request.clone()).await.unwrap();
			reply.number.xpect_eq(5);
			matches!(reply.outcomes[..], [ChangeOutcome::Held(_)]).xpect_true();
		}
	}
}
