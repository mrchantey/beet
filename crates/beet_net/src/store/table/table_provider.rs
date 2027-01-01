use crate::prelude::*;
use beet_core::prelude::*;
use core::ops::Bound;
use serde::Deserialize;
use serde::Serialize;

/// Storage provider for one partition's tables: rows read and written as
/// [`StoredRow`]s, each write guarded by a [`Precondition`]. Rows alone: a table
/// store holds no bytes, which are a [`BlobProvider`]'s.
///
/// A provider is one database with one writer, atomic within itself:
/// [`partition`](Self::partition) scopes another one out of the same
/// declaration, the way [`with_subfolder`](BlobProvider::with_subfolder) scopes
/// a blob store, and [`apply`](Self::apply) is atomic across this partition's
/// tables and never beyond them.
///
/// Optional capabilities are asked of a provider with
/// [`supports`](Self::supports), and one it lacks is refused with
/// [`TableError::Unsupported`]. Which backend supports what is the table
/// section of `crates/beet_net/README.md`.
///
/// Keys order by their raw bytes on every backend, so a scan answers the same
/// rows in the same order wherever the table lives.
///
/// # A PDS as a backend
///
/// An atproto PDS maps onto this surface with record tables only: a
/// partition is an atproto repo, a table a collection (any other name refused), a key
/// an rkey. [`get_row`](Self::get_row) is `getRecord`;
/// [`put_row`](Self::put_row) is `putRecord` with `swapRecord`, the cid for
/// [`Precondition::Matches`] and `null` for [`Precondition::Absent`], as
/// `XrpcPds` writes a record; [`remove_row`](Self::remove_row) is
/// `deleteRecord` with `swapRecord`; [`scan_rows`](Self::scan_rows) is
/// `listRecords` with its cursor and `reverse`, end bounds applied client
/// side. [`apply`](Self::apply) reads the records its preconditions name and
/// is one `applyWrites`, which has no precondition of its own. So another of
/// the account's writers may come between, there and in a space at a host
/// ignoring `swapRecord`, which [`write_log`](Self::write_log) tells of. A PDS
/// has no secondary indexes and refuses them.
pub trait TableProvider: StoreBackend {
	/// Returns a boxed clone of this provider for type erasure.
	fn box_clone_table(&self) -> Box<dyn TableProvider>;

	/// The partition `id` of this declaration: its own database, isolated
	/// from this one and every other partition. Nests, so a partition of a
	/// partition is `parent/child`.
	///
	/// ## Errors
	/// Errors where this provider has no partitions: a PDS, whose other
	/// repos are other scopes, or one partition handed to its own action
	/// ([`PartitionScope`]).
	fn partition(&self, id: &PartitionId) -> Result<Box<dyn TableProvider>>;

	/// This provider where it copies what is written for a page to show with
	/// no runtime ([`PaintedTableStore`]).
	#[cfg(feature = "json")]
	fn painted(&self) -> Option<PaintedTableStore> { None }

	/// Where what a document kept here spills is kept unless it is told
	/// another place: a repo's own blobs, or beside the rows. `None` for
	/// tables holding rows alone.
	#[cfg(all(feature = "json", feature = "postcard"))]
	fn document_blobs(&self) -> Option<DocBlobs> { None }

	/// Whether this backend supports `capability`.
	fn supports(&self, capability: Capability) -> bool;

	/// The row at `key` in `table`, `None` where there is none.
	fn get_row(
		&self,
		table: &TableSpec,
		key: &TableKey,
	) -> SendBoxedFuture<Result<Option<StoredRow>>>;

	/// Write `row` at its key in `table` when `precondition` holds of the row
	/// there now, else a [`TableError::Conflict`].
	fn put_row(
		&self,
		table: &TableSpec,
		row: StoredRow,
		precondition: Precondition,
	) -> SendBoxedFuture<Result>;

	/// Remove the row at `key` in `table` when `precondition` holds of it,
	/// else a [`TableError::Conflict`]. Removing a missing row under
	/// [`Precondition::Any`] succeeds.
	fn remove_row(
		&self,
		table: &TableSpec,
		key: &TableKey,
		precondition: Precondition,
	) -> SendBoxedFuture<Result>;

	/// The tables of this partition holding at least one row, by name,
	/// sorted: what a copy of a whole partition reads ([`TableCopy`]).
	fn tables(&self) -> SendBoxedFuture<Result<Vec<SmolStr>>>;

	/// One page of `table`'s rows in key order within `scan`'s bounds, and
	/// the cursor of the next page if there is one.
	fn scan_rows(
		&self,
		table: &TableSpec,
		scan: Scan,
	) -> SendBoxedFuture<Result<ScanPage>>;

	/// Apply every write or none, each under its own precondition, across
	/// this partition's tables. Refused by a backend that cannot make a batch
	/// atomic ([`Capability::AtomicApply`]).
	fn apply(&self, writes: Vec<TableWrite>) -> SendBoxedFuture<Result> {
		let _ = writes;
		let refusal = TableError::unsupported(self, Capability::AtomicApply);
		Box::pin(async move { Err(refusal.into()) })
	}

	/// Retire the rows at `keys` in `table` once a copy is safe elsewhere (an
	/// archive): gone from every read from now on. The default removes them,
	/// all at once where the backend lands a batch whole
	/// ([`Capability::AtomicApply`]); one that expires rows itself (Dynamo's
	/// `ttl`) marks them instead, so the removal costs nothing.
	fn expire_rows(
		&self,
		table: &TableSpec,
		keys: Vec<TableKey>,
	) -> SendBoxedFuture<Result> {
		if self.supports(Capability::AtomicApply) {
			return self.apply(
				keys.into_iter()
					.map(|key| TableWrite::Remove {
						table: table.clone(),
						key,
						precondition: Precondition::Any,
					})
					.collect(),
			);
		}
		let this = self.box_clone_table();
		let table = table.clone();
		Box::pin(async move {
			keys.into_iter()
				.map(|key| this.remove_row(&table, &key, Precondition::Any))
				.xmap(|removes| {
					async_ext::try_join_all_bounded(
						BlobStore::GET_ALL_CONCURRENCY,
						removes,
					)
				})
				.await?;
			Ok(())
		})
	}

	/// Run the partition action at `request`'s path in this partition, where
	/// the partition is hosted, answering what the action answers. Refused
	/// by a backend that hosts nothing ([`Capability::Actions`]); the net
	/// crate's README, "Tables", has the rules an action keeps.
	fn call(&self, request: Request) -> SendBoxedFuture<Result<Response>> {
		let _ = request;
		let refusal = TableError::unsupported(self, Capability::Actions);
		Box::pin(async move { Err(refusal.into()) })
	}

	/// Wait until every write landed so far outlives this store's machine,
	/// ie its rollup holds it. A store kept nowhere else
	/// answers at once: what it holds is as kept as it will be.
	fn kept(&self) -> SendBoxedFuture<Result> { Box::pin(async { OK }) }

	/// Fold what this store keeps besides its rows into as little as it can,
	/// so a row removed leaves that too: a log it writes ahead
	/// ([`SqliteStore`]) and whatever keeps it elsewhere ([`TableRollup`]).
	/// What a caller asks of a partition gone quiet. A store of rows alone has
	/// nothing to fold.
	fn compact(&self) -> SendBoxedFuture<Result> { Box::pin(async { OK }) }

	/// Take this partition for this machine whichever has it, what is held
	/// here replaced by what keeps it elsewhere ([`TableRollup`]): how one
	/// moved away comes back. A store kept nowhere else has nothing to take.
	fn take(&self) -> SendBoxedFuture<Result> { Box::pin(async { OK }) }

	/// The log of what was written here, for a store one of whose
	/// preconditions another writer may slip past, so what a write replaced
	/// is learned after it ([`LayerSync`]). `None` for one that checks each as
	/// it writes, as most do.
	fn write_log(&self) -> Option<Box<dyn TableWriteLog>> { None }

	/// Whether each table is a collection of records named by its [`Nsid`], so
	/// one kept beside them for a device's own sake has no place here.
	fn is_records_only(&self) -> bool { false }

	/// Whether a user's record of a collection `kept="runtime"` is written
	/// here ([`RecordsKept::Runtime`]): in a device's copy, which is synced with
	/// the runtime's, and never in an account's own space.
	fn keeps_runtime_records(&self) -> bool { !self.is_records_only() }

	/// Whether `event` is of a blob these tables are kept in, which a watcher
	/// of the blob store around them does not take for content. None for a
	/// backend keeping no blobs.
	fn holds_blob(&self, event: &BlobEvent) -> bool {
		let _ = event;
		false
	}

	/// Each file or directory that changes as another process of this machine
	/// writes this partition, there or not, for a runtime to read it again
	/// (`TablesWritten`). None for a backend no other process writes, or that
	/// no file tells of.
	fn watch_paths(&self) -> Vec<AbsPath> { Vec::new() }

	/// One page of `table`'s rows ordered by the declared index `index`,
	/// within `scan`'s bounds over its fields. Refused by a backend without
	/// secondary indexes ([`Capability::Indexes`]).
	fn scan_index(
		&self,
		table: &TableSpec,
		index: &TableIndex,
		scan: IndexScan,
	) -> SendBoxedFuture<Result<ScanPage>> {
		let _ = (table, index, scan);
		let refusal = TableError::unsupported(self, Capability::Indexes);
		Box::pin(async move { Err(refusal.into()) })
	}
}

/// What was written to a store, each write naming the version it replaced
/// ([`TableProvider::write_log`]).
pub trait TableWriteLog: 'static + Send + Sync {
	/// The place the log has come to, empty where nothing was ever written.
	fn place(&self) -> SendBoxedFuture<Result<SmolStr>>;

	/// Every write after `place`, the oldest first. A store may have dropped
	/// the oldest of them.
	fn since(
		&self,
		place: SmolStr,
	) -> SendBoxedFuture<Result<Vec<LoggedTableWrite>>>;
}

/// One write of a [`TableWriteLog`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoggedTableWrite {
	/// Its place in the log, each after the last as text, one batch sharing
	/// one.
	pub place: SmolStr,
	/// The table written.
	pub table: SmolStr,
	/// The key written.
	pub key: TableKey,
	/// The version it left, `None` for a removal.
	pub cid: Option<Cid>,
	/// The version it replaced, `None` where there was none.
	pub replaced: Option<Cid>,
}

/// An optional capability a table backend may lack, asked of it with
/// [`TableProvider::supports`].
#[derive(
	Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Reflect,
)]
pub enum Capability {
	/// [`TableProvider::apply`], every write of a batch or none.
	AtomicApply,
	/// Declared secondary indexes and [`TableProvider::scan_index`].
	Indexes,
	/// Arbitrary SQL beside the typed surface.
	Sql,
	/// [`TableProvider::call`], a partition action run where its partition
	/// is hosted.
	Actions,
	/// A [`Wake`], a partition action run at a time by its partition's host.
	Wakes,
}

impl Capability {
	/// Every capability, for a backend listing what it supports.
	pub const ALL: [Self; 5] = [
		Self::AtomicApply,
		Self::Indexes,
		Self::Sql,
		Self::Actions,
		Self::Wakes,
	];

	/// Whether it is the host of a partition that has this, never the tables
	/// alone.
	pub fn is_hosted(&self) -> bool {
		matches!(self, Self::Actions | Self::Wakes)
	}
}

impl core::fmt::Display for Capability {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Self::AtomicApply => write!(f, "atomic batches"),
			Self::Indexes => write!(f, "secondary indexes"),
			Self::Sql => write!(f, "sql"),
			Self::Actions => write!(
				f,
				"partition actions, which run only where a partition is \
				 hosted: declare the tables a `<DurableObjectStore/>`"
			),
			Self::Wakes => write!(
				f,
				"wakes, which run only where a partition is hosted: declare \
				 the tables a `<DurableObjectStore/>`"
			),
		}
	}
}

/// The table errors a caller matches on: a failed precondition to retry, and
/// a capability or limit the backend refuses. Every other failure is a plain
/// error. Recover one from a [`BevyError`] with [`TableError::of`].
#[derive(Debug, Clone, PartialEq, thiserror::Error, Serialize, Deserialize)]
pub enum TableError {
	/// A write's [`Precondition`] did not hold.
	#[error("conflict at `{table}/{key}`: expected {expected}, found {}", Precondition::describe_found(found.as_ref()))]
	Conflict {
		/// The table written.
		table: SmolStr,
		/// The key written.
		key: TableKey,
		/// What the write required.
		expected: Precondition,
		/// The cid there instead, `None` for no row.
		found: Option<Cid>,
	},
	/// The backend lacks a [`Capability`].
	#[error("`{backend}` does not support {capability}")]
	Unsupported {
		/// The backend, its [`describe`](StoreBackend::describe).
		backend: SmolStr,
		/// What it lacks.
		capability: Capability,
	},
	/// A request past one of the backend's fixed limits.
	#[error("`{backend}` refuses {found} {what}, past its limit of {limit}")]
	Limit {
		/// The backend, its [`describe`](StoreBackend::describe).
		backend: SmolStr,
		/// What is limited, ie `writes in one batch`.
		what: SmolStr,
		/// The backend's limit.
		limit: usize,
		/// What was asked for.
		found: usize,
	},
}

impl TableError {
	/// The refusal of `capability` by `provider`.
	pub fn unsupported(
		provider: &(impl ?Sized + StoreBackend),
		capability: Capability,
	) -> Self {
		Self::Unsupported {
			backend: provider.describe().into(),
			capability,
		}
	}

	/// The table error `err` carries, if it is one.
	pub fn of(err: &BevyError) -> Option<&Self> { err.downcast_ref::<Self>() }

	/// `precondition` checked against `found`, the cid of the row at `key`
	/// in `table`, else the conflict naming what was found.
	pub fn check(
		precondition: &Precondition,
		table: &str,
		key: &TableKey,
		found: Option<&Cid>,
	) -> Result<(), Self> {
		match precondition.holds(found) {
			true => Ok(()),
			false => Err(Self::Conflict {
				table: table.into(),
				key: key.clone(),
				expected: precondition.clone(),
				found: found.cloned(),
			}),
		}
	}

	/// Whether `err` is a failed precondition, the error a read-modify-write
	/// retries on.
	pub fn is_conflict(err: &BevyError) -> bool {
		matches!(Self::of(err), Some(Self::Conflict { .. }))
	}
}

/// A table as a provider sees it: its name, and the secondary indexes its
/// row type declares, which a backend with indexes maintains on every write.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TableSpec {
	/// [`TableStoreRow::table_name`].
	pub name: SmolStr,
	/// [`TableStoreRow::indexes`].
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub indexes: Vec<TableIndex>,
}

impl TableSpec {
	/// Whether every store may keep a table of this name: snake case
	/// (`[a-z][a-z0-9_]*`) or an NSID, which the text of a SQL query takes.
	///
	/// ## Errors
	/// Errors naming it where it is neither.
	pub fn check_name(&self) -> Result {
		match Self::is_snake(&self.name) || self.collection().is_some() {
			true => OK,
			false => bevybail!(
				"invalid table name `{}`: expected [a-z][a-z0-9_]* or an NSID",
				self.name
			),
		}
	}

	/// Whether `name` is `[a-z][a-z0-9_]*`.
	pub(crate) fn is_snake(name: &str) -> bool {
		name.starts_with(|ch: char| ch.is_ascii_lowercase())
			&& name.chars().all(|ch| {
				ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_'
			})
	}

	/// The table `name` with no indexes.
	pub fn new(name: impl Into<SmolStr>) -> Self {
		Self {
			name: name.into(),
			indexes: Vec::new(),
		}
	}

	/// The table a row type declares.
	pub fn of<T: TableStoreRow>() -> Self {
		Self {
			name: T::table_name(),
			indexes: T::indexes(),
		}
	}

	/// With these indexes.
	pub fn with_indexes(
		mut self,
		indexes: impl IntoIterator<Item = TableIndex>,
	) -> Self {
		self.indexes = indexes.into_iter().collect();
		self
	}

	/// The declared index `name`.
	pub fn index(&self, name: &str) -> Result<&TableIndex> {
		self.indexes
			.iter()
			.find(|index| index.name == name)
			.ok_or_else(|| {
				bevyhow!("table `{}` declares no index `{name}`", self.name)
			})
	}

	/// The NSID this table is named by, when it is a record table.
	pub fn collection(&self) -> Option<Nsid> { Nsid::parse(&self.name).ok() }
}

impl From<&str> for TableSpec {
	fn from(name: &str) -> Self { Self::new(name) }
}
impl From<SmolStr> for TableSpec {
	fn from(name: SmolStr) -> Self { Self::new(name) }
}
impl From<&TableSpec> for TableSpec {
	fn from(spec: &TableSpec) -> Self { spec.clone() }
}

/// The name of one partition: 1 to 512 characters of `A-Za-z0-9._:~-` per
/// segment (an rkey's alphabet, so a DID is one), segments joined by `/` for
/// a partition of a partition. A backend addresses it as given, ie as a Durable
/// Object's name, or on a disk by its [`file_names`](Self::file_names).
#[derive(
	Debug,
	Clone,
	PartialEq,
	Eq,
	PartialOrd,
	Ord,
	Hash,
	Reflect,
	StringPrimitive,
	Serialize,
	Deserialize,
)]
#[serde(try_from = "SmolStr", into = "SmolStr")]
pub struct PartitionId(SmolStr);

impl PartitionId {
	/// Parse a partition id, refusing a segment no backend could address.
	pub fn parse(text: &str) -> Result<Self> {
		for segment in text.split('/') {
			Rkey::parse(segment).map_err(|err| {
				bevyhow!("invalid partition id `{text}`: {err}")
			})?;
		}
		Self(text.into()).xok()
	}

	/// The partition named for the account `did`, the one character of a did
	/// no partition's name has spelled by one no did has.
	///
	/// ## Errors
	/// Errors where the did is longer than a name may be.
	pub fn of_account(did: &Did) -> Result<Self> {
		Self::parse(&did.as_str().replace('%', "~"))
	}

	/// The account `segment` of this partition's name names
	/// ([`of_account`](Self::of_account)).
	pub(crate) fn account_segment(&self, segment: &str) -> Result<Did> {
		Did::parse(&segment.replace('~', "%")).map_err(|err| {
			bevyhow!("the partition `{self}` names no account: {err}")
		})
	}

	/// This partition's child `id`.
	pub fn join(&self, id: &PartitionId) -> Self {
		Self(format!("{}/{}", self.0, id.0).into())
	}

	/// What stands for a declaration's own partition in a
	/// [`folder_name`](Self::folder_name), and between the segments of a
	/// nested one: a character no segment holds.
	const FOLDER_JOIN: &'static str = "+";

	/// Each segment as the name of a file or folder, a nested partition's in
	/// the folder before it, no two partitions' the same on any filesystem
	/// ([`percent_ext::encode_name`]): one ignoring letter case would
	/// otherwise keep `Notes` and `notes` as one.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_net::prelude::*;
	/// let id = PartitionId::parse("lobby/Notes")?;
	/// id.file_names().collect::<Vec<_>>().xpect_eq(["lobby", "%4Eotes"]);
	/// # Ok::<_, BevyError>(())
	/// ```
	pub fn file_names(&self) -> impl Iterator<Item = String> {
		self.segments()
			.map(|segment| percent_ext::encode_name(segment, ""))
	}

	/// The path of its file, with no extension, or of its folder: its
	/// [`file_names`](Self::file_names), each within the one before.
	pub fn file_path(&self) -> String {
		self.file_names().collect::<Vec<_>>().join("/")
	}

	/// The partition whose [`file_names`](Self::file_names) are `names`.
	///
	/// ## Errors
	/// Errors where they are no partition's.
	pub fn of_file_names<'a>(
		names: impl IntoIterator<Item = &'a str>,
	) -> Result<Self> {
		let names = names.into_iter().collect::<Vec<_>>();
		let id = names
			.iter()
			.map(|name| percent_ext::decode(name, false))
			.collect::<Vec<_>>()
			.join("/")
			.xmap(|id| Self::parse(&id))?;
		if !id.file_names().eq(names.iter().copied()) {
			bevybail!("the partition `{id}` is not kept at `{names:?}`");
		}
		id.xok()
	}

	/// The name of the folder holding what is kept beside the rows of the
	/// partition `id`, ie its blobs: its [`file_names`](Self::file_names) as
	/// one, `+` for a declaration's own.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_net::prelude::*;
	/// let aside = PartitionId::parse("lobby/aside")?;
	/// let name = PartitionId::folder_name(Some(&aside))?;
	/// name.as_str().xpect_eq("lobby+aside");
	/// PartitionId::of_folder(name.as_str())?.xpect_eq(Some(aside));
	/// # Ok::<_, BevyError>(())
	/// ```
	pub fn folder_name(id: Option<&Self>) -> Result<PathSegment> {
		match id {
			Some(id) => id
				.file_names()
				.collect::<Vec<_>>()
				.join(Self::FOLDER_JOIN)
				.xmap(|name| PathSegment::parse(&name)),
			None => PathSegment::parse(Self::FOLDER_JOIN),
		}
	}

	/// The partition the folder `name` is of, `None` for a declaration's own
	/// ([`folder_name`](Self::folder_name)).
	pub fn of_folder(name: &str) -> Result<Option<Self>> {
		match name == Self::FOLDER_JOIN {
			true => None,
			false => {
				Self::of_file_names(name.split(Self::FOLDER_JOIN))?.xsome()
			}
		}
		.xok()
	}

	/// Each segment, outermost first.
	pub fn segments(&self) -> impl Iterator<Item = &str> { self.0.split('/') }

	/// Whether this is `ancestor` or a partition beneath it.
	pub fn is_within(&self, ancestor: &PartitionId) -> bool {
		self.0
			.strip_prefix(ancestor.as_str())
			.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
	}
}

/// The bounds, direction and page of a [`TableProvider::scan_rows`]. Bounds
/// compare keys as raw bytes; an unbounded scan reads the whole table a page
/// at a time.
///
/// ```
/// # use beet_net::prelude::*;
/// let scan = Scan::default().from("a").before("m").limit(10).reverse();
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Scan {
	/// The lowest key, whichever the direction.
	pub start: Bound<TableKey>,
	/// The highest key, whichever the direction.
	pub end: Bound<TableKey>,
	/// The most rows a page answers; a backend may answer fewer, with a
	/// cursor.
	pub limit: Option<usize>,
	/// Highest key first.
	pub reverse: bool,
	/// Where the previous page stopped, see [`ScanPage::cursor`].
	pub cursor: Option<ScanCursor>,
}

impl Default for Scan {
	fn default() -> Self {
		Self {
			start: Bound::Unbounded,
			end: Bound::Unbounded,
			limit: None,
			reverse: false,
			cursor: None,
		}
	}
}

impl Scan {
	/// Keys from `key`, inclusive.
	pub fn from(mut self, key: impl Into<TableKey>) -> Self {
		self.start = Bound::Included(key.into());
		self
	}
	/// Keys after `key`.
	pub fn after(mut self, key: impl Into<TableKey>) -> Self {
		self.start = Bound::Excluded(key.into());
		self
	}
	/// Keys up to `key`, inclusive.
	pub fn through(mut self, key: impl Into<TableKey>) -> Self {
		self.end = Bound::Included(key.into());
		self
	}
	/// Keys before `key`.
	pub fn before(mut self, key: impl Into<TableKey>) -> Self {
		self.end = Bound::Excluded(key.into());
		self
	}
	/// At most `limit` rows a page.
	pub fn limit(mut self, limit: usize) -> Self {
		self.limit = Some(limit);
		self
	}
	/// Highest key first.
	pub fn reverse(mut self) -> Self {
		self.reverse = true;
		self
	}
	/// Continue after a previous page.
	pub fn with_cursor(mut self, cursor: Option<ScanCursor>) -> Self {
		self.cursor = cursor;
		self
	}

	/// Whether `key` lies within the bounds.
	pub fn contains(&self, key: &TableKey) -> bool {
		let above = match &self.start {
			Bound::Included(start) => key >= start,
			Bound::Excluded(start) => key > start,
			Bound::Unbounded => true,
		};
		let below = match &self.end {
			Bound::Included(end) => key <= end,
			Bound::Excluded(end) => key < end,
			Bound::Unbounded => true,
		};
		above && below
	}

	/// The bounds narrowed past a cursor that is the last key a page
	/// answered, the cursor a backend without its own answers.
	pub fn after_key_cursor(&self) -> Self {
		let mut scan = self.clone();
		if let Some(cursor) = scan.cursor.take() {
			let key = TableKey::from(cursor.as_str());
			match scan.reverse {
				false => scan.start = Bound::Excluded(key),
				true => scan.end = Bound::Excluded(key),
			}
		}
		scan
	}
}

/// Where a scan stopped, opaque to the caller: handed back with the same
/// bounds, it answers the next page.
#[derive(
	Debug, Clone, PartialEq, Eq, Hash, Deref, Serialize, Deserialize, Reflect,
)]
#[serde(transparent)]
pub struct ScanCursor(SmolStr);

impl ScanCursor {
	/// A cursor carrying `text`, the backend's own encoding.
	pub fn new(text: impl Into<SmolStr>) -> Self { Self(text.into()) }
	/// The backend's encoding.
	pub fn as_str(&self) -> &str { &self.0 }
}

/// One page of a scan: its rows and the cursor of the next, `None` on the
/// last page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TablePage<T> {
	/// The rows, in scan order.
	pub rows: Vec<T>,
	/// The next page's cursor, `None` when this is the last.
	pub cursor: Option<ScanCursor>,
}

impl<T> Default for TablePage<T> {
	fn default() -> Self {
		Self {
			rows: Vec::new(),
			cursor: None,
		}
	}
}

impl<T> TablePage<T> {
	/// The same page with each row mapped.
	pub fn try_map<U>(
		self,
		func: impl FnMut(T) -> Result<U>,
	) -> Result<TablePage<U>> {
		TablePage {
			rows: self.rows.into_iter().map(func).collect::<Result<_>>()?,
			cursor: self.cursor,
		}
		.xok()
	}

	/// The page of `rows` (already filtered to the scan's bounds and sorted
	/// ascending by `key`) that `scan` answers, its cursor the last key
	/// answered: the scan of a backend that lists rather than queries.
	pub fn from_sorted(
		mut rows: Vec<T>,
		scan: &Scan,
		key: impl Fn(&T) -> &TableKey,
	) -> Self {
		if scan.reverse {
			rows.reverse();
		}
		let more = scan.limit.is_some_and(|limit| rows.len() > limit);
		if let Some(limit) = scan.limit {
			rows.truncate(limit);
		}
		let cursor = more
			.then(|| rows.last().map(|row| ScanCursor::new(key(row).as_str())))
			.flatten();
		Self { rows, cursor }
	}
}

/// A page of stored rows, what a provider answers.
pub type ScanPage = TablePage<StoredRow>;

/// One write of a [`TableProvider::apply`] batch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum TableWrite {
	/// Write a row at its key.
	Put {
		/// The table written.
		table: TableSpec,
		/// The row.
		row: StoredRow,
		/// What the row there now must be.
		precondition: Precondition,
	},
	/// Remove the row at a key.
	Remove {
		/// The table written.
		table: TableSpec,
		/// The key.
		key: TableKey,
		/// What the row there now must be.
		precondition: Precondition,
	},
}

impl TableWrite {
	/// This write, landing only over what `over` holds of.
	pub(crate) fn over(mut self, over: Precondition) -> Self {
		let (Self::Put { precondition, .. }
		| Self::Remove { precondition, .. }) = &mut self;
		*precondition = over;
		self
	}

	/// The table this write names.
	pub fn table(&self) -> &TableSpec {
		match self {
			Self::Put { table, .. } | Self::Remove { table, .. } => table,
		}
	}
	/// The key this write names.
	pub fn key(&self) -> &TableKey {
		match self {
			Self::Put { row, .. } => row.key(),
			Self::Remove { key, .. } => key,
		}
	}
	/// What this write requires.
	pub fn precondition(&self) -> &Precondition {
		match self {
			Self::Put { precondition, .. }
			| Self::Remove { precondition, .. } => precondition,
		}
	}
}
