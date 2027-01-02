//! [`RecordWriter`]: a package collection's records as their single writer
//! changes them, one verb at a time.
use super::removed_records::*;
use super::row_takedowns::*;
use crate::prelude::*;
use beet_core::prelude::*;

/// The records of one of a package's own collections as the package's
/// server holds them: the single writer of each.
/// A caller sends the verbs it makes ([`RecordOp`]), never the record they
/// make, and each is checked against the collection's [`Grants`] for the
/// caller, applied to the record the store holds, and answered with the
/// record it made, all inside one conditional apply retried on a conflict,
/// so concurrent increments all count.
///
/// A record's creator is stamped at create beside its value, never by the
/// caller ([`StoredRecord::author`]). A change named by a token
/// ([`RecordChange::token`]) leaves a receipt holding the
/// record it made, so the same change sent again answers that record and
/// changes nothing, for a day and the day after.
///
/// A row the package's moderators took down ([`LabelRow`]) is there for its
/// author and for them alone, and takes no change but theirs, its author
/// still removing it.
///
/// A record removed a moment ago is let back exactly as it was stored, to
/// whoever may create there, though its fields would refuse it as a new one:
/// an undo is no new record, and it is the writer that knows what it removed,
/// never the caller.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// let decl = RecordWriter::counter_decl();
/// let writer = RecordWriter::new(
/// 	TableStore::new(InMemoryTableStore::new()),
/// 	decl,
/// 	Caller::Anonymous,
/// );
/// let token = Uuid::new_v4();
/// let count = |record: Option<StoredRecord>| {
/// 	record.unwrap().value.get("count").cloned().unwrap()
/// };
/// writer
/// 	.apply(&Rkey::SELF, vec![RecordOp::increment("count")], Some(token))
/// 	.await
/// 	.map(count)?
/// 	.xpect_eq(Value::Int(1));
/// // the same change again changes nothing
/// writer
/// 	.apply(&Rkey::SELF, vec![RecordOp::increment("count")], Some(token))
/// 	.await
/// 	.map(count)?
/// 	.xpect_eq(Value::Int(1));
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
#[derive(Debug, Clone)]
pub struct RecordWriter {
	/// The package's tables.
	store: TableStore,
	/// The collection.
	decl: CollectionDecl,
	/// Who asks.
	caller: Caller,
	/// What the caller is in the package's space.
	access: CallerAccess,
	/// What was taken out of the collection.
	takedowns: RowTakedowns,
	/// The records a layer holding none of the collection reads through,
	/// a record's first change made from its seed's.
	seed: Vec<(Rkey, Value)>,
	/// Whether an edit of a record not there is refused whoever makes it
	/// ([`held_only`](Self::held_only)).
	held_only: bool,
	/// How a change retries a conflicting write.
	retry: ConflictRetry,
}

/// One change of a package's record as a client sends it to the package's
/// records route, the body of its `changeRecord` call
/// ([`RecordsClient::CHANGE_RECORD`]): its verbs, the token naming it so a
/// retry changes the record once, and where a page sends it, that page and
/// the island of it to answer with, rendered with the record the change
/// made. The token rides the body, since a PDS proxying the call forwards
/// no header of the client's.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordChange {
	/// The verbs, made as one change.
	pub ops: Vec<RecordOp>,
	/// The change's token, the receipt a retry finds.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub token: Option<Uuid>,
	/// The path of the page sending it, ie `/blog`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub page: Option<SmolStr>,
	/// The island of [`page`](Self::page) to answer with, absent to answer
	/// the record.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub island: Option<SmolStr>,
}

impl RecordChange {
	/// The change `ops` make, answering the record.
	pub fn new(ops: Vec<RecordOp>) -> Self {
		Self {
			ops,
			token: None,
			page: None,
			island: None,
		}
	}

	/// This change named by `token`, so a retry changes the record once.
	pub fn with_token(mut self, token: Uuid) -> Self {
		self.token = Some(token);
		self
	}
}

/// A record as the records route answers one, absent where none is held:
/// an xrpc call answers an object.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct RecordReply {
	/// The record, none where its caller may not read it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub record: Option<StoredRecord>,
	/// What the caller is in the package's space, where the collection
	/// grants a member or a role a verb: what a page shows it by
	/// ([`Records::user_holds`]), never what the package's server decides by.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub member: Option<MemberAccess>,
}

/// A record as its single writer holds it: its key, its value and who
/// created it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredRecord {
	/// The record key.
	pub key: Rkey,
	/// The record, its `$type` dropped.
	#[serde(with = "atproto_value_serde")]
	pub value: Value,
	/// The account that created it, `None` where the package did or none
	/// signed in.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub author: Option<Did>,
	/// What the package's moderators label it now ([`LabelRow`]), read
	/// beside it from the collection labeling its own and never stored with
	/// it.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub labels: Vec<LabelValue>,
}

impl StoredRecord {
	/// The row field holding a record's creator, beside its value and
	/// written by its single writer alone: `$`-prefixed, so no field of a
	/// record names it.
	pub const AUTHOR: &'static str = "$author";

	/// The account that created the record `row` holds, `None` where it names
	/// none.
	pub(crate) fn author_of(row: &Row) -> Option<Did> {
		row.field(Self::AUTHOR)
			.and_then(|author| author.as_str().ok())
			.and_then(|author| Did::parse(author).ok())
	}

	/// The record `row` of `collection` holds at `key`, its wire form.
	///
	/// ## Errors
	/// Errors where the row is no record, or its creator no did.
	pub fn from_row(key: Rkey, mut row: Value) -> Result<Self> {
		let author = match &mut row {
			Value::Map(map) => map.remove(Self::AUTHOR),
			_ => None,
		}
		.map(|author| author.as_str().map(SmolStr::from))
		.transpose()?
		.map(|author| Did::parse(&author))
		.transpose()?;
		let mut value = AtprotoValue::from_wire(row)?.decode();
		if let Value::Map(map) = &mut value {
			map.remove("$type");
		}
		Self {
			key,
			value,
			author,
			labels: Vec::new(),
		}
		.xok()
	}

	/// This record as the row of `collection` holding it.
	///
	/// ## Errors
	/// Errors where the value is no record.
	pub fn into_row(self, collection: &Nsid) -> Result<StoredRow> {
		let mut row = AtprotoValue::try_from(self.value)?
			.into_record(collection)?
			.into_wire();
		if let (Value::Map(map), Some(author)) = (&mut row, self.author) {
			map.insert(Self::AUTHOR, author.as_str());
		}
		StoredRow::new(self.key, Row::from_value(row)?)
	}
}

impl RecordWriter {
	/// One change in this many expires receipts older than yesterday, so the
	/// rest wait on no scan.
	pub const EXPIRE_ONE_IN: u8 = 16;
	/// The most receipts such a change expires, several times what the changes
	/// between two of them leave on average.
	pub const EXPIRE_PER_CHANGE: usize = 64;

	/// The records of `decl`, kept in `store` and changed by `caller`.
	pub fn new(
		store: TableStore,
		decl: CollectionDecl,
		caller: Caller,
	) -> Self {
		Self {
			store,
			decl,
			caller,
			access: default(),
			takedowns: default(),
			seed: default(),
			held_only: false,
			retry: default(),
		}
	}

	/// These verbs making a record's first change from the seed's record at
	/// its key, where the store holds none: the seed the caller copies
	/// with the change ([`apply_with`](Self::apply_with)).
	pub fn with_seed(mut self, seed: Vec<(Rkey, Value)>) -> Self {
		self.seed = seed;
		self
	}

	/// These verbs editing none but a record that is there, the package's own
	/// edits too: what a runtime adds to somebody's record, which they may have
	/// removed since it was read and which no edit of it brings back.
	pub fn held_only(mut self) -> Self {
		self.held_only = true;
		self
	}

	/// These verbs with `access` what the caller is in the package's space.
	pub fn with_access(mut self, access: CallerAccess) -> Self {
		self.access = access;
		self
	}

	/// These verbs without what `takedowns` takes out of the collection.
	pub(super) fn with_takedowns(mut self, takedowns: RowTakedowns) -> Self {
		self.takedowns = takedowns;
		self
	}

	/// A visit count's declaration, for examples: `self` keyed, read by
	/// anyone, its `count` incremented by anyone.
	pub fn counter_decl() -> CollectionDecl {
		let mut grants = Grants {
			read: vec![Grantee::Anyone],
			create: vec![Grantee::Nobody],
			delete: vec![Grantee::Nobody],
			set: None,
			fields: default(),
		};
		grants.fields.insert("count".into(), FieldGrants {
			set: None,
			increment: Some(vec![Grantee::Anyone]),
			decrement: Some(vec![Grantee::Nobody]),
		});
		CollectionDecl {
			name: nsid!("org.beet.example.visits"),
			owner: Owner::Package,
			from: None,
			kept: default(),
			permissions: default(),
			key: RecordKeyKind::Literal(Rkey::SELF),
			grants,
			fields: Some(ValueSchema::Struct(StructSchema {
				fields: vec![
					NamedFieldSchema::new("count", ValueSchema::I64(default()))
						.with_on_missing(OnMissing::Zero),
				],
				..default()
			})),
			fields_document: None,
			seed: None,
			typed: false,
			component: false,
			labels: None,
		}
	}

	/// The collection.
	pub fn collection(&self) -> &Nsid { &self.decl.name }

	/// The collection's declaration.
	pub fn decl(&self) -> &CollectionDecl { &self.decl }

	/// The grant context of a record created by `author`.
	fn context<'a>(&'a self, author: Option<&'a Did>) -> GrantContext<'a> {
		GrantContext {
			caller: &self.caller,
			author,
			access: &self.access,
		}
	}

	/// Whether the caller reads `record`: anyone one that is not taken down,
	/// and one that is its author and who says what is.
	fn is_shown(&self, record: &StoredRecord) -> bool {
		!self.takedowns.hides(record)
			|| self.takedowns.is_reviewed_by(&self.context(None))
			|| self
				.caller
				.did()
				.is_some_and(|caller| record.author.as_ref() == Some(caller))
	}

	/// `record` as the caller reads it: a label without who put it there,
	/// but to who labels.
	fn answered(&self, mut record: StoredRecord) -> StoredRecord {
		if self.decl.labels.is_some()
			&& !RowTakedowns::is_labeled_by(&self.decl, &self.context(None))
		{
			record.author = None;
		}
		record
	}

	/// Which of the collection's records the caller reads.
	///
	/// ## Errors
	/// Errors with the [`GrantRefusal`] where it reads none.
	pub fn read_reach(&self) -> Result<ReadReach, GrantRefusal> {
		self.decl.grants.read_reach(
			self.collection(),
			None,
			&self.context(None),
		)
	}

	/// Whether the caller reads `record`, taken down or not.
	pub fn reads(&self, record: &StoredRecord) -> bool {
		self.decl
			.grants
			.read_reach(
				self.collection(),
				Some(&record.key),
				&self.context(None),
			)
			.is_ok_and(|reach| reach.admits(record.author.as_ref()))
	}

	/// The record at `key`, `None` where none is held, it is taken down or it
	/// is another's that the caller may not read, one no different from
	/// another to them, and refused where they read none of the collection.
	///
	/// ## Errors
	/// Errors with the [`GrantRefusal`], or where the store fails.
	pub async fn read(&self, key: &Rkey) -> Result<Option<StoredRecord>> {
		let reach = self.decl.grants.read_reach(
			self.collection(),
			Some(key),
			&self.context(None),
		)?;
		self.labeled(key)
			.await?
			.filter(|record| {
				reach.admits(record.author.as_ref()) && self.is_shown(record)
			})
			.map(|record| self.answered(record))
			.xok()
	}

	/// Every record of the collection the caller reads but what is taken down,
	/// in key order, refused where it reads none of them. Nothing says another
	/// was left out.
	///
	/// ## Errors
	/// Errors with the [`GrantRefusal`], or where the store fails.
	pub async fn list(&self) -> Result<Vec<StoredRecord>> {
		let reach = self.read_reach()?;
		let mut records = self
			.store
			.scan_all(self.collection().as_str(), Scan::default())
			.await?
			.into_iter()
			.map(|row| {
				let (key, _, row) = row.into_parts();
				StoredRecord::from_row(
					Rkey::parse(key.as_str())?,
					row.into_json_form(),
				)
			})
			.collect::<Result<Vec<_>>>()?;
		// the seed is read through while the store holds none
		if records.is_empty() {
			records = self
				.seed
				.iter()
				.map(|(key, value)| StoredRecord {
					key: key.clone(),
					value: value.clone(),
					author: None,
					labels: Vec::new(),
				})
				.collect();
		}
		records.retain(|record| reach.admits(record.author.as_ref()));
		self.takedowns
			.all_labeled(&self.store, records)
			.await?
			.into_iter()
			.filter(|record| self.is_shown(record))
			.map(|record| self.answered(record))
			.collect::<Vec<_>>()
			.xok()
	}

	/// The record at `key`, the seed's where the store holds none, and the
	/// precondition a write over it lands on.
	async fn held(
		&self,
		key: &Rkey,
	) -> Result<(Option<StoredRecord>, Precondition)> {
		let Some(row) = self.store.get(self.collection().as_str(), key).await?
		else {
			let seeded =
				self.seed.iter().find(|(seeded, _)| seeded == key).map(
					|(key, value)| StoredRecord {
						key: key.clone(),
						value: value.clone(),
						author: None,
						labels: Vec::new(),
					},
				);
			return Ok((seeded, Precondition::Absent));
		};
		let (_, cid, row) = row.into_parts();
		(
			StoredRecord::from_row(key.clone(), row.into_json_form())?.xsome(),
			Precondition::Matches(cid),
		)
			.xok()
	}

	/// Who created the record at `key`, whoever asks, `None` where none is
	/// held or nobody it could name did.
	///
	/// ## Errors
	/// Errors where the store fails.
	pub async fn author(&self, key: &Rkey) -> Result<Option<Did>> {
		self.held_record(key)
			.await?
			.and_then(|record| record.author)
			.xok()
	}

	/// The record at `key` as its next change starts from, the seed's where
	/// the store holds none, read whatever the read grants.
	pub(crate) async fn held_record(
		&self,
		key: &Rkey,
	) -> Result<Option<StoredRecord>> {
		self.held(key).await?.0.xok()
	}

	/// Whether any record may be taken down.
	pub(super) fn is_moderated(&self) -> bool { !self.takedowns.is_empty() }

	/// The record at `key` with what it is labeled, whoever asks.
	pub(super) async fn labeled(
		&self,
		key: &Rkey,
	) -> Result<Option<StoredRecord>> {
		match self.held(key).await?.0 {
			Some(record) => {
				self.takedowns.labeled(&self.store, record).await.map(Some)
			}
			None => Ok(None),
		}
	}

	/// Whether the record at `key` is taken down, whoever asks.
	pub(super) async fn is_taken_down(&self, key: &Rkey) -> Result<bool> {
		self.labeled(key)
			.await?
			.is_some_and(|record| self.takedowns.hides(&record))
			.xok()
	}

	/// The key of every record taken down, whoever asks.
	pub(super) async fn taken_down(&self) -> Result<HashSet<Rkey>> {
		self.takedowns.keys(&self.store, self.collection()).await
	}

	/// The value of [`held_record`](Self::held_record).
	pub(crate) async fn held_value(&self, key: &Rkey) -> Result<Option<Value>> {
		self.held_record(key)
			.await?
			.map(|record| record.value)
			.xok()
	}

	/// Make `ops` on the record at `key` as one change, answering the record
	/// made, `None` once deleted: each checked against the grants, a token
	/// already seen answering what its change made and changing nothing.
	///
	/// ## Errors
	/// Errors with the [`GrantRefusal`] of an op the caller holds no grant
	/// for, refusing every op; where a create finds the record, an edit
	/// finds none under a minted key or a change leaves one its fields refuse;
	/// where it changes one taken down, each an [`HttpError`] its caller is
	/// told; and where the store fails or conflicts on every attempt.
	pub async fn apply(
		&self,
		key: &Rkey,
		ops: Vec<RecordOp>,
		token: Option<Uuid>,
	) -> Result<Option<StoredRecord>> {
		self.apply_with(key, ops, token, || async { Vec::new().xok() })
			.await
	}

	/// [`apply`](Self::apply), landing what `also` answers in the same apply,
	/// asked on every attempt, ie the seed a collection's first write copies.
	pub(crate) async fn apply_with<
		Fut: Future<Output = Result<Vec<TableWrite>>>,
	>(
		&self,
		key: &Rkey,
		ops: Vec<RecordOp>,
		token: Option<Uuid>,
		also: impl Fn() -> Fut,
	) -> Result<Option<StoredRecord>> {
		if self.decl.check_key(key).is_err() {
			return Err(HttpError::bad_request(format!(
				"`{key}` is no key of `{}`, whose records are keyed `{}`",
				self.collection(),
				self.decl.key
			))
			.into());
		}
		let today = Date::today();
		let mut has_tried = false;
		let answer = self
			.retry
			.run(|| {
				let is_again = core::mem::replace(&mut has_tried, true);
				let attempt = self.attempt(key, &ops, token, today, &also);
				async move {
					// a conflict may be this change's own receipt
					if is_again
						&& let Some(record) = self.receipt(today, token).await?
					{
						return record.xok();
					}
					match attempt.await {
						// a change already made may be refused made again, ie
						// a create finding the record it created
						Err(err) if !TableError::is_conflict(&err) => {
							match self.receipt(today, token).await {
								Ok(Some(record)) => record.xok(),
								_ => Err(err),
							}
						}
						answer => answer,
					}
				}
			})
			.await?;
		// the change landed whatever the cleanup does, and a later one
		// expires what this could not
		if token.is_some_and(Self::expires)
			&& let Err(err) = self.expire_receipts(today).await
		{
			warn!("verb receipts were not expired: {err}");
		}
		match answer {
			Some(record) => {
				self.takedowns.labeled(&self.store, record).await?.xsome()
			}
			None => None,
		}
		.xok()
	}

	/// Make the change once: the record read, changed and landed with its
	/// receipt, which the apply refuses where today or yesterday holds one,
	/// so the receipts are read only once a change is refused.
	async fn attempt<Fut: Future<Output = Result<Vec<TableWrite>>>>(
		&self,
		key: &Rkey,
		ops: &[RecordOp],
		token: Option<Uuid>,
		today: Date,
		also: &impl Fn() -> Fut,
	) -> Result<Option<StoredRecord>> {
		let (held, precondition) = self.held(key).await?;
		let made = match self.restored(key, ops, held.as_ref())? {
			Some(restored) => Some(restored),
			None => {
				let made = self.make(key, ops, held.as_ref())?;
				if made.is_some()
					&& let Some(held) = &held
				{
					self.refuse_hidden(held).await?;
				}
				if let Some(made) = &made {
					self.validate(made, held.as_ref()).await?;
				}
				made
			}
		};
		let mut writes = also().await?;
		writes.push(match made.clone() {
			Some(made) => TableWrite::Put {
				table: self.collection().as_str().into(),
				row: made.into_row(self.collection())?,
				precondition,
			},
			None => TableWrite::Remove {
				table: self.collection().as_str().into(),
				key: key.as_str().into(),
				precondition,
			},
		});
		if let Some(token) = token {
			let receipts = self.store.table::<VerbReceipt>();
			// removes nothing, the apply conflicting where there is one
			writes.push(TableWrite::Remove {
				table: receipts.spec().clone(),
				key: VerbReceipt::key_of(today.add_days(-1), token),
				precondition: Precondition::Absent,
			});
			writes.push(receipts.put_write(
				VerbReceipt {
					day: today,
					token,
					record: made.clone(),
				},
				Precondition::Absent,
			)?);
		}
		self.store.apply(writes).await?;
		if made.is_none()
			&& let Some(held) = &held
		{
			RemovedRecords::remember(&self.store, self.collection(), held)?;
		}
		made.xok()
	}

	/// The record `ops` put back where nothing is `held`, `None` where they
	/// make another than was removed there a moment ago: each op checked
	/// against the grants as any, its value against no field.
	fn restored(
		&self,
		key: &Rkey,
		ops: &[RecordOp],
		held: Option<&StoredRecord>,
	) -> Result<Option<StoredRecord>> {
		let (None, Some((RecordOp::Create { value }, moves))) =
			(held, ops.split_first())
		else {
			return Ok(None);
		};
		let author = self.caller.did();
		for op in ops {
			self.decl.grants.check(
				self.collection(),
				key,
				op,
				&self.context(author),
			)?;
		}
		// what moves its counters from where a create starts them
		let mut value = value.clone();
		for op in moves {
			op.make_on(&mut value, &self.decl.grants)?;
		}
		RemovedRecords::is_removed(&self.store, self.collection(), key, &value)
			.then(|| StoredRecord {
				key: key.clone(),
				value,
				author: author.cloned(),
				labels: Vec::new(),
			})
			.xok()
	}

	/// What the change `token` names made, today or yesterday, `None` where
	/// it left no receipt.
	async fn receipt(
		&self,
		today: Date,
		token: Option<Uuid>,
	) -> Result<Option<Option<StoredRecord>>> {
		let Some(token) = token else {
			return Ok(None);
		};
		let receipts = self.store.table::<VerbReceipt>();
		for day in [today, today.add_days(-1)] {
			if let Some(receipt) =
				receipts.get(VerbReceipt::key_of(day, token)).await?
			{
				return receipt.record.xsome().xok();
			}
		}
		Ok(None)
	}

	/// Whether the change `token` names expires old receipts, one in
	/// [`Self::EXPIRE_ONE_IN`] by the token's random end.
	fn expires(token: Uuid) -> bool {
		token.as_bytes()[15].is_multiple_of(Self::EXPIRE_ONE_IN)
	}

	/// The record `ops` make of `held`, each checked against the grants,
	/// `None` once deleted.
	pub(super) fn make(
		&self,
		key: &Rkey,
		ops: &[RecordOp],
		held: Option<&StoredRecord>,
	) -> Result<Option<StoredRecord>> {
		let default =
			|| self.decl.default_value().unwrap_or(Value::Map(default()));
		let mut record = held.cloned();
		for op in ops {
			let author = match op {
				RecordOp::Create { .. } => self.caller.did(),
				_ => record.as_ref().and_then(|record| record.author.as_ref()),
			};
			self.decl.grants.check(
				self.collection(),
				key,
				op,
				&self.context(author),
			)?;
			record = match (op, record) {
				(RecordOp::Create { .. }, Some(_)) => {
					return Err(HttpError::new(
						StatusCode::CONFLICT,
						format!(
							"`{}/{key}` exists, so it is created by no one",
							self.collection()
						),
					)
					.into());
				}
				(RecordOp::Create { value }, None) => {
					self.refuse_counters(key, value)?;
					if let Some(fields) =
						self.decl.fields.as_ref().filter(|_| !self.decl.typed)
					{
						self.decl.check_required(fields, value).map_err(
							|err| HttpError::bad_request(err.to_string()),
						)?;
					}
					let mut made = default();
					made.merge(value.clone());
					StoredRecord {
						key: key.clone(),
						value: made,
						author: self.caller.did().cloned(),
						labels: Vec::new(),
					}
					.xsome()
				}
				(RecordOp::Delete, _) => None,
				// a minted key names a record once held, so one that is not
				// was removed, and no edit brings it back but the package's
				// own, which merges what a person's devices did apart
				(_, None)
					if self.held_only
						|| (self.decl.key == RecordKeyKind::Tid
							&& self.caller != Caller::Package) =>
				{
					return Err(HttpError::new(
						StatusCode::GONE,
						format!(
							"`{}/{key}` is not there to change, so it was \
							 removed or its key is mistaken",
							self.collection()
						),
					)
					.into());
				}
				// a record nobody wrote holds its default
				(op, record) => {
					let mut record = record.unwrap_or_else(|| StoredRecord {
						key: key.clone(),
						value: default(),
						author: None,
						labels: Vec::new(),
					});
					op.make_on(&mut record.value, &self.decl.grants)?;
					record.xsome()
				}
			};
		}
		record.xok()
	}

	/// Refuse a created record setting a counter other than its default,
	/// which only an increment moves.
	fn refuse_counters(&self, key: &Rkey, value: &Value) -> Result {
		let default = self.decl.default_value().unwrap_or(Value::Null);
		for field in self.decl.grants.counters() {
			let path = FieldPath::parse(field);
			match value.get_path(path.as_slice()) {
				Some(set) if Some(set) != default.get_path(path.as_slice()) => {
					return Err(HttpError::bad_request(format!(
						"a create of `{}/{key}` sets the counter `{field}`, \
						 which starts at its default and moves by increment \
						 and decrement alone",
						self.collection()
					))
					.into());
				}
				_ => {}
			}
		}
		OK
	}

	/// Refuse a change of `held` where it is taken down and the caller has no
	/// say in that.
	async fn refuse_hidden(&self, held: &StoredRecord) -> Result {
		let held = self.takedowns.labeled(&self.store, held.clone()).await?;
		match self.takedowns.is_reviewed_by(&self.context(None))
			|| !self.takedowns.hides(&held)
		{
			true => OK,
			false => Err(HttpError::new(
				StatusCode::FORBIDDEN,
				format!(
					"`{}/{}` was taken down by the package's moderators, so \
					 its author removes it and nobody else changes it",
					self.collection(),
					held.key
				),
			)
			.into()),
		}
	}

	/// Refuse a label kept elsewhere than beside its subject, where a reader
	/// of that would not find it.
	fn check_label(&self, record: &StoredRecord) -> Result {
		let Some(subject) = &self.decl.labels else {
			return OK;
		};
		let label = record.value.clone().into_serde::<LabelRow>()?;
		match label.is_kept_at(&record.key) {
			true => OK,
			false => Err(HttpError::bad_request(format!(
				"a label of `{subject}/{}` is keyed `{}<tid>`, never `{}`",
				label.subject,
				LabelRow::prefix(&label.subject),
				record.key
			))
			.into()),
		}
	}

	/// Refuse a record the collection's fields refuse, a key they do not
	/// declare too unless the record `held` has it as it is, ie of a field
	/// since removed, wherever in its list the item holding it now stands.
	pub(super) async fn validate(
		&self,
		record: &StoredRecord,
		held: Option<&StoredRecord>,
	) -> Result {
		let Some(fields) = &self.decl.fields else {
			return OK;
		};
		// a field declared since the record was written reads its default
		let mut completed = self.decl.complete(record.value.clone());
		let mut errors = fields.validate(&mut completed).await;
		errors.retain(|error| {
			!(error.undeclared
				&& held.zip(record.value.get_path(&error.path)).is_some_and(
					|(held, value)| {
						Self::is_held(&held.value, &error.path, value)
					},
				))
		});
		match errors.is_empty() {
			true => self.check_label(record),
			false => Err(HttpError::bad_request(format!(
				"`{}/{}` would hold what its fields refuse: {}",
				self.collection(),
				record.key,
				errors
					.iter()
					.map(ToString::to_string)
					.collect::<Vec<_>>()
					.join("; ")
			))
			.into()),
		}
	}

	/// Whether `held` holds `value` at `path`, any item of a list standing
	/// for the one it names.
	fn is_held(held: &Value, path: &[FieldSegment], value: &Value) -> bool {
		match (path, held) {
			([], held) => held == value,
			([FieldSegment::ArrayIndex(_), rest @ ..], Value::List(items)) => {
				items.iter().any(|item| Self::is_held(item, rest, value))
			}
			([segment, rest @ ..], held) => held
				.get_path(core::slice::from_ref(segment))
				.is_some_and(|held| Self::is_held(held, rest, value)),
		}
	}

	/// Expire at most [`Self::EXPIRE_PER_CHANGE`] receipts of the days
	/// before yesterday.
	async fn expire_receipts(&self, today: Date) -> Result {
		let receipts = self.store.table::<VerbReceipt>();
		let expired = receipts
			.scan(
				Scan::default()
					.before(today.add_days(-1).to_string())
					.limit(Self::EXPIRE_PER_CHANGE),
			)
			.await?
			.rows
			.iter()
			.map(TableStoreRow::key)
			.collect::<Vec<_>>();
		if expired.is_empty() {
			return OK;
		}
		receipts
			.store()
			.expire(receipts.spec().clone(), expired)
			.await
	}
}

/// The record one change made, keyed by its UTC day and token,
/// `<date>:<token>`, so the receipts of a day scan together and the oldest
/// first, beside the package's records in their partition.
#[derive(Debug, Clone, Serialize, Deserialize, TypePath)]
struct VerbReceipt {
	/// The UTC day the change landed.
	#[serde(skip)]
	day: Date,
	/// The change's token.
	#[serde(skip)]
	token: Uuid,
	/// The record it made, `None` once deleted.
	record: Option<StoredRecord>,
}

impl VerbReceipt {
	/// The key of the receipt `token` left on `day`.
	fn key_of(day: Date, token: Uuid) -> TableKey {
		format!("{day}:{token}").into()
	}
}

/// Kept apart from the package's collections, its table named as none is and
/// its [`collection`](TableStoreRow::collection) `None`: the writer's own
/// idempotency log beneath the records it writes, read by nothing else and
/// holding nothing a grant could be asked of.
impl TableStoreRow for VerbReceipt {
	fn table_name() -> SmolStr { "verb_receipt".into() }
	fn key(&self) -> TableKey { Self::key_of(self.day, self.token) }
	fn from_row(key: &TableKey, row: Row) -> Result<Self> {
		let (day, token) = key.split_once(':').ok_or_else(|| {
			bevyhow!("verb receipt `{key}` is not keyed `<date>:<token>`")
		})?;
		let mut row = AtprotoValue::from_wire(row.into_json_form())?.decode();
		if let Value::Map(map) = &mut row {
			map.remove("$type");
		}
		Self {
			day: Date::parse(day)?,
			token: Uuid::parse_str(token)?,
			..row.into_serde()?
		}
		.xok()
	}
}

#[cfg(test)]
mod test {
	use super::VerbReceipt;
	use crate::prelude::*;
	use beet_core::prelude::*;

	fn ada() -> Caller {
		Caller::Account(Did::parse("did:web:ada.example").unwrap())
	}
	fn bob() -> Caller {
		Caller::Account(Did::parse("did:web:bob.example").unwrap())
	}

	fn grantees(text: &str) -> Vec<Grantee> {
		Grantee::parse_list(text).unwrap()
	}

	/// A `tid` keyed collection of `fields`, each `(name, set grantees)` a
	/// string field, its record verbs read, create and delete.
	fn decl(
		name: &str,
		[read, create, delete]: [&str; 3],
		fields: &[(&str, &str)],
	) -> CollectionDecl {
		let mut grants = Grants {
			read: grantees(read),
			create: grantees(create),
			delete: grantees(delete),
			set: None,
			fields: default(),
		};
		for (field, set) in fields {
			grants.fields.insert((*field).into(), FieldGrants {
				set: Some(grantees(set)),
				..default()
			});
		}
		CollectionDecl {
			name: Nsid::parse(name).unwrap(),
			owner: Owner::Package,
			from: None,
			kept: default(),
			permissions: default(),
			key: RecordKeyKind::Tid,
			grants,
			fields: Some(ValueSchema::Struct(StructSchema {
				fields: fields
					.iter()
					.map(|(field, _)| {
						NamedFieldSchema::new(
							*field,
							ValueSchema::String(default()),
						)
						.with_on_missing(OnMissing::Zero)
					})
					.collect(),
				..default()
			})),
			fields_document: None,
			seed: None,
			typed: false,
			component: false,
			labels: None,
		}
	}

	fn store() -> TableStore { TableStore::new(InMemoryTableStore::new()) }

	fn key() -> Rkey { Rkey::parse("3lf2a7kq3xc2a").unwrap() }

	fn set(field: &str, value: &str) -> RecordOp {
		RecordOp::Set {
			value: value!({ field: value }),
		}
	}

	fn create(field: &str, value: &str) -> RecordOp {
		RecordOp::Create {
			value: value!({ field: value }),
		}
	}

	/// The refusal `result` errs with.
	fn refusal<T: core::fmt::Debug>(result: Result<T>) -> GrantRefusal {
		GrantRefusal::of(&result.unwrap_err()).unwrap().clone()
	}

	async fn count(writer: &RecordWriter) -> Value {
		writer
			.read(&Rkey::SELF)
			.await
			.unwrap()
			.unwrap()
			.value
			.get("count")
			.cloned()
			.unwrap()
	}

	#[beet_core::test]
	async fn concurrent_increments_all_count() {
		let store = store();
		let writer = |_| {
			RecordWriter::new(
				store.clone(),
				RecordWriter::counter_decl(),
				Caller::Anonymous,
			)
		};
		async_ext::try_join_all((0..3).map(writer).map(|writer| async move {
			writer
				.apply(&Rkey::SELF, vec![RecordOp::increment("count")], None)
				.await
		}))
		.await
		.unwrap();
		count(&writer(0)).await.xpect_eq(Value::Int(3));
	}

	/// REGRESSION: a field declared `required` once records were held refused
	/// every change of those.
	#[beet_core::test]
	async fn a_field_required_since_strands_no_record() {
		let store = store();
		let mut decl = decl("org.beet.beetmania.task", ["anyone"; 3], &[(
			"title", "anyone",
		)]);
		RecordWriter::new(store.clone(), decl.clone(), Caller::Anonymous)
			.apply(&key(), vec![create("title", "beets")], None)
			.await
			.unwrap();
		let Some(ValueSchema::Struct(fields)) = &mut decl.fields else {
			unreachable!()
		};
		let mut reporter =
			NamedFieldSchema::new("reporter", ValueSchema::String(default()));
		reporter.required = true;
		fields.fields.push(reporter);
		RecordWriter::new(store, decl, Caller::Anonymous)
			.apply(&key(), vec![set("title", "borscht")], None)
			.await
			.unwrap()
			.unwrap()
			.value["title"]
			.xpect_eq(Value::str("borscht"));
	}

	/// What the writer removed a moment ago is let back exactly as it was,
	/// though its fields refuse it as a new record: under its own key alone, in its own store, never another value,
	/// and never to somebody who may not create there.
	#[beet_core::test]
	async fn what_was_removed_is_let_back_as_it_was() {
		let older = value!({ "title": "beets", "votes": 3 });
		let other = value!({ "title": "turnips", "votes": 3 });
		let plant = async |store: &TableStore| {
			let record = StoredRecord {
				key: key(),
				value: older.clone(),
				author: None,
				labels: Vec::new(),
			};
			let task = nsid!("org.beet.beetmania.task");
			store
				.put(
					task.as_str(),
					record.into_row(&task).unwrap(),
					Precondition::Absent,
				)
				.await
				.unwrap();
		};
		let task = |create: &str| {
			decl("org.beet.beetmania.task", ["anyone", create, "anyone"], &[
				("summary", "anyone"),
			])
		};
		let writer = |store: &TableStore, create: &str| {
			RecordWriter::new(store.clone(), task(create), Caller::Anonymous)
		};
		let restore = |value: &Value| {
			vec![RecordOp::Create {
				value: value.clone(),
			}]
		};
		let (store, elsewhere) =
			(store(), TableStore::new(InMemoryTableStore::new()));
		plant(&store).await;
		let anyone = writer(&store, "anyone");
		anyone
			.apply(&key(), vec![RecordOp::Delete], None)
			.await
			.unwrap();

		let refused = async |writer: &RecordWriter, key: &Rkey, value| {
			HttpError::from_opaque(
				writer.apply(key, restore(value), None).await.unwrap_err(),
			)
			.status_code
		};
		refused(&anyone, &key(), &other)
			.await
			.xpect_eq(StatusCode::BAD_REQUEST);
		refused(&anyone, &Rkey::parse("3lf2a7kq3xc2b").unwrap(), &older)
			.await
			.xpect_eq(StatusCode::BAD_REQUEST);
		refused(&writer(&elsewhere, "anyone"), &key(), &older)
			.await
			.xpect_eq(StatusCode::BAD_REQUEST);
		let refusal = writer(&store, "nobody")
			.apply(&key(), restore(&older), None)
			.await
			.unwrap_err();
		CloneError::find::<GrantRefusal>(&refusal).xpect_some();
		anyone.list().await.unwrap().xpect_empty();

		anyone
			.apply(&key(), restore(&older), None)
			.await
			.unwrap()
			.unwrap()
			.value
			.xpect_eq(older.clone());
		anyone
			.held_value(&key())
			.await
			.unwrap()
			.xpect_eq(Some(older.clone()));
	}

	/// A required field left out is the caller's to put right, never stored
	/// empty.
	#[beet_core::test]
	async fn a_create_without_a_required_field_is_refused() {
		let mut decl = decl("org.beet.beetmania.task", ["anyone"; 3], &[
			("title", "anyone"),
			("note", "anyone"),
		]);
		let Some(ValueSchema::Struct(fields)) = &mut decl.fields else {
			unreachable!()
		};
		fields.fields[1].required = false;
		let writer = RecordWriter::new(store(), decl, Caller::Anonymous);
		let refused = writer
			.apply(&key(), vec![create("note", "beets")], None)
			.await
			.unwrap_err();
		refused.to_string().xpect_contains("required field `title`");
		HttpError::from_opaque(refused)
			.status_code
			.xpect_eq(StatusCode::BAD_REQUEST);
		writer.list().await.unwrap().xpect_empty();
		writer
			.apply(&key(), vec![create("title", "beets")], None)
			.await
			.unwrap();
	}

	#[beet_core::test]
	async fn a_forged_count_is_refused() {
		let writer = RecordWriter::new(
			store(),
			RecordWriter::counter_decl(),
			Caller::Anonymous,
		);
		refusal(
			writer
				.apply(
					&Rkey::SELF,
					vec![RecordOp::Set {
						value: value!({ "count": 1_000_000 }),
					}],
					None,
				)
				.await,
		)
		.kind
		.xpect_eq(GrantRefusalKind::Counter);
		refusal(
			writer
				.apply(
					&Rkey::SELF,
					vec![RecordOp::Increment {
						field: "count".into(),
						by: 1_000_000,
					}],
					None,
				)
				.await,
		)
		.kind
		.xpect_eq(GrantRefusalKind::Step { by: 1_000_000 });
		// the package's own process moves it as far as it likes
		RecordWriter::new(
			writer.store.clone(),
			RecordWriter::counter_decl(),
			Caller::Package,
		)
		.apply(
			&Rkey::SELF,
			vec![RecordOp::Increment {
				field: "count".into(),
				by: 5,
			}],
			None,
		)
		.await
		.unwrap();
		count(&writer).await.xpect_eq(Value::Int(5));
	}

	#[beet_core::test]
	async fn a_token_applies_once() {
		let writer = RecordWriter::new(
			store(),
			RecordWriter::counter_decl(),
			Caller::Anonymous,
		);
		let token = uuid_ext::now_v7();
		for _ in 0..3 {
			writer
				.apply(
					&Rkey::SELF,
					vec![RecordOp::increment("count")],
					Some(token),
				)
				.await
				.unwrap();
		}
		count(&writer).await.xpect_eq(Value::Int(1));
		writer
			.apply(
				&Rkey::SELF,
				vec![RecordOp::increment("count")],
				Some(uuid_ext::now_v7()),
			)
			.await
			.unwrap();
		count(&writer).await.xpect_eq(Value::Int(2));
	}

	/// A token ending in `end`, which decides whether its change expires.
	fn token_ending(end: u8) -> Uuid {
		let mut bytes = *Uuid::new_v4().as_bytes();
		bytes[15] = end;
		Uuid::from_bytes(bytes)
	}

	/// Each trip may cross a network, so a change makes two: the record's
	/// read and the apply.
	#[beet_core::test]
	async fn a_change_is_one_read_and_one_apply() {
		let faulty = FaultyTableStore::new(InMemoryTableStore::new());
		let writer = RecordWriter::new(
			TableStore::new(faulty.clone()),
			RecordWriter::counter_decl(),
			Caller::Anonymous,
		);
		for _ in 0..2 {
			writer
				.apply(
					&Rkey::SELF,
					vec![RecordOp::increment("count")],
					Some(token_ending(1)),
				)
				.await
				.unwrap();
		}
		[TableOp::Get, TableOp::Apply, TableOp::Scan]
			.map(|op| faulty.calls(op))
			.xpect_eq([2, 2, 0]);
	}

	/// A change sent again the day after finds the receipt it left.
	#[beet_core::test]
	async fn a_token_applies_once_across_midnight() {
		let store = store();
		let writer = RecordWriter::new(
			store.clone(),
			RecordWriter::counter_decl(),
			Caller::Anonymous,
		);
		let token = token_ending(1);
		let yesterday = Date::today().add_days(-1);
		store
			.table::<VerbReceipt>()
			.put(VerbReceipt {
				day: yesterday,
				token,
				record: None,
			})
			.await
			.unwrap();
		writer
			.apply(&Rkey::SELF, vec![RecordOp::increment("count")], Some(token))
			.await
			.unwrap()
			.xpect_none();
		writer.read(&Rkey::SELF).await.unwrap().xpect_none();
		store
			.table::<VerbReceipt>()
			.get(VerbReceipt::key_of(yesterday, token))
			.await
			.unwrap()
			.xpect_some();
	}

	/// A create sent again answers what it created, never that it is there.
	#[beet_core::test]
	async fn a_create_sent_again_answers_its_record() {
		let notes = decl(
			"org.beet.beetmania.note",
			["anyone", "anyone", "author"],
			&[("text", "author")],
		);
		let writer = RecordWriter::new(store(), notes, ada());
		let token = Some(token_ending(1));
		let first = writer
			.apply(&key(), vec![create("text", "hi")], token)
			.await
			.unwrap();
		first.is_some().xpect_true();
		writer
			.apply(&key(), vec![create("text", "hi")], token)
			.await
			.unwrap()
			.xpect_eq(first);
	}

	/// Old receipts go with the changes whose tokens say so, and no others.
	#[beet_core::test]
	async fn one_change_in_a_few_expires_receipts() {
		let store = store();
		let writer = RecordWriter::new(
			store.clone(),
			RecordWriter::counter_decl(),
			Caller::Anonymous,
		);
		let (day, token) = (Date::today().add_days(-2), token_ending(1));
		let old = VerbReceipt::key_of(day, token);
		let receipts = store.table::<VerbReceipt>();
		receipts
			.put(VerbReceipt {
				day,
				token,
				record: None,
			})
			.await
			.unwrap();
		for (end, is_held) in [(1, true), (0, false)] {
			writer
				.apply(
					&Rkey::SELF,
					vec![RecordOp::increment("count")],
					Some(token_ending(end)),
				)
				.await
				.unwrap();
			receipts
				.get(old.clone())
				.await
				.unwrap()
				.is_some()
				.xpect_eq(is_held);
		}
	}

	#[beet_core::test]
	async fn team_todos_are_their_members() {
		let todos = decl(
			"org.beet.beetmania.todo",
			["members", "members", "author"],
			&[("title", "members")],
		);
		let store = store();
		let writer = |caller: Caller, read: bool| {
			let access =
				MemberAccess::listed(caller.did().unwrap().clone(), read, read);
			RecordWriter::new(store.clone(), todos.clone(), caller)
				.with_access(access.into())
		};
		// a stranger creates none
		refusal(
			writer(bob(), false)
				.apply(&key(), vec![create("title", "Sow")], None)
				.await,
		)
		.kind
		.xpect_eq(GrantRefusalKind::NotHeld {
			holders: vec![Grantee::Members],
		});
		let created = writer(ada(), true)
			.apply(&key(), vec![create("title", "Sow")], None)
			.await
			.unwrap()
			.unwrap();
		created.author.xpect_eq(ada().did().cloned());
		// another member sets a field of ada's
		writer(bob(), true)
			.apply(&key(), vec![set("title", "Sow beets")], None)
			.await
			.unwrap()
			.unwrap()
			.value
			.xpect_eq(value!({ "title": "Sow beets" }));
		// the author, not the setter, removes it
		refusal(
			writer(bob(), true)
				.apply(&key(), vec![RecordOp::Delete], None)
				.await,
		)
		.verb
		.xpect_eq(RecordVerb::Delete);
		writer(ada(), true)
			.apply(&key(), vec![RecordOp::Delete], None)
			.await
			.unwrap()
			.xpect_none();
	}

	/// The status `result` answers its caller with.
	fn status<T: core::fmt::Debug>(result: Result<T>) -> StatusCode {
		result
			.unwrap_err()
			.downcast_ref::<HttpError>()
			.unwrap()
			.status_code
	}

	/// An edit of a record removed is refused, where it made one nobody wrote
	/// holding the edited field alone.
	#[beet_core::test]
	async fn an_edit_brings_no_removed_record_back() {
		let mut messages = decl(
			"org.beet.beetmania.message",
			["anyone", "signed-in", "author"],
			&[("text", "signed-in")],
		);
		messages.grants.fields.insert("likes".into(), FieldGrants {
			increment: Some(vec![Grantee::Anyone]),
			..default()
		});
		let writer = RecordWriter::new(store(), messages, ada());
		let key = key();
		let apply = |ops| writer.apply(&key, ops, None);
		apply(vec![create("text", "hi")]).await.unwrap();
		status(apply(vec![create("text", "hi")]).await)
			.xpect_eq(StatusCode::CONFLICT);
		apply(vec![RecordOp::Delete]).await.unwrap();
		for edit in [set("text", "bye"), RecordOp::increment("likes")] {
			status(apply(vec![edit]).await).xpect_eq(StatusCode::GONE);
		}
		writer.read(&key).await.unwrap().xpect_none();
		// a key of another kind is the caller's mistake
		status(
			writer
				.apply(&Rkey::SELF, vec![create("text", "hi")], None)
				.await,
		)
		.xpect_eq(StatusCode::BAD_REQUEST);
	}

	#[beet_core::test]
	async fn chat_is_edited_by_its_author() {
		let chat = decl(
			"org.beet.beetmania.message",
			["anyone", "signed-in", "author"],
			&[("text", "author")],
		);
		let store = store();
		let writer =
			|caller| RecordWriter::new(store.clone(), chat.clone(), caller);
		refusal(
			writer(Caller::Anonymous)
				.apply(&key(), vec![create("text", "hi")], None)
				.await,
		)
		.verb
		.xpect_eq(RecordVerb::Create);
		writer(ada())
			.apply(&key(), vec![create("text", "hi")], None)
			.await
			.unwrap();
		let refused = refusal(
			writer(bob())
				.apply(&key(), vec![set("text", "bye")], None)
				.await,
		);
		refused.field.xpect_eq(Some(SmolStr::from("text")));
		refused.to_string().xpect_contains("the record's author");
		writer(ada())
			.apply(&key(), vec![set("text", "hello")], None)
			.await
			.unwrap()
			.unwrap()
			.value
			.xpect_eq(value!({ "text": "hello" }));
	}

	#[beet_core::test]
	async fn a_high_score_is_created_by_its_action() {
		let scores = decl(
			"org.beet.beetmania.score",
			["anyone", "action:scores/submit", "nobody"],
			&[("name", "nobody")],
		);
		let store = store();
		let writer =
			|caller| RecordWriter::new(store.clone(), scores.clone(), caller);
		refusal(
			writer(ada())
				.apply(&key(), vec![create("name", "ada")], None)
				.await,
		)
		.to_string()
		.xpect_contains("the action `scores/submit` alone, so call it");
		refusal(
			writer(Caller::Action(fwd_path!("scores/forge")))
				.apply(&key(), vec![create("name", "ada")], None)
				.await,
		);
		writer(Caller::Action(fwd_path!("scores/submit")))
			.apply(&key(), vec![create("name", "ada")], None)
			.await
			.unwrap();
	}

	/// A moderator deletes another's message, and a member who is none is
	/// refused by the role's name.
	#[beet_core::test]
	async fn a_moderator_deletes_what_a_member_may_not() {
		let messages = decl(
			"org.beet.beetmania.message",
			["anyone", "signed-in", "author, role:moderator"],
			&[("text", "author")],
		);
		let store = store();
		let writer = |caller: Caller, role: RoleId| {
			let access = MemberAccess {
				roles: vec![role],
				..MemberAccess::none(caller.did().unwrap().clone())
			};
			RecordWriter::new(store.clone(), messages.clone(), caller)
				.with_access(access.into())
		};
		writer(ada(), RoleId::MEMBER)
			.apply(&key(), vec![create("text", "hi")], None)
			.await
			.unwrap();
		refusal(
			writer(bob(), RoleId::MEMBER)
				.apply(&key(), vec![RecordOp::Delete], None)
				.await,
		)
		.to_string()
		.xpect_contains(
			"the record's author or whoever holds the role `moderator`",
		);
		writer(bob(), RoleId::parse("moderator").unwrap())
			.apply(&key(), vec![RecordOp::Delete], None)
			.await
			.unwrap()
			.xpect_none();
	}

	/// A message its moderator took down is gone to everyone but its author,
	/// who may remove it and nothing more, and them; who did it is their own
	/// to know.
	#[beet_core::test]
	async fn a_moderator_takes_a_message_down() {
		let messages = decl(
			"org.beet.beetmania.message",
			["anyone", "signed-in", "author"],
			&[("text", "author, members")],
		);
		let moderators =
			|| vec![Grantee::Role(RoleId::parse("moderator").unwrap())];
		let mut collections = Collections(vec![
			messages.clone(),
			CollectionDecl::labeling(
				nsid!("org.beet.beetmania.messageLabel"),
				messages.name.clone(),
			)
			.with_grant(RecordVerb::Create, moderators())
			.with_grant(RecordVerb::Delete, moderators()),
		]);
		collections.fill_labels().unwrap();
		let labels = collections.0[1].clone();
		let store = store();
		// who asks of either collection, holding `role`
		let records = |caller: Caller, role: Option<&str>| {
			let access = caller
				.did()
				.map(|did| MemberAccess {
					read: true,
					roles: role
						.map(|role| RoleId::parse(role).unwrap())
						.into_iter()
						.collect(),
					..MemberAccess::none(did.clone())
				})
				.map(CallerAccess::from)
				.unwrap_or_default();
			let records = Records::user(store.clone())
				.with_package(store.clone())
				.with_collections(&collections)
				.with_caller(caller, access);
			async move |collection: &Nsid| {
				records.package_writer(collection).await.unwrap()
			}
		};
		let author = records(ada(), None);
		let moderator = records(bob(), Some("moderator"));
		let visitor = records(Caller::Anonymous, None);
		let other = Rkey::parse("3lf2a7kq3xc2b").unwrap();
		for key in [key(), other.clone()] {
			author(&messages.name)
				.await
				.apply(&key, vec![create("text", "hi")], None)
				.await
				.unwrap();
		}

		let label = LabelRow::new(key(), LabelValue::TAKEDOWN);
		let labeled = || {
			vec![RecordOp::Create {
				value: Value::from_serde(&label).unwrap(),
			}]
		};
		let label_key = LabelRow::key_of(&key()).unwrap();
		refusal(
			author(&labels.name)
				.await
				.apply(&label_key, labeled(), None)
				.await,
		);
		// beside another row it would never be found
		moderator(&labels.name)
			.await
			.apply(&LabelRow::key_of(&other).unwrap(), labeled(), None)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("is keyed");
		moderator(&labels.name)
			.await
			.apply(&label_key, labeled(), None)
			.await
			.unwrap();

		for (asks, is_shown) in
			[(&visitor, false), (&author, true), (&moderator, true)]
		{
			let writer = asks(&messages.name).await;
			writer
				.read(&key())
				.await
				.unwrap()
				.map(|record| record.labels)
				.xpect_eq(is_shown.then(|| vec![LabelValue::TAKEDOWN]));
			writer
				.list()
				.await
				.unwrap()
				.len()
				.xpect_eq(1 + is_shown as usize);
		}
		// a page the server renders is anyone's
		let page = Records::user(store.clone())
			.with_package(store.clone())
			.with_collections(&collections);
		page.stored(&RecordId::named(messages.name.clone(), key()))
			.await
			.unwrap()
			.xpect_none();
		page.list(&messages.name).await.unwrap().len().xpect_eq(1);

		for (asks, is_told) in [(&visitor, false), (&moderator, true)] {
			asks(&labels.name)
				.await
				.read(&label_key)
				.await
				.unwrap()
				.unwrap()
				.author
				.is_some()
				.xpect_eq(is_told);
		}

		author(&messages.name)
			.await
			.apply(&key(), vec![set("text", "bye")], None)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("taken down");
		author(&messages.name)
			.await
			.apply(&key(), vec![RecordOp::Delete], None)
			.await
			.unwrap()
			.xpect_none();
	}

	/// What an account taken down in the package's space wrote is hidden as
	/// its records there are.
	#[beet_core::test]
	async fn an_account_taken_down_takes_its_rows() {
		let messages = decl(
			"org.beet.beetmania.message",
			["anyone", "signed-in", "author"],
			&[("text", "author")],
		);
		let store = store();
		for (caller, key) in [
			(ada(), key()),
			(bob(), Rkey::parse("3lf2a7kq3xc2b").unwrap()),
		] {
			RecordWriter::new(store.clone(), messages.clone(), caller)
				.apply(&key, vec![create("text", "hi")], None)
				.await
				.unwrap();
		}
		let space = Pds::temp().package_space("chat").unwrap();
		space.create_space().await.unwrap();
		let page = Records::user(store.clone())
			.with_package(store.clone())
			.with_collections(&Collections(vec![messages.clone()]))
			.with_space(SpaceMembers::new(space.clone(), None));
		page.list(&messages.name).await.unwrap().len().xpect_eq(2);
		space
			.put(&Rkeyed::new(
				Rkey::from(Tid::now()),
				LabelRecord::new(
					LabelSubject::Account(ada().did().unwrap().clone()),
					LabelValue::TAKEDOWN,
				),
			))
			.await
			.unwrap();
		page.list(&messages.name)
			.await
			.unwrap()
			.into_iter()
			.map(|(key, _)| key.to_string())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["3lf2a7kq3xc2b"]);
		page.stored(&RecordId::named(messages.name.clone(), key()))
			.await
			.unwrap()
			.xpect_none();
	}

	/// A record holding a key of a field since removed is still edited, the
	/// key kept, where a write bringing one is refused.
	#[beet_core::test]
	async fn an_undeclared_key_is_kept_and_never_brought() {
		let decl = |fields: Option<ValueSchema>| CollectionDecl {
			fields,
			..decl(
				"org.beet.beetmania.note",
				["anyone", "anyone", "anyone"],
				&[("text", "anyone")],
			)
		};
		let text = ValueSchema::Struct(StructSchema {
			fields: vec![NamedFieldSchema::new(
				"text",
				ValueSchema::String(default()),
			)],
			..default()
		});
		let store = store();
		RecordWriter::new(store.clone(), decl(None), ada())
			.apply(
				&key(),
				vec![RecordOp::Create {
					value: value!({ "text": "hi", "mood": "glad" }),
				}],
				None,
			)
			.await
			.unwrap();
		let writer = RecordWriter::new(store, decl(Some(text)), ada());
		writer
			.apply(&key(), vec![set("text", "bye")], None)
			.await
			.unwrap()
			.unwrap()
			.value
			.xpect_eq(value!({ "text": "bye", "mood": "glad" }));
		writer
			.apply(&key(), vec![set("weather", "wet")], None)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("weather");
	}

	/// A key of a list's item since removed is kept wherever the item moves,
	/// and never brought to another.
	#[beet_core::test]
	async fn an_undeclared_key_moves_with_its_item() {
		let decl = |fields: Option<ValueSchema>| CollectionDecl {
			fields,
			..decl(
				"org.beet.beetmania.note",
				["anyone", "anyone", "anyone"],
				&[("lines", "anyone")],
			)
		};
		let lines = ValueSchema::Struct(StructSchema {
			fields: vec![NamedFieldSchema::new(
				"lines",
				ValueSchema::List(ListSchema {
					item: Box::new(ValueSchema::Struct(StructSchema {
						fields: vec![NamedFieldSchema::new(
							"text",
							ValueSchema::String(default()),
						)],
						..default()
					})),
					..default()
				}),
			)],
			..default()
		});
		let store = store();
		RecordWriter::new(store.clone(), decl(None), ada())
			.apply(
				&key(),
				vec![RecordOp::Create {
					value: value!({ "lines": [
						{ "text": "a" },
						{ "text": "b", "mood": "glad" }
					] }),
				}],
				None,
			)
			.await
			.unwrap();
		let writer = RecordWriter::new(store, decl(Some(lines)), ada());
		let moved = value!([{ "text": "b", "mood": "glad" }, { "text": "a" }]);
		writer
			.apply(
				&key(),
				vec![RecordOp::Set {
					value: value!({ "lines": moved.clone() }),
				}],
				None,
			)
			.await
			.unwrap()
			.unwrap()
			.value
			.xpect_eq(value!({ "lines": moved }));
		writer
			.apply(
				&key(),
				vec![RecordOp::Set {
					value: value!({ "lines": [{ "text": "a", "mood": "sad" }] }),
				}],
				None,
			)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("mood");
	}

	#[beet_core::test]
	async fn an_ungranted_verb_is_refused() {
		let notes = decl(
			"org.beet.beetmania.note",
			["anyone", "anyone", "nobody"],
			&[("text", "anyone")],
		);
		let writer = RecordWriter::new(store(), notes, ada());
		writer
			.apply(&key(), vec![create("text", "hi")], None)
			.await
			.unwrap();
		let refused =
			refusal(writer.apply(&key(), vec![RecordOp::Delete], None).await);
		refused.kind.xpect_eq(GrantRefusalKind::NotHeld {
			holders: vec![Grantee::Nobody],
		});
		// a refused op refuses the whole change
		refusal(
			writer
				.apply(&key(), vec![set("text", "bye"), RecordOp::Delete], None)
				.await,
		);
		writer
			.read(&key())
			.await
			.unwrap()
			.unwrap()
			.value
			.xpect_eq(value!({ "text": "hi" }));
	}
}
