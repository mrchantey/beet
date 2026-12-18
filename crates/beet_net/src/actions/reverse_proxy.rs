//! [`ReverseProxy`], a path prefix forwarded to an upstream.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use bevy::platform::sync::Arc;
use core::future::Future;

/// Forwards every request under a path prefix to an upstream, streaming both
/// bodies, so a server-sent event reaches the client as the upstream sends
/// it: `/claude/v1/messages` under the prefix `/claude` reaches
/// `https://api.anthropic.com/v1/messages`.
///
/// The forwarded request keeps the client's method, query, headers and body,
/// less the hop-by-hop headers (`connection`, `transfer-encoding`, `upgrade`
/// and kin), `host`, a server's own `x-beet-` stamps and the caller's
/// [`drop_headers`](Self::with_drop_headers), then passes through the
/// caller's [`prepare`](Self::with_prepare), which adds what the upstream
/// needs, ie a login read for each request. A request off the prefix is
/// answered `404`, and an upstream that cannot be reached, or a `prepare`
/// that fails, `502`.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// let proxy = ReverseProxy::new("/claude", "https://api.anthropic.com")
/// 	.with_drop_headers(["x-api-key"]);
/// let request = Request::get("/claude/v1/models?limit=1")
/// 	.with_header_raw("x-api-key", "client key")
/// 	.with_header_raw("accept", "application/json");
/// let forwarded = proxy.forward(request.into_parts().0).unwrap();
/// forwarded
/// 	.url()
/// 	.to_string()
/// 	.xpect_eq("https://api.anthropic.com/v1/models?limit=1");
/// forwarded.headers().contains_raw("x-api-key").xpect_false();
/// forwarded.headers().contains_raw("accept").xpect_true();
/// ```
#[derive(Clone)]
pub struct ReverseProxy {
	/// The path prefix forwarded, ie `/claude`.
	prefix: SmolStr,
	/// The url the rest of the path is joined to, ie
	/// `https://chatgpt.com/backend-api/codex`.
	upstream: SmolStr,
	/// Headers dropped beside the hop-by-hop ones, ie a client's own
	/// credential.
	drop_headers: Vec<SmolStr>,
	/// Edits each forwarded request before it is sent.
	prepare: Option<PrepareFn>,
}

type PrepareFn = Arc<
	dyn 'static
		+ Send
		+ Sync
		+ Fn(RequestParts) -> LocalBoxedFuture<'static, Result<RequestParts>>,
>;

impl core::fmt::Debug for ReverseProxy {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("ReverseProxy")
			.field("prefix", &self.prefix)
			.field("upstream", &self.upstream)
			.field("drop_headers", &self.drop_headers)
			.field("prepare", &self.prepare.is_some())
			.finish()
	}
}

/// Headers meaning something to one connection alone (RFC 9110 §7.6.1),
/// never forwarded either way, beside `host`, which names the upstream's own.
const HOP_BY_HOP: [&str; 9] = [
	"connection",
	"keep-alive",
	"proxy-connection",
	"proxy-authenticate",
	"proxy-authorization",
	"te",
	"trailer",
	"transfer-encoding",
	"upgrade",
];

impl ReverseProxy {
	/// Forward requests under `prefix` to `upstream`.
	pub fn new(
		prefix: impl Into<SmolStr>,
		upstream: impl Into<SmolStr>,
	) -> Self {
		Self {
			prefix: prefix.into(),
			upstream: upstream.into(),
			drop_headers: default(),
			prepare: None,
		}
	}

	/// Drop `headers` from each request too, ie a client's own credential.
	pub fn with_drop_headers(
		mut self,
		headers: impl IntoIterator<Item = impl Into<SmolStr>>,
	) -> Self {
		self.drop_headers
			.extend(headers.into_iter().map(|header| header.into()));
		self
	}

	/// Edit each forwarded request before it is sent, ie adding a login read
	/// for each request; an error answers the client `502`.
	pub fn with_prepare<Func, Fut>(mut self, func: Func) -> Self
	where
		Func: 'static + Send + Sync + Fn(RequestParts) -> Fut,
		Fut: 'static + Future<Output = Result<RequestParts>>,
	{
		self.prepare = Some(Arc::new(move |parts| Box::pin(func(parts))));
		self
	}

	/// `parts` addressed to the upstream, less the headers it drops, `None`
	/// when its path is off the prefix.
	pub fn forward(&self, mut parts: RequestParts) -> Option<RequestParts> {
		let path = parts.path_string();
		let rest = self.rest_of(&path)?;
		let query = parts.query_string();
		let url = match query.is_empty() {
			true => format!("{}{rest}", self.upstream.trim_end_matches('/')),
			false => {
				format!("{}{rest}?{query}", self.upstream.trim_end_matches('/'))
			}
		};
		*parts.url_mut() = Url::parse(&url).ok()?;
		let dropped = parts
			.headers()
			.keys()
			.filter(|key| self.drops(key))
			.cloned()
			.collect::<Vec<_>>();
		for key in dropped {
			parts.headers_mut().remove_raw(&key);
		}
		parts.xsome()
	}

	/// Forward `request` and answer the upstream's response, its body
	/// streamed as it arrives.
	pub async fn exchange(&self, request: Request) -> Response {
		let (parts, body) = request.into_parts();
		let path = parts.path_string();
		let Some(parts) = self.forward(parts) else {
			return Response::from_status(StatusCode::NOT_FOUND);
		};
		match self.send(parts, body).await {
			Ok(response) => Self::strip_response(response),
			Err(err) => {
				warn!("reverse proxy {path} to {}: {err}", self.upstream);
				Response::from_status(StatusCode::BAD_GATEWAY)
			}
		}
	}

	/// This proxy as a `Request -> Response` action, ie a server's child,
	/// run on the thread serving the connection, as a bare target's client
	/// is not `Send`.
	pub fn into_action(self) -> Action<Request, Response> {
		Action::new_async_local(move |cx: ActionContext<Request>| async move {
			self.exchange(cx.input).await
		})
	}

	/// Prepare and send the forwarded request.
	async fn send(&self, parts: RequestParts, body: Body) -> Result<Response> {
		let parts = match &self.prepare {
			Some(prepare) => prepare(parts).await?,
			None => parts,
		};
		Request::from_parts(parts, body).send().await
	}

	/// The path after the prefix, `None` off it: `/claude/v1` under `/claude`
	/// is `/v1`, and `/claudette` is off it.
	fn rest_of<'a>(&self, path: &'a str) -> Option<&'a str> {
		let prefix = self.prefix.trim_end_matches('/');
		let rest = path.strip_prefix(prefix)?;
		(rest.is_empty() || rest.starts_with('/')).then_some(rest)
	}

	/// Whether `key` is dropped from a forwarded request.
	fn drops(&self, key: &str) -> bool {
		HOP_BY_HOP.contains(&key)
			|| key == "host"
			|| key.starts_with("x-beet-")
			|| self
				.drop_headers
				.iter()
				.any(|header| header.eq_ignore_ascii_case(key))
	}

	/// The upstream's response less its hop-by-hop headers, which describe
	/// the upstream's connection rather than the client's.
	fn strip_response(response: Response) -> Response {
		let (mut parts, body) = response.into_parts();
		for key in HOP_BY_HOP {
			parts.headers_mut().remove_raw(key);
		}
		Response::from_parts(parts, default()).with_body(body)
	}
}

#[cfg(all(test, feature = "server", not(target_arch = "wasm32")))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use futures_lite::StreamExt;

	/// An upstream answering each request with the headers it received.
	async fn header_echo() -> String {
		HttpServer::spawn_test(exchange_ext::handler(|cx| {
			let headers = cx
				.take()
				.headers()
				.iter_all()
				.map(|(key, values)| format!("{key}={}", values.join(",")))
				.collect::<Vec<_>>()
				.join("\n");
			Response::ok().with_body(headers)
		}))
		.await
	}

	#[beet_core::test]
	async fn drops_and_adds_headers() {
		let upstream = header_echo().await;
		let proxy = HttpServer::spawn_test(
			ReverseProxy::new("/up", upstream)
				.with_drop_headers(["x-api-key"])
				.with_prepare(|mut parts| async move {
					parts.headers_mut().set_raw("authorization", "Bearer host");
					Ok(parts)
				})
				.into_action(),
		)
		.await;
		Request::get(format!("{proxy}/up/models"))
			.with_header_raw("x-api-key", "sandbox")
			.with_header_raw("accept", "text/plain")
			// a client's own stamp, never forwarded as the server's word
			.with_header_raw("x-beet-forged", "sandbox")
			.send()
			.await
			.unwrap()
			.into_result()
			.await
			.unwrap()
			.text()
			.await
			.unwrap()
			.xpect_contains("authorization=Bearer host")
			.xpect_contains("accept=text/plain")
			.xnot()
			.xpect_contains("x-api-key")
			.xnot()
			.xpect_contains("x-beet-forged");
	}

	#[beet_core::test]
	async fn off_the_prefix_is_not_found() {
		let proxy = HttpServer::spawn_test(
			ReverseProxy::new("/up", "http://127.0.0.1:9").into_action(),
		)
		.await;
		Request::get(format!("{proxy}/upstream"))
			.send()
			.await
			.unwrap()
			.status()
			.xpect_eq(StatusCode::NOT_FOUND);
	}

	/// The upstream sends its second event only once the client has read the
	/// first, so a proxy buffering the body never answers.
	#[beet_core::test]
	async fn streams_server_sent_events() {
		let (first_read, first_read_rx) = OnceValue::<()>::oneshot();
		let first_read_rx =
			std::sync::Arc::new(std::sync::Mutex::new(Some(first_read_rx)));
		let upstream =
			HttpServer::spawn_test(exchange_ext::handler(move |_| {
				let first_read = first_read_rx.lock().unwrap().take().unwrap();
				let events = futures_lite::stream::once_future(async {
					Ok(bytes::Bytes::from("data: one\n\n"))
				})
				.chain(futures_lite::stream::once_future(async move {
					first_read.wait().await;
					Ok(bytes::Bytes::from("data: two\n\n"))
				}));
				Response::ok()
					.with_header("content-type", "text/event-stream")
					.with_body(Body::stream(events))
			}))
			.await;
		let proxy = HttpServer::spawn_test(
			ReverseProxy::new("/up", upstream).into_action(),
		)
		.await;
		let mut body = Request::get(format!("{proxy}/up/events"))
			.send()
			.await
			.unwrap()
			.into_result()
			.await
			.unwrap()
			.body;
		let first = body.next().await.unwrap().unwrap();
		String::from_utf8_lossy(&first).xpect_eq("data: one\n\n");
		first_read.signal(());
		let mut rest = Vec::new();
		while let Some(chunk) = body.next().await.unwrap() {
			rest.extend_from_slice(&chunk);
		}
		String::from_utf8_lossy(&rest).xpect_eq("data: two\n\n");
	}
}
