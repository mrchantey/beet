use crate::prelude::*;
use beet_core::prelude::*;
use rusqlite::Connection;
use rusqlite::types::Value as SqlValue;
use rusqlite::types::ValueRef;
use std::sync::Arc;
use std::sync::Mutex;

/// A SQLite database file as a table store: each [`TableStoreRow`] table a real
/// SQL table (`key TEXT PRIMARY KEY, json TEXT NOT NULL, cid TEXT NOT NULL`, see
/// its [`TableProvider`] impl), so a backend-agnostic caller reaches it through
/// the erased [`TableStore`] like any other while a consumer that chose SQLite
/// indexes and queries the rows with SQL ([`execute`](Self::execute),
/// [`query`](Self::query)), or from markup through
/// [`SqlSelect`](crate::prelude::SqlSelect). Rows alone: blobs in the same file
/// are a [`SqliteBlobStore`]'s.
///
/// One pooled connection per path is shared by every clone of the store, opened
/// in WAL mode on first use (which creates the file); every operation runs on
/// the blocking pool, never on the async executor. Rows are stored as canonical json (sorted keys), so the same document always stores
/// the same text and `json = ?` comparisons are meaningful.
///
/// Opened by whoever names its path, so it has no holder to say what changed:
/// processes sharing a user's hear of each other by its file
/// ([`TablesWritten`]), and a package whose pages show what others change keeps its tables in a
/// [`DurableObjectStore`], whose native host keeps SQLite files too.
#[derive(Debug, Clone, Component, Get, Reflect)]
#[reflect(Component, Default)]
#[component(on_insert = TableStore::on_insert::<Self>)]
pub struct SqliteStore {
	/// The database file. Coerces from a workspace-relative string attribute
	/// in markup, ie `<SqliteStore path="data.db"/>`.
	path: AbsPath,
}

/// The pooled connection, a [`Mutex`] since a [`Connection`] is not [`Sync`],
/// opened under it by the first operation to need it.
type SharedConnection = Arc<Mutex<Option<Connection>>>;

cfg_if! {
	if #[cfg(target_arch = "wasm32")] {
		/// What a future must be to reach [`SqliteStore::erase`]: nothing in
		/// particular on wasm, where there is one thread and `SendWrapper`
		/// asserts the rest.
		trait Erasable: 'static + Future {}
		impl<T: 'static + Future> Erasable for T {}
	} else {
		/// What a future must be to reach [`SqliteStore::erase`]: [`Send`],
		/// since the executor it lands on is threaded.
		trait Erasable: 'static + Send + Future {}
		impl<T: 'static + Send + Future> Erasable for T {}
	}
}

/// One connection per database file, shared by every store on that path.
///
/// Each is pooled unopened, so nothing awaits while others wait for it: a task
/// opening one may be of a world nobody is updating.
static POOL: LazyPool<AbsPath, SharedConnection, SharedConnection> =
	LazyPool::new(|_| Box::pin(core::future::ready(default())));

/// The workspace's own `data.db`, so `<SqliteStore/>` names that index
/// and `<SqliteStore path="other.db"/>` any other database. A default is what
/// makes the tag authorable at all: markup builds the default and writes the
/// attributes over it.
impl Default for SqliteStore {
	fn default() -> Self { Self::new(WsPath::from(fwd_path!("data.db"))) }
}

impl SqliteStore {
	/// The path prefix naming a database held in memory rather than a file.
	const MEMORY_ROOT: &'static str = "/:memory:";

	/// A database held in memory under `name`, shared by every store of that
	/// name in this process and gone when the last is removed: what an
	/// archive is built in before it is serialized, and where a fetched one
	/// is opened.
	pub fn memory(name: impl AsRef<str>) -> Self {
		Self::new(AbsPath::new_unchecked(format!(
			"{}/{}",
			Self::MEMORY_ROOT,
			name.as_ref()
		)))
	}

	/// A read-only database opened in memory from the `bytes` of a database
	/// file, ie an archive fetched from a bucket, under `name`: queryable with
	/// [`SqlSelect`](crate::prelude::SqlSelect), [`query`](Self::query) and
	/// the same [`Table`] reads as any database, refusing every write.
	pub async fn from_bytes(
		name: impl AsRef<str>,
		bytes: Vec<u8>,
	) -> Result<Self> {
		let store = Self::memory(name);
		let conn = Self::offload(move || {
			let mut conn = Connection::open_in_memory()?;
			conn.deserialize_read_exact(
				rusqlite::MAIN_DB,
				std::io::Cursor::new(&bytes),
				bytes.len(),
				true,
			)?;
			conn.pragma_update(None, "query_only", true)?;
			Arc::new(Mutex::new(Some(conn))).xok()
		})
		.await?;
		POOL.insert(store.path.clone(), conn);
		store.xok()
	}

	/// The whole database as the bytes of its file, what an archive writes
	/// to a bucket: serialized from the live connection, so it works alike
	/// for a file and a database held in memory, a Worker's included.
	pub async fn to_bytes(&self) -> Result<Vec<u8>> {
		self.run(|conn| conn.serialize(rusqlite::MAIN_DB)?.to_vec().xok())
			.await
	}

	/// Whether this database is held in memory rather than in a file: every
	/// database on wasm, which has no file to hold it, and a
	/// [`memory`](Self::memory) one anywhere.
	fn in_memory(&self) -> bool {
		cfg!(target_arch = "wasm32")
			|| self.path.as_str().starts_with(Self::MEMORY_ROOT)
	}

	/// The store at the database file `path`, created on first use.
	pub fn new(path: impl Into<AbsPath>) -> Self { Self { path: path.into() } }

	/// The database file of partition `id`: `<dir>/<stem>/<id>.db` beside
	/// this one, a nested id a nested directory, so a partition is one
	/// exportable file and [`SqlSelect`](crate::prelude::SqlSelect),
	/// [`execute`](Self::execute) and [`query`](Self::query) work against it
	/// as against any database.
	pub fn partition_store(&self, id: &PartitionId) -> Self {
		let mut path = self.partitions_dir();
		let names = id.file_names().collect::<Vec<_>>();
		for (idx, name) in names.iter().enumerate() {
			path = match idx + 1 == names.len() {
				true => path.join(format!("{name}.db")),
				false => path.join(name),
			};
		}
		Self::new(path)
	}

	/// The directory this database's partitions live in, `<dir>/<stem>`.
	fn partitions_dir(&self) -> AbsPath {
		let stem = self
			.path
			.file_stem()
			.map(|stem| stem.to_string())
			.unwrap_or_default();
		self.path
			.parent()
			.map(|parent| parent.join(&stem))
			.unwrap_or_else(|| AbsPath::new_unchecked(stem))
	}

	/// The store a `sqlite:<path>` uri names, a relative path resolved against
	/// the cwd, see [`StoreUri::Sqlite`].
	pub fn from_uri(uri: &StoreUri) -> Result<Self> {
		let StoreUri::Sqlite { path } = uri else {
			bevybail!("store `{uri}` is not a sqlite: database");
		};
		Self::new(AbsPath::new(path)?).xok()
	}

	/// Run a statement, or a `;` separated batch, returning the rows changed
	/// by the last: how a consumer creates views, indexes over
	/// `json_extract(json, '$.field')` and FTS5 tables. Deliberately not on
	/// [`TableProvider`]: SQL is this backend's own, and a caller reaching for
	/// it has already chosen SQLite.
	pub async fn execute(&self, sql: &str) -> Result<usize> {
		let sql = sql.to_string();
		self.run(move |conn| {
			conn.execute_batch(&sql)?;
			conn.changes().xmap(|changed| changed as usize).xok()
		})
		.await
	}

	/// Create `table` and its indexes if missing, as its first write would,
	/// so a view or a query over it reads empty rather than failing on an
	/// absent table. SQL's own concern, like [`execute`](Self::execute).
	pub async fn ensure_table(&self, table: impl Into<TableSpec>) -> Result {
		let table = table.into();
		self.run(move |conn| SqlTable::new(&table)?.ensure(conn))
			.await
	}

	/// Run a query, each row a [`Value::Map`] keyed by column name. The SQL
	/// twin of [`execute`](Self::execute), see there.
	pub async fn query(&self, sql: &str) -> Result<Vec<Value>> {
		let sql = sql.to_string();
		self.run(move |conn| {
			let mut stmt = conn.prepare(&sql)?;
			let columns = stmt
				.column_names()
				.into_iter()
				.map(SmolStr::from)
				.collect::<Vec<_>>();
			let mut rows = stmt.query([])?;
			let mut out = Vec::new();
			while let Some(row) = rows.next()? {
				columns
					.iter()
					.enumerate()
					.map(|(idx, column)| {
						Ok((column.clone(), value_of(row.get_ref(idx)?)?))
					})
					.collect::<Result<Map>>()?
					.xmap(Value::Map)
					.xmap(|value| out.push(value));
			}
			out.xok()
		})
		.await
	}

	/// The most databases held open, each a few files of the many or few a
	/// process may have: a host keeps one for each of its partitions, whose
	/// number is up to whoever calls it.
	const MOST_OPEN: usize = 128;

	/// Evict this path's pooled connection, closing it, so the next operation
	/// opens afresh: what [`store_remove`](StoreBackend::store_remove)
	/// does before deleting the file the connection was open on.
	async fn close(&self) {
		let conn = POOL.remove(&self.path);
		// closing checkpoints the WAL, filesystem work to offload
		let _ = Self::offload(move || Ok(drop(conn))).await;
	}

	/// Open the database at `path`, creating it. WAL
	/// journaling with full sync: a write answered is on the disk, whatever
	/// stops the process or the machine, and a reader never blocks the
	/// writer. What is removed is overwritten in the file rather than left in
	/// it until its place is needed.
	///
	/// Both of those are about a real file, so neither happens for a database
	/// held [`in memory`](Self::in_memory), whose `path` is a name rather than
	/// a location. That one lives in its connection and goes with it: never
	/// opened by name, since the wasm VFS keeps a named database after its
	/// last connection closes, so a removed store would open with its rows
	/// still in it. Registering a durable browser VFS (OPFS) is the seam to
	/// widen this at.
	fn open(path: &AbsPath) -> Result<Connection> {
		match Self::new(path.clone()).in_memory() {
			true => Connection::open_in_memory()?.xok(),
			false => {
				if let Some(parent) = path.parent() {
					fs_ext::create_dir_all(&parent)?;
				}
				let conn = Connection::open(path.as_str())?;
				conn.pragma_update(None, "journal_mode", "WAL")?;
				conn.pragma_update(None, "synchronous", "FULL")?;
				conn.pragma_update(None, "secure_delete", "ON")?;
				conn.xok()
			}
		}
	}

	/// Run `func` against the pooled connection, off the async executor,
	/// opening it where nothing has and closing those longest unused where too
	/// many are open.
	pub(crate) fn run<T: 'static + Send>(
		&self,
		func: impl 'static + Send + FnOnce(&Connection) -> Result<T>,
	) -> SendBoxedFuture<Result<T>> {
		let this = self.clone();
		Self::erase(async move {
			let conn = POOL.get(&this.path).await;
			let idle = POOL.trim(Self::MOST_OPEN, |path, conn| {
				// one held in memory lives in its connection
				!Self::new(path.clone()).in_memory()
					&& Arc::strong_count(conn) == 1
			});
			Self::offload(move || {
				drop(idle);
				// a poisoned lock only means a panic mid-operation; the
				// connection itself is still consistent
				let mut conn =
					conn.lock().unwrap_or_else(|err| err.into_inner());
				let conn = match &mut *conn {
					Some(conn) => conn,
					none => {
						none.insert(Self::open(&this.path).map_err(|err| {
							bevyhow!(
								"cannot open the database `{}`: {err}",
								this.path
							)
						})?)
					}
				};
				func(conn)
			})
			.await
		})
	}

	/// Erase a pooled operation into the currency every store provider answers
	/// in, which is [`Send`].
	///
	/// The pool's own future is not, on wasm: bevy's `BoxedFuture` is its
	/// conditional-send alias there. With one thread to be on, wrapping is the
	/// same assertion every browser store in this module already makes.
	fn erase<T: 'static>(fut: impl Erasable<Output = T>) -> SendBoxedFuture<T> {
		cfg_if! {
			if #[cfg(target_arch = "wasm32")] {
				Box::pin(send_wrapper::SendWrapper::new(fut))
			} else {
				Box::pin(fut)
			}
		}
	}

	/// Run blocking SQLite work off the async executor, which natively means
	/// the `blocking` pool.
	///
	/// On wasm it means HERE: there are no threads to hand it to, so the call
	/// occupies whichever one it is on for its duration. That is the whole of
	/// the seam, and it is internal — every caller, native included, sees the
	/// same future. A browser build that cares about jank belongs in a
	/// dedicated worker for the same reason its durable VFS would.
	fn offload<T: 'static + Send>(
		func: impl 'static + Send + FnOnce() -> Result<T>,
	) -> SendBoxedFuture<Result<T>> {
		cfg_if! {
			if #[cfg(target_arch = "wasm32")] {
				Box::pin(core::future::ready(func()))
			} else {
				Box::pin(blocking::unblock(func))
			}
		}
	}
}

/// A column value as a [`Value`]: SQLite's five storage classes map one to
/// one, text required to be utf8.
fn value_of(value: ValueRef) -> Result<Value> {
	match value {
		ValueRef::Null => Value::Null,
		ValueRef::Integer(int) => Value::Int(int),
		ValueRef::Real(float) => Value::Float(float),
		ValueRef::Text(text) => Value::Str(core::str::from_utf8(text)?.into()),
		ValueRef::Blob(blob) => Value::Bytes(blob.to_vec()),
	}
	.xok()
}

impl StoreBackend for SqliteStore {
	fn id(&self) -> &'static str { "sqlite" }

	fn describe(&self) -> String { format!("sqlite:{}", self.path) }

	fn region(&self) -> Option<String> { None }

	fn is_local(&self) -> bool { true }

	/// Whether the database is there to open.
	///
	/// That is a file on disk, or for a database in memory, whose `path` is a
	/// name rather than a location, this process holding a connection to it.
	fn store_exists(&self) -> SendBoxedFuture<Result<bool>> {
		let path = self.path.clone();
		match self.in_memory() {
			true => Self::erase(async move { POOL.contains(&path).xok() }),
			false => {
				Box::pin(async move { fs_ext::exists_async(path).await?.xok() })
			}
		}
	}

	/// Create the database file.
	///
	/// # Errors
	/// Fails if the file already exists.
	fn store_create(&self) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Self::erase(async move {
			if this.store_exists().await? {
				bevybail!("sqlite store `{}` already exists", this.path);
			}
			this.run(|_| Ok(())).await
		})
	}

	/// Close the pooled connection and delete the file, a
	/// [`SqliteBlobStore`]'s blobs in it included, with the WAL sidecars a
	/// crash may have left beside it and every partition's file. For a database
	/// in memory closing IS the delete: it lives in the connection, and there
	/// is no file and no sidecar to unlink.
	///
	/// # Errors
	/// Fails if the database does not exist.
	fn store_remove(&self) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Self::erase(async move {
			if !this.store_exists().await? {
				bevybail!("sqlite store `{}` does not exist", this.path);
			}
			this.close().await;
			// this database's partitions go with it
			let partitions = this.partitions_dir();
			let closed = POOL.remove_where(|path| {
				path.as_str().starts_with(&format!("{partitions}/"))
			});
			let _ = Self::offload(move || Ok(drop(closed))).await;
			if !this.in_memory() {
				if fs_ext::exists_async(&partitions).await? {
					fs_ext::remove_async(&partitions).await?;
				}
				fs_ext::remove_async(&this.path).await?;
				for sidecar in ["-wal", "-shm"] {
					let sidecar = format!("{}{sidecar}", this.path);
					if fs_ext::exists_async(&sidecar).await? {
						fs_ext::remove_async(&sidecar).await?;
					}
				}
			}
			Ok(())
		})
	}
}

/// Native table form: [`SqlTable`]'s schema and semantics run through this
/// connection, every precondition one statement under the connection's lock
/// and [`apply`](TableProvider::apply) one transaction. A partition is its own
/// database file, `<dir>/<stem>/<partition>.db` beside this one
/// ([`partition_store`](Self::partition_store)), so one partition is one
/// exportable file.
impl TableProvider for SqliteStore {
	fn box_clone_table(&self) -> Box<dyn TableProvider> {
		Box::new(self.clone())
	}

	fn partition(&self, id: &PartitionId) -> Result<Box<dyn TableProvider>> {
		Ok(Box::new(self.partition_store(id)))
	}

	/// In the same file ([`SqliteBlobStore`]), so one path keeps a folder of
	/// documents whole.
	#[cfg(all(feature = "json", feature = "postcard"))]
	fn document_blobs(&self) -> Option<DocBlobs> {
		SqliteBlobStore::from(self.clone())
			.xmap(BlobStore::new)
			.xmap(|blobs| DocBlobs::beside(&blobs))
			.xsome()
	}

	/// Everything but what a host does: a file opened directly runs no
	/// action, its [`PartitionHost`] does.
	fn supports(&self, capability: Capability) -> bool {
		!capability.is_hosted()
	}

	/// The log a write lands in, and the database it is folded into as the
	/// last connection closes.
	fn watch_paths(&self) -> Vec<AbsPath> {
		match self.in_memory() {
			true => Vec::new(),
			false => vec![
				self.path.clone(),
				AbsPath::new_unchecked(format!("{}-wal", self.path)),
			],
		}
	}

	fn get_row(
		&self,
		table: &TableSpec,
		key: &TableKey,
	) -> SendBoxedFuture<Result<Option<StoredRow>>> {
		let table = table.clone();
		let key = key.clone();
		self.run(move |conn| SqlTable::new(&table)?.get(conn, &key))
	}

	fn put_row(
		&self,
		table: &TableSpec,
		row: StoredRow,
		precondition: Precondition,
	) -> SendBoxedFuture<Result> {
		let table = table.clone();
		self.run(move |conn| {
			SqlTable::new(&table)?.put(conn, &row, &precondition)
		})
	}

	fn remove_row(
		&self,
		table: &TableSpec,
		key: &TableKey,
		precondition: Precondition,
	) -> SendBoxedFuture<Result> {
		let table = table.clone();
		let key = key.clone();
		self.run(move |conn| {
			SqlTable::new(&table)?.remove(conn, &key, &precondition)
		})
	}

	fn tables(&self) -> SendBoxedFuture<Result<Vec<SmolStr>>> {
		self.run(|conn| SqlTable::names(conn))
	}

	fn scan_rows(
		&self,
		table: &TableSpec,
		scan: Scan,
	) -> SendBoxedFuture<Result<ScanPage>> {
		let table = table.clone();
		self.run(move |conn| SqlTable::new(&table)?.scan(conn, &scan))
	}

	fn apply(&self, writes: Vec<TableWrite>) -> SendBoxedFuture<Result> {
		self.run(move |conn| SqlTable::apply(conn, &writes))
	}

	/// Empty the write ahead log, which holds what a removed row said until it
	/// is written over. One another process is reading keeps it until the last
	/// connection closes.
	fn compact(&self) -> SendBoxedFuture<Result> {
		self.run(|conn| {
			conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
			OK
		})
	}

	fn scan_index(
		&self,
		table: &TableSpec,
		index: &TableIndex,
		scan: IndexScan,
	) -> SendBoxedFuture<Result<ScanPage>> {
		let table = table.clone();
		let index = index.clone();
		self.run(move |conn| {
			SqlTable::new(&table)?.scan_index(conn, &index, &scan)
		})
	}
}

/// A rusqlite connection runs [`SqlTable`]'s statements.
impl SqlEngine for Connection {
	fn execute(&self, sql: &str, args: &[SqlArg]) -> Result<usize> {
		Connection::execute(
			self,
			sql,
			rusqlite::params_from_iter(args.iter().map(SqliteStore::to_sql)),
		)?
		.xok()
	}

	fn query(&self, sql: &str, args: &[SqlArg]) -> Result<Vec<Vec<SqlArg>>> {
		let mut stmt = self.prepare(sql)?;
		let columns = stmt.column_count();
		let mut rows = stmt.query(rusqlite::params_from_iter(
			args.iter().map(SqliteStore::to_sql),
		))?;
		let mut out = Vec::new();
		while let Some(row) = rows.next()? {
			out.push(
				(0..columns)
					.map(|idx| SqliteStore::from_sql(row.get_ref(idx)?))
					.collect::<Result<Vec<_>>>()?,
			);
		}
		out.xok()
	}

	fn transaction(
		&self,
		func: &mut dyn FnMut(&dyn SqlEngine) -> Result,
	) -> Result {
		// the write lock is taken first, so what `func` reads is what it
		// writes over whatever other process has the file open; dropped
		// uncommitted on an error, rolling every statement back
		let tx = rusqlite::Transaction::new_unchecked(
			self,
			rusqlite::TransactionBehavior::Immediate,
		)?;
		func(&*tx)?;
		tx.commit()?;
		Ok(())
	}
}

impl SqliteStore {
	/// An [`SqlArg`] as rusqlite binds it.
	fn to_sql(arg: &SqlArg) -> SqlValue {
		match arg {
			SqlArg::Null => SqlValue::Null,
			SqlArg::Integer(int) => SqlValue::Integer(*int),
			SqlArg::Real(float) => SqlValue::Real(*float),
			SqlArg::Text(text) => SqlValue::Text(text.clone()),
			SqlArg::Blob(blob) => SqlValue::Blob(blob.clone()),
		}
	}

	/// A column as an [`SqlArg`].
	fn from_sql(value: ValueRef) -> Result<SqlArg> {
		match value {
			ValueRef::Null => SqlArg::Null,
			ValueRef::Integer(int) => SqlArg::Integer(int),
			ValueRef::Real(float) => SqlArg::Real(float),
			ValueRef::Text(text) => {
				SqlArg::Text(core::str::from_utf8(text)?.into())
			}
			ValueRef::Blob(blob) => SqlArg::Blob(blob.to_vec()),
		}
		.xok()
	}
}

/// The one port hook the `printf` vendored in `sqlite-wasm-rs`' libc shim
/// leaves to whoever links it, and the only free fn in this module because an
/// `extern "C"` symbol cannot be an associated item.
///
/// `wasm32-unknown-unknown` has no libc, so each C library in a build brings
/// its own shim. SQLite's is the one that defines the standard `printf` names,
/// and its `printf.o` joins the link the moment ANY C code in the binary
/// references one of them — quickjs does, so `sqlite` + `quickjs` in one wasm
/// binary is the case that needs this. That object calls `putchar_`, which the
/// library documents as the caller's to provide, and without it the link fails
/// on an undefined symbol.
///
/// Buffered to a line, since C prints a character at a time and a console logs
/// a call at a time.
#[cfg(target_arch = "wasm32")]
#[unsafe(no_mangle)]
pub extern "C" fn putchar_(char: core::ffi::c_char) {
	use std::cell::RefCell;
	thread_local! {
		static LINE: RefCell<String> = const { RefCell::new(String::new()) };
	}
	LINE.with_borrow_mut(|line| match char as u8 {
		b'\n' => beet_core::cross_log!("{}", core::mem::take(line)),
		byte => line.push(byte as char),
	});
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// A store nothing else shares, and whatever has to outlive it.
	///
	/// Natively that is a real database file under a temp dir, kept alive by
	/// the guard. On wasm every database is held in memory, so
	/// there is nothing to keep and the name alone makes it distinct — the
	/// pool is keyed by path, so two tests sharing one would share a
	/// connection.
	fn temp_store() -> (impl Sized, SqliteStore) {
		cfg_if! {
			if #[cfg(target_arch = "wasm32")] {
				use std::sync::atomic::AtomicUsize;
				use std::sync::atomic::Ordering;
				static NEXT: AtomicUsize = AtomicUsize::new(0);
				let nth = NEXT.fetch_add(1, Ordering::SeqCst);
				let path = AbsPath::new_unchecked(format!("/store-{nth}.db"));
				((), SqliteStore::new(path))
			} else {
				let dir = TempDir::new_ws().unwrap();
				let store = SqliteStore::new(dir.join("store.db"));
				(dir, store)
			}
		}
	}

	/// The whole suite, a few hundred commits, each a blocking pool hop.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn table() {
		let (_dir, store) = temp_store();
		table_test::run(TableStore::new(store)).await;
	}

	/// Documents in one database, and each folder of them in its own.
	#[cfg(feature = "postcard")]
	#[beet_core::test(timeout_ms = 60_000)]
	async fn documents() {
		use crate::store::document::doc_test;
		for partition in [DocPartition::Whole, DocPartition::Child] {
			let (_dir, store) = temp_store();
			doc_test::run_all(DocStore::new(
				TableDocStore::new(
					TableStore::new(store),
					DocBlobs::Store(BlobStore::temp()),
				)
				.with_partition(partition),
			))
			.await;
		}
	}

	/// A file that is no database is named, and left as it was.
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test]
	async fn names_a_file_it_cannot_read() {
		use table_test::NamedRow;
		let dir = TempDir::new_ws().unwrap();
		let path = dir.join("notes.db");
		let notes = "not a database ".repeat(100);
		fs_ext::write(&path, &notes).unwrap();
		TableStore::new(SqliteStore::new(path.clone()))
			.table::<NamedRow>()
			.get_all()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains(path.as_str());
		fs_ext::read_to_string(&path).unwrap().xpect_eq(notes);
	}

	/// An operation begun and never polled again, ie by a task of a world
	/// nobody is updating, holds up no other, of its own database nor of
	/// another.
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test]
	async fn one_parked_holds_up_nobody() {
		use beet_core::exports::futures_lite::future::poll_once;
		use table_test::NamedRow;
		let dir = TempDir::new_ws().unwrap();
		let store = |name: &str| {
			TableStore::new(SqliteStore::new(dir.join(name)))
				.table::<NamedRow>()
		};
		let mut parked = core::pin::pin!(async {
			store("parked.db").put(NamedRow::new("parked", 1)).await
		});
		poll_once(&mut parked).await;
		for name in ["parked.db", "other.db"] {
			async_ext::timeout(
				Duration::from_secs(5),
				store(name).put(NamedRow::new("stays", 1)),
			)
			.await
			.unwrap()
			.unwrap();
		}
	}

	/// What a removed row said is in no file of the store's once it is folded.
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test]
	async fn leaves_nothing_of_a_removed_row() {
		use table_test::NamedRow;
		let dir = TempDir::new_ws().unwrap();
		let sqlite = SqliteStore::new(dir.join("store.db"));
		// in use, so no other test's store has the pool close it, which folds it
		let _open = super::POOL.get(&sqlite.path).await;
		let store = TableStore::new(sqlite);
		let rows = store.table::<NamedRow>();
		let long = "ask the miller ".repeat(1_000);
		for name in [long.as_str(), "ask the miller once", "stays"] {
			rows.put(NamedRow::new(name, 1)).await.unwrap();
		}
		let holds = |text: &str| {
			ReadDir::files_recursive(dir.path())
				.unwrap()
				.into_iter()
				.any(|file| {
					fs_ext::read(file)
						.unwrap()
						.windows(text.len())
						.any(|part| part == text.as_bytes())
				})
		};
		rows.remove(long.clone()).await.unwrap();
		rows.remove("ask the miller once").await.unwrap();
		holds("ask the miller").xpect_true();
		store.compact().await.unwrap();
		holds("ask the miller").xpect_false();
		holds("stays").xpect_true();
	}

	#[beet_core::test]
	async fn removes_a_partition_alone() {
		let (_dir, store) = temp_store();
		table_test::removes_a_partition_alone(&TableStore::new(store)).await;
	}

	#[beet_core::test]
	async fn sql_errors_roll_back() {
		let (_dir, store) = temp_store();
		table_test::sql_errors_roll_back(&TableStore::new(store)).await;
	}

	/// An ensured table reads empty to SQL before its first write.
	#[beet_core::test]
	async fn ensured_table_reads_empty() {
		let (_dir, store) = temp_store();
		store
			.query("SELECT key FROM notes")
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("no such table");
		store.ensure_table("notes").await.unwrap();
		store
			.query("SELECT key FROM notes")
			.await
			.unwrap()
			.xpect_empty();
	}

	/// The component lands its table store and no blob store.
	#[beet_core::test]
	fn materializes_tables_alone() {
		let (_dir, store) = temp_store();
		let mut world = World::new();
		let entity = world.spawn(store).id();
		world.flush();
		world.entity(entity).contains::<TableStore>().xpect_true();
		world.entity(entity).contains::<BlobStore>().xpect_false();
	}

	/// The shape a consumer indexes a json table by: `VIRTUAL` columns
	/// generated from the row's `json` plus one index across them, which is
	/// what turns a fold over the rows into a b-tree walk. Worth its own case
	/// because it is the one thing a build swapping SQLite's ffi could plausibly
	/// lose, and the query plan is the only thing that says whether it did.
	#[beet_core::test]
	async fn generated_columns_are_indexed() {
		let (_dir, store) = temp_store();
		let table = Table::<TableItem<u32>>::new(store.clone());
		table.put(TableItem::new(7u32)).await.unwrap();
		store
			.execute(
				"ALTER TABLE \"org.beet.net.tableItemU32\" ADD COLUMN data INTEGER \
				 GENERATED ALWAYS AS (json_extract(json, '$.data')) VIRTUAL; \
				 CREATE INDEX idx_table_item_data ON \"org.beet.net.tableItemU32\" (data)",
			)
			.await
			.unwrap();
		store
			.query(
				"EXPLAIN QUERY PLAN SELECT count(*) FROM \"org.beet.net.tableItemU32\" \
				 WHERE data = 7",
			)
			.await
			.unwrap()
			.xmap(|rows| format!("{rows:?}"))
			.xpect_contains("idx_table_item_data");
	}

	/// A declared index is an expression index the planner walks for an
	/// index scan, rather than sorting the table.
	#[beet_core::test]
	async fn declared_index_is_walked() {
		let (_dir, store) = temp_store();
		let table = Table::<table_test::IndexedRow>::new(store.clone());
		table
			.put(table_test::IndexedRow {
				key: "k".into(),
				group: Value::from("g"),
				rank: 1,
			})
			.await
			.unwrap();
		store
			.query(
				"EXPLAIN QUERY PLAN SELECT key FROM \"indexed_rows\" \
				 ORDER BY json_extract(json, '$.\"rank\"'), key",
			)
			.await
			.unwrap()
			.xmap(|rows| format!("{rows:?}"))
			.xpect_contains("indexed_rows__by_rank")
			.xnot()
			.xpect_contains("TEMP B-TREE");
	}

	/// The escape hatch: a view over `json_extract` reads the rows a typed
	/// table wrote, each result row keyed by column name.
	#[beet_core::test]
	async fn query_reads_json_extract() {
		let (_dir, store) = temp_store();
		let table = Table::<TableItem<u32>>::new(store.clone());
		table.put(TableItem::new(7u32)).await.unwrap();
		table.put(TableItem::new(9u32)).await.unwrap();
		store
			.execute(
				"CREATE VIEW payloads AS \
				 SELECT key, json_extract(json, '$.data') AS data \
				 FROM \"org.beet.net.tableItemU32\"",
			)
			.await
			.unwrap();
		store
			.query("SELECT data FROM payloads ORDER BY data")
			.await
			.unwrap()
			.xpect_eq(vec![
				Value::Map(Map::new([("data", 7i64)])),
				Value::Map(Map::new([("data", 9i64)])),
			]);
	}

	/// Two writes of the same document with different map insertion order
	/// store identical text and cid, so a diff by text means a diff by
	/// content.
	#[beet_core::test]
	async fn canonical_json_is_stable() {
		let (_dir, store) = temp_store();
		let tables = TableStore::new(store.clone());
		let stored = async |row: Value| {
			tables
				.put(
					"rows",
					StoredRow::new("row", Row::from_value(row).unwrap())
						.unwrap(),
					Precondition::Any,
				)
				.await
				.unwrap();
			store
				.query("SELECT json, cid FROM rows")
				.await
				.unwrap()
				.xmap(|rows| rows[0].clone())
		};
		let text = stored(value!({ "b": 2, "a": 1 })).await;
		text.as_map()
			.unwrap()
			.get("json")
			.unwrap()
			.clone()
			.xpect_eq(Value::from(r#"{"a":1,"b":2}"#));
		stored(value!({ "a": 1, "b": 2 })).await.xpect_eq(text);
	}

	/// An invalid or reserved table name never reaches the SQL, and a record
	/// table's NSID is a valid one.
	#[beet_core::test]
	async fn table_names() {
		let (_dir, store) = temp_store();
		let tables = TableStore::new(store);
		let row = || StoredRow::new("k", Row::default()).unwrap();
		for bad in ["Foo-Bar", "1abc", "", "blobs", "a\"b"] {
			tables.put(bad, row(), Precondition::Any).await.unwrap_err();
		}
		tables
			.get("com.example.note", "k")
			.await
			.unwrap()
			.xpect_none();
	}

	/// A partition is its own database file beside the declared one, which
	/// the SQL escape hatch reads, and removing the store removes it.
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test]
	async fn partition_is_a_file() {
		let (_dir, store) = temp_store();
		store.store_try_create().await.unwrap();
		let partition =
			store.partition_store(&PartitionId::parse("did:plc:abc").unwrap());
		partition.path().to_string().xpect_eq(
			store
				.path()
				.parent()
				.unwrap()
				.join("store/did:plc:abc.db")
				.to_string(),
		);
		Table::<table_test::NamedRow>::new(partition.clone())
			.put(table_test::NamedRow::new("x", 1))
			.await
			.unwrap();
		partition
			.query("SELECT key FROM named_rows")
			.await
			.unwrap()
			.len()
			.xpect_eq(1);
		fs_ext::exists(partition.path()).unwrap().xpect_true();
		store.store_remove().await.unwrap();
		fs_ext::exists(partition.path()).unwrap().xpect_false();
	}
}
