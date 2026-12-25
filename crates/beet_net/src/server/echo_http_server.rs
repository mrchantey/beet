//! Local echo HTTP server for testing.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;

/// Structured response from the echo server.
///
/// Contains the request details echoed back:
/// method, path segments, headers, query parameters, and body text.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct EchoResponse {
	/// The HTTP method used, ie `GET`, `POST`.
	pub method: HttpMethod,
	/// Path segments from the request URL.
	pub path: Vec<SmolStr>,
	/// Request headers as a multimap.
	pub headers: MultiMap<SmolStr, SmolStr>,
	/// Query parameters as a multimap.
	pub query: MultiMap<SmolStr, SmolStr>,
	/// The request body as text.
	pub body: SmolStr,
}

/// Test event payload for SSE endpoint.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SseTestEvent {
	/// The event index.
	pub index: u32,
	/// The event message.
	pub msg: String,
}

/// A local echo HTTP server for integration tests.
///
/// Returns request details as a JSON response body, including method, path,
/// headers, body, and query params. Also supports SSE and streaming JSON endpoints.
pub struct EchoHttpServer {
	/// The base URL of the running server, ie `http://127.0.0.1:38401`.
	url: Url,
}

impl EchoHttpServer {
	/// The base [`Url`] of the running server.
	pub fn url(&self) -> &Url { &self.url }

	/// Starts a new echo HTTP server on a background thread.
	///
	/// Use [`url()`](Self::url) to make requests against the running server.
	pub async fn new() -> Self {
		let server = HttpServer::bind_loopback(HttpServer::start_mini_on);
		let url = Url::coerce(&server.0.local_url());
		std::thread::spawn(|| {
			App::new()
				.add_plugins((WakeRunnerPlugin::minimal(), ServerPlugin))
				.spawn((server, children![exchange_ext::handler(echo_request)]))
				.run();
		});
		time_ext::sleep_millis(100).await;
		Self { url }
	}
}

/// Routes requests based on the first path segment.
fn echo_request(req: ActionContext<Request>) -> Response {
	let req = req.take();
	match req.path().first().map(|seg| seg.as_str()) {
		Some("sse") => sse_response(&req),
		Some("stream") => stream_response(&req),
		_ => standard_echo_response(req),
	}
}

/// Builds a JSON response echoing the request's method, path, headers, body, and query params.
fn standard_echo_response(req: Request) -> Response {
	let method = *req.method();
	let path = req.path().clone();

	let mut headers = MultiMap::new();
	for (key, values) in req.headers.iter_all() {
		for value in values {
			headers.insert(
				SmolStr::from(key.as_str()),
				SmolStr::from(value.as_str()),
			);
		}
	}

	// a bare key echoes as a key with no value, apart from empty text
	let mut query = MultiMap::new();
	for entry in req.params() {
		match &entry.input {
			ParamInput::Text(text) | ParamInput::Json(text) => {
				query.insert(entry.key.clone(), text.clone())
			}
			ParamInput::Bare | ParamInput::Remove => {
				query.insert_key(entry.key.clone())
			}
		}
	}

	// Extract body last since `try_into_bytes` consumes it
	let body = req
		.body
		.try_into_bytes()
		.map(|bytes| SmolStr::from(String::from_utf8_lossy(bytes.as_ref())))
		.unwrap_or_default();

	let echo = EchoResponse {
		method,
		path,
		headers,
		query,
		body,
	};

	Response::with_json(&echo).unwrap()
}

/// Returns a Server-Sent Events stream.
/// Accepts an optional `count` query param (defaults to 3).
fn sse_response(req: &Request) -> Response {
	let count: u32 = req
		.get_param("count")
		.and_then(|val| val.parse().ok())
		.unwrap_or(3);

	let stream = futures_lite::stream::iter((0..count).map(|idx| {
		let data = MediaType::Json.serialize(&SseTestEvent {
			index: idx,
			msg: "hello".into(),
		})?;
		[b"event: message\ndata: ".as_slice(), &data, b"\n\n"]
			.concat()
			.xmap(Bytes::from)
			.xok()
	}));

	Response::ok()
		.with_content_type(MediaType::EventStream)
		.with_body(Body::stream(stream))
}

/// Returns newline-delimited JSON objects as a stream.
/// Path format: `/stream/{count}` where count defaults to 3.
fn stream_response(req: &Request) -> Response {
	let count: u32 = req
		.path()
		.get(1)
		.and_then(|val| val.parse().ok())
		.unwrap_or(3);

	let stream = futures_lite::stream::iter((0..count).map(|idx| {
		let line = value!({"index": (idx), "data": "stream-chunk"});
		Ok(Bytes::from(format!("{}\n", line.to_json_string())))
	}));

	Response::ok()
		.with_content_type(MediaType::Json)
		.with_body(Body::stream(stream))
}

#[cfg(test)]
#[cfg(all(
	feature = "server",
	feature = "ureq",
	feature = "json",
	not(target_arch = "wasm32")
))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// Helper to send a request and deserialize the echo response.
	async fn echo(request: Request) -> EchoResponse {
		request
			.send()
			.await
			.unwrap()
			.into_result()
			.await
			.unwrap()
			.json::<EchoResponse>()
			.await
			.unwrap()
	}

	#[beet_core::test]
	async fn echo_get() {
		let server = EchoHttpServer::new().await;
		let resp = echo(Request::get(server.url().clone().push("get"))).await;
		resp.method.xpect_eq(HttpMethod::Get);
		resp.path.xpect_eq(vec![SmolStr::new("get")]);
	}

	#[beet_core::test]
	async fn echo_post_with_body() {
		let server = EchoHttpServer::new().await;
		let resp = echo(
			Request::post(server.url().clone().push("post"))
				.with_body("hello world"),
		)
		.await;
		resp.method.xpect_eq(HttpMethod::Post);
		resp.body.xpect_eq("hello world");
	}

	#[beet_core::test]
	async fn echo_custom_header() {
		let server = EchoHttpServer::new().await;
		let resp = echo(
			Request::get(server.url().clone().push("headers"))
				.with_header_raw("x-foo", "Bar"),
		)
		.await;
		resp.headers.get("x-foo").unwrap().xpect_eq("Bar");
	}

	#[beet_core::test]
	async fn echo_query_params() {
		let server = EchoHttpServer::new().await;
		let resp = echo(
			Request::get(server.url().clone().push("search").with_flag("flag"))
				.with_param("foo", "bar")
				.with_param("baz", "42")
				.with_param("empty", ""),
		)
		.await;
		resp.query.get("foo").unwrap().xpect_eq("bar");
		resp.query.get("baz").unwrap().xpect_eq("42");
		// a bare key survives the http hop apart from empty text
		resp.query.get_vec("flag").unwrap().xpect_empty();
		resp.query.get("empty").unwrap().xpect_eq("");
	}

	#[beet_core::test]
	async fn echo_sse() {
		let server = EchoHttpServer::new().await;
		let resp = Request::get(server.url().clone().push("sse"))
			.with_param("count", "2")
			.send()
			.await
			.unwrap()
			.into_result()
			.await
			.unwrap();
		let text = resp.text().await.unwrap();
		text.xref().xpect_contains("event: message");
		text.xref().xpect_contains("\"index\":0");
		text.xref().xpect_contains("\"index\":1");
	}
}
