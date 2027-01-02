//! The Worker side of a [`DurableObjectStore`]: the client sending each
//! partition's requests to its object, and the object answering them over its
//! own SQLite storage.
use crate::prelude::*;
use alloc::collections::BTreeSet;
use beet_core::prelude::*;
use core::sync::atomic::AtomicU64;
use core::sync::atomic::Ordering;
use send_wrapper::SendWrapper;
use wasm_bindgen::prelude::*;
use worker::SqlStorageValue;

impl DurableObjectStore {
	/// The client sending each request to the object of the partition its
	/// path names, through the namespace `binding`.
	/// Each object keeps its partition in the bucket bound as `rollup`, where
	/// one is named.
	pub(crate) fn object_client(
		binding: SmolStr,
		rollup: Option<SmolStr>,
	) -> TableWireClient {
		TableWireClient::new(TableWireTransport::new(
			format!("durable-object:{binding}"),
			move |request| {
				let (binding, rollup) = (binding.clone(), rollup.clone());
				Box::pin(SendWrapper::new(async move {
					Self::fetch(&binding, rollup, request).await
				})) as SendBoxedFuture<Result<Response>>
			},
		))
		.with_capabilities(Self::CAPABILITIES.to_vec())
	}

	/// Send `request` to the object of the partition its path names, the
	/// partition's segments stripped, so the object answers as its own root.
	async fn fetch(
		binding: &str,
		rollup: Option<SmolStr>,
		request: Request,
	) -> Result<Response> {
		let (id, path) =
			TableWire::split_partition(request.request_parts().path())?;
		let name = id
			.as_ref()
			.map_or_else(|| Self::ROOT.to_string(), |id| id.to_string());
		let mut request = request;
		DurableObjectAddress::new(binding, id)
			.with_rollup(rollup)
			.write(&mut request);
		// every occurrence forwarded in order, each input untouched
		let url = Url::new(
			Scheme::Https,
			Some("object".into()),
			path,
			request.request_parts().params().clone(),
			None,
		);
		let stub = WorkerEnv::with(|env| {
			env.durable_object(binding)?
				.id_from_name(&name)?
				.get_stub()
				.map_err(BevyError::from)
		})?;
		let request =
			WorkerEnv::to_worker_request(request, &url.to_string()).await?;
		WorkerEnv::to_response(stub.fetch_with_request(request).await?).await
	}

	/// Join whoever is asking this Worker to upgrade to the changes of the
	/// declaration's own partition: answers the end its object holds the
	/// other of, over which it sends each [`CollectionChange`] as a frame
	/// ([`CollectionChange::frame`]). The object sleeps with its sockets
	/// open, so one nobody writes to costs nothing.
	///
	/// The object knows no grants, so it is told which collections are
	/// `read_by_anyone`, the changes of any other heard as the client's user
	/// reads it ([`hear_changes`](Self::hear_changes)), and so of one the
	/// package declares nowhere by nobody. Nothing of the caller's request is
	/// sent on, the object proving nobody.
	pub async fn join_changes(
		&self,
		read_by_anyone: BTreeSet<Nsid>,
	) -> Result<Response> {
		let request = read_by_anyone.iter().fold(
			Request::get(Self::CHANGES).with_header_raw("upgrade", "websocket"),
			|request, collection| {
				request.with_param(Self::READ_BY_ANYONE, collection.as_str())
			},
		);
		Self::fetch(self.binding(), self.rollup_binding().clone(), request)
			.await
	}

	/// Tell the joined `client` of the changes of `collection` its user
	/// `caller` reads, `reach` of it, which whoever asks proved
	/// ([`ClientHears`]). A client
	/// gone meanwhile hears nothing.
	pub async fn hear_changes(
		&self,
		client: SmolStr,
		caller: Caller,
		collection: Nsid,
		reach: Option<ReadReach>,
	) -> Result {
		let request = Request::post(Self::CHANGES)
			.with_body(MediaType::Json.serialize(&HearChanges {
				client,
				caller,
				collection,
				reach,
			})?)
			.with_content_type(MediaType::Json);
		Self::fetch(self.binding(), self.rollup_binding().clone(), request)
			.await?
			.into_result()
			.await?;
		OK
	}
}

/// What a joined client's user reads of one collection, as the Worker that
/// proved them tells the object holding the socket.
#[derive(Serialize, Deserialize)]
struct HearChanges {
	client: SmolStr,
	caller: Caller,
	collection: Nsid,
	reach: Option<ReadReach>,
}

/// What an object keeps with a joined socket, found again as it wakes.
#[derive(Serialize, Deserialize)]
struct JoinedSocket {
	heard: ClientHears,
	/// The collections anyone reads, as the client joined.
	read_by_anyone: BTreeSet<Nsid>,
}

impl JoinedSocket {
	/// What is kept with `socket`, `None` where nothing is.
	fn of(socket: &worker::WebSocket) -> Option<Self> {
		let kept = socket.deserialize_attachment::<String>().ok().flatten()?;
		MediaType::Json.deserialize(kept.as_bytes()).ok()
	}

	/// Keep this with `socket`.
	fn keep(&self, socket: &worker::WebSocket) -> Result {
		let kept = String::from_utf8(MediaType::Json.serialize(self)?)?;
		socket.serialize_attachment(kept)?;
		OK
	}

	/// Whether the client is to be told of `change` ([`ClientHears::tell`]).
	fn tell(&mut self, change: &CollectionChange) -> bool {
		self.heard
			.tell(change, self.read_by_anyone.contains(&change.collection))
	}
}

/// One Durable Object's own SQLite storage as a partition: [`SqlTable`]'s
/// schema and semantics run through the object's `SqlStorage`. Batches use
/// `storage.transactionSync`, rolling back every write if any statement fails.
///
/// An object is one partition, the Worker having routed every partition to
/// its own, so it has no partitions: [`partition`](TableProvider::partition)
/// refuses.
#[derive(Clone)]
pub struct DurableObjectSql {
	sql: worker::SqlStorage,
	storage: SendWrapper<TransactionStorage>,
	/// Told each collection a write changes, once it lands.
	changes: PartitionChanges,
}

impl DurableObjectSql {
	/// Creates the partition owned by `storage`, noting in `changes` each
	/// collection a write changes.
	pub fn new(storage: worker::Storage, changes: PartitionChanges) -> Self {
		Self {
			changes,
			sql: storage.sql(),
			storage: SendWrapper::new(
				storage
					.as_raw()
					.unchecked_ref::<TransactionStorage>()
					.clone(),
			),
		}
	}

	/// Run `func` against this storage as a provider future.
	fn run<T: 'static>(
		&self,
		func: impl 'static + FnOnce(&Self) -> Result<T>,
	) -> SendBoxedFuture<Result<T>> {
		let this = self.clone();
		Box::pin(SendWrapper::new(async move { func(&this) }))
	}

	/// Land `writes`, noting what they change.
	fn write(&self, writes: Vec<TableWrite>) -> SendBoxedFuture<Result> {
		self.run(move |this| {
			let mut changed = NotedChanges::of(&writes);
			for (table, key) in NotedChanges::removals(&writes) {
				let held = SqlTable::new(table)
					.and_then(|sql_table| sql_table.get(this, key));
				changed.remove(table, held);
			}
			SqlTable::apply(this, &writes)?;
			this.changes.note(changed);
			OK
		})
	}

	fn bind(arg: &SqlArg) -> Result<SqlStorageValue> {
		match arg {
			SqlArg::Null => SqlStorageValue::Null,
			// past 2^53 a js number cannot hold it exactly: bound as a float
			SqlArg::Integer(int) => SqlStorageValue::try_from_i64(*int)
				.unwrap_or(SqlStorageValue::Float(*int as f64)),
			SqlArg::Real(float) => SqlStorageValue::Float(*float),
			SqlArg::Text(text) => SqlStorageValue::String(text.clone()),
			SqlArg::Blob(blob) => SqlStorageValue::Blob(blob.clone()),
		}
		.xok()
	}

	fn column(value: SqlStorageValue) -> SqlArg {
		match value {
			SqlStorageValue::Null => SqlArg::Null,
			SqlStorageValue::Boolean(bool) => SqlArg::Integer(bool as i64),
			SqlStorageValue::Integer(int) => SqlArg::Integer(int),
			SqlStorageValue::Float(float) => SqlArg::Real(float),
			SqlStorageValue::String(text) => SqlArg::Text(text),
			SqlStorageValue::Blob(blob) => SqlArg::Blob(blob),
		}
	}

	fn exec(&self, sql: &str, args: &[SqlArg]) -> Result<worker::SqlCursor> {
		let bindings =
			args.iter().map(Self::bind).collect::<Result<Vec<_>>>()?;
		self.sql.exec(sql, bindings)?.xok()
	}
}

/// What an object did for one request or alarm, as Cloudflare charges for it:
/// the rows its statements read and wrote, those of an index among them, and
/// how long it was awake.
///
/// Counted for the isolate, whose objects interleave as they wait, so a sum
/// over many is right where one alone may hold a neighbor's.
struct ObjectCost {
	began: Instant,
	read: u64,
	written: u64,
}

impl ObjectCost {
	/// The rows this isolate's objects read and wrote.
	const ROWS: [&'static AtomicU64; 2] = {
		static READ: AtomicU64 = AtomicU64::new(0);
		static WRITTEN: AtomicU64 = AtomicU64::new(0);
		[&READ, &WRITTEN]
	};

	fn begin() -> Self {
		let [read, written] =
			Self::ROWS.map(|rows| rows.load(Ordering::Relaxed));
		Self {
			began: Instant::now(),
			read,
			written,
		}
	}

	/// Count what `cursor`, run to its end, did.
	fn count(cursor: &worker::SqlCursor) {
		let [read, written] = Self::ROWS;
		read.fetch_add(cursor.rows_read() as u64, Ordering::Relaxed);
		written.fetch_add(cursor.rows_written() as u64, Ordering::Relaxed);
	}

	/// Say what `what` cost.
	fn log(&self, what: &str) {
		let since = Self::begin();
		debug!(
			"object cost: {} ms, {} rows read, {} written, {} MB held by its \
			 isolate, {what}",
			self.began.elapsed().as_millis(),
			since.read - self.read,
			since.written - self.written,
			// pages of 64 KB, a wasm memory never giving one back
			core::arch::wasm32::memory_size(0) / 16,
		);
	}
}

impl SqlEngine for DurableObjectSql {
	fn execute(&self, sql: &str, args: &[SqlArg]) -> Result<usize> {
		let cursor = self.exec(sql, args)?;
		// the statement runs as its cursor is consumed
		for row in cursor.raw() {
			row?;
		}
		ObjectCost::count(&cursor);
		cursor.rows_written().xok()
	}

	fn query(&self, sql: &str, args: &[SqlArg]) -> Result<Vec<Vec<SqlArg>>> {
		let cursor = self.exec(sql, args)?;
		let rows = cursor
			.raw()
			.map(|row| Ok(row?.into_iter().map(Self::column).collect()))
			.collect();
		ObjectCost::count(&cursor);
		rows
	}

	/// Runs every statement in a synchronous storage transaction.
	fn transaction(
		&self,
		func: &mut dyn FnMut(&dyn SqlEngine) -> Result,
	) -> Result {
		JsSyncCallback::call(
			|| func(self),
			|callback| self.storage.transaction_sync(callback),
		)
	}
}

impl StoreBackend for DurableObjectSql {
	fn id(&self) -> &'static str { "durable-object" }

	fn describe(&self) -> String { "durable-object".into() }

	fn region(&self) -> Option<String> { None }

	fn store_exists(&self) -> SendBoxedFuture<Result<bool>> {
		Box::pin(async { true.xok() })
	}

	fn store_create(&self) -> SendBoxedFuture<Result> {
		Box::pin(async { Ok(()) })
	}

	/// Drop every table, the object's storage left empty.
	fn store_remove(&self) -> SendBoxedFuture<Result> {
		self.run(|this| {
			let tables = this.query(
				"SELECT name FROM sqlite_master WHERE type = 'table' \
				 AND name NOT LIKE 'sqlite_%' AND name NOT LIKE '_cf_%'",
				&[],
			)?;
			for table in tables {
				if let Some(SqlArg::Text(name)) = table.into_iter().next() {
					this.execute(
						&format!("DROP TABLE IF EXISTS \"{name}\""),
						&[],
					)?;
				}
			}
			Ok(())
		})
	}
}

impl TableProvider for DurableObjectSql {
	fn box_clone_table(&self) -> Box<dyn TableProvider> {
		Box::new(self.clone())
	}
	fn partition(&self, id: &PartitionId) -> Result<Box<dyn TableProvider>> {
		bevybail!(
			"a Durable Object is one partition and has no partition `{id}`: \
			 the Worker routes each partition to its own object"
		)
	}
	/// Its object's, but for what the object does as its host.
	fn supports(&self, capability: Capability) -> bool {
		!capability.is_hosted()
			&& DurableObjectStore::CAPABILITIES.contains(&capability)
	}
	fn get_row(
		&self,
		table: &TableSpec,
		key: &TableKey,
	) -> SendBoxedFuture<Result<Option<StoredRow>>> {
		let table = table.clone();
		let key = key.clone();
		self.run(move |this| SqlTable::new(&table)?.get(this, &key))
	}
	fn put_row(
		&self,
		table: &TableSpec,
		row: StoredRow,
		precondition: Precondition,
	) -> SendBoxedFuture<Result> {
		self.write(vec![TableWrite::Put {
			table: table.clone(),
			row,
			precondition,
		}])
	}
	fn remove_row(
		&self,
		table: &TableSpec,
		key: &TableKey,
		precondition: Precondition,
	) -> SendBoxedFuture<Result> {
		self.write(vec![TableWrite::Remove {
			table: table.clone(),
			key: key.clone(),
			precondition,
		}])
	}
	fn tables(&self) -> SendBoxedFuture<Result<Vec<SmolStr>>> {
		self.run(|this| SqlTable::names(this))
	}
	fn scan_rows(
		&self,
		table: &TableSpec,
		scan: Scan,
	) -> SendBoxedFuture<Result<ScanPage>> {
		let table = table.clone();
		self.run(move |this| SqlTable::new(&table)?.scan(this, &scan))
	}
	fn apply(&self, writes: Vec<TableWrite>) -> SendBoxedFuture<Result> {
		self.write(writes)
	}
	fn scan_index(
		&self,
		table: &TableSpec,
		index: &TableIndex,
		scan: IndexScan,
	) -> SendBoxedFuture<Result<ScanPage>> {
		let table = table.clone();
		let index = index.clone();
		self.run(move |this| {
			SqlTable::new(&table)?.scan_index(this, &index, &scan)
		})
	}
}

#[wasm_bindgen]
extern "C" {
	#[wasm_bindgen(extends = js_sys::Object)]
	#[derive(Clone)]
	type TransactionStorage;

	#[wasm_bindgen(method, catch, js_name = transactionSync)]
	fn transaction_sync(
		this: &TransactionStorage,
		callback: &js_sys::Function,
	) -> core::result::Result<JsValue, JsValue>;
}

/// The isolate's handler for its objects' partition actions, which the
/// Worker's entry registers ([`DurableObjectStore::set_object_handler`]).
static OBJECT_HANDLER: bevy::platform::sync::OnceLock<PartitionHandler> =
	bevy::platform::sync::OnceLock::new();

impl DurableObjectStore {
	/// Run every object's partition actions in this isolate with `handler`,
	/// set once by the Worker's entry as the isolate starts, ahead of any
	/// object's first request. An object with none answers an action `501`.
	///
	/// ## Errors
	/// Errors when a handler is already set.
	pub fn set_object_handler(handler: PartitionHandler) -> Result {
		OBJECT_HANDLER.set(handler).map_err(|_| {
			bevyhow!("this isolate's Durable Objects already have a handler")
		})
	}
}

// private, so the class is the Worker's export alone: `wasm_bindgen` exports
// it by symbol, and its macro's glue never reaches the crate's api
mod class {
	use super::*;

	/// The Durable Object class every partition of a [`DurableObjectStore`]
	/// is: it hosts its partition, answering the [`TableWire`] protocol over
	/// its own SQLite storage and its partition actions with the isolate's
	/// [`PartitionHandler`] ([`TableWire::host`]), exported from the
	/// Worker's wasm under [`DurableObjectStore::CLASS`]. It learns its
	/// binding and partition only from the [`DurableObjectAddress`] the
	/// Worker's client sends beside each request, refusing a request with
	/// none.
	///
	/// One request at a time, wire and action alike: the runtime's input
	/// gate holds only across storage, and an action awaiting a bucket or
	/// http would otherwise let another request land between its read and
	/// its write. Each request sets the ambient [`WorkerEnv`] from the env
	/// the object was constructed with, so an action reaches the Worker's
	/// other bindings.
	///
	/// Its alarm is the clock of its partition's [wakes](Wake) and of the
	/// [`TableRollup`] shipping it to its bucket, set after each request to
	/// whichever is sooner. An alarm that fails sets itself again, since the
	/// runtime tries one six times and then no more.
	///
	/// It holds the sockets of the runtimes joined to its changes
	/// ([`DurableObjectStore::join_changes`]), asleep between writes, and once
	/// a request or an alarm has written sends each of them every
	/// [`CollectionChange`] it made.
	// every handler, the macro naming one at a time or all of them
	#[worker::durable_object]
	pub struct BeetTableObject {
		state: worker::State,
		env: worker::Env,
		/// The collections changed since the joined runtimes were last told.
		changes: PartitionChanges,
		/// Held for the whole of each request and alarm.
		lock: async_lock::Mutex<Clock>,
	}

	/// What an object remembers between requests, all of it found again
	/// where it is evicted.
	#[derive(Default)]
	struct Clock {
		/// When its alarm is set for, once it has looked.
		alarm: Option<Option<Timestamp>>,
		/// The address in its storage, once it has looked.
		address: Option<DurableObjectAddress>,
		/// Its partition kept in its bucket.
		#[cfg(feature = "sqlite")]
		rollup: Option<TableRollup>,
	}

	impl worker::DurableObject for BeetTableObject {
		fn new(state: worker::State, env: worker::Env) -> Self {
			Self {
				state,
				env,
				changes: default(),
				lock: default(),
			}
		}

		async fn fetch(
			&self,
			req: worker::Request,
		) -> worker::Result<worker::Response> {
			let mut clock = self.lock.lock().await;
			let cost = ObjectCost::begin();
			let path = req.path();
			WorkerEnv::set(self.env.clone());
			let response = match self.answer(&mut clock, req).await {
				Ok(response) => response,
				Err(err) => Response::status_text(
					StatusCode::BAD_REQUEST,
					err.to_string(),
				),
			};
			self.tell_changes();
			cost.log(&path);
			WorkerEnv::to_worker_response(response)
				.await
				.map_err(|err| worker::Error::RustError(err.to_string()))
		}

		async fn alarm(&self) -> worker::Result<worker::Response> {
			let mut clock = self.lock.lock().await;
			WorkerEnv::set(self.env.clone());
			let cost = ObjectCost::begin();
			clock.alarm = Some(None);
			if let Err(err) = self.tick(&mut clock).await {
				error!("a Durable Object's alarm: {err}");
				self.set_alarm(&mut clock, Timestamp::now() + Self::RETRY)
					.await
					.map_err(|err| worker::Error::RustError(err.to_string()))?;
			}
			self.tell_changes();
			cost.log("alarm");
			worker::Response::empty()
		}

		/// What a joined runtime says is nothing to a partition.
		async fn websocket_message(
			&self,
			_ws: worker::WebSocket,
			_message: worker::WebSocketIncomingMessage,
		) -> worker::Result<()> {
			Ok(())
		}

		/// Close this end too, a code only a transport gives refused.
		async fn websocket_close(
			&self,
			ws: worker::WebSocket,
			code: usize,
			reason: String,
			_was_clean: bool,
		) -> worker::Result<()> {
			ws.close(u16::try_from(code).ok(), Some(reason)).ok();
			Ok(())
		}

		async fn websocket_error(
			&self,
			_ws: worker::WebSocket,
			error: worker::Error,
		) -> worker::Result<()> {
			debug!("a runtime joined to an object's changes: {error}");
			Ok(())
		}
	}

	impl BeetTableObject {
		/// Where the object's address is kept, which an alarm is not told.
		const ADDRESS: &'static str = "beet-address";
		/// How long what lands waits to be shipped unasked: Cloudflare keeps
		/// an object itself, so its rollup is for leaving, and is shipped at
		/// once for whoever waits on it.
		#[cfg(feature = "sqlite")]
		const SHIP: Duration = Duration::from_secs(60 * 60);
		/// The most bytes saying what one client's user reads.
		const MAX_HEARD: usize = 4096;
		/// How long after a failed alarm it is tried again.
		const RETRY: Duration = Duration::from_secs(60);

		/// Answer `req` as the host of its partition.
		async fn answer(
			&self,
			clock: &mut Clock,
			req: worker::Request,
		) -> Result<Response> {
			let mut request = WorkerEnv::to_request(req).await?;
			let address = DurableObjectAddress::take(&mut request)?;
			if request.path_string().trim_matches('/')
				== DurableObjectStore::CHANGES
			{
				return match request.method() {
					HttpMethod::Post => self.hear(request).await,
					_ => self.join(&request),
				};
			}
			let tables = self.tables(clock, &address)?;
			let scope =
				PartitionScope::over(tables, address.partition().clone());
			request.extensions.insert(address.clone());
			let path = request.request_parts().path().clone();
			let response =
				TableWire::host(scope, OBJECT_HANDLER.get(), &path, request)
					.await;
			self.look_ahead(clock, &address).await?;
			response.xok()
		}

		/// Hold one end of a new socket, answering the other, over which its
		/// client is told its name.
		fn join(&self, request: &Request) -> Result<Response> {
			let socket = JoinedSocket {
				heard: default(),
				read_by_anyone: request
					.params()
					.get_all(DurableObjectStore::READ_BY_ANYONE)
					.into_iter()
					.map(Nsid::parse)
					.collect::<Result<_, _>>()?,
			};
			let pair = worker::WebSocketPair::new()?;
			self.state.accept_websocket_with_tags(&pair.server, &[socket
				.heard
				.client()]);
			socket.keep(&pair.server)?;
			pair.server.send_with_str(socket.heard.joined().frame()?)?;
			WorkerEnv::socket_response(pair.client).xok()
		}

		/// Keep with a client's socket what its user was proved to read.
		async fn hear(&self, request: Request) -> Result<Response> {
			let HearChanges {
				client,
				caller,
				collection,
				reach,
			} = MediaType::Json.deserialize(
				&request
					.into_parts()
					.1
					.into_bytes_within(BeetTableObject::MAX_HEARD)
					.await?,
			)?;
			for socket in self.state.get_websockets_with_tag(&client) {
				if let Some(mut joined) = JoinedSocket::of(&socket) {
					joined.heard.read(
						caller.clone(),
						collection.clone(),
						reach.clone(),
					);
					joined.keep(&socket)?;
				}
			}
			Response::ok().xok()
		}

		/// Send every joined runtime each collection changed since the last
		/// that it hears of.
		fn tell_changes(&self) {
			let changes = self
				.changes
				.take()
				.into_iter()
				.filter_map(|change| {
					let frame = change
						.frame()
						.inspect_err(|err| error!("a change not sent: {err}"))
						.ok()?;
					Some((change, frame))
				})
				.collect::<Vec<_>>();
			if changes.is_empty() {
				return;
			}
			for socket in self.state.get_websockets() {
				let Some(mut joined) = JoinedSocket::of(&socket) else {
					continue;
				};
				let frames = changes
					.iter()
					.filter(|(change, _)| joined.tell(change))
					.map(|(_, frame)| frame)
					.collect::<Vec<_>>();
				// kept first, so one that can't be is told nothing more
				if frames.is_empty()
					|| joined
						.keep(&socket)
						.inspect_err(|err| error!("a client not told: {err}"))
						.is_err()
				{
					continue;
				}
				for frame in frames {
					// one closing meanwhile hears no more
					socket.send_with_str(frame).ok();
				}
			}
		}

		/// The partition's tables in this object's own storage.
		fn own_tables(&self) -> DurableObjectSql {
			DurableObjectSql::new(self.state.storage(), self.changes.clone())
		}

		/// The partition's tables, kept in the bucket `address` names.
		///
		/// ## Errors
		/// Errors where it names one and this build holds no `sqlite`, which
		/// writes what a bucket keeps.
		#[cfg_attr(not(feature = "sqlite"), allow(unused_variables))]
		fn tables(
			&self,
			clock: &mut Clock,
			address: &DurableObjectAddress,
		) -> Result<alloc::sync::Arc<dyn TableProvider>> {
			let own = self.own_tables();
			let Some(binding) = address.rollup() else {
				return Ok(alloc::sync::Arc::new(own));
			};
			cfg_if! {
				if #[cfg(feature = "sqlite")] {
					let rollup = match &clock.rollup {
						Some(rollup) => rollup,
						None => clock.rollup.insert(TableRollup::of_partition(
							address.partition().clone(),
							TableStore::new(own),
							BlobStore::new(R2WorkersStore::new(binding.clone())),
						)?),
					};
					alloc::sync::Arc::<dyn TableProvider>::from(
						rollup.store().provider().box_clone_table(),
					)
					.xok()
				} else {
					bevybail!(
						"an object keeps its partition in the bucket \
						 `{binding}` with the feature `sqlite`, which this \
						 Worker is built without"
					)
				}
			}
		}

		/// Do what is due: the wakes whose time has come, and the rollup.
		async fn tick(&self, clock: &mut Clock) -> Result {
			let address = self
				.state
				.storage()
				.get::<DurableObjectAddress>(Self::ADDRESS)
				.await?
				.ok_or_else(|| {
					bevyhow!("an object woken before it was ever addressed")
				})?;
			let tables = self.tables(clock, &address)?;
			if let Some(handler) = OBJECT_HANDLER.get() {
				Wake::run_due(
					tables.clone(),
					address.partition().clone(),
					handler,
					Timestamp::now(),
					|request| {
						request.extensions.insert(address.clone());
					},
				)
				.await?;
			}
			tables.kept().await?;
			self.look_ahead(clock, &address).await
		}

		/// Set the alarm for whatever is due next.
		async fn look_ahead(
			&self,
			clock: &mut Clock,
			address: &DurableObjectAddress,
		) -> Result {
			let own = self.own_tables();
			#[cfg(feature = "sqlite")]
			let ship = match &clock.rollup {
				Some(rollup) if rollup.is_waiting().await? => {
					Some(Timestamp::now() + Self::SHIP)
				}
				_ => None,
			};
			#[cfg(not(feature = "sqlite"))]
			let ship = None;
			let next = [Wake::next(&TableStore::new(own)).await?, ship]
				.into_iter()
				.flatten()
				.min();
			let Some(next) = next else { return OK };
			if clock.address.as_ref() != Some(address) {
				self.state
					.storage()
					.put(Self::ADDRESS, address.clone())
					.await?;
				clock.address = Some(address.clone());
			}
			self.set_alarm(clock, next).await
		}

		/// Be woken at `due`, unless something sooner wakes it.
		async fn set_alarm(&self, clock: &mut Clock, due: Timestamp) -> Result {
			let set = match clock.alarm {
				Some(set) => set,
				None => self
					.state
					.storage()
					.get_alarm()
					.await?
					.map(Timestamp::from_millis),
			};
			if set.is_some_and(|set| set <= due) {
				clock.alarm = Some(set);
				return OK;
			}
			self.state
				.storage()
				.set_alarm(worker::ScheduledTime::new(js_sys::Date::new(
					&JsValue::from_f64(due.millis() as f64),
				)))
				.await?;
			clock.alarm = Some(Some(due));
			OK
		}
	}
}
