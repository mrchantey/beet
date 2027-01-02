//! [`RuntimeSync`]: this device's copy of an account's records and the
//! runtime keeping them, brought together.
use crate::prelude::*;
use crate::store::begun_record::BegunRecord;
use beet_core::prelude::*;
use serde::Deserialize;
use serde::Serialize;

/// This device's copy of the records an account's runtime keeps
/// ([`RuntimeRecords`]) brought together with them, over the
/// [`UserTableStore`] a page reads and writes at once, whether the runtime can
/// be reached or not.
///
/// Every write here leaves a mark saying when it was made ([`edits`]). A sync
/// sends each marked record as the verbs that change what both sides last had
/// into what this device has now, and lays over the device's copy everything
/// changed there since it last asked:
///
/// - a record only the runtime's side changed takes that;
/// - one both changed is merged field by field ([`RecordOp::merge`]), the
///   later write winning only where both changed one field, and every counter
///   moved by both, then sent again;
/// - one side removed and the other changed keeps the change.
///
/// A runtime lost and restored from a copy is told what this device knows past
/// where the copy ended, so nothing a device was told of is lost with it
/// ([`RuntimeRecords`]).
///
/// Which write is the later is a record's own to say and not each field's: a
/// device's last change of it against the last the runtime made.
///
/// What it is about to send is kept until it is answered, and sent again
/// exactly as it was where no answer came, so the runtime makes it once however
/// long that takes. Two tabs of one browser share the copy and may sync at
/// once: each step lands only over the state it was worked out from.
///
/// [`edits`]: Self::edits
#[derive(Debug, Clone)]
pub struct RuntimeSync {
	/// The device's copy, which also keeps what it last synced.
	local: TableStore,
	/// The account's runtime.
	runtime: AccountRuntime,
	/// The collections the runtime keeps.
	collections: Collections,
	/// How a step another tab overtook is worked out again.
	retry: ConflictRetry,
}

/// What one [`RuntimeSync::sync`] did, each record by its table and key.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct RuntimeSyncReport {
	/// Records the runtime had changed, written here.
	pub pulled: Vec<(SmolStr, TableKey)>,
	/// Records this device changed, made there.
	pub pushed: Vec<(SmolStr, TableKey)>,
	/// Records both changed, merged.
	pub merged: Vec<(SmolStr, TableKey)>,
	/// Records the runtime refuses as this device has them, with why: kept
	/// here as they are, and sent again once they change or, where
	/// there was no room, once there is.
	pub refused: Vec<(SmolStr, TableKey, SmolStr)>,
	/// The place this device's copy came to ([`FeedLines`]), further on with
	/// each record changed there.
	pub seq: u64,
}

impl RuntimeSyncReport {
	/// Whether neither side had anything the other lacked.
	pub fn is_quiet(&self) -> bool {
		self.is_unchanged_here()
			&& self.pushed.is_empty()
			&& self.refused.is_empty()
	}

	/// Whether nothing shown on this device changed.
	pub fn is_unchanged_here(&self) -> bool {
		self.pulled.is_empty() && self.merged.is_empty()
	}
}

/// A record changed here and not yet made by the runtime.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
struct RuntimeEdit {
	/// The table.
	table: SmolStr,
	/// The record's key in it.
	record: TableKey,
	/// When it was last changed.
	written: Timestamp,
	/// The version that change left, so a mark says which change it is of.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	left: Option<Cid>,
	/// Why the runtime refuses it as it is.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	refused: Option<EditRefusal>,
}

/// Why a runtime refuses a record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct EditRefusal {
	/// The reason, as a person reads it.
	reason: SmolStr,
	/// Where it was for want of room, the bytes there were: it is sent again
	/// once there are more.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	room: Option<u64>,
	/// Whether the runtime made nobody's change of the account's: it is sent
	/// again once it does.
	#[serde(default, skip_serializing_if = "core::ops::Not::not")]
	is_held: bool,
}

impl EditRefusal {
	/// Refused for `reason` until it changes.
	fn new(reason: impl Into<SmolStr>) -> Self {
		Self {
			reason: reason.into(),
			room: None,
			is_held: false,
		}
	}

	/// Refused where only `room` bytes were left.
	fn full(room: u64) -> Self {
		Self {
			reason: format!(
				"your account may keep {room} more bytes there, which is less \
				 than it takes, so it waits on this device until you remove \
				 something"
			)
			.into(),
			room: Some(room),
			is_held: false,
		}
	}

	/// The refusal `outcome` is, `None` where it is none.
	fn of(outcome: &ChangeOutcome) -> Option<Self> {
		match outcome {
			ChangeOutcome::Full(room) => Self::full(*room).xsome(),
			ChangeOutcome::Held(reason) => Self {
				is_held: true,
				..Self::new(reason.clone())
			}
			.xsome(),
			ChangeOutcome::Refused(reason) => Self::new(reason.clone()).xsome(),
			ChangeOutcome::Made | ChangeOutcome::Overtaken => None,
		}
	}

	/// Whether what it was refused for is over, `reply` leaving more room than
	/// there was or holding nothing back any more.
	fn is_over(&self, reply: &RuntimeSyncReply) -> bool {
		self.room.is_some_and(|before| before < reply.room)
			|| (self.is_held && reply.held.is_none())
	}
}

impl RuntimeEdit {
	/// When one is said to have been changed that was here before anything
	/// marked a change.
	const FROM_BEFORE: Timestamp = Timestamp::from_secs(0);

	/// The mark of `row` of `table`, here before anything marked a change.
	fn from_before(table: SmolStr, row: &StoredRow) -> Self {
		Self {
			table,
			record: row.key().clone(),
			written: Self::FROM_BEFORE,
			left: Some(row.cid().clone()),
			refused: None,
		}
	}

	/// Whether its record was here before anything marked a change.
	fn is_from_before(&self) -> bool { self.written == Self::FROM_BEFORE }

	/// Whether its record is a seed's mark.
	fn is_mark(&self) -> bool { self.table == SeededMark::COLLECTION.as_str() }
}

impl TableStoreRow for RuntimeEdit {
	fn table_name() -> SmolStr { "runtime_edits".into() }
	fn key(&self) -> TableKey { RuntimeSync::place(&self.table, &self.record) }
}

/// Where this device has come to with the runtime, the one row of its table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
struct RuntimeCursor {
	/// The name this copy goes by, made up with it.
	device: Uuid,
	/// The number of its last call making changes.
	number: u64,
	/// The place it last saw.
	since: u64,
	/// The furthest place it was ever told of, past [`since`](Self::since)
	/// where it asks for some of it again.
	#[serde(default)]
	seen: u64,
	/// The lines of the places it was told of.
	#[serde(default)]
	lines: FeedLines,
	/// The place before the first change it made in the line it last made one
	/// in ([`RuntimeSyncRequest::joined`]).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	joined: Option<FeedPlace>,
	/// The collections it has asked after, so one a newer release declares is
	/// asked after from the start.
	collections: BTreeSet<Nsid>,
	/// What it sent under `number` and has had no answer to.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	sent: Vec<SentRecord>,
	/// The runtime last found keeping the account's records, `None` for the
	/// package's own.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	active: Option<ActiveRuntime>,
	/// The runtimes left without being asked, what each changed since yet to be
	/// taken or left ([`SettledRuntime::left`]).
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	left: Vec<SmolStr>,
	/// The runtimes the records are gone from for good, each to be told so
	/// until it hears, since one keeping them on terms has a place for them
	/// yet ([`HostOp::End`]), for [a month](RuntimeSync::GONE_FOR) at the most.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	gone: Vec<GoneRuntime>,
	/// A records service the last sign in let nobody reach, asked for by the
	/// next ([`ServiceUngranted`]).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	ungranted_host: Option<SmolStr>,
	/// Why the records can neither move nor be copied
	/// ([`AccountRuntime::stays`]).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	immovable: Option<SmolStr>,
	/// The copy at the account's PDS as this device last knew it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	copied: Option<CopiedPlace>,
	/// Whether the user wants none.
	#[serde(default, skip_serializing_if = "core::ops::Not::not")]
	is_uncopied: bool,
}

/// A runtime the account's records are gone from for good.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct GoneRuntime {
	service: SmolStr,
	/// When this device first knew.
	since: Timestamp,
}

/// How far a runtime's records were copied to the account's PDS.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct CopiedPlace {
	/// The runtime.
	runtime: ActiveRuntime,
	/// The place its copy had come to.
	place: u64,
	/// When.
	copied: Timestamp,
}

/// Where this device last found an account's records of a package kept
/// ([`RuntimeSync::kept`]).
#[derive(Debug, Clone, PartialEq)]
pub struct RuntimeKept {
	/// The runtime.
	pub active: ActiveRuntime,
	/// The records service of each left without being asked, what that changed
	/// since yet to be taken or left.
	pub left: Vec<SmolStr>,
	/// A records service the user is to sign in again to reach.
	pub ungranted_host: Option<SmolStr>,
	/// When the runtime's records were last copied to the account's PDS, as
	/// this device knows.
	pub copied: Option<Timestamp>,
	/// Whether the user wants no such copy ([`RuntimeSync::set_copied`]).
	pub is_uncopied: bool,
	/// Why they can neither move nor be copied, `None` where they can.
	pub immovable: Option<SmolStr>,
	/// Each record the runtime refuses as this device has it, with why: on
	/// this device alone for as long as it is among these.
	pub refused: Vec<(SmolStr, TableKey, SmolStr)>,
}

impl TableStoreRow for RuntimeCursor {
	fn table_name() -> SmolStr { "runtime_cursor".into() }
	fn key(&self) -> TableKey { Self::KEY.into() }
}

impl RuntimeCursor {
	const KEY: &'static str = "cursor";

	/// See [`RuntimeSync::elsewhere_in`].
	fn elsewhere(self, own: &str) -> Vec<SmolStr> {
		let mut services = self
			.active
			.map(|active| active.service)
			.into_iter()
			.chain(self.left)
			.chain(self.gone.into_iter().map(|gone| gone.service))
			.chain(self.ungranted_host)
			.filter(|service| service != own)
			.collect::<Vec<_>>();
		services.sort();
		services.dedup();
		services
	}

	/// The cursor of a copy that has seen nothing.
	fn new() -> Self {
		Self {
			device: uuid_ext::now_v7(),
			number: 0,
			since: 0,
			seen: 0,
			lines: default(),
			joined: None,
			collections: default(),
			sent: default(),
			active: None,
			left: Vec::new(),
			gone: Vec::new(),
			ungranted_host: None,
			immovable: None,
			copied: None,
			is_uncopied: false,
		}
	}

	/// Whether the call `other` makes is this one's: one of a number, sent
	/// once from a place, however its records read back.
	fn is_call(&self, other: &Self) -> bool {
		(self.device, self.number, self.since, self.sent.len())
			== (other.device, other.number, other.since, other.sent.len())
	}
}

/// Where the runtime last changed a record, beside the record as both sides
/// last had it, kept for one removed too: what a runtime lost and restored is
/// sent back ([`RuntimeSyncReply::cut`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
struct RuntimeKnown {
	/// The table.
	table: SmolStr,
	/// The record's key in it.
	record: TableKey,
	/// The place.
	place: FeedPlace,
	/// When it was changed.
	written: Timestamp,
	/// The devices' calls it is made of.
	#[serde(default, skip_serializing_if = "DeviceCalls::is_empty")]
	calls: DeviceCalls,
}

impl TableStoreRow for RuntimeKnown {
	fn table_name() -> SmolStr { "runtime_known".into() }
	fn key(&self) -> TableKey { RuntimeSync::place(&self.table, &self.record) }
}

/// One record as it was sent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct SentRecord {
	/// The change.
	change: DeviceChange,
	/// The record it makes, its row's wire form, `None` for a removal.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	row: Option<Value>,
}

/// One record of this device's copy while an answer is laid over it: each row
/// as it was read, and as it is to be.
struct LocalRecord {
	table: SmolStr,
	key: TableKey,
	read: LocalRows,
	next: LocalRows,
}

/// What this device keeps of one record.
#[derive(Default, Clone)]
struct LocalRows {
	/// The record.
	record: Option<StoredRow>,
	/// The record as both sides last had it.
	base: Option<StoredRow>,
	/// Where the runtime last changed it.
	known: Option<RuntimeKnown>,
	/// What it was begun from where both sides have none in common
	/// ([`BegunRecord`]).
	begun: Option<BegunRecord>,
	/// The mark of its change.
	edit: Option<RuntimeEdit>,
	/// What merging it let go of, none of what was read.
	lost: Vec<LostChange>,
}

impl RuntimeSync {
	/// How long what a runtime keeps may go uncopied, and so what is lost
	/// where it vanishes with every device that knew of it.
	pub(super) const COPY_EVERY: Duration = Duration::from_hours(1);

	/// The table of the device's copy keeping each record as both sides last
	/// had it, keyed `<table>/<key>`.
	pub const BASE: &'static str = "runtime_base";

	/// The sync of `local`, this device's copy, with the account's `runtime`,
	/// for each of `collections` it keeps.
	pub fn new(
		local: TableStore,
		runtime: impl Into<AccountRuntime>,
		collections: &Collections,
	) -> Self {
		Self {
			local,
			runtime: runtime.into(),
			collections: collections.runtime_kept(),
			retry: default(),
		}
	}

	/// What `from`, a copy on this device, had yet to send of `row` of
	/// `table` and what that was begun from, as the writes telling `to`,
	/// another copy, to land with the record there: a visitor's records go to
	/// whoever signs in, and so to their runtime, one from before anything
	/// marked a change among them. Nothing where `to` keeps records alone, an
	/// account's own space, which is no copy its runtime is synced with.
	///
	/// ## Errors
	/// Errors where either copy cannot be read.
	pub async fn handed_over(
		from: &TableStore,
		to: &TableStore,
		table: &str,
		row: &StoredRow,
	) -> Result<Vec<TableWrite>> {
		if to.is_records_only() {
			return Vec::new().xok();
		}
		let place = Self::place(table, row.key());
		let mut writes = Vec::new();
		let edits = from.table::<RuntimeEdit>();
		if !edits.exists(place.clone()).await?
			&& Self::is_asked_after(to, table, row.key()).await?
		{
			writes.push(edits.put_write(
				RuntimeEdit::from_before(table.into(), row),
				Precondition::Any,
			)?);
		}
		for table_kept in Self::handed_tables() {
			let row = from.get(table_kept.as_str(), place.clone()).await?;
			if let Some(row) = row {
				writes.push(TableWrite::Put {
					table: table_kept.into(),
					row,
					precondition: Precondition::Any,
				});
			}
		}
		writes.xok()
	}

	/// Whether the change `local` holds of the record at `key` of `table` is
	/// its runtime's to be told of.
	///
	/// ## Errors
	/// Errors where the copy cannot be read.
	pub async fn is_marked(
		local: &TableStore,
		table: &str,
		key: &TableKey,
	) -> Result<bool> {
		local
			.table::<RuntimeEdit>()
			.exists(Self::place(table, key))
			.await
	}

	/// Whether the copy `local` has asked its runtime after the collection the
	/// record at `key` of `table` is of, or marks the seed of, so marks its
	/// records to be sent no more.
	async fn is_asked_after(
		local: &TableStore,
		table: &str,
		key: &TableKey,
	) -> Result<bool> {
		let collection = match table == SeededMark::COLLECTION.as_str() {
			true => key.as_str(),
			false => table,
		};
		local
			.table::<RuntimeCursor>()
			.get(RuntimeCursor::KEY)
			.await?
			.is_some_and(|cursor| {
				cursor
					.collections
					.iter()
					.any(|asked| asked.as_str() == collection)
			})
			.xok()
	}

	/// The writes forgetting what [`handed_over`](Self::handed_over) tells.
	pub fn forgotten(table: &str, key: &TableKey) -> Vec<TableWrite> {
		Self::handed_tables()
			.into_iter()
			.map(|table_kept| TableWrite::Remove {
				table: table_kept.into(),
				key: Self::place(table, key),
				precondition: Precondition::Any,
			})
			.collect()
	}

	/// The tables a record's change goes to another copy with.
	fn handed_tables() -> [SmolStr; 2] {
		[RuntimeEdit::table_name(), BegunRecord::table_name()]
	}

	/// The tables of the device's copy a sync keeps for itself.
	pub fn tables() -> [SmolStr; 5] {
		[
			Self::BASE.into(),
			RuntimeKnown::table_name(),
			RuntimeEdit::table_name(),
			RuntimeCursor::table_name(),
			BegunRecord::table_name(),
		]
	}

	/// The mark each of `writes` of a record the runtime keeps lands with, so
	/// the next sync sends it.
	pub(crate) fn edits(
		local: &TableStore,
		collections: &Collections,
		writes: &[TableWrite],
	) -> Result<Vec<TableWrite>> {
		let now = Timestamp::now();
		let edits = local.table::<RuntimeEdit>();
		writes
			.iter()
			.filter(|write| {
				Self::is_kept(collections, &write.table().name, write.key())
			})
			.map(|write| {
				edits.put_write(
					RuntimeEdit {
						table: write.table().name.clone(),
						record: write.key().clone(),
						written: now,
						left: match write {
							TableWrite::Put { row, .. } => {
								Some(row.cid().clone())
							}
							TableWrite::Remove { .. } => None,
						},
						refused: None,
					},
					Precondition::Any,
				)
			})
			.collect()
	}

	/// Whether the runtime keeps the record at `key` of `table`.
	pub(crate) fn is_kept(
		collections: &Collections,
		table: &SmolStr,
		key: &TableKey,
	) -> bool {
		Nsid::parse(table)
			.and_then(|collection| {
				RuntimeRecords::decl(
					collections,
					&collection,
					&Rkey::parse(key.as_str())?,
				)
			})
			.is_ok()
	}

	/// The key of the record at `key` of `table` in the sync's own tables.
	fn place(table: &str, key: &TableKey) -> TableKey {
		format!("{table}/{key}").into()
	}

	/// Send everything changed here, and lay everything changed there over
	/// this device's copy, until neither has anything the other lacks.
	///
	/// ## Errors
	/// Errors where the runtime cannot be reached or refuses the call, what it
	/// was sent kept to be sent again, with a [`RuntimeElsewhere`] where the
	/// records are no longer kept there, and where the device's copy cannot be
	/// read or written.
	pub async fn sync(&self) -> Result<RuntimeSyncReport> {
		let active = self.active().await?;
		match self.noting(self.sync_with(&active).await).await {
			Ok(report) => report.xok(),
			Err(err) => {
				// it may have moved, which the account's space knows
				let settled = match self.settle().await {
					Ok(settled) => settled,
					Err(_) if RuntimeElsewhere::of(&err).is_none() => {
						return Err(err);
					}
					Err(err) => return Err(err),
				};
				let is_moved =
					settled != active || RuntimeElsewhere::of(&err).is_some();
				match is_moved {
					true => self.sync_with(&settled).await,
					false => Err(err),
				}
			}
		}
	}

	/// The runtime this device last found keeping the account's records.
	async fn active(&self) -> Result<ActiveRuntime> {
		self.kept().await.map(|kept| kept.active)
	}

	/// What this device last knew of where the account's records are kept.
	pub async fn kept(&self) -> Result<RuntimeKept> {
		let cursor = self
			.local
			.table::<RuntimeCursor>()
			.get(RuntimeCursor::KEY)
			.await?
			.unwrap_or_else(RuntimeCursor::new);
		RuntimeKept {
			active: cursor.active.unwrap_or_else(|| self.runtime.own()),
			left: cursor.left,
			ungranted_host: cursor
				.ungranted_host
				.filter(|service| !self.runtime.is_granted(service)),
			copied: cursor.copied.map(|copied| copied.copied),
			is_uncopied: cursor.is_uncopied,
			immovable: cursor.immovable,
			refused: self.refused().await?,
		}
		.xok()
	}

	/// Each record the runtime refuses, whichever sync it was refused in.
	async fn refused(&self) -> Result<Vec<(SmolStr, TableKey, SmolStr)>> {
		self.local
			.table::<RuntimeEdit>()
			.scan_all(default())
			.await?
			.into_iter()
			.filter(|edit| {
				Self::is_kept(&self.collections, &edit.table, &edit.record)
			})
			.filter_map(|edit| {
				Some((edit.table, edit.record, edit.refused?.reason))
			})
			.collect::<Vec<_>>()
			.xok()
	}

	/// Each records service besides the package's own this device has a use
	/// for, asked for as the account signs in.
	pub async fn elsewhere(&self) -> Result<Vec<SmolStr>> {
		Self::elsewhere_in(&self.local, &self.runtime.own().service).await
	}

	/// Each records service besides `own`, the package's, that the device
	/// keeping an account's records in `tables` has a use for
	/// ([`elsewhere`](Self::elsewhere)), known before the account is signed
	/// in.
	///
	/// ## Errors
	/// Errors where `tables` cannot be read.
	pub async fn elsewhere_in(
		tables: &TableStore,
		own: &str,
	) -> Result<Vec<SmolStr>> {
		tables
			.table::<RuntimeCursor>()
			.get(RuntimeCursor::KEY)
			.await?
			.map(|cursor| cursor.elsewhere(own))
			.unwrap_or_default()
			.xok()
	}

	/// Keep what `change` makes of the cursor.
	async fn change_cursor(
		&self,
		change: impl Fn(&mut RuntimeCursor),
	) -> Result {
		let cursors = self.local.table::<RuntimeCursor>();
		self.retry
			.run(|| async {
				let held = cursors.get_with_cid(RuntimeCursor::KEY).await?;
				let precondition =
					Precondition::over(held.as_ref().map(|(_, cid)| cid));
				let held =
					held.map_or_else(RuntimeCursor::new, |(cursor, _)| cursor);
				let mut next = held.clone();
				change(&mut next);
				if next == held {
					return OK;
				}
				cursors.put_if(next, precondition).await.map(|_| ())
			})
			.await
	}

	/// `called`, what a runtime answered, a service the sign in let nobody
	/// reach remembered for the next.
	async fn noting<T>(&self, called: Result<T>) -> Result<T> {
		if let Err(err) = &called
			&& let Some(ServiceUngranted(service)) = ServiceUngranted::of(err)
		{
			self.change_cursor(|cursor| {
				cursor.ungranted_host = Some(service.clone());
			})
			.await?;
		}
		called
	}

	/// Copy what the runtime keeps to the account's PDS
	/// ([`AccountRuntime::copy`]) where it is due: records changed since the
	/// last, no more than once in [`Self::COPY_EVERY`]. A runtime left alone
	/// changes only as its devices say, so the device changing them copies
	/// them.
	///
	/// ## Errors
	/// Errors where either cannot be reached.
	pub async fn copy_due(&self) -> Result {
		let Some(cursor) = self
			.local
			.table::<RuntimeCursor>()
			.get(RuntimeCursor::KEY)
			.await?
			.filter(|cursor| {
				cursor.since > 0
					&& !cursor.is_uncopied
					&& cursor.immovable.is_none()
					&& self.runtime.immovable().is_none()
			})
		else {
			return OK;
		};
		let runtime = cursor.active.unwrap_or_else(|| self.runtime.own());
		let is_due = cursor.copied.is_none_or(|copied| {
			copied.runtime != runtime
				|| (copied.place < cursor.since
					&& copied.copied + Self::COPY_EVERY <= Timestamp::now())
		});
		if !is_due {
			return OK;
		}
		let Some(place) = self.runtime.copy(&runtime).await? else {
			return OK;
		};
		let copied = CopiedPlace {
			place,
			copied: Timestamp::now(),
			runtime,
		};
		self.change_cursor(|cursor| cursor.copied = Some(copied.clone()))
			.await
	}

	/// Have the records copied to the account's PDS from here on, or no more
	/// and what was copied removed ([`AccountRuntime::set_copied`]). Each other
	/// device goes by it as it next [settles](Self::settle).
	///
	/// ## Errors
	/// Errors as that does.
	pub async fn set_copied(&self, is_copied: bool) -> Result {
		self.noting(self.runtime.set_copied(is_copied).await)
			.await?;
		self.settle().await?;
		match is_copied {
			true => self.copy_due().await,
			false => OK,
		}
	}

	/// Move the account's records to the runtime at `service`
	/// ([`AccountRuntime::move_to`]) and keep to it from here.
	///
	/// ## Errors
	/// Errors as that does, with a [`RuntimeUnreached`] where the one keeping
	/// them does not answer, and with a [`ServiceUngranted`] where the sign in
	/// lets the package reach no such service, for the next to ask.
	pub async fn move_to(&self, service: &str) -> Result<ActiveRuntime> {
		// what this device alone knows goes with the rest, or follows, and what
		// the next changed as it was left may be here already
		if let Err(err) = self.sync().await {
			debug!("moving records this device has yet to send: {err}");
		}
		if self.kept().await?.left.iter().any(|left| left == service) {
			self.late().await?;
		}
		self.moving(service, self.runtime.move_to(service).await)
			.await
	}

	/// Move the account's records to the runtime at `service` from the last
	/// copy at its PDS ([`AccountRuntime::move_from_copy`]) and keep to it from
	/// here.
	///
	/// ## Errors
	/// Errors as [`move_to`](Self::move_to) does.
	pub async fn move_from_copy(&self, service: &str) -> Result<ActiveRuntime> {
		self.moving(service, self.runtime.move_from_copy(service).await)
			.await
	}

	/// Keep to the runtime at `service`, where `moved` says the records went
	/// there. One this sign in reached is not asked for by the next.
	async fn moving(
		&self,
		service: &str,
		moved: Result<SettledRuntime>,
	) -> Result<ActiveRuntime> {
		let moved = self.noting(moved).await;
		let is_ungranted = moved
			.as_ref()
			.is_err_and(|err| ServiceUngranted::of(err).is_some());
		if !is_ungranted {
			self.change_cursor(|cursor| {
				if cursor.ungranted_host.as_deref() == Some(service) {
					cursor.ungranted_host = None;
				}
			})
			.await?;
		}
		moved?;
		self.settle().await
	}

	/// What a runtime left by [`move_from_copy`](Self::move_from_copy) changed
	/// past the copy ([`AccountRuntime::late`]) and this device has no copy
	/// of.
	///
	/// ## Errors
	/// Errors where the account's PDS cannot be reached.
	pub async fn late(&self) -> Result<Vec<RuntimeRecord>> {
		self.late_apart().await.map(|late| {
			late.into_iter().flat_map(|(_, records)| records).collect()
		})
	}

	/// Each runtime with changes made late, and those of them this device has
	/// no copy of: where it has one of each, so does the runtime keeping them
	/// now, and they are asked about no more.
	async fn late_apart(
		&self,
	) -> Result<Vec<(LateRuntime, Vec<RuntimeRecord>)>> {
		let mut apart = Vec::new();
		if self.runtime.immovable().is_some() {
			return apart.xok();
		}
		for late in self.noting(self.runtime.late().await).await? {
			let mut records = Vec::new();
			for record in &late.changes.records {
				let place = Self::place(
					record.collection.as_str(),
					&record.key.as_str().into(),
				);
				let base = self.local.get(Self::BASE, place.clone()).await?;
				let row = record.stored()?;
				// one removed is known only to a device that was told of it
				let is_told = row.is_some()
					|| self
						.local
						.table::<RuntimeKnown>()
						.get(place)
						.await?
						.is_some();
				if !is_told || Self::cid(&base) != Self::cid(&row) {
					records.push(record.clone());
				}
			}
			match records.is_empty() {
				true => self.runtime.finish_late(&[late]).await?,
				false => apart.push((late, records)),
			}
		}
		apart.xok()
	}

	/// Say what becomes of `asked`, what was changed late
	/// ([`late`](Self::late)): merged in and brought here where `is_taken`,
	/// else forgotten. Answers why any of it was refused, each kept apart
	/// still, as is what came since it was asked about.
	///
	/// ## Errors
	/// Errors where the account's PDS or its runtime cannot be reached.
	pub async fn answer_late(
		&self,
		asked: &[RuntimeRecord],
		is_taken: bool,
	) -> Result<Vec<SmolStr>> {
		if !is_taken {
			let left = self
				.late_apart()
				.await?
				.into_iter()
				.filter(|(_, records)| {
					records.iter().all(|record| asked.contains(record))
				})
				.map(|(late, _)| late)
				.collect::<Vec<_>>();
			self.runtime.finish_late(&left).await?;
			self.settle().await?;
			return Vec::new().xok();
		}
		let mut reasons = self
			.noting(self.runtime.take_late().await)
			.await?
			.iter()
			.filter_map(|(_, outcome)| EditRefusal::of(outcome))
			.map(|refusal| refusal.reason)
			.collect::<Vec<_>>();
		reasons.sort();
		reasons.dedup();
		self.settle().await?;
		self.sync().await?;
		reasons.xok()
	}

	/// Find which runtime keeps the account's records
	/// ([`AccountRuntime::settle`]) and keep to it from here. Where a move is
	/// not finished, or the sign in reaches it not, the one the account's
	/// space names is kept to all the same, and no other is told anything.
	///
	/// ## Errors
	/// Errors where the account's PDS or a runtime cannot be reached.
	pub async fn settle(&self) -> Result<ActiveRuntime> {
		let known = self.active().await?;
		let settled = self.runtime.settle_after(&known).await;
		let settled = self.noting(settled).await;
		let stays = self.runtime.immovable();
		let named = match &settled {
			// nothing said where they are, so they are where they were
			_ if stays.is_some() => None,
			Ok(settled) => settled.clone().xsome(),
			Err(_) => self.runtime.named().await.ok(),
		};
		self.change_cursor(|cursor| {
			cursor.immovable = stays.clone();
			let Some(SettledRuntime {
				active,
				left,
				is_uncopied,
			}) = &named
			else {
				return;
			};
			cursor.is_uncopied = *is_uncopied;
			if cursor.is_uncopied {
				cursor.copied = None;
			}
			let own = self.runtime.own();
			let before = cursor.active.take().unwrap_or_else(|| own.clone());
			cursor.active = (*active != own).then(|| active.clone());
			let was_left = core::mem::replace(&mut cursor.left, left.clone());
			for gone in [before.service].into_iter().chain(was_left) {
				if !cursor.gone.iter().any(|known| known.service == gone) {
					cursor.gone.push(GoneRuntime {
						service: gone,
						since: Timestamp::now(),
					});
				}
			}
			// one keeping them again, or that may have some of its own still
			cursor.gone.retain(|gone| {
				gone.service != active.service
					&& !cursor.left.contains(&gone.service)
					&& gone.since + Self::GONE_FOR > Timestamp::now()
			});
			// it was reached, and is asked for as the one keeping them
			if settled.is_ok()
				&& cursor.ungranted_host.as_ref() == Some(&active.service)
			{
				cursor.ungranted_host = None;
			}
		})
		.await?;
		settled?;
		self.leave_gone().await?;
		self.active().await
	}

	/// How long one is told, that may have gone itself.
	const GONE_FOR: Duration = Duration::from_hours(30 * 24);
	/// How long each is waited for.
	const GONE_WITHIN: Duration = Duration::from_secs(5);

	/// Tell each runtime the records are gone from that they are kept
	/// elsewhere, so one keeping them on terms has what is left of them removed
	/// and its place free. One that does not answer is told as this next
	/// settles.
	async fn leave_gone(&self) -> Result {
		let cursor = self
			.local
			.table::<RuntimeCursor>()
			.get(RuntimeCursor::KEY)
			.await?
			.filter(|cursor| !cursor.gone.is_empty());
		let Some(cursor) = cursor else {
			return OK;
		};
		let term = cursor
			.active
			.unwrap_or_else(|| self.runtime.own())
			.term
			.xsome();
		let asks = cursor.gone.into_iter().map(async |gone| {
			let service = gone.service;
			let ask = RuntimeOp::Host(HostOp::End { moved: term });
			// nobody is asked to sign in again for it
			let told = async_ext::timeout(
				Self::GONE_WITHIN,
				self.runtime.manage(&service, ask),
			)
			.await
			.unwrap_or_else(|_| Err(bevyhow!("it does not answer")));
			match told {
				Ok(_) => service.xsome(),
				Err(err) => {
					debug!(
						"`{service}` keeps a place for records gone from it: \
						 {err}"
					);
					None
				}
			}
		});
		let told = async_ext::join_all(asks)
			.await
			.into_iter()
			.flatten()
			.collect::<Vec<_>>();
		self.change_cursor(|cursor| {
			cursor.gone.retain(|gone| !told.contains(&gone.service));
		})
		.await
	}

	/// See [`sync`](Self::sync), with the runtime at `active`.
	async fn sync_with(
		&self,
		active: &ActiveRuntime,
	) -> Result<RuntimeSyncReport> {
		let client = self.runtime.client(active);
		let mut report = RuntimeSyncReport::default();
		let (mut more, mut is_pulled) = (false, false);
		let mut cuts = 0;
		for _ in 0..Self::MOST_CALLS {
			let (cursor, settled) = self
				.retry
				.run(|| async { self.send(!more, is_pulled).await })
				.await?;
			report.extend(settled);
			let reply = client
				.sync_records(&RuntimeSyncRequest {
					term: active.term,
					device: cursor.device,
					number: cursor.number,
					changes: cursor
						.sent
						.iter()
						.map(|sent| sent.change.clone())
						.collect(),
					since: cursor.since,
					lines: cursor.lines.clone(),
					seen: cursor.seen,
					joined: cursor.joined,
					lost: Vec::new(),
				})
				.await?;
			if let Some(standing) = reply.elsewhere {
				return Err(RuntimeElsewhere { standing }.into());
			}
			reply.check()?;
			if reply.is_erased {
				cuts += 1;
				if cuts > Self::MOST_CUTS {
					bevybail!(
						"the runtime says these records are erased, however \
						 often this device removes them"
					);
				}
				report.pulled.extend(self.forget().await?);
				(more, is_pulled) = (false, false);
				continue;
			}
			if let Some(cut) = reply.cut {
				cuts += 1;
				if cuts > Self::MOST_CUTS {
					bevybail!(
						"the runtime loses what it is told as it is told it"
					);
				}
				// what it lost may be that it closed for another
				if self.settle().await? != *active {
					return Err(RuntimeElsewhere {
						standing: RuntimeStanding {
							term: active.term,
							state: RuntimeState::Closed { is_whole: false },
						},
					}
					.into());
				}
				self.send_back(
					(active, &client),
					(&cursor, cut, reply.lines),
					&mut report,
				)
				.await?;
				// asked again from there, what was sent and never answered
				// sent once more
				(more, is_pulled) = (true, false);
				continue;
			}
			self.retry
				.run(|| async { self.land(&cursor, &reply).await })
				.await?
				.xmap(|landed| report.extend(landed));
			more = reply.more;
			is_pulled = !more;
			report.seq = reply.seq;
			if !more && !self.is_pending().await? {
				return report.xok();
			}
		}
		bevybail!("the runtime answers without end")
	}

	/// The most calls one sync makes, for a runtime answering without end.
	const MOST_CALLS: usize = 100_000;
	/// The most times it is told in one that the runtime lost something.
	const MOST_CUTS: usize = 8;

	/// Ask the runtime keeping the account's records about what it does while
	/// the account's devices are off ([`BackgroundOp`]).
	///
	/// ## Errors
	/// Errors where it cannot be reached, or answers for nothing of the kind.
	pub async fn background(
		&self,
		ask: BackgroundOp,
	) -> Result<BackgroundStanding> {
		let active = self.active().await?;
		self.noting(
			self.runtime
				.client(&active)
				.manage_runtime(&RuntimeOp::Background(ask))
				.await,
		)
		.await?
		.background
		.ok_or_else(|| {
			bevyhow!(
				"`{}` says nothing of what it does while an account's devices \
				 are off",
				active.service
			)
		})
	}

	/// Ask the runtime keeping the account's records, or the one at `service`,
	/// whether it does and on what terms ([`HostOp`]), `None` for one keeping
	/// them for anybody.
	///
	/// ## Errors
	/// Errors where it cannot be reached or refuses, ie as it takes nobody new.
	pub async fn host(
		&self,
		service: Option<&str>,
		ask: HostOp,
	) -> Result<Option<HostStanding>> {
		let active = self.active().await?;
		let service = match service {
			Some(service) => service.into(),
			None => active.service,
		};
		let ask = match ask {
			HostOp::Begin { agreed, .. } => HostOp::Begin {
				agreed,
				term: active.term.xsome(),
			},
			ask => ask,
		};
		let asked = self.runtime.manage(&service, RuntimeOp::Host(ask));
		self.noting(asked.await).await?.host.xok()
	}

	/// Have the runtime at `service` keep the account's records on its terms
	/// before they move there, `agreed` those its person read and agreed to.
	///
	/// ## Errors
	/// Errors with a [`HostUnasked`] saying the terms where they have yet to,
	/// and where it would take none of them now, before any runtime is told of
	/// a move.
	pub async fn ask_host(
		&self,
		service: &str,
		agreed: Option<&str>,
	) -> Result {
		self.runtime.find(service).await?;
		let standing = self.host(Some(service), HostOp::Describe).await?;
		let Some(standing) = standing else {
			return OK;
		};
		let taken = standing.takes(service);
		match (agreed, &taken) {
			(Some(agreed), Err(err)) if err.is::<HostUnasked>() => {
				// so what it is told of where they are is as they are
				if let Err(err) = self.settle().await {
					debug!("asked by what this device last knew: {err}");
				}
				self.host(Some(service), HostOp::begin(agreed))
					.await
					.map(|_| ())
			}
			_ => taken,
		}
	}

	/// Erase every record the runtime keeps for the account, everywhere they
	/// are kept ([`AccountRuntime::erase`]), and this device's own. Answers the
	/// records service of each earlier runtime that could not be told.
	///
	/// A runtime that lost what it kept has it back from this device first, so
	/// it knows what was erased and no device brings that back.
	///
	/// ## Errors
	/// Errors where the runtime keeping them or the account's PDS cannot be
	/// reached, and where one that lost them was not told of them again.
	pub async fn erase(&self) -> Result<Vec<SmolStr>> {
		if let Err(err) = self.sync().await {
			let active = self.active().await?;
			let reply = self
				.runtime
				.client(&active)
				.manage_runtime(&RuntimeOp::Describe)
				.await?;
			// one too full to take anything more is erased all the same, and
			// one that lost everything would not know what was erased
			if reply.standing.state == RuntimeState::Empty {
				return Err(err);
			}
			debug!("erasing what was not synced first: {err}");
		}
		let unreached = self.noting(self.runtime.erase().await).await?;
		self.sync().await?;
		unreached.xok()
	}

	/// Remove each record the runtime told this device of or was told by it,
	/// the account having erased them, and begin again as one that knows
	/// nothing: a record it never sent is sent then as a new one. Answers those
	/// removed.
	async fn forget(&self) -> Result<Vec<(SmolStr, TableKey)>> {
		let mut removed = Vec::new();
		let known = self
			.local
			.table::<RuntimeKnown>()
			.scan_all(default())
			.await?;
		let kept = LostChanges::new(self.local.clone());
		let lost = kept.list().await?;
		for known in known {
			let is_shown = self
				.retry
				.run(|| async {
					let mut record = self
						.read(known.table.clone(), known.record.clone())
						.await?;
					let is_shown = record.read.record.is_some();
					record.next = default();
					let mut writes = self.writes(record)?;
					writes.extend(
						lost.iter()
							.filter(|lost| {
								lost.table == known.table
									&& lost.record == known.record
							})
							.map(|lost| kept.forgotten(lost)),
					);
					self.local.apply(writes).await?;
					is_shown.xok()
				})
				.await?;
			if is_shown {
				removed.push((known.table, known.record));
			}
		}
		// last, so one stopped before is told the same again
		self.change_cursor(|cursor| {
			*cursor = RuntimeCursor {
				active: cursor.active.take(),
				left: core::mem::take(&mut cursor.left),
				gone: core::mem::take(&mut cursor.gone),
				ungranted_host: cursor.ungranted_host.take(),
				immovable: cursor.immovable.take(),
				..RuntimeCursor::new()
			};
		})
		.await?;
		removed.xok()
	}

	/// Send back what this device knows past `cut`, the place a runtime lost
	/// and restored came back to, then go on from there.
	async fn send_back(
		&self,
		(active, client): (&ActiveRuntime, &RecordsClient),
		(cursor, cut, mut lines): (&RuntimeCursor, u64, FeedLines),
		report: &mut RuntimeSyncReport,
	) -> Result {
		let mut known = self
			.local
			.table::<RuntimeKnown>()
			.scan_all(default())
			.await?;
		known.retain(|known| {
			known.place.seq > cut
				&& Self::is_kept(&self.collections, &known.table, &known.record)
		});
		known.sort_by_key(|known| known.place.seq);
		let mut lost = Vec::with_capacity(known.len());
		for known in known {
			let base = self
				.local
				.get(Self::BASE, Self::place(&known.table, &known.record))
				.await?;
			lost.push(RuntimeRecord {
				collection: Nsid::parse(&known.table)?,
				key: Rkey::parse(known.record.as_str())?,
				place: known.place,
				written: known.written,
				calls: known.calls,
				record: base.map(|row| row.into_row().into_json_form()),
			});
		}
		for lost in RuntimeRecord::batches(lost)? {
			let request = RuntimeSyncRequest {
				term: active.term,
				device: cursor.device,
				number: cursor.number,
				changes: Vec::new(),
				since: cursor.since,
				lines: cursor.lines.clone(),
				seen: cursor.seen,
				joined: cursor.joined,
				lost,
			};
			let reply = client.sync_records(&request).await?;
			if let Some(standing) = reply.elsewhere {
				return Err(RuntimeElsewhere { standing }.into());
			}
			lines = reply.lines;
			if reply.cut.is_none() || reply.outcomes.len() != request.lost.len()
			{
				bevybail!(
					"the runtime said it lost what this device knows, and \
					 answers for {} of the {} records it was sent back",
					reply.outcomes.len(),
					request.lost.len()
				);
			}
			for (lost, outcome) in request.lost.iter().zip(&reply.outcomes) {
				self.retry
					.run(|| async { self.unmake(lost, outcome).await })
					.await?
					.xmap(|refused| report.refused.extend(refused));
			}
		}
		// what is asked again tells this device what became of it all
		let cursors = self.local.table::<RuntimeCursor>();
		self.retry
			.run(|| async {
				let Some((held, cid)) = cursors
					.get_with_cid(RuntimeCursor::KEY)
					.await?
					.filter(|(held, _)| {
						(held.seen, &held.lines) == (cursor.seen, &cursor.lines)
					})
				else {
					// another tab did as much
					return OK;
				};
				let next = RuntimeCursor {
					since: held.since.min(cut),
					seen: cut,
					lines: lines.clone(),
					..held
				};
				cursors
					.put_if(next, Precondition::Matches(cid))
					.await
					.map(|_| ())
			})
			.await
	}

	/// Make `lost`, which the runtime no longer has and refuses to take back
	/// for `outcome`, this device's own change again, none where it did take
	/// it.
	async fn unmake(
		&self,
		lost: &RuntimeRecord,
		outcome: &ChangeOutcome,
	) -> Result<Option<(SmolStr, TableKey, SmolStr)>> {
		let Some(refusal) = EditRefusal::of(outcome) else {
			return Ok(None);
		};
		let table = SmolStr::from(lost.collection.as_str());
		let mut record =
			self.read(table.clone(), lost.key.as_str().into()).await?;
		record.next.base = None;
		record.next.known = None;
		record.next.edit = record.next.record.as_ref().map(|row| {
			let mut edit = RuntimeEdit::from_before(table.clone(), row);
			edit.written = lost.written;
			edit.refused = Some(refusal.clone());
			edit
		});
		self.local.apply(self.writes(record)?).await?;
		Ok(Some((table, lost.key.as_str().into(), refusal.reason)))
	}

	/// Whether a change made here waits to be sent.
	async fn is_pending(&self) -> Result<bool> {
		self.edits_waiting().await.map(|edits| !edits.is_empty())
	}

	/// The changes made here to send, each seed's mark after its records, so
	/// one the runtime has says it was given every record of the seed. One the
	/// runtime refused, or that it keeps the collection of no longer, waits,
	/// as does the mark of a collection with a record refused.
	async fn edits_waiting(&self) -> Result<Vec<RuntimeEdit>> {
		let mut edits = self
			.local
			.table::<RuntimeEdit>()
			.scan_all(default())
			.await?;
		let refused = edits
			.iter()
			.filter(|edit| edit.refused.is_some())
			.map(|edit| edit.table.clone())
			.collect::<BTreeSet<_>>();
		edits.retain(|edit| {
			edit.refused.is_none()
				&& !(edit.is_mark() && refused.contains(edit.record.as_str()))
				&& Self::is_kept(&self.collections, &edit.table, &edit.record)
		});
		edits.sort_by_key(RuntimeEdit::is_mark);
		edits.xok()
	}

	/// The call to make now: the last again where no answer came to it, else
	/// one of what changed here since where `is_sending`, kept before it is
	/// made, with the records found removed there as it was made and those too
	/// large to send. A device given a seed, or new to a collection, asks what
	/// the runtime has before it says what it holds, unless that `is_pulled`.
	async fn send(
		&self,
		is_sending: bool,
		is_pulled: bool,
	) -> Result<(RuntimeCursor, RuntimeSyncReport)> {
		let cursors = self.local.table::<RuntimeCursor>();
		let held = cursors.get_with_cid(RuntimeCursor::KEY).await?;
		let precondition = match &held {
			Some((_, cid)) => Precondition::Matches(cid.clone()),
			None => Precondition::Absent,
		};
		let mut cursor = match held {
			Some((cursor, _)) => cursor,
			None => RuntimeCursor::new(),
		};
		let mut report = RuntimeSyncReport::default();
		if !cursor.sent.is_empty() {
			return (cursor, report).xok();
		}
		let mut writes = self.begin(&mut cursor).await?;
		let is_told = is_pulled
			|| (cursor.since > 0
				&& !self
					.edits_waiting()
					.await?
					.iter()
					.any(RuntimeEdit::is_mark));
		if is_sending && is_told && writes.is_empty() {
			let (sent, settled);
			(sent, settled, report) = self.changes().await?;
			if !sent.is_empty() {
				cursor.number += 1;
				cursor.sent = sent;
			}
			writes.extend(settled);
		}
		if writes.is_empty()
			&& cursor.sent.is_empty()
			&& precondition != Precondition::Absent
		{
			return (cursor, report).xok();
		}
		writes.push(cursors.put_write(cursor.clone(), precondition)?);
		self.local.apply(writes).await?;
		(cursor, report).xok()
	}

	/// Ask after each collection `cursor` has not before from the start, what
	/// this device already holds of it, ie from before the runtime kept it,
	/// marked to be sent.
	async fn begin(
		&self,
		cursor: &mut RuntimeCursor,
	) -> Result<Vec<TableWrite>> {
		let edits = self.local.table::<RuntimeEdit>();
		let mut writes = Vec::new();
		for decl in &self.collections.0 {
			if !cursor.collections.insert(decl.name.clone()) {
				continue;
			}
			cursor.since = 0;
			let table = SmolStr::from(decl.name.as_str());
			let mark = self
				.local
				.get(SeededMark::COLLECTION.as_str(), decl.name.as_str())
				.await?
				.map(|row| (SeededMark::COLLECTION.as_str().into(), row));
			let held = self
				.local
				.scan_all(table.as_str(), default())
				.await?
				.into_iter()
				.map(|row| (table.clone(), row));
			for (table, row) in held.chain(mark) {
				let place = Self::place(&table, row.key());
				// one kept in the user's space until now began, on each of
				// their devices, as that last had it
				if let Some(space) =
					self.local.get(LayerSync::BASE, place.clone()).await?
				{
					writes.push(self.local.table().put_write(
						BegunRecord {
							is_user_made: true,
							..BegunRecord::new(
								table.clone(),
								row.key().clone(),
								space.into_row(),
							)
						},
						Precondition::Any,
					)?);
				}
				if edits.exists(place).await? {
					continue;
				}
				writes.push(edits.put_write(
					RuntimeEdit::from_before(table, &row),
					Precondition::Absent,
				)?);
			}
		}
		writes.xok()
	}

	/// The next of what changed here to send, the writes settling each mark
	/// of a record that says nothing new or is too large to send, and what
	/// those did: each record removed here since it was there, and each
	/// refused.
	async fn changes(
		&self,
	) -> Result<(Vec<SentRecord>, Vec<TableWrite>, RuntimeSyncReport)> {
		let edits = self.local.table::<RuntimeEdit>();
		let (mut sent, mut settled) = (Vec::new(), Vec::new());
		let mut report = RuntimeSyncReport::default();
		let mut refused = BTreeSet::new();
		let mut bytes = 0;
		for edit in self.edits_waiting().await? {
			if sent.len() == RuntimeRecords::MAX_CHANGES {
				break;
			}
			// a mark is sent once every record of its collection was taken
			if edit.is_mark()
				&& (refused.contains(edit.record.as_str())
					|| sent.iter().any(|sent: &SentRecord| {
						sent.change.collection.as_str() == edit.record.as_str()
					})) {
				continue;
			}
			let rows = self.rows(&edit.table, &edit.record).await?;
			if self.is_removed_there(&edit, &rows).await? {
				report
					.pulled
					.push((edit.table.clone(), edit.record.clone()));
				settled.extend(self.writes(LocalRecord {
					table: edit.table,
					key: edit.record,
					next: LocalRows {
						known: rows.known.clone(),
						..default()
					},
					read: rows,
				})?);
				continue;
			}
			let ops = self.ops(&edit, &rows)?;
			let mark = Precondition::Matches(
				edits.stored(edit.clone())?.cid().clone(),
			);
			if ops.is_empty() {
				settled.push(edits.remove_write(
					Self::place(&edit.table, &edit.record),
					mark,
				));
				continue;
			}
			let change = SentRecord {
				change: DeviceChange {
					collection: Nsid::parse(&edit.table)?,
					key: Rkey::parse(edit.record.as_str())?,
					ops,
					saw: rows.base.as_ref().map(|row| row.cid().clone()),
					written: edit.written,
				},
				row: rows.record.map(|row| row.into_row().into_json_form()),
			};
			let size = MediaType::Json.serialize(&change.change)?.len();
			if size > RuntimeRecords::MAX_RECORD {
				refused.insert(edit.table.clone());
				let refusal = EditRefusal::new(
					RuntimeRecords::too_large(size).to_string().trim(),
				);
				report.refused.push((
					edit.table.clone(),
					edit.record.clone(),
					refusal.reason.clone(),
				));
				settled.push(edits.put_write(
					RuntimeEdit {
						refused: Some(refusal),
						..edit
					},
					mark,
				)?);
				continue;
			}
			bytes += size;
			if !sent.is_empty() && bytes > RuntimeRecords::SEND_BYTES {
				break;
			}
			sent.push(change);
		}
		(sent, settled, report).xok()
	}

	/// Whether the record `edit` marks, held as its collection's seed gave it
	/// to every device alike, is one another device removed: the runtime was
	/// given the whole seed and has it no longer.
	async fn is_removed_there(
		&self,
		edit: &RuntimeEdit,
		rows: &LocalRows,
	) -> Result<bool> {
		let begun = rows
			.begun
			.as_ref()
			.filter(|begun| !begun.is_user_made)
			.map(BegunRecord::stored)
			.transpose()?;
		if rows.base.is_some()
			|| begun.is_none()
			|| Self::cid(&rows.record) != Self::cid(&begun)
		{
			return Ok(false);
		}
		let mark = TableKey::from(edit.table.as_str());
		self.local
			.get(
				Self::BASE,
				Self::place(SeededMark::COLLECTION.as_str(), &mark),
			)
			.await?
			.is_some()
			.xok()
	}

	/// The verbs making the record as both sides last had it the one here.
	fn ops(
		&self,
		edit: &RuntimeEdit,
		rows: &LocalRows,
	) -> Result<Vec<RecordOp>> {
		let (decl, rkey) = self.decl(&edit.table, &edit.record)?;
		let base = Self::value(&rkey, rows.base.as_ref())?;
		let record = Self::value(&rkey, rows.record.as_ref())?;
		let mut ops = RecordOp::diff(&decl, base.as_ref(), record.as_ref())?;
		// one kept as its default says nothing of its fields, and is there all
		// the same; and one not begun here moves its counters from what
		// another device may have sent already, so is made only where none is
		if rows.base.is_none()
			&& rows.record.is_some()
			&& ops.iter().all(RecordOp::is_move)
			&& (ops.is_empty() || rows.begun.is_some() || edit.is_from_before())
		{
			ops.insert(0, RecordOp::Set {
				value: Value::Map(default()),
			});
		}
		ops.xok()
	}

	fn decl(
		&self,
		table: &SmolStr,
		key: &TableKey,
	) -> Result<(CollectionDecl, Rkey)> {
		let key = Rkey::parse(key.as_str())?;
		let decl = RuntimeRecords::decl(
			&self.collections,
			&Nsid::parse(table)?,
			&key,
		)?;
		(decl, key).xok()
	}

	fn value(key: &Rkey, row: Option<&StoredRow>) -> Result<Option<Value>> {
		row.map(|row| RuntimeRecords::value_of(key, row.clone()))
			.transpose()
	}

	/// What this device keeps of the record at `key` of `table`.
	async fn rows(&self, table: &SmolStr, key: &TableKey) -> Result<LocalRows> {
		let place = Self::place(table, key);
		LocalRows {
			record: self.local.get(table.as_str(), key.clone()).await?,
			base: self
				.local
				.get(Self::BASE, place.clone())
				.await?
				.map(|row| StoredRow::new(key.clone(), row.into_row()))
				.transpose()?,
			known: self
				.local
				.table::<RuntimeKnown>()
				.get(place.clone())
				.await?,
			begun: self.local.table::<BegunRecord>().get(place.clone()).await?,
			edit: self.local.table::<RuntimeEdit>().get(place).await?,
		}
		.xok()
	}

	/// Lay `reply`, the answer to the call `sent`, over the device's copy,
	/// every record of it and the place it comes to as one.
	async fn land(
		&self,
		sent: &RuntimeCursor,
		reply: &RuntimeSyncReply,
	) -> Result<RuntimeSyncReport> {
		let mut report = RuntimeSyncReport::default();
		let cursors = self.local.table::<RuntimeCursor>();
		let held = cursors.get_with_cid(RuntimeCursor::KEY).await?;
		let Some((held, cid)) = held.filter(|(held, _)| held.is_call(sent))
		else {
			// another tab has landed this or a later one
			return report.xok();
		};
		if reply.outcomes.len() != sent.sent.len() {
			bevybail!(
				"the runtime was sent {} changes and answered for {}",
				sent.sent.len(),
				reply.outcomes.len()
			);
		}
		let mut records = Vec::<LocalRecord>::new();
		for (sent, outcome) in sent.sent.iter().zip(&reply.outcomes) {
			let change = &sent.change;
			let table = SmolStr::from(change.collection.as_str());
			let key = TableKey::from(change.key.as_str());
			let place = (table.clone(), key.clone());
			let mut record = self.read(table, key).await?;
			match outcome {
				ChangeOutcome::Made => {
					// what it is there now, and its place, are among those
					// answered
					record.next.base =
						Self::row_of(&change.key, sent.row.as_ref())?;
					if Self::cid(&record.next.base)
						== Self::cid(&record.next.record)
					{
						record.next.edit = None;
					}
					report.pushed.push(place);
				}
				ChangeOutcome::Overtaken => {}
				ChangeOutcome::Full(_)
				| ChangeOutcome::Held(_)
				| ChangeOutcome::Refused(_) => {
					let Some(refusal) = EditRefusal::of(outcome) else {
						continue;
					};
					report.refused.push((
						place.0,
						place.1,
						refusal.reason.clone(),
					));
					// unless it was changed since
					if let Some(edit) = &mut record.next.edit
						&& edit.written == change.written
					{
						edit.refused = Some(refusal);
					}
				}
			}
			records.push(record);
		}
		for upstream in &reply.records {
			let table = SmolStr::from(upstream.collection.as_str());
			let key = TableKey::from(upstream.key.as_str());
			// one a newer release declares, asked after once this one does
			if !Self::is_kept(&self.collections, &table, &key) {
				continue;
			}
			let row = Self::row_of(&upstream.key, upstream.record.as_ref())?;
			let idx = match records
				.iter()
				.position(|record| record.table == table && record.key == key)
			{
				Some(idx) => idx,
				None => {
					records.push(self.read(table.clone(), key.clone()).await?);
					records.len() - 1
				}
			};
			records[idx].next.known = Some(RuntimeKnown {
				table,
				record: key,
				place: upstream.place,
				written: upstream.written,
				calls: upstream.calls.clone(),
			});
			self.lay(&mut records[idx], row, upstream.written, &mut report)?;
		}
		self.make_room(&mut records, &reply).await?;
		let mut writes = Vec::new();
		for record in records {
			writes.extend(self.writes(record)?);
		}
		// a change made as this device is still catching up is told of ahead of
		// what came before it
		let told = reply.records.iter().map(|record| record.place.seq);
		let next = RuntimeCursor {
			since: reply.seq,
			seen: told.fold(held.seen.max(reply.seq), u64::max),
			joined: Self::joined(&held, reply).or(held.joined),
			lines: reply.lines.clone(),
			number: reply.number,
			sent: default(),
			..held.clone()
		};
		if writes.is_empty() && next == held {
			return report.xok();
		}
		writes.push(cursors.put_write(next, Precondition::Matches(cid))?);
		self.local.apply(writes).await?;
		report.xok()
	}

	/// The place before the first of the changes `reply` says were made of
	/// those `cursor` sent, where they are this device's first in their line.
	fn joined(
		cursor: &RuntimeCursor,
		reply: &RuntimeSyncReply,
	) -> Option<FeedPlace> {
		cursor
			.sent
			.iter()
			.zip(&reply.outcomes)
			.filter(|(_, outcome)| **outcome == ChangeOutcome::Made)
			.filter_map(|(sent, _)| {
				reply.records.iter().find(|record| {
					record.collection == sent.change.collection
						&& record.key == sent.change.key
				})
			})
			.map(|record| record.place)
			.filter(|place| {
				reply.lines.last().is_some_and(|line| line.id == place.line)
					&& cursor
						.joined
						.is_none_or(|joined| joined.line != place.line)
			})
			.min_by_key(|place| place.seq)
			.map(|place| FeedPlace {
				seq: place.seq.saturating_sub(1),
				..place
			})
	}

	/// Send again each record refused where there was less than `room`, those
	/// not among `records` joining them.
	async fn make_room(
		&self,
		records: &mut Vec<LocalRecord>,
		reply: &RuntimeSyncReply,
	) -> Result {
		let is_over = |edit: &RuntimeEdit| {
			edit.refused
				.as_ref()
				.is_some_and(|refusal| refusal.is_over(reply))
		};
		let edits = self.local.table::<RuntimeEdit>();
		for edit in edits.scan_all(default()).await? {
			let is_read = records.iter().any(|record| {
				record.table == edit.table && record.key == edit.record
			});
			if is_over(&edit) && !is_read {
				records.push(self.read(edit.table, edit.record).await?);
			}
		}
		for edit in records
			.iter_mut()
			.filter_map(|record| record.next.edit.as_mut())
			.filter(|edit| is_over(edit))
		{
			edit.refused = None;
		}
		OK
	}

	async fn read(&self, table: SmolStr, key: TableKey) -> Result<LocalRecord> {
		let read = self.rows(&table, &key).await?;
		LocalRecord {
			table,
			key,
			next: read.clone(),
			read,
		}
		.xok()
	}

	/// Lay `upstream`, the record as the runtime has it since `written`, over
	/// `record`.
	fn lay(
		&self,
		record: &mut LocalRecord,
		upstream: Option<StoredRow>,
		written: Timestamp,
		report: &mut RuntimeSyncReport,
	) -> Result {
		let place = (record.table.clone(), record.key.clone());
		let next = &mut record.next;
		let is_new = Self::cid(&upstream) != Self::cid(&next.base);
		let is_same = Self::cid(&upstream) == Self::cid(&next.record);
		let base = core::mem::replace(&mut next.base, upstream.clone());
		let Some(edit) = &mut next.edit else {
			if !is_same {
				next.record = upstream;
				report.pulled.push(place);
			}
			return OK;
		};
		if !is_new {
			if is_same {
				next.edit = None;
			}
			return OK;
		}
		match (&next.record, &upstream) {
			(None, None) => {
				next.edit = None;
				return OK;
			}
			// removed there and changed here, so made again, of what it was
			(Some(local), None) => {
				next.lost.extend(LostChange::of(
					&place.0,
					&place.1,
					false,
					None,
					base.as_ref(),
					None,
					Some(local),
				)?);
				if let Some(base) = base {
					next.begun = Some(BegunRecord::new(
						place.0.clone(),
						place.1.clone(),
						base.into_row(),
					));
				}
			}
			// removed here, and there as every device was given it
			(None, Some(there))
				if base.is_none()
					&& next
						.begun
						.as_ref()
						.map(BegunRecord::stored)
						.transpose()?
						.is_some_and(|begun| begun.cid() == there.cid()) =>
			{
				return OK;
			}
			// changed there and removed here, so it stays
			(None, _) => {
				next.lost.extend(LostChange::of(
					&place.0,
					&place.1,
					true,
					None,
					base.as_ref(),
					None,
					upstream.as_ref(),
				)?);
				next.record = upstream;
				next.edit = None;
			}
			(Some(local), Some(there)) => {
				let base = match (base, &next.begun) {
					(None, Some(begun)) => Some(StoredRow::new(
						place.1.clone(),
						begun.row.clone(),
					)?),
					(base, _) => base,
				};
				// two copies of one record, from before either was told of
				if is_same && base.is_none() && edit.is_from_before() {
					next.edit = None;
					return OK;
				}
				let (decl, key) = self.decl(&place.0, &place.1)?;
				let merged = RecordOp::merge(
					&decl,
					Self::value(&key, base.as_ref())?.as_ref(),
					&RuntimeRecords::value_of(&key, local.clone())?,
					&RuntimeRecords::value_of(&key, there.clone())?,
					edit.written > written,
				)?;
				let merged = StoredRecord {
					key,
					value: merged,
					author: None,
					labels: Vec::new(),
				}
				.into_row(&Nsid::parse(&place.0)?)?;
				for (is_here, side) in [(true, local), (false, there)] {
					next.lost.extend(LostChange::of(
						&place.0,
						&place.1,
						is_here,
						Some(&decl),
						base.as_ref(),
						Some(side),
						Some(&merged),
					)?);
				}
				// what it was refused for may be mended by the other's change
				edit.refused = None;
				edit.left = Some(merged.cid().clone());
				let is_quiet = is_same && merged.cid() == there.cid();
				if merged.cid() == there.cid() {
					next.edit = None;
				}
				next.record = Some(merged);
				if is_quiet {
					return OK;
				}
			}
		}
		report.merged.push(place);
		OK
	}

	/// The writes making `record` what it is to be, each over what was read.
	fn writes(&self, record: LocalRecord) -> Result<Vec<TableWrite>> {
		let LocalRecord {
			table,
			key,
			read,
			next,
		} = record;
		let place = Self::place(&table, &key);
		let write = |table: SmolStr,
		             key: TableKey,
		             read: Option<StoredRow>,
		             next: Option<StoredRow>| {
			let precondition = Precondition::over(Self::cid(&read));
			match (Self::cid(&read) == Self::cid(&next), next) {
				(true, _) => None,
				(false, Some(row)) => Some(TableWrite::Put {
					table: table.into(),
					row,
					precondition,
				}),
				(false, None) => Some(TableWrite::Remove {
					table: table.into(),
					key,
					precondition,
				}),
			}
		};
		let based = |row: Option<StoredRow>| {
			row.map(|row| StoredRow::new(place.clone(), row.into_row()))
				.transpose()
		};
		let edits = self.local.table::<RuntimeEdit>();
		let marked = |edit: Option<RuntimeEdit>| {
			edit.map(|edit| edits.stored(edit)).transpose()
		};
		let knowns = self.local.table::<RuntimeKnown>();
		let known = |known: Option<RuntimeKnown>| {
			known.map(|known| knowns.stored(known)).transpose()
		};
		let begins = self.local.table::<BegunRecord>();
		let begun = |begun: Option<BegunRecord>| {
			begun.map(|begun| begins.stored(begun)).transpose()
		};
		// one both sides have begins anew only once removed
		let next_begun = next.begun.filter(|_| next.base.is_none());
		let kept = LostChanges::new(self.local.clone());
		let lost = next
			.lost
			.into_iter()
			.map(|lost| kept.kept(lost))
			.collect::<Result<Vec<_>>>()?;
		[
			write(table, key, read.record, next.record),
			write(
				Self::BASE.into(),
				place.clone(),
				based(read.base)?,
				based(next.base)?,
			),
			write(
				RuntimeEdit::table_name(),
				place.clone(),
				marked(read.edit)?,
				marked(next.edit)?,
			),
			write(
				RuntimeKnown::table_name(),
				place.clone(),
				known(read.known)?,
				known(next.known)?,
			),
			write(
				BegunRecord::table_name(),
				place.clone(),
				begun(read.begun)?,
				begun(next_begun)?,
			),
		]
		.into_iter()
		.flatten()
		.chain(lost)
		.collect::<Vec<_>>()
		.xok()
	}

	fn cid(row: &Option<StoredRow>) -> Option<&Cid> {
		row.as_ref().map(StoredRow::cid)
	}

	fn row_of(key: &Rkey, row: Option<&Value>) -> Result<Option<StoredRow>> {
		row.map(|row| {
			StoredRow::new(key.as_str(), Row::from_json_form(row.clone())?)
		})
		.transpose()
	}
}

impl RuntimeSyncReport {
	/// This report with what the next call of the same sync did.
	fn extend(&mut self, next: Self) {
		self.pulled.extend(next.pulled);
		self.pushed.extend(next.pushed);
		self.merged.extend(next.merged);
		self.refused.extend(next.refused);
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use alloc::sync::Arc;
	use core::sync::atomic::AtomicBool;
	use core::sync::atomic::AtomicU32;
	use core::sync::atomic::Ordering;
	use std::sync::Mutex;

	const NOTE: Nsid = nsid!("org.beet.beetmania.note");
	const KEY: &str = "3lf2a7kq3xc2a";

	/// A note of a title and whether it is done, counting its visits.
	fn notes() -> CollectionDecl {
		let field = |name: &str, schema: ValueSchema| {
			NamedFieldSchema::new(name, schema).with_on_missing(OnMissing::Zero)
		};
		let mut decl = CollectionDecl::table(
			NOTE,
			RecordKeyKind::Tid,
			ValueSchema::Struct(StructSchema {
				fields: vec![
					field("title", ValueSchema::String(default())),
					field("done", ValueSchema::Bool(default())),
					field("visits", ValueSchema::I64(default())),
				],
				..default()
			}),
		);
		decl.owner = Owner::User;
		decl.kept = RecordsKept::Runtime;
		let nobody = || Some(vec![Grantee::Nobody]);
		decl.grants.fields.insert("visits".into(), FieldGrants {
			set: None,
			increment: nobody(),
			decrement: nobody(),
		});
		decl
	}

	const BEET: Nsid = nsid!("org.beet.beetmania.beet");

	/// A beet weighed and scanned, what json alone has no exact form for.
	fn beets() -> CollectionDecl {
		let mut decl = CollectionDecl::table(
			BEET,
			RecordKeyKind::Tid,
			ValueSchema::Struct(StructSchema {
				fields: vec![
					NamedFieldSchema::new(
						"weight",
						ValueSchema::F64(default()),
					),
					NamedFieldSchema::new(
						"scan",
						ValueSchema::Bytes(default()),
					),
				],
				..default()
			}),
		);
		decl.owner = Owner::User;
		decl.kept = RecordsKept::Runtime;
		decl
	}

	fn collections() -> Collections { Collections(vec![notes(), beets()]) }

	fn tables() -> TableStore { TableStore::new(InMemoryTableStore::new()) }

	fn id(key: &str) -> RecordId {
		RecordId::named(NOTE, Rkey::parse(key).unwrap())
	}

	/// An account's runtime, and how its answers fail to arrive.
	#[derive(Clone)]
	struct Runtime {
		records: RuntimeRecords,
		/// Whether the next answer is lost after the call was made.
		is_losing: Arc<AtomicBool>,
		calls: Arc<AtomicU32>,
		/// What comes before the call of a number, counted from the first.
		before: Arc<Mutex<Option<(u32, SendBoxedFuture<()>)>>>,
	}

	impl Runtime {
		fn new() -> Self { Self::over(tables()) }

		/// One of an account that may keep `bytes`.
		fn holding(bytes: u64) -> Self {
			let mut runtime = Self::new();
			runtime.records = runtime.records.with_limit(bytes);
			runtime
		}

		fn over(tables: TableStore) -> Self {
			Self {
				records: RuntimeRecords::new(tables, &collections()),
				is_losing: default(),
				calls: default(),
				before: default(),
			}
		}

		fn client(&self) -> RecordsClient {
			let runtime = self.clone();
			RecordsClient::new("runtime:test", move |request: Request| {
				let runtime = runtime.clone();
				Box::pin(async move {
					let call = runtime.calls.fetch_add(1, Ordering::SeqCst);
					let before = runtime
						.before
						.lock()
						.unwrap()
						.take_if(|(number, _)| *number == call);
					if let Some((_, before)) = before {
						before.await;
					}
					let bytes = request.into_parts().1.into_bytes().await?;
					let reply = runtime
						.records
						.sync(MediaType::Json.deserialize(&bytes)?)
						.await?;
					if runtime.is_losing.swap(false, Ordering::SeqCst) {
						bevybail!("the connection dropped");
					}
					Response::with_json(&reply)
				})
			})
		}

		/// A device of the account's, holding nothing yet.
		fn device(&self) -> Device {
			Device(
				Records::user(tables())
					.with_collections(&collections())
					.with_runtime(self.client()),
			)
		}

		/// [`device`](Self::device) of a release whose seed holds one note.
		fn seeded(&self) -> Device {
			let seed = value!({ (KEY): (note("plant", false, 0)) });
			let Device(records) = self.device();
			Device(
				records
					.with_seed(&NOTE, Seed::new("bafyseed", seed).unwrap())
					.unwrap(),
			)
		}

		/// The record at `key` here.
		async fn held(&self, key: &str) -> Option<Value> {
			let key = Rkey::parse(key).unwrap();
			self.records
				.store()
				.get(NOTE.as_str(), &key)
				.await
				.unwrap()
				.map(|row| RuntimeRecords::value_of(&key, row).unwrap())
		}
	}

	#[derive(Clone)]
	struct Device(Records);

	impl Device {
		async fn change(&self, op: RecordOp) {
			self.0.change(&id(KEY), vec![op]).await.unwrap();
		}
		async fn set(&self, value: Value) {
			self.change(RecordOp::Set { value }).await;
		}
		async fn sync(&self) -> RuntimeSyncReport {
			self.0.sync_runtime().await.unwrap()
		}
		async fn held(&self) -> Option<Value> {
			self.0.stored(&id(KEY)).await.unwrap()
		}
	}

	fn note(title: &str, done: bool, visits: i64) -> Value {
		value!({ "title": title, "done": done, "visits": visits })
	}

	/// A float and bytes are the same on both sides, a whole float a float
	/// still, so nothing moves again.
	#[beet_core::test]
	async fn carries_floats_and_bytes_exactly() {
		let runtime = Runtime::new();
		let (laptop, phone) = (runtime.device(), runtime.device());
		let beet = RecordId::named(BEET, Rkey::parse(KEY).unwrap());
		let value = |weight: f64| {
			value!({
				"weight": weight,
				"scan": (Value::Bytes(vec![0, 159, 146, 150].into())),
			})
		};
		let change = async |device: &Device, op: RecordOp| {
			device.0.change(&beet, vec![op]).await.unwrap();
		};
		change(&laptop, RecordOp::Create { value: value(2.0) }).await;
		laptop.sync().await.pushed.len().xpect_eq(1);
		phone.sync().await.pulled.len().xpect_eq(1);
		phone
			.0
			.stored(&beet)
			.await
			.unwrap()
			.xpect_eq(Some(value(2.0)));
		let set = value!({ "weight": 0.1 });
		change(&phone, RecordOp::Set { value: set }).await;
		phone.sync().await.pushed.len().xpect_eq(1);
		laptop.sync().await.pulled.len().xpect_eq(1);
		laptop
			.0
			.stored(&beet)
			.await
			.unwrap()
			.xpect_eq(Some(value(0.1)));
		for device in [&laptop, &phone] {
			device.sync().await.is_quiet().xpect_true();
		}
	}

	/// A runtime's provider vanishes and another restores a copy older than
	/// what its devices were told: what each knows is there again and counted
	/// once, whichever comes back first, with a change made since kept and one
	/// whose answer was never heard made once.
	#[beet_core::test]
	async fn a_restored_runtime_is_told_what_it_lost() {
		let tables_kept = tables();
		let runtime = Runtime::over(tables_kept.clone());
		let (laptop, phone) = (runtime.device(), runtime.device());
		let second = id("3lf2a7kq3xc2b");
		laptop
			.change(RecordOp::Create {
				value: value!({ "title": "plant" }),
			})
			.await;
		laptop.change(RecordOp::increment("visits")).await;
		laptop.sync().await;
		phone.sync().await;
		let copy = tables();
		TableCopy::new(tables_kept, copy.clone())
			.run()
			.await
			.unwrap();

		// what the copy lacks: two counts, a record begun and another's title
		laptop.change(RecordOp::increment("visits")).await;
		laptop
			.0
			.change(&second, vec![RecordOp::Create {
				value: value!({ "title": "water" }),
			}])
			.await
			.unwrap();
		laptop.sync().await;
		// the phone is told of a count its own device never heard was made
		runtime.is_losing.store(true, Ordering::SeqCst);
		laptop.change(RecordOp::increment("visits")).await;
		laptop.0.sync_runtime().await.unwrap_err();
		phone.sync().await;
		phone.held().await.xpect_eq(Some(note("plant", false, 3)));

		let restored = Runtime::over(copy);
		restored.records.feed().begin_line().await.unwrap();
		let [laptop, phone] = [laptop, phone].map(|device| {
			Device(device.0.clone().with_runtime(restored.client()))
		});
		// a device new to it changes the record before either is back
		let tablet = restored.device();
		tablet.sync().await;
		tablet.held().await.xpect_eq(Some(note("plant", false, 1)));
		tablet.set(value!({ "done": true })).await;
		tablet.change(RecordOp::increment("visits")).await;
		tablet.sync().await;
		phone.sync().await;
		laptop.sync().await;
		phone.sync().await;
		tablet.sync().await;
		let merged = Some(note("plant", true, 4));
		restored.held(KEY).await.xpect_eq(merged.clone());
		for device in [&laptop, &phone, &tablet] {
			device.held().await.xpect_eq(merged.clone());
			device
				.0
				.stored(&second)
				.await
				.unwrap()
				.xpect_eq(Some(note("water", false, 0)));
			device.sync().await.is_quiet().xpect_true();
		}
	}

	/// A copy of what `runtime` keeps, going on as another's after a vanished
	/// one.
	async fn copied(runtime: &Runtime) -> Runtime {
		let copy = tables();
		TableCopy::new(runtime.records.feed().tables().clone(), copy.clone())
			.run()
			.await
			.unwrap();
		let copied = Runtime::over(copy);
		copied.records.feed().begin_line().await.unwrap();
		copied
	}

	/// This device, its account's runtime `runtime` from here.
	fn follow(device: Device, runtime: &Runtime) -> Device {
		Device(device.0.clone().with_runtime(runtime.client()))
	}

	/// Two runtimes go on from one copy, each changing the same record before
	/// a device that followed one comes to the other: neither's change is
	/// taken for the other's, though both count their places alike.
	#[beet_core::test]
	async fn two_runtimes_from_one_copy_are_told_apart() {
		let runtime = Runtime::new();
		let (laptop, phone) = (runtime.device(), runtime.device());
		laptop
			.change(RecordOp::Create {
				value: value!({ "title": "plant" }),
			})
			.await;
		laptop.sync().await;
		phone.sync().await;
		let (first, second) = (copied(&runtime).await, copied(&runtime).await);
		let laptop = follow(laptop, &first);
		laptop.sync().await;
		laptop.change(RecordOp::increment("visits")).await;
		laptop.set(value!({ "title": "water" })).await;
		laptop.sync().await;
		let phone = follow(phone, &second);
		phone.sync().await;
		phone.change(RecordOp::increment("visits")).await;
		phone.set(value!({ "done": true })).await;
		phone.sync().await;

		let laptop = follow(laptop, &second);
		laptop.sync().await;
		phone.sync().await;
		let merged = Some(note("water", true, 2));
		for device in [&laptop, &phone] {
			device.held().await.xpect_eq(merged.clone());
			device.sync().await.is_quiet().xpect_true();
		}
		second.held(KEY).await.xpect_eq(merged);
	}

	/// A call made by a runtime since lost, its answer never heard, counts
	/// once though made again before the device it was told to comes back, and
	/// what that one knew of others' is kept.
	#[beet_core::test]
	async fn a_call_made_in_both_counts_once() {
		let runtime = Runtime::new();
		let devices = [runtime.device(), runtime.device(), runtime.device()];
		let [laptop, phone, tablet] = &devices;
		laptop
			.change(RecordOp::Create {
				value: value!({ "title": "plant" }),
			})
			.await;
		for device in &devices {
			device.sync().await;
		}
		let next = copied(&runtime).await;
		runtime.is_losing.store(true, Ordering::SeqCst);
		laptop.change(RecordOp::increment("visits")).await;
		laptop.0.sync_runtime().await.unwrap_err();
		tablet.change(RecordOp::increment("visits")).await;
		tablet.sync().await;
		phone.sync().await;
		phone.held().await.xpect_eq(Some(note("plant", false, 2)));

		let [laptop, phone, tablet] =
			devices.map(|device| follow(device, &next));
		for device in [&laptop, &phone, &tablet, &laptop, &phone] {
			device.sync().await;
		}
		for device in [&laptop, &phone, &tablet] {
			device.held().await.xpect_eq(Some(note("plant", false, 2)));
		}
	}

	/// A call made just before a runtime lost everything it had, and told of to
	/// another device, counts once whichever of them comes back first.
	#[beet_core::test]
	async fn a_call_made_before_all_was_lost_counts_once() {
		for is_first in [true, false] {
			let runtime = Runtime::new();
			let devices = [runtime.device(), runtime.device()];
			let [laptop, phone] = &devices;
			laptop
				.change(RecordOp::Create {
					value: value!({ "title": "plant" }),
				})
				.await;
			laptop.sync().await;
			phone.sync().await;
			runtime.is_losing.store(true, Ordering::SeqCst);
			laptop.change(RecordOp::increment("visits")).await;
			laptop.0.sync_runtime().await.unwrap_err();
			phone.sync().await;

			let begun = Runtime::new();
			let mut devices = devices.map(|device| follow(device, &begun));
			if !is_first {
				devices.reverse();
			}
			for device in devices.iter().chain(&devices) {
				device.sync().await;
			}
			for device in &devices {
				device.held().await.xpect_eq(Some(note("plant", false, 1)));
			}
		}
	}

	/// Nor does a second runtime lost make a call count twice, its device
	/// having made another since.
	#[beet_core::test]
	async fn a_call_made_in_three_counts_once() {
		let runtime = Runtime::new();
		let devices = [runtime.device(), runtime.device()];
		let [laptop, phone] = &devices;
		laptop
			.change(RecordOp::Create {
				value: value!({ "title": "plant" }),
			})
			.await;
		laptop.sync().await;
		phone.sync().await;
		let second = copied(&runtime).await;
		runtime.is_losing.store(true, Ordering::SeqCst);
		laptop.change(RecordOp::increment("visits")).await;
		laptop.0.sync_runtime().await.unwrap_err();
		phone.sync().await;
		let [laptop, phone] = devices;
		let laptop = follow(laptop, &second);
		laptop.sync().await;
		let third = copied(&second).await;
		let (laptop, phone) = (follow(laptop, &third), follow(phone, &third));
		laptop.change(RecordOp::increment("visits")).await;
		for device in [&laptop, &phone, &laptop] {
			device.sync().await;
		}
		for device in [&laptop, &phone] {
			device.held().await.xpect_eq(Some(note("plant", false, 2)));
		}
	}

	/// A runtime whose disk was put back as it was, saying so to nobody, finds
	/// it out from a device that went on calling it, and is told what it lost
	/// though others changed as much since.
	#[beet_core::test]
	async fn a_disk_put_back_is_found_out() {
		let runtime = Runtime::new();
		let devices = [runtime.device(), runtime.device()];
		let [laptop, phone] = &devices;
		laptop
			.change(RecordOp::Create {
				value: value!({ "title": "plant" }),
			})
			.await;
		laptop.sync().await;
		phone.sync().await;
		let before = tables();
		TableCopy::new(runtime.records.feed().tables().clone(), before.clone())
			.run()
			.await
			.unwrap();
		laptop.change(RecordOp::increment("visits")).await;
		laptop.sync().await;

		let restored = Runtime::over(before);
		let [laptop, phone] = devices.map(|device| follow(device, &restored));
		let second = id("3lf2a7kq3xc2b");
		for title in ["one", "two", "three"] {
			let value = value!({ "title": title });
			phone
				.0
				.change(&second, vec![RecordOp::Set { value }])
				.await
				.unwrap();
			phone.sync().await;
		}
		laptop.change(RecordOp::increment("visits")).await;
		for device in [&laptop, &phone, &laptop] {
			device.sync().await;
		}
		for device in [&laptop, &phone] {
			device.held().await.xpect_eq(Some(note("plant", false, 2)));
			device
				.0
				.stored(&second)
				.await
				.unwrap()
				.xpect_eq(Some(note("three", false, 0)));
		}
	}

	/// An account cannot be made to keep more by devices without end, nor a
	/// runtime by lists without end.
	#[beet_core::test]
	async fn what_is_beside_the_records_is_bounded() {
		let runtime = Runtime::holding(1_000);
		let unknown = "org.beet.beetmania.".to_string() + &"a".repeat(60);
		let changes = (0..RuntimeRecords::MAX_CHANGES)
			.map(|index| DeviceChange {
				collection: Nsid::parse(&unknown).unwrap(),
				key: Rkey::parse(&format!("key{index}")).unwrap(),
				ops: vec![RecordOp::Delete],
				saw: None,
				written: Timestamp::now(),
			})
			.collect::<Vec<_>>();
		let mut refused = None;
		for _ in 0..1_000 {
			let request = RuntimeSyncRequest {
				term: 1,
				device: uuid_ext::now_v7(),
				number: 1,
				changes: changes.clone(),
				since: 0,
				lines: default(),
				seen: 0,
				joined: None,
				lost: Vec::new(),
			};
			if let Err(err) = runtime.records.sync(request).await {
				refused = Some(err);
				break;
			}
		}
		refused
			.unwrap()
			.to_string()
			.xpect_contains("no other device can be added");
		let lines = |count: usize| {
			let line = FeedLine {
				id: Tid::now(),
				start: 0,
				end: None,
			};
			let lines = MediaType::Json.serialize(&vec![line; count]).unwrap();
			MediaType::Json.deserialize::<FeedLines>(&lines)
		};
		lines(64).unwrap();
		lines(65).unwrap_err();
	}

	/// A change made by a call that had yet to tell its device of all there
	/// was before it is known to be lost with the runtime, and told again.
	#[beet_core::test]
	async fn a_change_sent_while_catching_up_is_not_lost() {
		let runtime = Runtime::new();
		let (laptop, phone) = (runtime.device(), runtime.device());
		laptop.set(note("plant", false, 0)).await;
		laptop.sync().await;
		let mut key = Tid::now();
		for number in 0..RuntimeRecords::PAGE + 5 {
			key = Tid::after(key);
			let value = value!({ "title": (number.to_string()) });
			phone
				.0
				.change(&id(&key.to_string()), vec![RecordOp::Create { value }])
				.await
				.unwrap();
		}
		phone.sync().await;
		let copy = copied(&runtime).await;
		laptop.set(note("water", false, 0)).await;
		// it is cut off once its change is made and a page is answered
		let calls = runtime.calls.load(Ordering::SeqCst);
		runtime.before.lock().unwrap().replace((calls + 1, {
			let runtime = runtime.clone();
			Box::pin(async move {
				runtime.is_losing.store(true, Ordering::SeqCst);
			})
		}));
		laptop.0.sync_runtime().await.unwrap_err();
		runtime
			.held(KEY)
			.await
			.xpect_eq(Some(note("water", false, 0)));

		let laptop = follow(laptop, &copy);
		laptop.sync().await;
		laptop.held().await.xpect_eq(Some(note("water", false, 0)));
		copy.held(KEY).await.xpect_eq(Some(note("water", false, 0)));
	}

	/// A record begun with a count in the same call counts it once where that
	/// call is made again by a runtime brought back, its answer never heard,
	/// and another device was told of it.
	#[beet_core::test]
	async fn a_record_begun_counted_counts_once() {
		let runtime = Runtime::new();
		let devices = [runtime.device(), runtime.device()];
		let [laptop, phone] = &devices;
		let value = value!({ "title": "water" });
		laptop
			.0
			.change(&id("3lf2a7kq3xc2b"), vec![RecordOp::Create { value }])
			.await
			.unwrap();
		laptop.sync().await;
		let copy = copied(&runtime).await;
		laptop
			.change(RecordOp::Create {
				value: value!({ "title": "plant" }),
			})
			.await;
		laptop.change(RecordOp::increment("visits")).await;
		runtime.is_losing.store(true, Ordering::SeqCst);
		laptop.0.sync_runtime().await.unwrap_err();
		phone.sync().await;
		phone.held().await.xpect_eq(Some(note("plant", false, 1)));

		let [laptop, phone] = devices.map(|device| follow(device, &copy));
		for device in [&laptop, &phone, &laptop] {
			device.sync().await;
		}
		for device in [&laptop, &phone] {
			device.held().await.xpect_eq(Some(note("plant", false, 1)));
		}
		copy.held(KEY).await.xpect_eq(Some(note("plant", false, 1)));
	}

	/// A disk put back as it was before a device's first call is found out by
	/// that device's next, though others changed as much since.
	#[beet_core::test]
	async fn a_disk_put_back_before_a_device_came_is_found_out() {
		let runtime = Runtime::new();
		let devices = [runtime.device(), runtime.device()];
		let [laptop, phone] = &devices;
		laptop.set(note("plant", false, 0)).await;
		laptop.sync().await;
		let before = tables();
		TableCopy::new(runtime.records.feed().tables().clone(), before.clone())
			.run()
			.await
			.unwrap();
		let second = id("3lf2a7kq3xc2b");
		let begin = async |device: &Device, id: &RecordId, title: &str| {
			let value = value!({ "title": title });
			device
				.0
				.change(id, vec![RecordOp::Create { value }])
				.await
				.unwrap();
			device.sync().await;
		};
		begin(phone, &second, "water").await;

		let restored = Runtime::over(before);
		let [laptop, phone] = devices.map(|device| follow(device, &restored));
		let third = id("3lf2a7kq3xc2c");
		begin(&laptop, &third, "weed").await;
		phone.change(RecordOp::increment("visits")).await;
		for device in [&phone, &laptop] {
			device.sync().await;
		}
		for device in [&laptop, &phone] {
			device.held().await.xpect_eq(Some(note("plant", false, 1)));
			for (id, title) in [(&second, "water"), (&third, "weed")] {
				device
					.0
					.stored(id)
					.await
					.unwrap()
					.xpect_eq(Some(note(title, false, 0)));
			}
			device.sync().await.is_quiet().xpect_true();
		}
	}

	/// What a device knows that a runtime brought back has no room for is kept
	/// on the device, which goes on syncing the rest.
	#[beet_core::test]
	async fn what_does_not_fit_is_kept_here() {
		let runtime = Runtime::new();
		let device = runtime.device();
		device.set(note(&"a".repeat(3_000), false, 0)).await;
		let second = id("3lf2a7kq3xc2b");
		let value = value!({ "title": "water" });
		device
			.0
			.change(&second, vec![RecordOp::Create { value }])
			.await
			.unwrap();
		device.sync().await;
		let small = Runtime::holding(2_500);
		let device = follow(device, &small);
		device.sync().await.refused.len().xpect_eq(1);
		small.held(KEY).await.xpect_none();
		small.held("3lf2a7kq3xc2b").await.xpect_some();
		device.held().await.xpect_some();
		device.set(note("short", false, 0)).await;
		device.sync().await.refused.xpect_empty();
		small.held(KEY).await.xpect_some();
	}

	/// A change of a record this device last saw at another version than the
	/// runtime has, which no place tells it of, is merged rather than asked
	/// for ever.
	#[beet_core::test]
	async fn a_change_overtaken_is_told_what_by() {
		let runtime = Runtime::new();
		let device = runtime.device();
		device.set(note("plant", false, 0)).await;
		device.sync().await;
		// changed beneath the feed, as a disk brought back would be
		let row = StoredRecord {
			key: Rkey::parse(KEY).unwrap(),
			value: note("water", false, 0),
			author: None,
			labels: Vec::new(),
		}
		.into_row(&NOTE)
		.unwrap();
		runtime
			.records
			.feed()
			.tables()
			.put(NOTE.as_str(), row, Precondition::Any)
			.await
			.unwrap();
		device.set(value!({ "done": true })).await;
		device.sync().await;
		device.held().await.xpect_eq(Some(note("water", true, 0)));
		runtime
			.held(KEY)
			.await
			.xpect_eq(Some(note("water", true, 0)));
	}

	/// What is kept beside a record, and each device's own row, count towards
	/// what an account may keep.
	#[beet_core::test]
	async fn everything_kept_is_counted() {
		let runtime = Runtime::new();
		let device = runtime.device();
		device.set(note(&"a".repeat(1_000), false, 0)).await;
		device.sync().await;
		let bytes = async |runtime: &Runtime| {
			runtime.records.feed().head().await.unwrap().0.bytes
		};
		let next = copied(&runtime).await;
		let before = bytes(&next).await;
		before.xpect_greater_than(1_200);
		let device = follow(device, &next);
		device.set(note("short", false, 0)).await;
		device.sync().await;
		// the version it had in the line before is there still
		bytes(&next).await.xpect_greater_than(before);
		// and in a part of it, which is counted as it lands
		let part = next.records.part(0).await.unwrap();
		let moved = Runtime::new();
		moved.records.load(2, "next", 0, part).await.unwrap();
		bytes(&moved).await.xpect_eq(bytes(&next).await);
		let small = Runtime::holding(500);
		let part = next.records.part(0).await.unwrap();
		small
			.records
			.load(2, "next", 0, part)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("more than an account may keep");
	}

	/// A runtime that kept no copy is told everything by the devices that
	/// knew it, a removal among it, so a device that slept through the removal
	/// does not bring the record back.
	#[beet_core::test]
	async fn a_runtime_begun_again_is_told_everything() {
		let runtime = Runtime::new();
		let (laptop, phone) = (runtime.device(), runtime.device());
		let second = id("3lf2a7kq3xc2b");
		for id in [&id(KEY), &second] {
			let value = value!({ "title": "plant" });
			laptop
				.0
				.change(id, vec![RecordOp::Create { value }])
				.await
				.unwrap();
		}
		laptop.sync().await;
		phone.sync().await;
		laptop.change(RecordOp::Delete).await;
		laptop.sync().await;
		let begun = Runtime::new();
		let [laptop, phone] = [laptop, phone].map(|device| {
			Device(device.0.clone().with_runtime(begun.client()))
		});
		phone.sync().await;
		begun.held(KEY).await.xpect_some();
		laptop.sync().await;
		phone.sync().await;
		begun.held(KEY).await.xpect_none();
		for device in [&laptop, &phone] {
			device.held().await.xpect_none();
			device.0.stored(&second).await.unwrap().xpect_some();
			device.sync().await.is_quiet().xpect_true();
		}
	}

	/// Two devices change one record apart: a field each changed is kept, the
	/// later has a field both did, and a counter counts both.
	#[beet_core::test]
	async fn merges_two_devices() {
		let runtime = Runtime::new();
		let (laptop, phone) = (runtime.device(), runtime.device());
		laptop
			.change(RecordOp::Create {
				value: value!({ "title": "plant" }),
			})
			.await;
		laptop.sync().await.pushed.len().xpect_eq(1);
		phone.sync().await.pulled.len().xpect_eq(1);
		phone.held().await.xpect_eq(Some(note("plant", false, 0)));

		phone.set(value!({ "done": true, "title": "water" })).await;
		phone.change(RecordOp::increment("visits")).await;
		time_ext::sleep_millis(5).await;
		laptop.set(value!({ "title": "plant the beans" })).await;
		laptop.change(RecordOp::increment("visits")).await;
		laptop.change(RecordOp::increment("visits")).await;

		phone.sync().await;
		laptop.sync().await.merged.len().xpect_eq(1);
		phone.sync().await;
		let merged = Some(note("plant the beans", true, 3));
		laptop.held().await.xpect_eq(merged.clone());
		phone.held().await.xpect_eq(merged.clone());
		runtime.held(KEY).await.xpect_eq(merged);
		// and nothing is left to say
		for device in [&laptop, &phone] {
			device.sync().await.is_quiet().xpect_true();
		}
	}

	/// A record there is no room for stays on its device, whatever is with it
	/// made, and is made by itself once another device removes something.
	#[beet_core::test]
	async fn a_full_account_keeps_its_change_until_there_is_room() {
		let runtime = Runtime::holding(1_500);
		let (laptop, phone) = (runtime.device(), runtime.device());
		let long = |key: &str| (id(key), "x".repeat(600));
		let create =
			async |device: &Device, (id, title): (RecordId, String)| {
				let value = value!({ "title": (title.as_str()) });
				device
					.0
					.change(&id, vec![RecordOp::Create { value }])
					.await
					.unwrap();
			};
		create(&laptop, long(KEY)).await;
		laptop.sync().await.pushed.len().xpect_eq(1);
		phone.sync().await;
		let (second, small) = ("3lf2a7kq3xc2b", "3lf2a7kq3xc2c");
		create(&phone, long(second)).await;
		create(&phone, (id(small), "small".into())).await;
		let report = phone.sync().await;
		report.pushed.len().xpect_eq(1);
		report.refused.len().xpect_eq(1);
		report.refused[0].2.as_str().xpect_contains("more bytes");
		runtime.held(second).await.xpect_none();
		let refused = async || {
			phone
				.0
				.runtime_sync()
				.unwrap()
				.kept()
				.await
				.unwrap()
				.refused
		};
		refused().await.xpect_eq(report.refused);
		phone.0.stored(&id(second)).await.unwrap().xpect_some();
		// asked again it says nothing new, and a full one may still remove
		phone.sync().await.is_quiet().xpect_true();
		refused().await.len().xpect_eq(1);
		laptop.change(RecordOp::Delete).await;
		laptop.sync().await.pushed.len().xpect_eq(1);
		phone.sync().await.pushed.len().xpect_eq(1);
		runtime.held(second).await.xpect_some();
		phone.sync().await.is_quiet().xpect_true();
		refused().await.xpect_empty();
	}

	/// The earlier write of a field both changed loses, though it is synced
	/// last.
	#[beet_core::test]
	async fn the_later_write_wins_whichever_syncs_last() {
		let runtime = Runtime::new();
		let (laptop, phone) = (runtime.device(), runtime.device());
		laptop
			.change(RecordOp::Create {
				value: value!({ "title": "plant" }),
			})
			.await;
		laptop.sync().await;
		phone.sync().await;
		laptop.set(value!({ "title": "earlier" })).await;
		time_ext::sleep_millis(5).await;
		phone.set(value!({ "title": "later" })).await;
		phone.sync().await;
		laptop.sync().await;
		laptop.held().await.xpect_eq(Some(note("later", false, 0)));

		// the earlier is kept here, and put back every device has it
		let kept = laptop.0.lost_changes().unwrap();
		let changes = kept.list().await.unwrap();
		changes.len().xpect_eq(1);
		changes[0].is_here.xpect_true();
		changes[0]
			.lost_fields()
			.unwrap()
			.xpect_eq(vec![("title".into(), Value::str("earlier"))]);
		kept.put_back(&changes[0]).await.unwrap();
		kept.list().await.unwrap().xpect_empty();
		laptop.sync().await;
		phone.sync().await;
		phone.held().await.xpect_eq(Some(note("earlier", false, 0)));
	}

	/// The earlier write is kept too where it is the other device's, and is
	/// gone with the records as the account erases them.
	#[beet_core::test]
	async fn keeps_what_the_other_device_lost_until_erased() {
		let runtime = Runtime::new();
		let (laptop, phone) = (runtime.device(), runtime.device());
		laptop
			.change(RecordOp::Create {
				value: value!({ "title": "plant" }),
			})
			.await;
		laptop.sync().await;
		phone.sync().await;
		phone.set(value!({ "title": "earlier" })).await;
		time_ext::sleep_millis(5).await;
		laptop.set(value!({ "title": "later" })).await;
		phone.sync().await;
		laptop.sync().await;
		laptop.held().await.xpect_eq(Some(note("later", false, 0)));
		let kept = laptop.0.lost_changes().unwrap();
		let changes = kept.list().await.unwrap();
		changes.len().xpect_eq(1);
		changes[0].is_here.xpect_false();
		changes[0]
			.lost_fields()
			.unwrap()
			.xpect_eq(vec![("title".into(), Value::str("earlier"))]);
		laptop.0.runtime_sync().unwrap().erase().await.unwrap();
		kept.list().await.unwrap().xpect_empty();
	}

	/// A removal is kept unless the other device changed the record.
	#[beet_core::test]
	async fn a_change_is_kept_over_a_removal() {
		let runtime = Runtime::new();
		let (laptop, phone) = (runtime.device(), runtime.device());
		laptop
			.change(RecordOp::Create {
				value: value!({ "title": "plant" }),
			})
			.await;
		laptop.sync().await;
		phone.sync().await;
		// each way round
		for (removing, changing, title) in
			[(&laptop, &phone, "water"), (&phone, &laptop, "weed")]
		{
			removing.change(RecordOp::Delete).await;
			changing.set(value!({ "title": title })).await;
			removing.sync().await;
			changing.sync().await;
			removing.sync().await;
			for device in [removing, changing] {
				device.held().await.xpect_eq(Some(note(title, false, 0)));
			}
		}
		laptop.change(RecordOp::Delete).await;
		laptop.sync().await;
		phone.sync().await.pulled.len().xpect_eq(1);
		phone.held().await.xpect_none();
		runtime.held(KEY).await.xpect_none();
	}

	/// A counter moved keeps a record as any other change does, whole, and is
	/// counted once by each device that did, though both learn of the removal
	/// before either makes it again.
	#[beet_core::test]
	async fn a_count_is_kept_over_a_removal() {
		for is_together in [false, true] {
			let runtime = Runtime::new();
			let [laptop, phone, tablet] =
				core::array::from_fn(|_| runtime.device());
			laptop
				.change(RecordOp::Create {
					value: value!({ "title": "plant" }),
				})
				.await;
			laptop
				.change(RecordOp::Increment {
					field: "visits".into(),
					by: 5,
				})
				.await;
			for device in [&laptop, &phone, &tablet] {
				device.sync().await;
			}
			laptop.change(RecordOp::Delete).await;
			laptop.sync().await;
			phone.change(RecordOp::increment("visits")).await;
			tablet.change(RecordOp::increment("visits")).await;
			if is_together {
				// the phone is told, then the tablet is told and makes it
				let next = runtime.calls.load(Ordering::SeqCst) + 1;
				let tablet = tablet.clone();
				*runtime.before.lock().unwrap() = Some((
					next,
					Box::pin(async move { drop(tablet.sync().await) }),
				));
			}
			phone.sync().await;
			runtime.before.lock().unwrap().is_none().xpect_true();
			for device in [&tablet, &laptop, &phone] {
				device.sync().await;
			}
			for device in [&laptop, &phone, &tablet] {
				device.held().await.xpect_eq(Some(note("plant", false, 7)));
				device.sync().await.is_quiet().xpect_true();
			}
		}
	}

	/// Two devices making the same change moved a counter twice.
	#[beet_core::test]
	async fn the_same_count_on_two_devices_is_two() {
		let runtime = Runtime::new();
		let (laptop, phone) = (runtime.device(), runtime.device());
		laptop
			.change(RecordOp::Create {
				value: value!({ "title": "plant" }),
			})
			.await;
		laptop.sync().await;
		phone.sync().await;
		for device in [&laptop, &phone] {
			device.set(value!({ "done": true })).await;
			device.change(RecordOp::increment("visits")).await;
		}
		for device in [&laptop, &phone, &laptop] {
			device.sync().await;
		}
		for device in [&laptop, &phone] {
			device.held().await.xpect_eq(Some(note("plant", true, 2)));
		}
		// one made while the answer bringing the same is on its way
		laptop.change(RecordOp::increment("visits")).await;
		laptop.sync().await;
		let user = phone.clone();
		let next = runtime.calls.load(Ordering::SeqCst);
		*runtime.before.lock().unwrap() = Some((
			next,
			Box::pin(async move {
				user.change(RecordOp::increment("visits")).await
			}),
		));
		phone.sync().await;
		runtime.before.lock().unwrap().is_none().xpect_true();
		laptop.sync().await;
		for device in [&laptop, &phone] {
			device.held().await.xpect_eq(Some(note("plant", true, 4)));
		}
	}

	/// A page still showing what was stored before a sync changes only what
	/// its user did, and makes again one removed under it.
	#[beet_core::test]
	async fn a_stale_page_changes_only_what_its_user_did() {
		let device = Runtime::new().device();
		let shown = note("old", false, 0);
		device
			.change(RecordOp::Create {
				value: value!({ "title": "new", "done": true }),
			})
			.await;
		device
			.change(RecordOp::Increment {
				field: "visits".into(),
				by: 3,
			})
			.await;
		let next = note("old", false, 1);
		let change = async || {
			device
				.0
				.change_from(&id(KEY), Some(&shown), Some(next.clone()))
				.await
				.unwrap()
		};
		change().await;
		device.held().await.xpect_eq(Some(note("new", true, 4)));
		device.change(RecordOp::Delete).await;
		change().await;
		device.held().await.xpect_eq(Some(next.clone()));
	}

	/// What a device never touched of the record its seed gave it is no
	/// change, however late it touched the rest.
	#[beet_core::test]
	async fn a_seed_is_no_change() {
		let runtime = Runtime::new();
		let (laptop, phone) = (runtime.seeded(), runtime.seeded());
		phone.set(value!({ "title": "beans" })).await;
		time_ext::sleep_millis(5).await;
		laptop.set(value!({ "done": true })).await;
		for device in [&laptop, &phone, &laptop] {
			device.sync().await;
		}
		for device in [&laptop, &phone] {
			device.held().await.xpect_eq(Some(note("beans", true, 0)));
		}
	}

	/// A record a seed gave each device alike is removed by the one that
	/// removed it, whichever syncs first, and a change of it is kept.
	#[beet_core::test]
	async fn a_removed_seed_record_stays_removed() {
		let other = "3lf2a7kq3xc2b";
		for is_changed in [false, true] {
			for is_removed_first in [true, false] {
				let runtime = Runtime::new();
				let (laptop, phone) = (runtime.seeded(), runtime.seeded());
				laptop.change(RecordOp::Delete).await;
				let changed = match is_changed {
					true => KEY,
					false => other,
				};
				phone
					.0
					.put(&id(changed), note("water", false, 0))
					.await
					.unwrap();
				let order = match is_removed_first {
					true => [&laptop, &phone, &laptop],
					false => [&phone, &laptop, &phone],
				};
				for device in order {
					device.sync().await;
				}
				for device in [&laptop, &phone] {
					for (key, is_there) in
						[(KEY, is_changed), (other, !is_changed)]
					{
						device
							.0
							.stored(&id(key))
							.await
							.unwrap()
							.is_some()
							.xpect_eq(is_there);
					}
					device.sync().await.is_quiet().xpect_true();
				}
			}
		}
	}

	/// A seed record its user removed and put back is theirs, and removed by
	/// no sync.
	#[beet_core::test]
	async fn a_seed_record_put_back_stays() {
		let runtime = Runtime::new();
		let (laptop, phone) = (runtime.seeded(), runtime.seeded());
		laptop.change(RecordOp::Delete).await;
		laptop.sync().await;
		laptop
			.0
			.put(&id(KEY), note("plant", false, 0))
			.await
			.unwrap();
		for device in [&laptop, &phone, &laptop, &phone] {
			device.sync().await;
			device.held().await.xpect_some();
		}
	}

	/// A seed's mark is sent once the runtime has its every record, so none
	/// it refused is removed for having never got there.
	#[beet_core::test]
	async fn a_seed_refused_in_part_is_not_marked() {
		let runtime = Runtime::new();
		let device = runtime.seeded();
		let other = id("3lf2a7kq3xc2b");
		let long = "beans ".repeat(RuntimeRecords::MAX_RECORD / 6);
		device.0.put(&other, note(&long, false, 0)).await.unwrap();
		device.sync().await;
		runtime.held(KEY).await.xpect_some();
		let is_marked = async || {
			runtime
				.records
				.store()
				.get(SeededMark::COLLECTION.as_str(), NOTE.as_str())
				.await
				.unwrap()
				.is_some()
		};
		is_marked().await.xpect_false();
		device.0.put(&other, note("beans", false, 0)).await.unwrap();
		device.sync().await;
		is_marked().await.xpect_true();
		device.sync().await.is_quiet().xpect_true();
	}

	/// A record the space of one device alone held as the collection moved to
	/// the runtime is no seed's, so another device's seed removes it nowhere.
	#[beet_core::test]
	async fn a_record_from_a_space_outlives_a_seed() {
		for is_touched in [false, true] {
			let runtime = Runtime::new();
			let mut decl = notes();
			decl.kept = RecordsKept::Space;
			let Device(moved) = runtime.seeded();
			let store = moved.stores()[0].1.clone();
			let space = Records::user(store.clone())
				.with_collections(&Collections(vec![decl]))
				.with_sync(tables());
			space.put(&id(KEY), note("water", false, 0)).await.unwrap();
			space.sync().await.unwrap();
			let laptop = runtime.seeded();
			laptop.change(RecordOp::Delete).await;
			laptop.sync().await;
			let phone = Device(
				Records::user(store)
					.with_collections(&collections())
					.with_runtime(runtime.client()),
			);
			if is_touched {
				phone.set(value!({ "done": true })).await;
				phone.set(value!({ "done": false })).await;
			}
			phone.sync().await;
			phone.held().await.xpect_eq(Some(note("water", false, 0)));
			laptop.sync().await;
			laptop.held().await.xpect_eq(Some(note("water", false, 0)));
		}
	}

	/// A change of a collection the package keeps with its runtime no longer
	/// holds back no other.
	#[beet_core::test]
	async fn a_collection_kept_elsewhere_holds_back_no_other() {
		let runtime = Runtime::new();
		let device = runtime.device();
		let beet = RecordId::named(BEET, Rkey::parse(KEY).unwrap());
		device
			.0
			.put(
				&beet,
				value!({ "weight": 1.5, "scan": (Value::Bytes(vec![0].into())) }),
			)
			.await
			.unwrap();
		device
			.change(RecordOp::Create {
				value: value!({ "title": "plant" }),
			})
			.await;
		// its next release
		let device = Device(
			Records::user(device.0.stores()[0].1.clone())
				.with_collections(&Collections(vec![notes()]))
				.with_runtime(runtime.client()),
		);
		device.sync().await.pushed.len().xpect_eq(1);
		runtime
			.held(KEY)
			.await
			.xpect_eq(Some(note("plant", false, 0)));
		device.sync().await.is_quiet().xpect_true();
	}

	/// A call whose answer is lost is made once, however much later it is
	/// made again and whatever changed meanwhile.
	#[beet_core::test]
	async fn a_call_made_again_changes_nothing() {
		let runtime = Runtime::new();
		let (laptop, phone) = (runtime.device(), runtime.device());
		laptop
			.change(RecordOp::Create {
				value: value!({ "title": "plant" }),
			})
			.await;
		laptop.change(RecordOp::increment("visits")).await;
		runtime.is_losing.store(true, Ordering::SeqCst);
		laptop.0.sync_runtime().await.unwrap_err();
		// a month of the other device's changes later
		phone.sync().await;
		for _ in 0..3 {
			phone.change(RecordOp::increment("visits")).await;
			phone.sync().await;
		}
		// this one's go on too, offline
		laptop.change(RecordOp::increment("visits")).await;
		laptop.sync().await;
		laptop.held().await.xpect_eq(Some(note("plant", false, 5)));
		runtime
			.held(KEY)
			.await
			.xpect_eq(Some(note("plant", false, 5)));
	}

	/// A record the runtime refuses stays as it is here, is said once and
	/// holds back no other, and goes once it is mended.
	#[beet_core::test]
	async fn a_refused_record_holds_back_no_other() {
		let runtime = Runtime::new();
		let device = runtime.device();
		// written around the fields' own check, ie by a release declaring them
		// otherwise
		let unchecked = Records::user(device.0.stores()[0].1.clone())
			.with_collections(&Collections(vec![CollectionDecl {
				fields: None,
				..notes()
			}]));
		unchecked
			.put(&id(KEY), value!({ "title": 3 }))
			.await
			.unwrap();
		let other = "3lf2a7kq3xc2b";
		device
			.0
			.put(&id(other), note("water", false, 0))
			.await
			.unwrap();
		let report = device.sync().await;
		report.pushed.len().xpect_eq(1);
		report.refused.len().xpect_eq(1);
		report.refused[0].2.as_str().xpect_contains("title");
		runtime.held(other).await.xpect_some();
		device.sync().await.is_quiet().xpect_true();
		device.0.put(&id(KEY), note("3", false, 0)).await.unwrap();
		device.sync().await.pushed.len().xpect_eq(1);
		runtime.held(KEY).await.xpect_some();
	}

	/// What a device held before the runtime kept it is sent, and a device
	/// that lets go of its copy takes the runtime's.
	#[beet_core::test]
	async fn takes_what_a_device_held_before() {
		let runtime = Runtime::new();
		let store = tables();
		Records::user(store.clone())
			.with_collections(&Collections(vec![CollectionDecl {
				kept: RecordsKept::Space,
				..notes()
			}]))
			.put(&id(KEY), note("plant", false, 0))
			.await
			.unwrap();
		let device = Device(
			Records::user(store)
				.with_collections(&collections())
				.with_runtime(runtime.client()),
		);
		device.sync().await.pushed.len().xpect_eq(1);
		runtime.held(KEY).await.xpect_some();
		device.0.reset().await.unwrap();
		device.held().await.xpect_none();
		device.sync().await.pulled.len().xpect_eq(1);
		device.held().await.xpect_some();
	}

	/// Two tabs of one copy syncing at once send each change once.
	#[beet_core::test]
	async fn two_tabs_send_each_change_once() {
		let runtime = Runtime::new();
		let device = runtime.device();
		device
			.change(RecordOp::Create {
				value: value!({ "title": "plant" }),
			})
			.await;
		device.sync().await;
		for _ in 0..4 {
			device.change(RecordOp::increment("visits")).await;
			let tabs = [&device, &device, &device]
				.map(|device| device.0.sync_runtime());
			async_ext::try_join_all(tabs).await.unwrap();
		}
		let held = Some(note("plant", false, 4));
		device.held().await.xpect_eq(held.clone());
		runtime.held(KEY).await.xpect_eq(held);
	}

	/// More records than one call or one page holds all go and all come.
	#[beet_core::test]
	async fn moves_more_than_a_page() {
		let runtime = Runtime::new();
		let (laptop, phone) = (runtime.device(), runtime.device());
		let count = RuntimeRecords::PAGE + 5;
		for idx in 0..count {
			let key: Rkey =
				Tid::from_parts(1_700_000_000_000_000 + idx as u64, 0).into();
			laptop
				.0
				.put(&RecordId::named(NOTE, key), note("plant", false, 0))
				.await
				.unwrap();
		}
		laptop.sync().await.pushed.len().xpect_eq(count);
		phone.sync().await.pulled.len().xpect_eq(count);
		phone.0.list(&NOTE).await.unwrap().len().xpect_eq(count);
	}
}
