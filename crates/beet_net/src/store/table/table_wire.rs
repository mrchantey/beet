//! The table wire protocol: one partition's rows over beet's
//! [`Request`]/[`Response`], so a table store is reachable from another
//! process exactly as it is in this one.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use core::ops::Bound;
use serde::Deserialize;
use serde::Serialize;

/// The table wire protocol, served by [`TableWire::serve`] and spoken by
/// [`TableWireClient`]: a server facet over http (`{ServeTables}`), a Durable
/// Object over its stub fetch and the in-process [`PartitionHost`] all answer
/// it, and one client reads all three.
///
/// Every path is relative to the mount. A partition is a leading `@<id>`
/// segment per partition id segment (no table name begins with `@`), so
/// `/@did:plc:abc/notes/3mw72aaeuj22n` is a row of partition `did:plc:abc`.
/// Rows travel as [`StoredRow`] json, cid included, never recomputed.
///
/// | request | answer |
/// | --- | --- |
/// | `GET /<table>/<key>` | the row, `ETag: "<cid>"`; `404` for none |
/// | `PUT /<table>/<key>` `{row, indexes}` | `204`, `ETag: "<cid>"` |
/// | `DELETE /<table>/<key>` | `204` |
/// | `GET /<table>?from=&after=&through=&before=&limit=&reverse&cursor=` | a [`ScanPage`] |
/// | `POST /_scan_index` `{table, index, scan}` | a [`ScanPage`] |
/// | `POST /_apply` `{writes}` | `204`, every write or none |
/// | `POST /_kept` | `204` once everything landed before it is kept wherever the partition is ([`TableProvider::kept`]) |
/// | `POST /_compact` | `204`, whatever keeps the partition folded ([`TableProvider::compact`]) |
/// | `POST /_take` | `204`, the partition the server's own again ([`TableProvider::take`]) |
/// | `POST /_action/<path>` | the partition action's own answer |
/// | `GET /_capabilities` | the [`Capability`]s supported |
/// | `GET /_tables` | the tables holding a row, by name |
/// | `GET` / `POST` / `DELETE` `/_store` | exists (`200`/`404`), create, remove |
///
/// Rows alone: a mount of bytes is `{ServeBlobs}`. A write's precondition
/// rides its headers: `If-Match: "<cid>"` or `If-None-Match: *`. A failed one
/// answers `412` with the [`TableError::Conflict`] as json, an unsupported
/// capability `501` and a limit `413`, each read back by the client as the
/// same typed error.
///
/// A scan answers at most [`PAGE`](Self::PAGE) rows a page whatever its
/// `limit`, so a listing left unbounded pages by cursor rather than answering
/// a whole table at once, which a Worker cannot hold in its memory.
///
/// `_action` runs a partition action ([`TableProvider::call`]): its method,
/// params, headers and body forwarded untouched to the action at `<path>`,
/// whose answer returns as is. A host answers it
/// ([`host`](Self::host)) with its [`PartitionHandler`], `501` naming the
/// seam when it has none, and any other server forwards it to its
/// provider's `call`, so a store that hosts nothing refuses it `501`.
pub struct TableWire;

impl TableWire {
	/// The most rows a scan's page answers.
	pub const PAGE: usize = 1000;

	/// The reserved segment of an atomic batch.
	const APPLY: &'static str = "_apply";
	/// The reserved segment of an index scan.
	const SCAN_INDEX: &'static str = "_scan_index";
	/// The reserved segment of the capability listing.
	const CAPABILITIES: &'static str = "_capabilities";
	/// The reserved segment of the table listing.
	const TABLES: &'static str = "_tables";
	/// The reserved segment of the store's lifecycle.
	const STORE: &'static str = "_store";
	/// The reserved segment waited on until a partition is kept.
	const KEPT: &'static str = "_kept";
	/// The reserved segment folding what keeps a partition.
	const COMPACT: &'static str = "_compact";
	/// The reserved segment taking a partition for the server.
	const TAKE: &'static str = "_take";
	/// The reserved segment of a partition action.
	const ACTION: &'static str = "_action";

	/// Answer `request`, its path relative to the mount, from `provider`.
	/// Never fails: an error is the response that says so.
	pub async fn serve(
		provider: &dyn TableProvider,
		request: Request,
	) -> Response {
		let path = request.request_parts().path().clone();
		Self::serve_path(provider, &path, request).await
	}

	/// [`serve`](Self::serve) `request` as though its path were `path`, the
	/// part below a mount: what a route serving the protocol under a prefix
	/// answers with.
	pub async fn serve_path(
		provider: &dyn TableProvider,
		path: &[SmolStr],
		request: Request,
	) -> Response {
		match Self::split_partition(path) {
			Ok((Some(id), path)) => match provider.partition(&id) {
				Ok(partition) => {
					Self::answer(partition.as_ref(), &path, request).await
				}
				Err(err) => Self::error_response(err),
			},
			Ok((None, path)) => Self::answer(provider, &path, request).await,
			Err(err) => Self::error_response(err),
		}
	}

	/// The partition a path's leading `@` segments name, `None` for the
	/// declaration's own, and the path after them.
	pub fn split_partition(
		path: &[SmolStr],
	) -> Result<(Option<PartitionId>, Vec<SmolStr>)> {
		let ids = path
			.iter()
			.map_while(|segment| segment.strip_prefix('@'))
			.collect::<Vec<_>>();
		let rest = path[ids.len()..].to_vec();
		match ids.is_empty() {
			true => (None, rest),
			false => (Some(PartitionId::parse(&ids.join("/"))?), rest),
		}
		.xok()
	}

	/// Answer `request` from `provider`, the partition already chosen and
	/// `path` the request's path after it, a partition action forwarded to
	/// the provider's [`call`](TableProvider::call).
	pub async fn answer(
		provider: &dyn TableProvider,
		path: &[SmolStr],
		request: Request,
	) -> Response {
		let method = *request.method();
		let answer = match path {
			[segment, action @ ..] if segment == Self::ACTION => {
				provider.call(Self::action_request(request, action)).await
			}
			_ => Self::route(provider, method, path, request).await,
		};
		answer.unwrap_or_else(Self::error_response)
	}

	/// Answer `request` as the host of `scope`'s partition, `path` the
	/// request's path after the partition: a partition action handed to
	/// `handler` with the scope in its extensions, and everything else from
	/// the partition's own provider. A host with no handler answers an
	/// action `501` naming it. The caller answers one request of a partition
	/// at a time, so no other lands between an action's read and its write,
	/// and an action's writes land as one apply once it answers with
	/// success, none of them where it fails ([`PartitionScope::commit`]).
	pub async fn host(
		scope: PartitionScope,
		handler: Option<&PartitionHandler>,
		path: &[SmolStr],
		request: Request,
	) -> Response {
		let provider = scope.direct().provider();
		match (path, handler) {
			([segment, action @ ..], Some(handler))
				if segment == Self::ACTION =>
			{
				let request = Self::action_request(request, action);
				Self::run_action(&scope, handler, request).await
			}
			([segment, ..], None) if segment == Self::ACTION => {
				Self::no_handler(&format!("`{}`", provider.describe()))
			}
			([segment], _)
				if segment == Self::CAPABILITIES
					&& *request.method() == HttpMethod::Get =>
			{
				Self::capabilities(provider)
					.into_iter()
					.chain([Capability::Actions, Capability::Wakes])
					.collect::<Vec<_>>()
					.xref()
					.xmap(Response::with_json)
					.unwrap_or_else(Self::error_response)
			}
			_ => Self::answer(provider, path, request).await,
		}
	}

	/// Run the action at `request`'s path in `scope`, its writes landing once
	/// it answers with success and dropped otherwise.
	pub(crate) async fn run_action(
		scope: &PartitionScope,
		handler: &PartitionHandler,
		mut request: Request,
	) -> Response {
		request.extensions.insert(scope.clone());
		match handler.call(request).await {
			Ok(response) if response.status().is_success() => {
				match scope.commit().await {
					Ok(()) => response,
					Err(err) => Self::error_response(err),
				}
			}
			Ok(response) => {
				scope.discard();
				response
			}
			Err(err) => {
				scope.discard();
				Self::error_response(err)
			}
		}
	}

	/// The `501` of `host`, which hosts partition actions and has no
	/// [`PartitionHandler`] to run them.
	pub(crate) fn no_handler(host: &str) -> Response {
		Response::status_text(
			StatusCode::NOT_IMPLEMENTED,
			format!(
				"{host} hosts partition actions and has no `PartitionHandler` \
				 to run them: the router crate's `RouterPlugin` fills one \
				 running the package's `PartitionAction` routes"
			),
		)
	}

	/// `request` addressed to the partition action at `path`, everything
	/// else about it untouched.
	fn action_request(mut request: Request, path: &[SmolStr]) -> Request {
		request.url_mut().set_path(path.to_vec());
		request
	}

	/// What `provider` supports that the wire carries: never
	/// [`Capability::Sql`], which no request speaks.
	fn capabilities(provider: &dyn TableProvider) -> Vec<Capability> {
		Capability::ALL
			.into_iter()
			.filter(|capability| {
				*capability != Capability::Sql && provider.supports(*capability)
			})
			.collect()
	}

	async fn route(
		provider: &dyn TableProvider,
		method: HttpMethod,
		path: &[SmolStr],
		request: Request,
	) -> Result<Response> {
		let precondition =
			Self::precondition(request.request_parts().headers())?;
		match (method, path) {
			(HttpMethod::Get, [segment]) if segment == Self::CAPABILITIES => {
				Self::capabilities(provider)
					.xref()
					.xmap(Response::with_json)
			}
			(HttpMethod::Get, [segment]) if segment == Self::TABLES => {
				provider.tables().await?.xref().xmap(Response::with_json)
			}
			(_, [segment]) if segment == Self::STORE => match method {
				HttpMethod::Get => match provider.store_exists().await? {
					true => Response::ok(),
					false => Response::not_found(),
				}
				.xok(),
				HttpMethod::Post => {
					provider.store_create().await?;
					Response::from_status(StatusCode::NO_CONTENT).xok()
				}
				HttpMethod::Delete => {
					provider.store_remove().await?;
					Response::from_status(StatusCode::NO_CONTENT).xok()
				}
				_ => Self::method_not_allowed(),
			},
			(HttpMethod::Post, [segment]) if segment == Self::KEPT => {
				provider.kept().await?;
				Response::from_status(StatusCode::NO_CONTENT).xok()
			}
			(HttpMethod::Post, [segment]) if segment == Self::COMPACT => {
				provider.compact().await?;
				Response::from_status(StatusCode::NO_CONTENT).xok()
			}
			(HttpMethod::Post, [segment]) if segment == Self::TAKE => {
				provider.take().await?;
				Response::from_status(StatusCode::NO_CONTENT).xok()
			}
			(HttpMethod::Post, [segment]) if segment == Self::APPLY => {
				let body = Self::body::<ApplyBody>(request).await?;
				TableStore::from_box(provider.box_clone_table())
					.apply(body.writes)
					.await?;
				Response::from_status(StatusCode::NO_CONTENT).xok()
			}
			(HttpMethod::Post, [segment]) if segment == Self::SCAN_INDEX => {
				let mut body = Self::body::<ScanIndexBody>(request).await?;
				let index = body.table.index(&body.index)?.clone();
				body.scan.limit = Self::bounded(body.scan.limit);
				provider
					.scan_index(&body.table, &index, body.scan)
					.await?
					.xref()
					.xmap(Response::with_json)
			}
			(HttpMethod::Get, [table]) => {
				let scan = Self::scan_of(request.request_parts())?;
				provider
					.scan_rows(&TableSpec::new(table.clone()), scan)
					.await?
					.xref()
					.xmap(Response::with_json)
			}
			(_, [table, key @ ..]) if !key.is_empty() => {
				let key = TableKey::from(key.join("/"));
				let spec = TableSpec::new(table.clone());
				match method {
					HttpMethod::Get => {
						match provider.get_row(&spec, &key).await? {
							Some(row) => Response::with_json(&row)?
								.with_header("etag", &Self::etag(row.cid())),
							None => Response::not_found(),
						}
						.xok()
					}
					HttpMethod::Put => {
						let body = Self::body::<PutBody>(request).await?;
						if body.row.key() != &key {
							bevybail!(
								"row `{}` was put at key `{key}`",
								body.row.key()
							);
						}
						let cid = body.row.cid().clone();
						let spec = spec.with_indexes(body.indexes);
						TableStore::from_box(provider.box_clone_table())
							.put(spec, body.row, precondition)
							.await?;
						Response::from_status(StatusCode::NO_CONTENT)
							.with_header("etag", &Self::etag(&cid))
							.xok()
					}
					HttpMethod::Delete => {
						provider.remove_row(&spec, &key, precondition).await?;
						Response::from_status(StatusCode::NO_CONTENT).xok()
					}
					_ => Self::method_not_allowed(),
				}
			}
			_ => Response::not_found().xok(),
		}
	}

	/// The quoted etag of a cid.
	fn etag(cid: &Cid) -> String { format!("\"{cid}\"") }

	/// The precondition a request's headers carry.
	fn precondition(headers: &HeaderMap) -> Result<Precondition> {
		match (
			headers.first_raw("if-match"),
			headers.first_raw("if-none-match"),
		) {
			(Some(_), Some(_)) => {
				bevybail!(
					"a write takes `If-Match` or `If-None-Match`, not both"
				)
			}
			(Some(tag), None) => {
				Precondition::Matches(Cid::parse(tag.trim_matches('"'))?)
			}
			(None, Some("*")) => Precondition::Absent,
			(None, Some(other)) => {
				bevybail!("`If-None-Match: {other}` is not supported, only `*`")
			}
			(None, None) => Precondition::Any,
		}
		.xok()
	}

	/// The scan a row listing's query params ask for, read through their
	/// contract, so `reverse` is a bool a bare key sets.
	fn scan_of(parts: &RequestParts) -> Result<Scan> {
		let params = parts.parse_params::<ScanParams>()?;
		let mut scan = Scan::default();
		if let Some(key) = params.from {
			scan.start = Bound::Included(key.into());
		}
		if let Some(key) = params.after {
			scan.start = Bound::Excluded(key.into());
		}
		if let Some(key) = params.through {
			scan.end = Bound::Included(key.into());
		}
		if let Some(key) = params.before {
			scan.end = Bound::Excluded(key.into());
		}
		scan.limit = Self::bounded(params.limit);
		scan.reverse = params.reverse;
		scan.cursor = params.cursor.map(ScanCursor::new);
		scan.xok()
	}

	/// A page's `limit`, at most [`PAGE`](Self::PAGE) rows.
	fn bounded(limit: Option<usize>) -> Option<usize> {
		limit
			.map_or(Self::PAGE, |limit| limit.min(Self::PAGE))
			.xsome()
	}

	/// The query params a scan is sent as, [`scan_of`](Self::scan_of)'s
	/// inverse.
	fn scan_params(scan: &Scan) -> Vec<(&'static str, String)> {
		let mut params = Vec::new();
		match &scan.start {
			Bound::Included(key) => params.push(("from", key.to_string())),
			Bound::Excluded(key) => params.push(("after", key.to_string())),
			Bound::Unbounded => {}
		}
		match &scan.end {
			Bound::Included(key) => params.push(("through", key.to_string())),
			Bound::Excluded(key) => params.push(("before", key.to_string())),
			Bound::Unbounded => {}
		}
		if let Some(limit) = scan.limit {
			params.push(("limit", limit.to_string()));
		}
		if scan.reverse {
			params.push(("reverse", "true".into()));
		}
		if let Some(cursor) = &scan.cursor {
			params.push(("cursor", cursor.to_string()));
		}
		params
	}

	async fn body<T: serde::de::DeserializeOwned>(
		request: Request,
	) -> Result<T> {
		let bytes = request.into_parts().1.into_bytes().await?;
		json_ext::from_slice::<T>(&bytes)?.xok()
	}

	fn method_not_allowed() -> Result<Response> {
		Response::from_status(StatusCode::METHOD_NOT_ALLOWED).xok()
	}

	/// The response an error is: a table error as its status and json, an
	/// http error its own status, anything else `500`.
	pub(crate) fn error_response(err: BevyError) -> Response {
		if let Some(table) = TableError::of(&err) {
			let status = match table {
				TableError::Conflict { .. } => StatusCode::PRECONDITION_FAILED,
				TableError::Unsupported { .. } => StatusCode::NOT_IMPLEMENTED,
				TableError::Limit { .. } => StatusCode::CONTENT_TOO_LARGE,
			};
			return Response::with_json(table)
				.map(|response| response.with_status(status))
				.unwrap_or_else(|_| Response::from_status(status));
		}
		if let Some(http) = err.downcast_ref::<HttpError>() {
			return Response::status_text(
				http.status_code,
				http.message.clone(),
			);
		}
		Response::status_text(
			StatusCode::INTERNAL_SERVER_ERROR,
			err.to_string(),
		)
	}
}

/// `PUT /<table>/<key>`.
#[derive(Serialize, Deserialize)]
struct PutBody {
	row: StoredRow,
	#[serde(default)]
	indexes: Vec<TableIndex>,
}

/// `POST /_apply`.
#[derive(Serialize, Deserialize)]
struct ApplyBody {
	writes: Vec<TableWrite>,
}

/// `POST /_scan_index`.
#[derive(Serialize, Deserialize)]
struct ScanIndexBody {
	table: TableSpec,
	index: SmolStr,
	scan: IndexScan,
}

/// Where a [`TableWireClient`]'s requests go: an http server, signed by
/// construction ([`http`](Self::http)), or a function answering them in
/// process ([`new`](Self::new): a [`PartitionHost`], a Durable Object's stub
/// fetch), unsigned since nothing outside the process, or outside the
/// Worker, reaches it.
#[derive(Clone)]
pub struct TableWireTransport {
	/// The mount, its path the prefix every request's path is joined to.
	base: Url,
	/// What sends a request.
	send:
		Arc<dyn Fn(Request) -> SendBoxedFuture<Result<Response>> + Send + Sync>,
	/// Where requests go, for any error naming it.
	describe: SmolStr,
}

impl TableWireTransport {
	/// Requests to the `{ServeTables}` mounted at `base`, ie
	/// `http://127.0.0.1:8337/tables`, each signed by `client` with its
	/// runtime key, so a table client over http is authenticated by
	/// construction and no call site handles the key.
	#[cfg(feature = "std")]
	pub fn http(
		base: impl AsRef<str>,
		client: RuntimeKeyClient,
	) -> Result<Self> {
		let base = Url::parse(base.as_ref())?;
		Self {
			describe: format!("table-wire:{base}").into(),
			base,
			send: Arc::new(move |request: Request| {
				let client = client.clone();
				Box::pin(async move { client.send(request).await })
					as SendBoxedFuture<Result<Response>>
			}),
		}
		.xok()
	}

	/// Requests answered by `send` in process, its paths rooted at `/`.
	pub fn new(
		describe: impl Into<SmolStr>,
		send: impl 'static
		+ Send
		+ Sync
		+ Fn(Request) -> SendBoxedFuture<Result<Response>>,
	) -> Self {
		Self {
			base: Url::parse("/").expect("a root path parses"),
			send: Arc::new(send),
			describe: describe.into(),
		}
	}

	/// The url of `segments` below the mount.
	fn url(
		&self,
		segments: impl IntoIterator<Item = impl Into<SmolStr>>,
	) -> Url {
		let mut path = self.base.path().clone();
		path.extend(segments.into_iter().map(Into::into));
		Url::new(
			self.base.scheme().clone(),
			self.base.authority().map(SmolStr::from),
			path,
			default(),
			None,
		)
	}
}

/// A [`TableProvider`] speaking the [`TableWire`] protocol to wherever its
/// [`TableWireTransport`] sends: another process's served store over http,
/// the in-process [`PartitionHost`], or a Durable Object.
///
/// Its capabilities are the server's, fetched once and remembered.
#[derive(Clone)]
pub struct TableWireClient {
	transport: TableWireTransport,
	partition: Option<PartitionId>,
	capabilities: Arc<bevy::platform::sync::OnceLock<Vec<Capability>>>,
}

impl core::fmt::Debug for TableWireClient {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("TableWireClient")
			.field("transport", &self.transport.describe)
			.field("partition", &self.partition)
			.finish()
	}
}

impl TableWireClient {
	/// A client of the store `transport` reaches, its capabilities unknown
	/// until fetched: prefer [`connect`](Self::connect).
	pub fn new(transport: TableWireTransport) -> Self {
		Self {
			transport,
			partition: None,
			capabilities: default(),
		}
	}

	/// A client of the store `transport` reaches, its capabilities fetched so
	/// [`supports`](TableProvider::supports) answers them.
	pub async fn connect(transport: TableWireTransport) -> Result<Self> {
		let client = Self::new(transport);
		client.capabilities().await?;
		client.xok()
	}

	/// The same client, its capabilities known without asking: a client of a
	/// backend whose capabilities are fixed.
	pub fn with_capabilities(self, capabilities: Vec<Capability>) -> Self {
		let _ = self.capabilities.set(capabilities);
		self
	}

	/// The capabilities the server answered, fetched once.
	pub async fn capabilities(&self) -> Result<Vec<Capability>> {
		if let Some(capabilities) = self.capabilities.get() {
			return capabilities.clone().xok();
		}
		let response = self
			.send(Request::get(self.url([TableWire::CAPABILITIES])))
			.await?;
		let capabilities = Self::checked(response)
			.await?
			.json::<Vec<Capability>>()
			.await?;
		let _ = self.capabilities.set(capabilities.clone());
		capabilities.xok()
	}

	/// The url of `segments` below this partition.
	fn url(
		&self,
		segments: impl IntoIterator<Item = impl Into<SmolStr>>,
	) -> Url {
		let partition = self
			.partition
			.iter()
			.flat_map(|id| {
				id.segments()
					.map(|segment| SmolStr::from(format!("@{segment}")))
			})
			.collect::<Vec<_>>();
		self.transport.url(
			partition
				.into_iter()
				.chain(segments.into_iter().map(Into::into)),
		)
	}

	/// The url of a row.
	fn row_url(&self, table: &TableSpec, key: &TableKey) -> Url {
		self.url([table.name.clone(), SmolStr::from(key.as_str())])
	}

	async fn send(&self, request: Request) -> Result<Response> {
		(self.transport.send)(request).await
	}

	/// `request` with `precondition` as its headers.
	fn with_precondition(
		request: Request,
		precondition: &Precondition,
	) -> Request {
		match precondition {
			Precondition::Any => request,
			Precondition::Absent => {
				request.with_header_raw("if-none-match", "*")
			}
			Precondition::Matches(cid) => {
				request.with_header_raw("if-match", &TableWire::etag(cid))
			}
		}
	}

	/// The response as is, unless it is a store's typed refusal of a
	/// partition action, which is the error it carries.
	async fn answered(response: Response) -> Result<Response> {
		if response.status() != StatusCode::NOT_IMPLEMENTED {
			return Ok(response);
		}
		let (parts, body) = response.into_parts();
		let bytes = body.into_bytes().await?;
		match json_ext::from_slice::<TableError>(&bytes) {
			Ok(err) => Err(err.into()),
			Err(_) => Response::from_parts(parts, bytes).xok(),
		}
	}

	/// The response when it succeeded, else the typed error it carries.
	async fn checked(response: Response) -> Result<Response> {
		let status = response.status();
		if status.is_success() {
			return Ok(response);
		}
		let text = response.text().await.unwrap_or_default();
		match json_ext::from_str::<TableError>(&text) {
			Ok(err) => Err(err.into()),
			Err(_) => Err(HttpError::new(status, text).into()),
		}
	}
}

impl StoreBackend for TableWireClient {
	fn id(&self) -> &'static str { "table-wire" }

	fn describe(&self) -> String {
		match &self.partition {
			Some(partition) => {
				format!("{}/@{partition}", self.transport.describe)
			}
			None => self.transport.describe.to_string(),
		}
	}

	fn region(&self) -> Option<String> { None }

	fn store_exists(&self) -> SendBoxedFuture<Result<bool>> {
		let this = self.clone();
		Box::pin(async move {
			let response = this
				.send(Request::get(this.url([TableWire::STORE])))
				.await?;
			match response.status() {
				status if status.is_success() => Ok(true),
				StatusCode::NOT_FOUND => Ok(false),
				_ => Self::checked(response).await.map(|_| false),
			}
		})
	}

	fn store_create(&self) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			Self::checked(
				this.send(Request::post(this.url([TableWire::STORE])))
					.await?,
			)
			.await?;
			Ok(())
		})
	}

	fn store_remove(&self) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			Self::checked(
				this.send(Request::delete(this.url([TableWire::STORE])))
					.await?,
			)
			.await?;
			Ok(())
		})
	}
}

impl TableWireClient {
	/// Wait until the partition has done what `segment` asks of it.
	fn told(&self, segment: &'static str) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			Self::checked(this.send(Request::post(this.url([segment]))).await?)
				.await?;
			OK
		})
	}
}

impl TableProvider for TableWireClient {
	fn box_clone_table(&self) -> Box<dyn TableProvider> {
		Box::new(self.clone())
	}

	fn partition(&self, id: &PartitionId) -> Result<Box<dyn TableProvider>> {
		Ok(Box::new(Self {
			partition: Some(match &self.partition {
				Some(parent) => parent.join(id),
				None => id.clone(),
			}),
			// the same server, so the same capabilities
			capabilities: self.capabilities.clone(),
			transport: self.transport.clone(),
		}))
	}

	fn kept(&self) -> SendBoxedFuture<Result> { self.told(TableWire::KEPT) }

	fn compact(&self) -> SendBoxedFuture<Result> {
		self.told(TableWire::COMPACT)
	}

	fn take(&self) -> SendBoxedFuture<Result> { self.told(TableWire::TAKE) }

	/// The capabilities the server answered, none before they are fetched
	/// ([`TableWireClient::connect`]).
	fn supports(&self, capability: Capability) -> bool {
		self.capabilities
			.get()
			.is_some_and(|capabilities| capabilities.contains(&capability))
	}

	fn get_row(
		&self,
		table: &TableSpec,
		key: &TableKey,
	) -> SendBoxedFuture<Result<Option<StoredRow>>> {
		let this = self.clone();
		let url = self.row_url(table, key);
		Box::pin(async move {
			let response = this.send(Request::get(url)).await?;
			if response.status() == StatusCode::NOT_FOUND {
				return Ok(None);
			}
			Self::checked(response)
				.await?
				.json::<StoredRow>()
				.await?
				.xsome()
				.xok()
		})
	}

	fn put_row(
		&self,
		table: &TableSpec,
		row: StoredRow,
		precondition: Precondition,
	) -> SendBoxedFuture<Result> {
		let this = self.clone();
		let url = self.row_url(table, row.key());
		let body = PutBody {
			row,
			indexes: table.indexes.clone(),
		};
		Box::pin(async move {
			let request = Self::with_precondition(
				Request::put(url).with_body(json_ext::to_vec(&body)?),
				&precondition,
			);
			Self::checked(this.send(request).await?).await.map(drop)
		})
	}

	fn remove_row(
		&self,
		table: &TableSpec,
		key: &TableKey,
		precondition: Precondition,
	) -> SendBoxedFuture<Result> {
		let this = self.clone();
		let url = self.row_url(table, key);
		Box::pin(async move {
			let request =
				Self::with_precondition(Request::delete(url), &precondition);
			Self::checked(this.send(request).await?).await.map(drop)
		})
	}

	fn tables(&self) -> SendBoxedFuture<Result<Vec<SmolStr>>> {
		let this = self.clone();
		Box::pin(async move {
			Self::checked(
				this.send(Request::get(this.url([TableWire::TABLES])))
					.await?,
			)
			.await?
			.json::<Vec<SmolStr>>()
			.await
		})
	}

	fn scan_rows(
		&self,
		table: &TableSpec,
		scan: Scan,
	) -> SendBoxedFuture<Result<ScanPage>> {
		let this = self.clone();
		let mut request = Request::get(self.url([table.name.clone()]));
		for (name, value) in TableWire::scan_params(&scan) {
			request = request.with_param(name, &value);
		}
		Box::pin(async move {
			Self::checked(this.send(request).await?)
				.await?
				.json::<ScanPage>()
				.await
		})
	}

	/// Sent to `_action` whatever the capabilities, so the server runs or
	/// refuses it; a refusal is its typed error, any other answer the
	/// action's own.
	fn call(&self, mut request: Request) -> SendBoxedFuture<Result<Response>> {
		let params = core::mem::take(request.params_mut());
		let mut url = self.url(
			core::iter::once(SmolStr::from(TableWire::ACTION))
				.chain(request.path().iter().cloned()),
		);
		*url.params_mut() = params;
		*request.url_mut() = url;
		let this = self.clone();
		Box::pin(async move { Self::answered(this.send(request).await?).await })
	}

	/// Sent whatever the capabilities, so the server refuses or applies it.
	fn apply(&self, writes: Vec<TableWrite>) -> SendBoxedFuture<Result> {
		let this = self.clone();
		let url = self.url([TableWire::APPLY]);
		Box::pin(async move {
			let body = json_ext::to_vec(&ApplyBody { writes })?;
			Self::checked(this.send(Request::post(url).with_body(body)).await?)
				.await
				.map(drop)
		})
	}

	fn scan_index(
		&self,
		table: &TableSpec,
		index: &TableIndex,
		scan: IndexScan,
	) -> SendBoxedFuture<Result<ScanPage>> {
		let this = self.clone();
		let url = self.url([TableWire::SCAN_INDEX]);
		let body = ScanIndexBody {
			table: table.clone(),
			index: index.name.clone(),
			scan,
		};
		Box::pin(async move {
			let body = json_ext::to_vec(&body)?;
			Self::checked(this.send(Request::post(url).with_body(body)).await?)
				.await?
				.json::<ScanPage>()
				.await
		})
	}

	fn expire_rows(
		&self,
		table: &TableSpec,
		keys: Vec<TableKey>,
	) -> SendBoxedFuture<Result> {
		let this = self.clone();
		let table = table.clone();
		Box::pin(async move {
			let writes = keys
				.into_iter()
				.map(|key| TableWrite::Remove {
					table: table.clone(),
					key,
					precondition: Precondition::Any,
				})
				.collect::<Vec<_>>();
			match this
				.capabilities()
				.await?
				.contains(&Capability::AtomicApply)
			{
				true => this.apply(writes).await,
				false => {
					for write in writes {
						this.remove_row(
							write.table(),
							write.key(),
							Precondition::Any,
						)
						.await?;
					}
					Ok(())
				}
			}
		})
	}
}

/// The query params of a row listing, [`TableWire::scan_of`]'s contract.
#[derive(Reflect)]
struct ScanParams {
	from: Option<SmolStr>,
	after: Option<SmolStr>,
	through: Option<SmolStr>,
	before: Option<SmolStr>,
	limit: Option<usize>,
	reverse: bool,
	cursor: Option<SmolStr>,
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// `reverse` is a bool, so a bare key reads true, as a flag built in
	/// process does, and `false` reads false.
	#[beet_core::test]
	fn scan_reads_reverse_as_a_bool() {
		let scan =
			|parts: RequestParts| TableWire::scan_of(&parts).unwrap().reverse;
		scan(RequestParts::get("/").with_flag("reverse")).xpect_true();
		scan(RequestParts::get("/?reverse")).xpect_true();
		scan(RequestParts::get("/?reverse=true")).xpect_true();
		scan(RequestParts::get("/?reverse=false")).xpect_false();
		scan(RequestParts::get("/")).xpect_false();
		TableWire::scan_of(&RequestParts::get("/?limit=x")).unwrap_err();
	}

	/// A scan's page is bounded by [`TableWire::PAGE`], asked or not.
	#[beet_core::test]
	fn scan_bounds_its_page() {
		let limit = |path: &str| {
			TableWire::scan_of(&RequestParts::get(path)).unwrap().limit
		};
		limit("/").xpect_eq(Some(TableWire::PAGE));
		limit("/?limit=5").xpect_eq(Some(5));
		limit(&format!("/?limit={}", TableWire::PAGE + 1))
			.xpect_eq(Some(TableWire::PAGE));
	}

	/// An unbounded listing through the wire answers a page and a cursor,
	/// and a read of every row follows it to the last.
	#[beet_core::test]
	async fn pages_an_unbounded_listing() {
		let store = in_process(InMemoryTableStore::new()).await;
		let rows = store.table::<table_test::NamedRow>();
		for i in 0..=TableWire::PAGE {
			rows.put(table_test::NamedRow::new(format!("{i:05}"), i as i64))
				.await
				.unwrap();
		}
		let page = rows.scan(Scan::default()).await.unwrap();
		page.rows.len().xpect_eq(TableWire::PAGE);
		page.cursor.is_some().xpect_true();
		rows.get_all()
			.await
			.unwrap()
			.len()
			.xpect_eq(TableWire::PAGE + 1);
	}

	fn json_tables(blobs: BlobStore) -> JsonTableProvider {
		JsonTableProvider::new(blobs).unwrap()
	}

	/// A store speaking the protocol to `provider`, answering in process.
	async fn in_process(provider: impl TableProvider + Clone) -> TableStore {
		TableWireClient::connect(TableWireTransport::new(
			"in-process",
			move |request| {
				let provider = provider.clone();
				Box::pin(async move {
					TableWire::serve(&provider, request).await.xok()
				}) as SendBoxedFuture<Result<Response>>
			},
		))
		.await
		.unwrap()
		.xmap(TableStore::new)
	}

	#[beet_core::test]
	async fn json() {
		table_test::run(in_process(json_tables(BlobStore::temp())).await).await
	}

	#[cfg(feature = "sqlite")]
	#[beet_core::test(timeout_ms = 60_000)]
	async fn sqlite() {
		table_test::run(in_process(SqliteStore::memory("wire-sqlite")).await)
			.await
	}

	/// A store that hosts nothing refuses a partition action typed through
	/// the wire, and lists neither actions nor sql, which no request speaks.
	#[cfg(feature = "sqlite")]
	#[beet_core::test]
	async fn refuses_actions_unhosted() {
		let store = in_process(SqliteStore::memory("wire-unhosted")).await;
		store.supports(Capability::Actions).xpect_false();
		store.supports(Capability::Sql).xpect_false();
		let err = store
			.partition("lobby")
			.unwrap()
			.call(Request::post("/count"))
			.await
			.unwrap_err();
		matches!(
			TableError::of(&err),
			Some(TableError::Unsupported {
				capability: Capability::Actions,
				..
			})
		)
		.xpect_true();
		TableStore::new(InMemoryTableStore::new())
			.call(Request::post("/count"))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("does not support partition actions");
	}

	/// A key holding a `/`, `#`, `?`, a space and multi-byte text reaches the
	/// server whole.
	#[beet_core::test]
	async fn keys_survive_the_path() {
		let store = in_process(json_tables(BlobStore::temp())).await;
		let rows = store.table::<table_test::NamedRow>();
		for key in ["a/b", "c#d", "e?f", "g h", "日本"] {
			rows.put(table_test::NamedRow::new(key, 1)).await.unwrap();
			rows.get(key).await.unwrap().unwrap().key.xpect_eq(key);
		}
	}

	/// The suite over http against a local server answering from each
	/// native backend.
	#[cfg(all(
		feature = "server",
		feature = "ureq",
		not(target_arch = "wasm32")
	))]
	mod http {
		use super::*;

		/// The suite over a signed local server answering from `provider`.
		async fn over_http(provider: impl TableProvider + Clone) {
			let client = table_test::signed_client(move |request: Request| {
				let provider = provider.clone();
				async move { TableWire::serve(&provider, request).await }
			})
			.await;
			table_test::run(TableStore::new(client)).await;
		}

		#[beet_core::test(timeout_ms = 60_000)]
		async fn json_memory() {
			over_http(json_tables(BlobStore::temp())).await
		}

		#[beet_core::test(timeout_ms = 60_000)]
		async fn json_fs() {
			let dir = TempDir::new_ws().unwrap();
			over_http(json_tables(BlobStore::new(FsStore::new(
				dir.path().clone(),
			))))
			.await
		}

		#[cfg(feature = "sqlite")]
		#[beet_core::test(timeout_ms = 120_000)]
		async fn sqlite() {
			let dir = TempDir::new_ws().unwrap();
			over_http(SqliteStore::new(dir.join("wire.db"))).await
		}

		/// The suite over http through a Worker under `wrangler dev`, each
		/// partition a Durable Object: a document mounting
		/// `<DurableObjectStore binding="TABLES"><Route path="tables" {ServeTables}/></DurableObjectStore>`,
		/// the Worker built with `worker-build` (`--features cloudflare,sqlite,beet/compile`).
		/// In a partition of its own, since the suite removes the store it
		/// is given and `archives_in_a_worker` records in the declaration's.
		#[beet_core::test(timeout_ms = 600_000)]
		#[ignore = "needs a Worker under wrangler dev on 127.0.0.1:8787"]
		async fn durable_objects() {
			table_test::run(
				TableStore::new(table_test::wrangler_dev("tables").await)
					.partition(format!("suite-{}", Tid::now()))
					.unwrap(),
			)
			.await;
		}

		/// A late SQL error rolls back the whole batch in an object.
		#[cfg(feature = "sqlite")]
		#[beet_core::test(timeout_ms = 120_000)]
		#[ignore = "needs a Worker under wrangler dev on 127.0.0.1:8787"]
		async fn durable_objects_roll_back_sql_errors() {
			let store =
				TableStore::new(table_test::wrangler_dev("tables").await)
					.partition(format!("rollback-{}", Tid::now()))
					.unwrap();
			table_test::sql_errors_roll_back(&store).await;
			store.store_remove().await.unwrap();
		}

		/// The suite's row cases over http through a Worker under `wrangler
		/// dev`, the rows json files on its R2 binding, so every write is the
		/// binding's conditional put: a document mounting
		/// `<R2WorkersStore binding="ARCHIVE" {JsonTableStore{path:"tables"}}><Route path="r2" {ServeTables}/></R2WorkersStore>`.
		#[beet_core::test(timeout_ms = 600_000)]
		#[ignore = "needs a Worker under wrangler dev on 127.0.0.1:8787"]
		async fn r2_binding() {
			table_test::run_rows(&TableStore::new(
				table_test::wrangler_dev("r2").await,
			))
			.await;
		}

		/// A Worker under `wrangler dev` answers requests arriving together,
		/// each waiting its turn with the world while another awaits its
		/// object, rather than the runtime canceling the waiters as hung.
		#[beet_core::test(timeout_ms = 120_000)]
		#[ignore = "needs a Worker under wrangler dev on 127.0.0.1:8787"]
		async fn wrangler_dev_answers_concurrent_requests() {
			let rows =
				TableStore::new(table_test::wrangler_dev("tables").await)
					.partition(format!("concurrent-{}", Tid::now()))
					.unwrap()
					.table::<table_test::NamedRow>();
			(0..8)
				.map(|index| {
					let rows = rows.clone();
					async move { rows.get(format!("absent-{index}").as_str()).await }
				})
				.xmap(async_ext::try_join_all)
				.await
				.unwrap()
				.into_iter()
				.all(|row| row.is_none())
				.xpect_true();
		}

		/// Both mounts of a Worker under `wrangler dev` refuse a read or a
		/// write no runtime of the package signed, naming the declaration it
		/// was checked against, while a signed client of the same mount is
		/// answered.
		#[beet_core::test(timeout_ms = 120_000)]
		#[ignore = "needs a Worker under wrangler dev on 127.0.0.1:8787"]
		async fn wrangler_dev_refuses_unsigned() {
			let partition = format!("unsigned-{}", Tid::now());
			for mount in ["tables", "r2"] {
				let store =
					TableStore::new(table_test::wrangler_dev(mount).await)
						.partition(&partition)
						.unwrap();
				let rows = store.table::<table_test::NamedRow>();
				rows.put(table_test::NamedRow::new("signed", 1))
					.await
					.unwrap();
				let url = table_test::wrangler_dev_url(&format!(
					"{mount}/{partition}/tables"
				));
				for request in
					[Request::get(&url), Request::put(&url).with_body("{}")]
				{
					let response = request.send().await.unwrap();
					response.status().xpect_eq(StatusCode::UNAUTHORIZED);
					RuntimeKeyRefusal::from_response(response)
						.await
						.unwrap()
						.to_string()
						.xpect_contains("carries no signature")
						.xpect_contains("env.BEET_RUNTIME_KEY");
				}
				rows.get("signed").await.unwrap().unwrap().value.xpect_eq(1);
				store.store_remove().await.unwrap();
			}
		}

		#[cfg(feature = "sqlite")]
		#[beet_core::test(timeout_ms = 120_000)]
		async fn partition_host() {
			let dir = TempDir::new_ws().unwrap();
			let host = PartitionHost::new(dir.path().clone());
			let client = table_test::signed_client(move |request: Request| {
				let host = host.clone();
				async move { host.serve(request).await }
			})
			.await;
			table_test::run(TableStore::new(client)).await;
		}
	}
}
