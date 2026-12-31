//! [`PdsTableStore`]: a repo's collections as tables.
use crate::prelude::*;
use beet_core::prelude::*;

/// A repo of a [`Pds`] as a [`TableStore`]: a table is a collection, named by
/// its NSID, a key an rkey and a row a record, so a declaration keeping rows
/// on a PDS keeps records. The converge and the blob upload stay inherent on
/// the [`Pds`], as SQL is on the sqlite store.
#[derive(Debug, Clone)]
pub struct PdsTableStore {
	pds: Pds,
}

impl PdsTableStore {
	/// The provider id.
	pub const ID: &'static str = "pds_table";

	/// The collections of the repo `pds` is scoped to.
	pub fn new(pds: Pds) -> Self { Self { pds } }

	/// The collections of the repo a package uri names, whichever package
	/// of it that is, reached as [`PdsStore::from_uri`] reaches it.
	///
	/// ## Errors
	/// Errors as [`PdsStore::from_uri`] does.
	#[cfg(feature = "std")]
	pub fn from_uri(uri: &PackageUri) -> Result<Self> {
		Self::new(PdsStore::from_uri(uri)?.pds().clone()).xok()
	}

	/// The collection `table` names, refused where it is no NSID.
	fn table_collection(table: &TableSpec) -> Result<Nsid> {
		table.collection().ok_or_else(|| {
			bevyhow!(
				"a PDS keeps records, so a table on one is a collection \
				 named by its NSID, not `{}`",
				table.name
			)
		})
	}

	/// The row a record reads as, its data model form as every backend keeps
	/// one, a float still its object, which the reader decodes.
	fn row_of(entry: RecordEntry) -> Result<StoredRow> {
		StoredRow::from_parts(
			TableKey::from(entry.uri.rkey().as_str()),
			entry.cid,
			Row::from_json_form(entry.value.into_wire())?,
		)
		.xok()
	}
}

impl PdsTableStore {
	/// Whether `err` is a batch refused since another writer came between its
	/// check and its write.
	fn is_overtaken(err: &BevyError) -> bool {
		#[cfg(feature = "atproto")]
		if ["RecordNotFound", "RecordAlreadyExists"]
			.iter()
			.any(|name| XrpcError::is(err, name))
		{
			return true;
		}
		RecordConflict::of(err).is_some()
	}

	/// `err`, met writing `key` of `table`, as the table's own conflict where
	/// it is a record's, which a retry answers.
	fn conflict(err: BevyError, table: SmolStr, key: TableKey) -> BevyError {
		match RecordConflict::of(&err) {
			Some(conflict) => TableError::Conflict {
				table,
				key,
				expected: conflict.expected.clone(),
				found: conflict.found.clone(),
			}
			.into(),
			None => err,
		}
	}
}

impl TableWriteLog for PdsTableStore {
	fn place(&self) -> SendBoxedFuture<Result<SmolStr>> {
		let pds = self.pds.clone();
		Box::pin(async move {
			pds.latest_commit()
				.await?
				.map(|commit| SmolStr::from(commit.rev.to_string()))
				.unwrap_or_default()
				.xok()
		})
	}

	fn since(
		&self,
		place: SmolStr,
	) -> SendBoxedFuture<Result<Vec<LoggedTableWrite>>> {
		let pds = self.pds.clone();
		Box::pin(async move {
			let since = match place.is_empty() {
				// a repo never written keeps no log to ask for
				true if pds.latest_commit().await?.is_none() => {
					return Ok(Vec::new());
				}
				true => None,
				false => Some(Tid::parse(&place)?),
			};
			pds.list_repo_ops(since)
				.await?
				.ops
				.into_iter()
				.map(|op| LoggedTableWrite {
					place: op.rev.to_string().into(),
					table: op.collection.as_str().into(),
					key: op.rkey.as_str().into(),
					cid: op.cid,
					replaced: op.prev,
				})
				.collect::<Vec<_>>()
				.xok()
		})
	}
}

impl StoreBackend for PdsTableStore {
	fn id(&self) -> &'static str { Self::ID }

	fn describe(&self) -> String { self.pds.describe() }

	fn region(&self) -> Option<String> { None }

	/// A repo is there for as long as its account is.
	fn store_exists(&self) -> SendBoxedFuture<Result<bool>> {
		Box::pin(async { true.xok() })
	}

	/// Create the space the repo is in, which the public one has none of.
	fn store_create(&self) -> SendBoxedFuture<Result> {
		let pds = self.pds.clone();
		Box::pin(async move {
			pds.create_space().await?;
			OK
		})
	}

	fn store_remove(&self) -> SendBoxedFuture<Result> {
		let refusal = bevyhow!(
			"{} is removed with its account, never by its store",
			self.describe()
		);
		Box::pin(async move { Err(refusal) })
	}
}

impl TableProvider for PdsTableStore {
	fn box_clone_table(&self) -> Box<dyn TableProvider> {
		Box::new(self.clone())
	}

	#[cfg(all(feature = "json", feature = "postcard"))]
	fn document_blobs(&self) -> Option<DocBlobs> {
		DocBlobs::Pds(self.pds.clone()).xsome()
	}

	/// Refused: another repo of the same account is another scope of
	/// its [`Pds`], never a partition of this one.
	fn partition(&self, id: &PartitionId) -> Result<Box<dyn TableProvider>> {
		bevybail!(
			"`{}` has no partition `{id}`: a repo of the same account is \
			 another scope of its `Pds` (`Pds::scoped`)",
			self.describe()
		)
	}

	/// A batch alone, the repo's `applyWrites`.
	fn supports(&self, capability: Capability) -> bool {
		capability == Capability::AtomicApply
	}

	/// Every precondition checked, then the batch applied as one
	/// `applyWrites`, which takes no precondition of its own per record:
	/// correct for one writer, racing a second.
	fn apply(&self, writes: Vec<TableWrite>) -> SendBoxedFuture<Result> {
		let pds = self.pds.clone();
		Box::pin(async move {
			let mut batch = Vec::with_capacity(writes.len());
			for write in writes {
				let collection = Self::table_collection(write.table())?;
				let rkey = Rkey::parse(write.key().as_str())?;
				let found = pds
					.get_record(&collection, &rkey)
					.await?
					.map(|entry| entry.cid);
				let (precondition, table) = match &write {
					TableWrite::Put {
						precondition,
						table,
						..
					}
					| TableWrite::Remove {
						precondition,
						table,
						..
					} => (precondition, table),
				};
				TableError::check(
					precondition,
					&table.name,
					write.key(),
					found.as_ref(),
				)?;
				match (write, found) {
					(TableWrite::Put { row, .. }, found) => {
						let record = Rkeyed::new(
							rkey,
							AtprotoValue::from_wire(
								row.into_row().into_json_form(),
							)?,
						);
						batch.push(match found {
							Some(_) => {
								RecordWrite::Update { collection, record }
							}
							None => RecordWrite::Create { collection, record },
						});
					}
					(TableWrite::Remove { .. }, Some(_)) => {
						batch.push(RecordWrite::Delete { collection, rkey });
					}
					// already gone
					(TableWrite::Remove { .. }, None) => {}
				}
			}
			let Some(first) = batch.first() else {
				return OK;
			};
			let (table, key) = (
				SmolStr::from(first.collection().as_str()),
				TableKey::from(first.rkey().as_str()),
			);
			match pds.apply_writes(batch).await {
				// another writer came between, the repo not saying at which
				Err(err) if Self::is_overtaken(&err) => {
					Err(TableError::Conflict {
						table,
						key,
						expected: Precondition::Any,
						found: None,
					}
					.into())
				}
				applied => applied.map(|_| ()),
			}
		})
	}

	fn get_row(
		&self,
		table: &TableSpec,
		key: &TableKey,
	) -> SendBoxedFuture<Result<Option<StoredRow>>> {
		let pds = self.pds.clone();
		let table = table.clone();
		let key = key.clone();
		Box::pin(async move {
			let collection = Self::table_collection(&table)?;
			pds.get_record(&collection, &Rkey::parse(key.as_str())?)
				.await?
				.map(Self::row_of)
				.transpose()
		})
	}

	fn put_row(
		&self,
		table: &TableSpec,
		row: StoredRow,
		precondition: Precondition,
	) -> SendBoxedFuture<Result> {
		let pds = self.pds.clone();
		let table = table.clone();
		Box::pin(async move {
			let collection = Self::table_collection(&table)?;
			let key = row.key().clone();
			let rkey = Rkey::parse(key.as_str())?;
			let value =
				AtprotoValue::from_wire(row.into_row().into_json_form())?;
			let written = pds
				.put_record_if(
					&collection,
					Rkeyed::new(rkey, value),
					precondition,
				)
				.await;
			written
				.map(|_| ())
				.map_err(|err| Self::conflict(err, table.name, key))
		})
	}

	fn remove_row(
		&self,
		table: &TableSpec,
		key: &TableKey,
		precondition: Precondition,
	) -> SendBoxedFuture<Result> {
		let pds = self.pds.clone();
		let table = table.clone();
		let key = key.clone();
		Box::pin(async move {
			let collection = Self::table_collection(&table)?;
			let rkey = Rkey::parse(key.as_str())?;
			pds.delete_record_if(&collection, &rkey, precondition)
				.await
				.map_err(|err| Self::conflict(err, table.name, key))
		})
	}

	fn is_records_only(&self) -> bool { true }

	/// A space's own log, since a host may write to one without checking the
	/// precondition it was sent ([`XrpcPds`]). The public repo's is checked
	/// everywhere.
	fn write_log(&self) -> Option<Box<dyn TableWriteLog>> {
		self.pds
			.scope()
			.space_ref()
			.is_some()
			.then(|| Box::new(self.clone()) as Box<dyn TableWriteLog>)
	}

	/// The collections a repo within a space holds a record of, which its
	/// listing names. Refused for a public repo, whose listing answers one
	/// collection at a time.
	fn tables(&self) -> SendBoxedFuture<Result<Vec<SmolStr>>> {
		if self.pds.scope().space_ref().is_none() {
			let refusal = bevyhow!(
				"{} cannot list its collections: name the tables, ie \
				 `TableCopy::with_tables`",
				self.describe()
			);
			return Box::pin(async move { Err(refusal) });
		}
		let pds = self.pds.clone();
		Box::pin(async move {
			pds.list_refs()
				.await?
				.into_iter()
				.map(|found| SmolStr::from(found.uri.collection().as_str()))
				.collect::<BTreeSet<_>>()
				.into_iter()
				.collect::<Vec<_>>()
				.xok()
		})
	}

	fn scan_rows(
		&self,
		table: &TableSpec,
		scan: Scan,
	) -> SendBoxedFuture<Result<ScanPage>> {
		let pds = self.pds.clone();
		let table = table.clone();
		Box::pin(async move {
			let collection = Self::table_collection(&table)?;
			let scan = scan.after_key_cursor();
			// a listing is in rkey order, its bounds applied here
			let mut rows = pds
				.list_records(&collection)
				.await?
				.into_iter()
				.map(Self::row_of)
				.collect::<Result<Vec<_>>>()?
				.into_iter()
				.filter(|row| scan.contains(row.key()))
				.collect::<Vec<_>>();
			if scan.reverse {
				rows.reverse();
			}
			let more = scan.limit.is_some_and(|limit| rows.len() > limit);
			if let Some(limit) = scan.limit {
				rows.truncate(limit);
			}
			ScanPage {
				cursor: match more {
					true => rows
						.last()
						.map(|row| ScanCursor::new(row.key().as_str())),
					false => None,
				},
				rows,
			}
			.xok()
		})
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// The record-only cases every backend answers alike.
	#[beet_core::test]
	async fn conformance() {
		table_test::run_records(TableStore::new(PdsTableStore::new(
			Pds::temp(),
		)))
		.await;
	}

	/// Rows are records: a table is a collection, written under a
	/// precondition and scanned in rkey order.
	#[beet_core::test]
	async fn rows_are_records() {
		let store = PdsTableStore::new(Pds::temp());
		let table = TableSpec::new("com.example.note");
		for key in ["b", "a", "c"] {
			let row = Row::from_value(
				value!({"$type": "com.example.note", "text": key}),
			)
			.unwrap();
			store
				.put_row(
					&table,
					StoredRow::new(key, row).unwrap(),
					Precondition::Absent,
				)
				.await
				.unwrap();
		}
		let page = store
			.scan_rows(&table, Scan::default().limit(2))
			.await
			.unwrap();
		page.rows
			.iter()
			.map(|row| row.key().as_str().to_string())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["a".to_string(), "b".to_string()]);
		page.cursor.xpect_some();
		let found = store
			.get_row(&table, &TableKey::from("a"))
			.await
			.unwrap()
			.unwrap();
		store
			.remove_row(&table, &TableKey::from("a"), Precondition::Absent)
			.await
			.unwrap_err();
		store
			.remove_row(
				&table,
				&TableKey::from("a"),
				Precondition::Matches(found.cid().clone()),
			)
			.await
			.unwrap();
		store
			.get_row(&TableSpec::new("not-an-nsid"), &TableKey::from("a"))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("named by its NSID");
	}
}
