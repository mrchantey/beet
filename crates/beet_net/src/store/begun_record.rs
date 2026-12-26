//! [`BegunRecord`]: what a record two devices each hold was begun from.
use crate::prelude::*;
use beet_core::prelude::*;
use serde::Deserialize;
use serde::Serialize;

/// The version a record on this device was begun from, kept while it has none
/// in common with the copy it syncs with, so what this device changed of it is
/// told from what it never touched: the seed's record a package gave every
/// device alike, the one removed elsewhere as this device changed it, or the
/// one the user's space held before the package's runtime kept it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub(crate) struct BegunRecord {
	/// The table.
	pub table: SmolStr,
	/// The record's key in it.
	pub record: TableKey,
	/// The version.
	pub row: Row,
	/// Whether the record is its user's though it equals this: one they
	/// removed and put back, or that their space held.
	pub is_user_made: bool,
}

impl TableStoreRow for BegunRecord {
	fn table_name() -> SmolStr { "sync_begun".into() }
	fn key(&self) -> TableKey { Self::key_of(&self.table, &self.record) }
}

impl BegunRecord {
	/// The record at `key` of `table`, begun from `row`.
	pub fn new(table: impl Into<SmolStr>, key: TableKey, row: Row) -> Self {
		Self {
			table: table.into(),
			record: key,
			row,
			is_user_made: false,
		}
	}

	/// The key of the record at `key` of `table` among these.
	pub fn key_of(table: &str, key: &TableKey) -> TableKey {
		format!("{table}/{key}").into()
	}

	/// Its version as the row it was.
	pub fn stored(&self) -> Result<StoredRow> {
		StoredRow::new(self.record.clone(), self.row.clone())
	}
}
