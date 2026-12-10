//! The Worker side of a [`DurableObjectStore`]: the client sending each
//! partition's requests to its object, and the object answering them over its
//! own SQLite storage.
use crate::prelude::*;
use beet_core::prelude::*;
use send_wrapper::SendWrapper;
use wasm_bindgen::prelude::*;
use worker::SqlStorageValue;

impl DurableObjectStore {
	/// The client sending each request to the object of the partition its
	/// path names, through the namespace `binding`.
	pub(crate) fn object_client(binding: SmolStr) -> TableWireClient {
		TableWireClient::new(TableWireTransport::new(
			format!("durable-object:{binding}"),
			move |request| {
				let binding = binding.clone();
				Box::pin(SendWrapper::new(async move {
					Self::fetch(&binding, request).await
				})) as SendBoxedFuture<Result<Response>>
			},
		))
		.with_capabilities(Self::CAPABILITIES.to_vec())
	}

	/// Send `request` to the object of the partition its path names, the
	/// partition's segments stripped, so the object answers as its own root.
	async fn fetch(binding: &str, request: Request) -> Result<Response> {
		let (id, path) =
			TableWire::split_partition(request.request_parts().path())?;
		let name = id
			.as_ref()
			.map_or_else(|| Self::ROOT.to_string(), |id| id.to_string());
		let mut request = request;
		DurableObjectAddress::new(binding, id).write(&mut request);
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
}

/// The headers carrying a [`DurableObjectAddress`] from the Worker's client
/// to its object, across the one hop no caller reaches.
impl DurableObjectAddress {
	/// The header naming the object's namespace binding.
	const BINDING: &'static str = "beet-object-binding";
	/// The header naming the object's partition, absent for the
	/// declaration's own.
	const PARTITION: &'static str = "beet-object-partition";

	/// Address `request` to this object, replacing any address it carried.
	fn write(&self, request: &mut Request) {
		let headers = request.request_parts_mut().headers_mut();
		headers.set_raw(Self::BINDING, self.binding().as_str());
		match self.partition() {
			Some(partition) => {
				headers.set_raw(Self::PARTITION, partition.to_string())
			}
			None => {
				headers.remove_raw(Self::PARTITION);
			}
		}
	}

	/// The address `request` carries, removed from its headers so the
	/// answer sees the request as its caller sent it.
	fn take(request: &mut Request) -> Result<Self> {
		let headers = request.request_parts_mut().headers_mut();
		let binding = headers
			.remove_raw(Self::BINDING)
			.and_then(|values| values.into_iter().next())
			.ok_or_else(|| {
				bevyhow!(
					"a request to a Durable Object without `{}`: an object is \
					 reached through its `DurableObjectStore`",
					Self::BINDING
				)
			})?;
		let partition = headers
			.remove_raw(Self::PARTITION)
			.and_then(|values| values.into_iter().next())
			.map(|partition| PartitionId::parse(&partition))
			.transpose()?;
		Self::new(binding, partition).xok()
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
}

impl DurableObjectSql {
	/// Creates the partition owned by `storage`.
	pub fn new(storage: worker::Storage) -> Self {
		Self {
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

impl SqlEngine for DurableObjectSql {
	fn execute(&self, sql: &str, args: &[SqlArg]) -> Result<usize> {
		let cursor = self.exec(sql, args)?;
		// the statement runs as its cursor is consumed
		for row in cursor.raw() {
			row?;
		}
		cursor.rows_written().xok()
	}

	fn query(&self, sql: &str, args: &[SqlArg]) -> Result<Vec<Vec<SqlArg>>> {
		self.exec(sql, args)?
			.raw()
			.map(|row| Ok(row?.into_iter().map(Self::column).collect()))
			.collect()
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
	/// Its object's, but for hosting actions, which the object does.
	fn supports(&self, capability: Capability) -> bool {
		capability != Capability::Actions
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
		let table = table.clone();
		self.run(move |this| {
			SqlTable::new(&table)?.put(this, &row, &precondition)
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
		self.run(move |this| {
			SqlTable::new(&table)?.remove(this, &key, &precondition)
		})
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
		self.run(move |this| SqlTable::apply(this, &writes))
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
	/// Worker's wasm under [`DurableObjectStore::CLASS`].
	///
	/// One request at a time, wire and action alike: the runtime's input
	/// gate holds only across storage, and an action awaiting a bucket or
	/// http would otherwise let another request land between its read and
	/// its write. Each request sets the ambient [`WorkerEnv`] from the env
	/// the object was constructed with, so an action reaches the Worker's
	/// other bindings.
	#[worker::durable_object(fetch)]
	pub struct BeetTableObject {
		state: worker::State,
		env: worker::Env,
		/// Held for the whole of each request.
		lock: async_lock::Mutex<()>,
	}

	impl worker::DurableObject for BeetTableObject {
		fn new(state: worker::State, env: worker::Env) -> Self {
			Self {
				state,
				env,
				lock: default(),
			}
		}

		async fn fetch(
			&self,
			req: worker::Request,
		) -> worker::Result<worker::Response> {
			let _turn = self.lock.lock().await;
			WorkerEnv::set(self.env.clone());
			let response = match self.answer(req).await {
				Ok(response) => response,
				Err(err) => Response::status_text(
					StatusCode::BAD_REQUEST,
					err.to_string(),
				),
			};
			WorkerEnv::to_worker_response(response)
				.await
				.map_err(|err| worker::Error::RustError(err.to_string()))
		}
	}

	impl BeetTableObject {
		/// Answer `req` as the host of its partition.
		async fn answer(&self, req: worker::Request) -> Result<Response> {
			let mut request = WorkerEnv::to_request(req).await?;
			let address = DurableObjectAddress::take(&mut request)?;
			let scope = PartitionScope::new(
				DurableObjectSql::new(self.state.storage()),
				address.partition().clone(),
			);
			request.extensions.insert(address);
			let path = request.request_parts().path().clone();
			TableWire::host(scope, OBJECT_HANDLER.get(), &path, request)
				.await
				.xok()
		}
	}
}
