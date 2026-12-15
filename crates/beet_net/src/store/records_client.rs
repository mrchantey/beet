//! [`RecordsClient`]: a visitor's way to its package's records, through the
//! package's server.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;

/// A visitor's runtime's way to its package's records, the package's layer
/// of its [`Records`]: a browser tab or its service worker holds no
/// credential for the package's tables, so it reads them through its
/// origin's records route and changes them by sending the verbs a change
/// makes ([`RecordOp`]) for the package's server to check against the
/// collection's grants and apply.
///
/// The protocol, below its mount (`/_records` at the origin):
///
/// | request | answer |
/// |---|---|
/// | `GET <collection>/<key>` | the [`StoredRecord`] as json, `null` where none is held |
/// | `GET <collection>?cursor=<key>` | a page, `{ records, cursor }`, of the records after the cursor |
/// | `POST <collection>/<key>`, a [`RecordChange`], its token in `Idempotency-Key` | the record made, `null` once deleted, or the island it names |
///
/// A refused read or change answers `403` with the [`GrantRefusal`] as
/// json, which the client raises as the typed refusal. As a
/// [`TableProvider`] it reads alone: a row is a record with its `$type`, and
/// every write is refused naming the verbs.
#[derive(Clone)]
pub struct RecordsClient {
	/// The mount, its path the prefix every request's path is joined to.
	base: Url,
	/// What sends a request.
	send:
		Arc<dyn Fn(Request) -> SendBoxedFuture<Result<Response>> + Send + Sync>,
	/// Where requests go, for any error naming it.
	describe: SmolStr,
}

impl core::fmt::Debug for RecordsClient {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("RecordsClient")
			.field("describe", &self.describe)
			.finish_non_exhaustive()
	}
}

/// Marks the route a package serves its records at (`beet_router`'s
/// `<ServeRecords/>`), so a visitor's runtime reaches its package's records
/// through its origin only where its package serves them, and a runtime
/// knows its router does.
#[derive(Debug, Default, Clone, Copy, Component, Reflect)]
#[reflect(Component)]
pub struct RecordsRoute;

/// The package records a runtime reaches through its package's records
/// route rather than its tables, a visitor's: inserted by the store plugin
/// where [`PackageTableStore::reachable`] is false, over
/// [`RecordsClient::origin`]. It is held once for its world since a layer's
/// reads are keyed by its store's identity, so every [`Records`] of the
/// package layer shares this one store.
#[derive(Debug, Clone, Resource)]
pub struct OriginRecords {
	store: TableStore,
	client: RecordsClient,
}

impl OriginRecords {
	/// The package records `client` reaches.
	pub fn new(client: RecordsClient) -> Self {
		Self {
			store: TableStore::new(client.clone()),
			client,
		}
	}

	/// The records at this runtime's origin.
	///
	/// ## Errors
	/// Errors as [`RecordsClient::origin`] does, in a runtime served from
	/// no origin.
	pub fn origin() -> Result<Self> {
		RecordsClient::origin()?.xmap(Self::new).xok()
	}

	/// The package's tables, read through its records route.
	pub fn store(&self) -> &TableStore { &self.store }

	/// The client the package's verbs are sent through.
	pub fn client(&self) -> &RecordsClient { &self.client }
}

/// One page of a collection's records as the route answers it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecordsPage {
	/// The records, in key order.
	pub records: Vec<StoredRecord>,
	/// The key after which the next page starts, `None` on the last.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub cursor: Option<Rkey>,
}

impl RecordsClient {
	/// Where a package serves its records, below its origin.
	pub const PATH: &'static str = "/_records";
	/// The most records one page answers.
	pub const PAGE: usize = 100;

	/// The records served at `base`, ie `/_records` at the page's origin,
	/// sent as ordinary requests.
	///
	/// ## Errors
	/// Errors where `base` is no url.
	#[cfg(feature = "std")]
	pub fn http(base: impl AsRef<str>) -> Result<Self> {
		let base = Url::parse(base.as_ref())?;
		Self {
			describe: format!("records:{base}").into(),
			base,
			send: Arc::new(|request: Request| {
				Box::pin(async move { request.send().await })
					as SendBoxedFuture<Result<Response>>
			}),
		}
		.xok()
	}

	/// The records a visitor's runtime, a browser tab or its service worker,
	/// reaches at [`Self::PATH`] of the origin that served it.
	///
	/// ## Errors
	/// Errors in a runtime served from no origin, which reaches its
	/// package's records some other way.
	pub fn origin() -> Result<Self> {
		cfg_if! {
			if #[cfg(all(target_arch = "wasm32", feature = "std"))] {
				let Some(origin) = js_runtime::origin() else {
					bevybail!(
						"this runtime was served from no origin to reach its \
						 package's records through"
					);
				};
				Self::http(format!("{origin}{}", Self::PATH))
			} else {
				bevybail!(
					"only a visitor's runtime, a browser tab or its service \
					 worker, reaches its package's records through its origin"
				)
			}
		}
	}

	/// The records `send` answers in process, below [`Self::PATH`].
	pub fn new(
		describe: impl Into<SmolStr>,
		send: impl 'static
		+ Send
		+ Sync
		+ Fn(Request) -> SendBoxedFuture<Result<Response>>,
	) -> Self {
		Self {
			base: Url::parse(Self::PATH).expect("the records path parses"),
			send: Arc::new(send),
			describe: describe.into(),
		}
	}

	/// The url of `segments` below the mount.
	fn url(&self, segments: &[&str]) -> Url {
		let mut path = self.base.path().clone();
		path.extend(segments.iter().map(|segment| SmolStr::from(*segment)));
		Url::new(
			self.base.scheme().clone(),
			self.base.authority().map(SmolStr::from),
			path,
			default(),
			None,
		)
	}

	/// The answer to `request`, a refusal raised as the typed
	/// [`GrantRefusal`].
	async fn exchange(&self, request: Request) -> Result<Response> {
		let response = (self.send)(request).await.map_err(|err| {
			bevyhow!(
				"the records at {} answered no request: {err}",
				self.describe
			)
		})?;
		if response.status() == StatusCode::FORBIDDEN {
			let err = response.into_error().await;
			return match json_ext::from_str::<GrantRefusal>(&err.message) {
				Ok(refusal) => Err(refusal.into()),
				Err(_) => Err(err.into()),
			};
		}
		response.into_result().await.map_err(|err| {
			bevyhow!(
				"the records at {} refused the request: {err}, so the \
				 package serves no records there (`<ServeRecords/>`)",
				self.describe
			)
		})
	}

	/// The record at `key` of `collection`, `None` where none is held.
	///
	/// ## Errors
	/// Errors with the [`GrantRefusal`] of a read the caller holds no grant
	/// for, and where the route answers no record.
	pub async fn get(
		&self,
		collection: &Nsid,
		key: &Rkey,
	) -> Result<Option<StoredRecord>> {
		self.exchange(
			Request::get(self.url(&[collection.as_str(), key.as_str()]))
				.with_accept(MediaType::Json),
		)
		.await?
		.json::<Option<StoredRecord>>()
		.await
	}

	/// The page of `collection`'s records after `cursor`.
	///
	/// ## Errors
	/// Errors as [`get`](Self::get) does.
	pub async fn page(
		&self,
		collection: &Nsid,
		cursor: Option<&Rkey>,
	) -> Result<RecordsPage> {
		let mut url = self.url(&[collection.as_str()]);
		if let Some(cursor) = cursor {
			url = url.with_param("cursor", cursor.as_str());
		}
		self.exchange(Request::get(url).with_accept(MediaType::Json))
			.await?
			.json::<RecordsPage>()
			.await
	}

	/// Send `ops` to the record at `key` of `collection` as one change,
	/// named by `token` so a retry changes it once, answering the record
	/// made, `None` once deleted.
	///
	/// ## Errors
	/// Errors with the [`GrantRefusal`] of an op the caller holds no grant
	/// for, and where the server refuses the change.
	pub async fn change(
		&self,
		collection: &Nsid,
		key: &Rkey,
		ops: &[RecordOp],
		token: Option<Uuid>,
	) -> Result<Option<StoredRecord>> {
		let mut request =
			Request::post(self.url(&[collection.as_str(), key.as_str()]))
				.with_body(
					MediaType::Json
						.serialize(&RecordChange::new(ops.to_vec()))?,
				)
				.with_content_type(MediaType::Json)
				.with_accept(MediaType::Json);
		if let Some(token) = token {
			request
				.headers_mut()
				.set_raw(RecordWriter::TOKEN_HEADER, token.to_string());
		}
		self.exchange(request)
			.await?
			.json::<Option<StoredRecord>>()
			.await
	}

	/// The refusal of a write through the table interface.
	fn refuse_write(&self) -> BevyError {
		bevyhow!(
			"a visitor changes its package's records by verb, through \
			 `Records`, never by writing rows to {}",
			self.describe
		)
	}
}

impl StoreBackend for RecordsClient {
	fn id(&self) -> &'static str { "records" }
	fn describe(&self) -> String { self.describe.to_string() }
	fn region(&self) -> Option<String> { None }
	fn store_exists(&self) -> SendBoxedFuture<Result<bool>> {
		Box::pin(async { Ok(true) })
	}
	fn store_create(&self) -> SendBoxedFuture<Result> { Box::pin(async { OK }) }
	fn store_remove(&self) -> SendBoxedFuture<Result> {
		let refusal = self.refuse_write();
		Box::pin(async move { Err(refusal) })
	}
}

impl TableProvider for RecordsClient {
	fn box_clone_table(&self) -> Box<dyn TableProvider> {
		Box::new(self.clone())
	}

	fn partition(&self, id: &PartitionId) -> Result<Box<dyn TableProvider>> {
		bevybail!("the records at {} keep no partition `{id}`", self.describe)
	}

	fn supports(&self, _capability: Capability) -> bool { false }

	fn get_row(
		&self,
		table: &TableSpec,
		key: &TableKey,
	) -> SendBoxedFuture<Result<Option<StoredRow>>> {
		let (this, table, key) = (self.clone(), table.clone(), key.clone());
		Box::pin(async move {
			let collection = Nsid::parse(&table.name)?;
			this.get(&collection, &Rkey::parse(key.as_str())?)
				.await?
				.map(|record| record.into_row(&collection))
				.transpose()
		})
	}

	fn put_row(
		&self,
		_table: &TableSpec,
		_row: StoredRow,
		_precondition: Precondition,
	) -> SendBoxedFuture<Result> {
		let refusal = self.refuse_write();
		Box::pin(async move { Err(refusal) })
	}

	fn remove_row(
		&self,
		_table: &TableSpec,
		_key: &TableKey,
		_precondition: Precondition,
	) -> SendBoxedFuture<Result> {
		let refusal = self.refuse_write();
		Box::pin(async move { Err(refusal) })
	}

	fn apply(&self, _writes: Vec<TableWrite>) -> SendBoxedFuture<Result> {
		let refusal = self.refuse_write();
		Box::pin(async move { Err(refusal) })
	}

	fn tables(&self) -> SendBoxedFuture<Result<Vec<SmolStr>>> {
		let describe = self.describe.clone();
		Box::pin(async move {
			bevybail!("the records at {describe} list no tables")
		})
	}

	/// A forward scan of a collection, a page of the route's at a time,
	/// its bounds and limit applied here.
	fn scan_rows(
		&self,
		table: &TableSpec,
		scan: Scan,
	) -> SendBoxedFuture<Result<ScanPage>> {
		let (this, table) = (self.clone(), table.clone());
		Box::pin(async move {
			if scan.reverse {
				bevybail!(
					"the records at {} scan forward alone",
					this.describe
				);
			}
			let collection = Nsid::parse(&table.name)?;
			let scan = scan.after_key_cursor();
			// start after a bound the route cannot be told
			let mut cursor = match &scan.start {
				core::ops::Bound::Excluded(key) => {
					Some(Rkey::parse(key.as_str())?)
				}
				_ => None,
			};
			let mut rows = Vec::new();
			loop {
				let page = this.page(&collection, cursor.as_ref()).await?;
				for record in page.records {
					let key = TableKey::from(record.key.as_str());
					if !scan.contains(&key) {
						continue;
					}
					if scan.limit.is_some_and(|limit| rows.len() >= limit) {
						let cursor = rows.last().map(|row: &StoredRow| {
							ScanCursor::new(row.key().as_str())
						});
						return ScanPage { rows, cursor }.xok();
					}
					rows.push(record.into_row(&collection)?);
				}
				match page.cursor {
					Some(next) => cursor = Some(next),
					None => return ScanPage { rows, cursor: None }.xok(),
				}
			}
		})
	}

	fn scan_index(
		&self,
		_table: &TableSpec,
		index: &TableIndex,
		_scan: IndexScan,
	) -> SendBoxedFuture<Result<ScanPage>> {
		let refusal = TableError::unsupported(self, Capability::Indexes);
		let _ = index;
		Box::pin(async move { Err(refusal.into()) })
	}
}
