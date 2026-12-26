//! [`EntryUserStore`]: where a tab keeps its user's records, read off a
//! package record.
use crate::prelude::*;

/// `org.beet.core#entryUserStore`, package meta: the browser store the entry
/// keeps its users' records in, its one `UserTableStore` as a tab of the
/// entry's browser runtime would build it.
///
/// Whatever renders a page is no browser, so its own `bx:cfg` leaves the
/// declaration out before it could be read. The compile sees it whole, and
/// answers its conditions for the runtime the entry runs on in a tab
/// ([`EntryRuntimes`]).
///
/// Present for an `IndexedDbStore` under a `JsonTableStore` alone, ie
/// `<IndexedDbStore db_name="todos" {(JsonTableStore{path:".records"}, UserTableStore)}/>`.
/// Absent for any other kind, for several declarations or none, and for one
/// under a condition no compile can answer (an `env:`, a runtime whose
/// features the record does not list), where only a full runtime finds the
/// user's records.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Component,
	Reflect,
	LexiconDef,
	Serialize,
	Deserialize,
)]
#[reflect(Component, Default, LexiconDef, Serialize, Deserialize)]
pub struct EntryUserStore {
	/// The IndexedDB database's name.
	pub database: SmolStr,
	/// The folder of the database its tables' files are in, its root when
	/// empty.
	#[serde(default)]
	#[reflect(@OnMissing::Zero)]
	#[reflect(default)]
	pub path: FwdPath,
}
