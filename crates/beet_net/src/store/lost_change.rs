//! [`LostChange`]: what a sync let another device's change win over, and
//! [`LostChanges`], all of them a device keeps until its user has answered each.
use crate::prelude::*;
use beet_core::prelude::*;
use serde::Deserialize;
use serde::Serialize;

/// A change to a record that lost to one made on another device, kept on the
/// device whose sync merged the two ([`LayerSync`], [`RuntimeSync`]) until its user puts it back or
/// lets it go ([`LostChanges`]).
///
/// It is as private as the record: it lies in the same tables, so it is no
/// part of another account's, and discarding the user's space discards it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct LostChange {
	/// The record's table.
	pub table: SmolStr,
	/// Its key there.
	pub record: TableKey,
	/// Whether it was made on this device, else on another.
	pub is_here: bool,
	/// When this device's sync let it go.
	pub lost_at: Timestamp,
	/// What it was.
	pub change: LostEdit,
}

/// What a [`LostChange`] had made of its record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum LostEdit {
	/// It set `fields`, by path, which the record now has otherwise.
	Set {
		/// The record as that device had it.
		row: Row,
		/// The fields that lost.
		fields: Vec<SmolStr>,
	},
	/// It removed the record, which the other's change brought back.
	Remove,
}

impl TableStoreRow for LostChange {
	fn table_name() -> SmolStr { "sync_lost".into() }
	/// By what was lost, so one merged again is kept once.
	fn key(&self) -> TableKey {
		let side = match self.is_here {
			true => "here",
			false => "elsewhere",
		};
		let lost = match &self.change {
			LostEdit::Set { row, .. } => {
				StoredRow::new(self.record.clone(), row.clone())
					.map(|row| row.cid().to_string())
					.unwrap_or_default()
			}
			LostEdit::Remove => "removed".into(),
		};
		format!("{}/{}/{side}/{lost}", self.table, self.record).into()
	}
}

impl LostChange {
	/// What `side`, one of two versions merged into `merged`, changed since
	/// `base` that `merged` has otherwise, `None` where it lost nothing. A
	/// field it cleared is no words of anybody's, so none that lost. A
	/// scene's patch has none, its later write winning, nor has a record beet
	/// keeps for itself.
	///
	/// ## Errors
	/// Errors where a version is no record.
	pub(crate) fn of(
		table: &str,
		key: &TableKey,
		is_here: bool,
		decl: Option<&CollectionDecl>,
		base: Option<&StoredRow>,
		side: Option<&StoredRow>,
		merged: Option<&StoredRow>,
	) -> Result<Option<Self>> {
		let is_users = ![
			PatchRecord::COLLECTION,
			AuthorizationRecord::COLLECTION,
			SeededMark::COLLECTION,
			UpstreamRecord::COLLECTION,
		]
		.iter()
		.any(|collection| collection.as_str() == table);
		let Some(merged) = merged.filter(|_| is_users) else {
			return None.xok();
		};
		let change = match side {
			None => LostEdit::Remove,
			Some(side) => {
				let base = base.map(Self::value).transpose()?;
				let fields = Self::fields(
					decl,
					base.as_ref(),
					&Self::value(side)?,
					&Self::value(merged)?,
				);
				if fields.is_empty() {
					return None.xok();
				}
				LostEdit::Set {
					row: side.row().clone(),
					fields,
				}
			}
		};
		Self {
			table: table.into(),
			record: key.clone(),
			is_here,
			lost_at: Timestamp::now(),
			change,
		}
		.xsome()
		.xok()
	}

	/// The fields `side` changed since `base` and `merged` has otherwise, by
	/// path, one granted apart told apart and a counter never among them.
	fn fields(
		decl: Option<&CollectionDecl>,
		base: Option<&Value>,
		side: &Value,
		merged: &Value,
	) -> Vec<SmolStr> {
		if let Some(decl) = decl {
			return RecordOp::fields_lost(decl, base, side, merged);
		}
		let Value::Map(side) = side else {
			return default();
		};
		let at = |value: Option<&Value>, key: &SmolStr| {
			value
				.and_then(|value| value.as_map().ok())
				.and_then(|map| map.0.get(key))
				.cloned()
		};
		side.0
			.iter()
			.filter(|(key, value)| {
				**value != Value::Null
					&& at(base, key).as_ref() != Some(*value)
					&& at(Some(merged), key).as_ref() != Some(*value)
			})
			.map(|(key, _)| key.clone())
			.collect()
	}

	/// Each field that lost, by path, with what it was, none for a removal.
	///
	/// ## Errors
	/// Errors where the version kept is no record.
	pub fn lost_fields(&self) -> Result<Vec<(SmolStr, Value)>> {
		let LostEdit::Set { row, fields } = &self.change else {
			return Vec::new().xok();
		};
		let value =
			Self::value(&StoredRow::new(self.record.clone(), row.clone())?)?;
		fields
			.iter()
			.filter_map(|field| {
				let lost = value.get_path(FieldPath::parse(field).as_slice());
				Some((field.clone(), lost?.clone()))
			})
			.collect::<Vec<_>>()
			.xok()
	}

	/// The record `row` holds.
	fn value(row: &StoredRow) -> Result<Value> {
		StoredRecord::from_row(
			Rkey::parse(row.key().as_str())?,
			row.row().clone().into_json_form(),
		)?
		.value
		.xok()
	}
}

/// The changes a device's syncs let go of, kept in the tables they synced.
#[derive(Debug, Clone)]
pub struct LostChanges {
	store: TableStore,
	/// What a package's runtime keeps, a change to which is marked to be sent.
	runtime: Collections,
}

impl LostChanges {
	/// Those kept in `store`, the local one of a sync.
	pub fn new(store: TableStore) -> Self {
		Self {
			store,
			runtime: default(),
		}
	}

	/// These with a change to a record of `runtime`, the collections a
	/// package's runtime keeps, sent to it.
	pub(crate) fn with_runtime(mut self, runtime: Collections) -> Self {
		self.runtime = runtime;
		self
	}

	/// Each kept, the latest lost first.
	///
	/// ## Errors
	/// Errors where the store cannot be read.
	pub async fn list(&self) -> Result<Vec<LostChange>> {
		let mut changes =
			self.store.table::<LostChange>().scan_all(default()).await?;
		changes.sort_by(|left, right| right.lost_at.cmp(&left.lost_at));
		changes.xok()
	}

	/// Make `change` again over its record as it is now, and keep it no more,
	/// both or neither. The next sync tells the other devices, as of any
	/// change made here.
	///
	/// ## Errors
	/// Errors where the record a field was lost of is gone, `change` still
	/// kept, or the store cannot be written.
	pub async fn put_back(&self, change: &LostChange) -> Result {
		ConflictRetry::default()
			.run(|| async {
				let held = self
					.store
					.get(change.table.as_str(), change.record.clone())
					.await?;
				let made = match (&change.change, held) {
					(LostEdit::Remove, None) => None,
					(LostEdit::Remove, Some(held)) => TableWrite::Remove {
						table: change.table.clone().into(),
						key: change.record.clone(),
						precondition: Precondition::Matches(held.cid().clone()),
					}
					.xsome(),
					(LostEdit::Set { .. }, None) => bevybail!(
						"`{}/{}` was removed since, so nothing is left to put \
						 it back in",
						change.table,
						change.record
					),
					(LostEdit::Set { .. }, Some(held)) => {
						let mut value = LostChange::value(&held)?;
						for (field, lost) in change.lost_fields()? {
							value.set_path(
								FieldPath::parse(&field).as_slice(),
								lost,
							)?;
						}
						let row = StoredRecord {
							key: Rkey::parse(change.record.as_str())?,
							value,
							author: None,
							labels: Vec::new(),
						}
						.into_row(&Nsid::parse(&change.table)?)?;
						TableWrite::Put {
							table: change.table.clone().into(),
							row,
							precondition: Precondition::Matches(
								held.cid().clone(),
							),
						}
						.xsome()
					}
				};
				let mut writes = made.into_iter().collect::<Vec<_>>();
				writes.extend(RuntimeSync::edits(
					&self.store,
					&self.runtime,
					&writes,
				)?);
				writes.push(self.forgotten(change));
				self.store.apply(writes).await
			})
			.await
	}

	/// Keep `change` no more, its record left as it is.
	///
	/// ## Errors
	/// Errors where the store cannot be written.
	pub async fn let_go(&self, change: &LostChange) -> Result {
		self.store.apply(vec![self.forgotten(change)]).await
	}

	/// The write keeping `change`.
	pub(crate) fn kept(&self, change: LostChange) -> Result<TableWrite> {
		self.store
			.table::<LostChange>()
			.put_write(change, Precondition::Any)
	}

	/// The write keeping `change` no more.
	pub(crate) fn forgotten(&self, change: &LostChange) -> TableWrite {
		self.store
			.table::<LostChange>()
			.remove_write(change.key(), Precondition::Any)
	}
}
