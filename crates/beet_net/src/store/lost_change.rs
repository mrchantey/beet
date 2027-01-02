//! [`LostChange`]: what a sync let another device's change win over, and
//! [`LostChanges`], all of them a device keeps until its user has answered each.
use crate::prelude::*;
use beet_core::prelude::*;
use serde::Deserialize;
use serde::Serialize;

/// A change to a record that lost to one made on another device, kept on the
/// device whose [`LayerSync`] merged the two until its user puts it back or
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
		/// The record as the merge left it, so words written since are told
		/// from those that won.
		merged: Row,
	},
	/// It removed the record, which the other's change brought back.
	Remove {
		/// The record as it came back.
		row: Row,
	},
}

impl TableStoreRow for LostChange {
	fn table_name() -> SmolStr { "sync_lost".into() }
	/// By what was lost, so one merged again is kept once.
	fn key(&self) -> TableKey {
		let side = match self.is_here {
			true => "here",
			false => "elsewhere",
		};
		let (kind, row) = match &self.change {
			LostEdit::Set { row, .. } => ("set", row),
			LostEdit::Remove { row } => ("removed", row),
		};
		let lost = StoredRow::new(self.record.clone(), row.clone())
			.map(|row| row.cid().to_string())
			.unwrap_or_default();
		format!("{}/{}/{side}/{kind}/{lost}", self.table, self.record).into()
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
			None => LostEdit::Remove {
				row: merged.row().clone(),
			},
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
					merged: merged.row().clone(),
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

	/// The record as the change had it, or as it came back of a removal.
	///
	/// ## Errors
	/// Errors where the version kept is no record.
	pub fn record_value(&self) -> Result<Value> {
		let (LostEdit::Set { row, .. } | LostEdit::Remove { row }) =
			&self.change;
		Self::value(&StoredRow::new(self.record.clone(), row.clone())?)
	}

	/// Each field that lost, by path, with what it was, none for a removal.
	///
	/// ## Errors
	/// Errors where the version kept is no record.
	pub fn lost_fields(&self) -> Result<Vec<(SmolStr, Value)>> {
		let LostEdit::Set { fields, .. } = &self.change else {
			return Vec::new().xok();
		};
		let value = self.record_value()?;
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
}

impl LostChanges {
	/// Those kept in `store`, the local one of a [`LayerSync`].
	pub fn new(store: TableStore) -> Self { Self { store } }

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
	/// change made here. One kept no more, ie answered in another tab, makes
	/// nothing. A field written again since the merge is kept in its turn as
	/// what was put back replaces it.
	///
	/// ## Errors
	/// Errors where the record a field was lost of is gone, or one to be
	/// removed again has changed since, each still kept, and where the store
	/// cannot be written.
	pub async fn put_back(&self, change: &LostChange) -> Result {
		ConflictRetry::default()
			.run(|| async {
				let lost = self.store.table::<LostChange>();
				let Some((_, cid)) = lost.get_with_cid(change.key()).await?
				else {
					return OK;
				};
				let held = self
					.store
					.get(change.table.as_str(), change.record.clone())
					.await?;
				let forgotten =
					lost.remove_write(change.key(), Precondition::Matches(cid));
				let Some(held) = held else {
					return match &change.change {
						LostEdit::Remove { .. } => {
							self.store.apply(vec![forgotten]).await
						}
						LostEdit::Set { .. } => bevybail!(
							"it was removed since, so there is nothing to put \
							 it back in"
						),
					};
				};
				let precondition = Precondition::Matches(held.cid().clone());
				let writes = match &change.change {
					LostEdit::Remove { row } if held.row() == row => vec![
						TableWrite::Remove {
							table: change.table.clone().into(),
							key: change.record.clone(),
							precondition,
						},
						forgotten,
					],
					// asked about again as it is now
					LostEdit::Remove { .. } => {
						let asked = LostChange {
							change: LostEdit::Remove {
								row: held.row().clone(),
							},
							..change.clone()
						};
						self.store
							.apply(vec![forgotten, self.kept(asked)?])
							.await?;
						bevybail!(
							"it has changed since, so look at it again first"
						);
					}
					LostEdit::Set { merged, .. } => {
						let merged = LostChange::value(&StoredRow::new(
							change.record.clone(),
							merged.clone(),
						)?)?;
						let current = LostChange::value(&held)?;
						let mut value = current.clone();
						let mut since = Vec::new();
						for (field, lost) in change.lost_fields()? {
							let path = FieldPath::parse(&field);
							let path = path.as_slice();
							match current.get_path(path) {
								None | Some(Value::Null) => {}
								now if now == merged.get_path(path)
									|| now == Some(&lost) => {}
								_ => since.push(field.clone()),
							}
							value.set_path(path, lost)?;
						}
						let row = StoredRecord {
							key: Rkey::parse(change.record.as_str())?,
							value,
							author: None,
							labels: Vec::new(),
						}
						.into_row(&Nsid::parse(&change.table)?)?;
						let mut writes = vec![forgotten];
						if !since.is_empty() {
							writes.push(self.kept(LostChange {
								is_here: true,
								lost_at: Timestamp::now(),
								change: LostEdit::Set {
									row: held.row().clone(),
									fields: since,
									merged: row.row().clone(),
								},
								..change.clone()
							})?);
						}
						writes.push(TableWrite::Put {
							table: change.table.clone().into(),
							row,
							precondition,
						});
						writes
					}
				};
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
