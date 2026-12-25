//! [`RuntimeRecords`]: an account's records as its package's runtime holds
//! them, each device's changes made once.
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
#[derive(Debug, Clone)]
pub struct RuntimeRecords {
	/// The partition's records, every change of them fed.
	feed: RecordFeed,
	/// The collections kept here.
	collections: Collections,
}

/// What a device asks of an account's runtime, the body of its
/// [`RecordsClient::SYNC_RECORDS`] call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeSyncRequest {
	/// The device, a name it made up for its copy.
	pub device: Uuid,
	/// Which of the device's calls making changes this is, from one, the last
	/// it made where it makes none.
	pub number: u64,
	/// What it changed, each record at most once.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub changes: Vec<DeviceChange>,
	/// The place it last saw ([`RuntimeSyncReply::seq`]), zero for nothing.
	pub since: u64,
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
	/// It was not, and as it stands never will be, ie a value its collection's
	/// fields refuse, for this reason.
	Refused(SmolStr),
}

/// What an account's runtime answers a device.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuntimeSyncReply {
	/// What became of each change asked for, in order.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub outcomes: Vec<ChangeOutcome>,
	/// The number of the last call of this device's to make changes.
	pub number: u64,
	/// Each record changed since the place asked after, this call's among them.
	pub records: Vec<RuntimeRecord>,
	/// The place these come to.
	pub seq: u64,
	/// Whether more follow it.
	#[serde(default, skip_serializing_if = "core::ops::Not::not")]
	pub more: bool,
	/// The bytes of records the account may still keep here.
	pub room: u64,
}

/// One record as an account's runtime holds it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuntimeRecord {
	/// The collection.
	pub collection: Nsid,
	/// The record's key.
	pub key: Rkey,
	/// When it was last changed.
	pub written: Timestamp,
	/// Its row in the form tables cross the wire in, so its version is the
	/// same on both sides, `None` once removed.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub record: Option<Value>,
}

/// The last a partition heard of one device.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
struct DeviceCursor {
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
}

impl TableStoreRow for DeviceCursor {
	fn table_name() -> SmolStr { "devices".into() }
	fn key(&self) -> TableKey { self.device.to_string().into() }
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

impl RuntimeRecords {
	/// The most records one call changes, each its row and its place in the
	/// feed, so all land in one apply of any backend's.
	pub const MAX_CHANGES: usize = 40;
	/// The most bytes of one record.
	pub const MAX_RECORD: usize = Self::MAX_BYTES - 1024;
	/// The most bytes the body of one call holds.
	pub const MAX_BYTES: usize = 1 << 20;
	/// The most characters of why a change is refused.
	const MAX_REASON: usize = 500;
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
		}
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

	/// Make what a device changed, each of its changes once, and answer what
	/// became of each and what else changed since it last asked.
	///
	/// ## Errors
	/// Errors where the call asks more than one may, where it follows a call
	/// never made here, and where the tables cannot be read or written.
	pub async fn sync(
		&self,
		request: RuntimeSyncRequest,
	) -> Result<RuntimeSyncReply> {
		let (outcomes, number) = match request.changes.is_empty() {
			true => (Vec::new(), request.number),
			false => self.change(&request).await?,
		};
		let page = self.feed.after(request.since, Self::PAGE).await?;
		let records = page
			.changes
			.into_iter()
			.map(|change| {
				RuntimeRecord {
					collection: Nsid::parse(&change.table)?,
					key: Rkey::parse(change.key.as_str())?,
					written: change.written,
					record: change
						.row
						.map(|row| row.into_row().into_json_form()),
				}
				.xok()
			})
			.collect::<Result<Vec<_>>>()?;
		RuntimeSyncReply {
			outcomes,
			number,
			records,
			seq: page.seq,
			more: page.more,
			room: self.feed.room().await?,
		}
		.xok()
	}

	/// Make the changes of `request`, answering what became of each and the
	/// last number heard of its device.
	async fn change(
		&self,
		request: &RuntimeSyncRequest,
	) -> Result<(Vec<ChangeOutcome>, u64)> {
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
					return (outcomes, last).xok();
				}
				if request.number != last + 1 {
					bevybail!(
						"the device {} makes its call {} and the last heard \
						 here was {last}, so this runtime lost some of what it \
						 was told",
						request.device,
						request.number
					);
				}
				let mut outcomes = Vec::with_capacity(request.changes.len());
				let mut writes = Vec::new();
				let mut written = HashMap::default();
				let now = Timestamp::now();
				let mut room = self.feed.room().await?;
				for change in &request.changes {
					let made = match self.make(change).await? {
						Ok(write) => {
							let growth = self.feed.growth(&write).await?;
							match write {
								TableWrite::Put { .. }
									if growth > room as i64 && growth > 0 =>
								{
									Err(ChangeOutcome::Full(room))
								}
								write => {
									room = room.saturating_add_signed(-growth);
									Ok(write)
								}
							}
						}
						refused => refused,
					};
					match made {
						Ok(write) => {
							written.insert(
								(
									write.table().name.clone(),
									write.key().clone(),
								),
								// a clock ahead of this one wins no merge by it
								change.written.min(now),
							);
							writes.push(write);
							outcomes.push(ChangeOutcome::Made);
						}
						Err(outcome) => outcomes.push(outcome),
					}
				}
				writes.push(devices.put_write(
					DeviceCursor {
						device: request.device,
						number: request.number,
						asked: asked.clone(),
						outcomes: outcomes.clone(),
						seen: now,
					},
					match held {
						Some((_, cid)) => Precondition::Matches(cid),
						None => Precondition::Absent,
					},
				)?);
				self.feed.land_written(writes, written).await?;
				(outcomes, request.number).xok()
			})
			.await
	}

	/// Refuse a call asking more than one may, or of one record twice.
	fn check(request: &RuntimeSyncRequest) -> Result {
		if request.changes.len() > Self::MAX_CHANGES {
			bevybail!(
				"one call changes at most {} records, and this changes {}",
				Self::MAX_CHANGES,
				request.changes.len()
			);
		}
		let mut records = HashSet::<(&Nsid, &Rkey)>::default();
		for change in &request.changes {
			if !records.insert((&change.collection, &change.key)) {
				bevybail!(
					"one call changes `{}/{}` twice",
					change.collection,
					change.key
				);
			}
		}
		OK
	}

	/// The write `change` makes, else why it makes none.
	async fn make(
		&self,
		change: &DeviceChange,
	) -> Result<Result<TableWrite, ChangeOutcome>> {
		let refused = |err: BevyError| {
			let reason = err.to_string();
			let reason = reason.trim().chars().take(Self::MAX_REASON);
			Ok(Err(ChangeOutcome::Refused(
				reason.collect::<String>().into(),
			)))
		};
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
		if let Err(err) = writer.validate(&made).await {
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
			since: 0,
		};
		let made = value!({ "title": "plant", "author": null });
		let again = value!({ "author": null, "title": "plant" });
		call(made)
			.digest()
			.unwrap()
			.xpect_eq(call(again).digest().unwrap());
	}
}
