//! Request sending with scheme-based routing.
//!
//! This module provides the [`Request::send`] method that routes requests
//! based on their URL scheme:
//!
//! - `http` | `https` → HTTP client (ureq, reqwest, or web-sys)
//! - `data` → inline data URI, decoded to a 200 response
//! - No scheme with authority → HTTP client
//! - No scheme without authority → the canonical loopback server on native
//!   (the browser document origin on wasm), so a site-rooted `/assets/…`
//!   fetches over HTTP exactly as a browser resolves it
//! - `file` and other → returns an error, a local read goes through a
//!   `BlobStore`
use crate::prelude::*;
use beet_core::prelude::*;

/// Boxed async HTTP send function: an owned [`Request`] in, a boxed future out.
///
/// The transport [`Request::send`] sends through: whichever was installed with
/// [`Request::set_http_client`], else, on first use, the one this build's
/// features select ([`Request::try_install_default_http_client`]). A
/// downstream adapter (embassy, an esp WiFi crate, …) plugs in its own
/// transport without living in `beet_net`, and wins whatever features are on.
pub type HttpSendFn =
	fn(Request) -> MaybeSendBoxedFuture<'static, Result<Response>>;

/// Why a request never left, so that nothing it asks for has happened and
/// sending it again repeats nothing: no address for its host, a refused
/// connection, a build without a transport. A transport answers any other
/// failure as its own error, the request then being one that may have arrived.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{reason}")]
pub struct RequestNotSent {
	/// What stopped it.
	pub reason: String,
}

impl RequestNotSent {
	/// A request stopped by `reason`.
	pub fn new(reason: impl Into<String>) -> Self {
		Self {
			reason: reason.into(),
		}
	}
}

static HTTP_CLIENT: BackendSlot<HttpSendFn> =
	BackendSlot::new("http transport");

impl Request {
	/// Install the HTTP transport [`Request::send`] uses, whatever transport
	/// features are enabled. Call once at startup from the adapter crate.
	///
	/// ## Errors
	///
	/// Errors when one is already installed, or a first send installed the
	/// default.
	pub fn set_http_client(client: HttpSendFn) -> Result {
		HTTP_CLIENT.install(client)
	}

	/// The installed HTTP transport, else the one this build's features
	/// select, installed now: the browser's fetch on wasm, else `ureq`, else
	/// `reqwest`.
	///
	/// ## Errors
	///
	/// Errors when none is installed and no transport feature is enabled.
	pub fn try_install_default_http_client() -> Result<HttpSendFn> {
		HTTP_CLIENT
			.get_or_install(|| {
				cfg_if! {
					if #[cfg(all(target_arch = "wasm32", feature = "std"))] {
						let send: HttpSendFn =
							|request| Box::pin(super::impl_web_sys::send_wasm(request));
						send.xok()
					} else if #[cfg(feature = "ureq")] {
						let send: HttpSendFn =
							|request| Box::pin(super::impl_ureq::send_ureq(request));
						send.xok()
					} else if #[cfg(feature = "reqwest")] {
						let send: HttpSendFn =
							|request| Box::pin(super::impl_reqwest::send_reqwest(request));
						send.xok()
					} else {
						Err(RequestNotSent::new(
							"this build enables no transport feature (ureq, \
							 reqwest): enable one, or install one with \
							 `Request::set_http_client`",
						)
						.into())
					}
				}
			})
			.copied()
	}
}

/// Validates that appropriate TLS features are enabled for HTTPS requests.
#[allow(unused)]
pub(super) fn check_https_features(_req: &Request) -> Result {
	#[cfg(not(any(feature = "rustls-tls", feature = "native-tls")))]
	{
		if _req.scheme() == &Scheme::Https {
			return Err(RequestNotSent::new(
				"Please enable either `beet/rustls-tls` or `beet/native-tls` feature to use HTTPS requests.",
			)
			.into());
		}
	}
	Ok(())
}

/// Send a request through the HTTP transport
/// ([`Request::try_install_default_http_client`]).
///
/// This is the HTTP-specific send path used by scheme routing. On every `std`
/// build its future is `Send`, so [`Request::send`] is too and a provider whose
/// contract hands back a `Send` future (a store, a PDS) awaits it directly: a
/// transport's future is `Send` only where [`MaybeSendBoxedFuture`] is, and
/// the browser's fetch never is ([`async_ext::assume_send`]).
#[allow(unused)]
async fn send_http(request: Request) -> Result<Response> {
	#[cfg(feature = "std")]
	let request = match OutboundHosts::admit(request.url())? {
		// where a redirect leads is nothing anybody declared
		true => request.with_redirects(Redirects::None),
		false => request,
	};
	let send = Request::try_install_default_http_client()?;
	cfg_if! {
		if #[cfg(feature = "std")] {
			async_ext::assume_send(send(request)).await
		} else {
			send(request).await
		}
	}
}

/// Rewrite an authority-less request to the canonical loopback server: set its
/// scheme to `http` and authority to `127.0.0.1:{current_port}`, leaving path,
/// query, and fragment intact, so a site-rooted `/assets/…` fetches over HTTP
/// exactly as a browser resolves it against the document origin.
///
/// Errors if no canonical server has bound a port yet
/// ([`CanonicalPort::get`]); the fetch then fails with that error, which is
/// the intended signal in a server-less context.
#[cfg(not(target_arch = "wasm32"))]
fn loopback_rewrite(request: Request) -> Result<Request> {
	Ok(loopback_to_port(request, CanonicalPort::get()?))
}

/// Set a request's URL to the `127.0.0.1:{port}` loopback origin, leaving its
/// path, query, and fragment intact. The pure half of [`loopback_rewrite`],
/// split out so the rewrite is testable without the process-global port.
#[cfg(not(target_arch = "wasm32"))]
fn loopback_to_port(mut request: Request, port: u16) -> Request {
	let url = request.url_mut();
	*url = core::mem::replace(url, Url::ROOT)
		.with_scheme(Scheme::Http)
		.with_authority(format!("127.0.0.1:{port}"));
	request
}

/// Extension trait for sending HTTP requests.
///
/// This trait provides a unified `send()` method that works across platforms,
/// automatically selecting the appropriate backend based on the URL scheme.
impl Request {
	/// Sends this request and returns the response.
	///
	/// # Scheme Routing
	///
	/// | Scheme | Backend |
	/// |--------|---------|
	/// | `http` / `https` | HTTP client (ureq, reqwest, or web-sys) |
	/// | `data` | Inline data URI decoded to a 200 response |
	/// | None + authority present | HTTP client |
	/// | None + no authority | Loopback to the canonical server (native) / document origin (wasm) |
	/// | `file`, other | Returns an error, a local read goes through a `BlobStore` |
	///
	/// # Errors
	///
	/// Returns an error if the request fails due to network issues,
	/// invalid URLs, missing TLS features for HTTPS requests, or
	/// an unsupported scheme, or if the answer is past its
	/// [`bounds`](Self::bounds).
	pub async fn send(self) -> Result<Response> {
		let Some(bounds) = self.bounds else {
			return self.route().await;
		};
		// the host alone, since a url may hold a password or a token
		let host = self.url().host().unwrap_or("this server").to_string();
		async_ext::timeout(bounds.timeout, async {
			let (parts, body) = self.route().await?.into_parts();
			let body = body.into_bytes_within(bounds.max_bytes).await?;
			Response::from_parts(parts, body).xok()
		})
		.await
		.map_err(|_| {
			bevyhow!("no answer from `{host}` within {:?}", bounds.timeout)
		})?
	}

	/// Send by the url's scheme.
	async fn route(self) -> Result<Response> {
		match self.scheme() {
			Scheme::Http | Scheme::Https => send_http(self).await,
			Scheme::None => {
				if self.url().authority().is_some() {
					// Authority present without a scheme, assume HTTP
					send_http(self).await
				} else {
					// No authority: an HTTP fetch, like a browser resolving a
					// site-rooted `/assets/…` against the document origin. On native
					// there is no document, so loopback-rewrite to the running
					// canonical server (erroring cleanly if none is up); on wasm
					// web-sys resolves it against the origin, so leave it untouched.
					cfg_if! {
						if #[cfg(target_arch = "wasm32")] {
							send_http(self).await
						} else {
							send_http(loopback_rewrite(self)?).await
						}
					}
				}
			}
			Scheme::About
				if self.path().first().map(SmolStr::as_str)
					== Some("blank") =>
			{
				Ok(Response::ok())
			}
			Scheme::Ws | Scheme::Wss => {
				bevybail!(
					"WebSocket schemes are not supported by Request::send, use the sockets module instead"
				);
			}
			Scheme::Data => send_data(self).await,
			Scheme::File => {
				bevybail!(
					"file:// is not sent, read it through a BlobStore: {}",
					self.url()
				);
			}
			Scheme::MailTo
			| Scheme::Tel
			| Scheme::JavaScript
			| Scheme::Blob
			| Scheme::Cid
			| Scheme::About
			| Scheme::Chrome => {
				bevybail!(
					"Non-hierarchical scheme '{}' is not supported by Request::send",
					self.scheme()
				);
			}
			Scheme::Other(scheme) => {
				bevybail!("Unsupported URL scheme: {scheme}");
			}
		}
	}
}

/// Serve an inline data URI as a synthetic 200 response.
///
/// Parses the data URI payload, decodes the body, and sets the `Content-Type`
/// header to the declared media type. The `Accept` header on the request is
/// respected — if the declared media type is not acceptable a 406 response is
/// returned.
async fn send_data(request: Request) -> Result<Response> {
	let mb = MediaBytes::from_url(request.url())?;

	// Content negotiation: check Accept header if present.
	let accepts = request
		.headers()
		.get::<header::Accept>()
		.and_then(|res| res.ok())
		.unwrap_or_default();

	if !accepts.is_empty() && !accepts.contains(mb.media_type()) {
		return Ok(Response::from_status(StatusCode::NOT_ACCEPTABLE));
	}

	Response::ok().with_media(mb).xok()
}

#[cfg(test)]
mod test_data_scheme {
	use crate::prelude::*;
	use beet_core::prelude::*;

	#[beet_core::test]
	async fn data_text_plain() {
		let response = Request::get("data:text/plain,Hello%20World")
			.send()
			.await
			.unwrap();
		response.status().xpect_eq(StatusCode::OK);
		response
			.parts
			.headers
			.get::<crate::headers::ContentType>()
			.unwrap()
			.unwrap()
			.xpect_eq(MediaType::Text);
	}

	#[beet_core::test]
	async fn data_html() {
		let response = Request::get("data:text/html,<h1>Hi</h1>")
			.send()
			.await
			.unwrap();
		response.status().xpect_eq(StatusCode::OK);
		let text = response.text().await.unwrap();
		text.xpect_contains("<h1>Hi</h1>");
	}

	#[beet_core::test]
	async fn data_base64() {
		// "Hello" base64-encoded
		let response = Request::get("data:text/plain;base64,SGVsbG8=")
			.send()
			.await
			.unwrap();
		response.status().xpect_eq(StatusCode::OK);
		response.text().await.unwrap().xpect_eq("Hello");
	}

	#[beet_core::test]
	async fn data_accept_mismatch_returns_406() {
		let response = Request::get("data:text/html,<h1>Hi</h1>")
			.with_accept(MediaType::Json)
			.send()
			.await
			.unwrap();
		response.status().xpect_eq(StatusCode::NOT_ACCEPTABLE);
	}
}

#[cfg(test)]
#[cfg(feature = "json")]
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
mod test_request {
	use crate::prelude::*;
	use beet_core::prelude::*;

	#[beet_core::test]
	#[ignore = "requires external network and system CA certs"]
	async fn works() {
		Request::get("https://example.com")
			.send()
			.await
			.unwrap()
			.xmap(|res| res.status())
			.xpect_eq(StatusCode::OK);
	}

	#[beet_core::test]
	async fn get_works() {
		let server = EchoHttpServer::new().await;
		Request::get(server.url().clone().push("get"))
			.send()
			.await
			.unwrap()
			.xmap(|res| res.status())
			.xpect_eq(StatusCode::OK);
	}

	#[beet_core::test]
	async fn post_json_works() {
		let server = EchoHttpServer::new().await;
		Request::post(server.url().clone().push("post"))
			.with_json_body(&value!({"foo": "bar"}))
			.unwrap()
			.send()
			.await
			.unwrap()
			.xmap(|res| res.status())
			.xpect_eq(StatusCode::OK);
	}

	#[beet_core::test]
	async fn custom_header_works() {
		let server = EchoHttpServer::new().await;
		let resp: EchoResponse =
			Request::get(server.url().clone().push("headers"))
				.with_header_raw("X-Foo", "Bar")
				.send()
				.await
				.unwrap()
				.into_result()
				.await
				.unwrap()
				.json()
				.await
				.unwrap();
		resp.headers.get("x-foo").unwrap().xpect_contains("Bar");
	}

	#[beet_core::test]
	async fn put_and_delete_work() {
		let server = EchoHttpServer::new().await;
		Request::get(server.url().clone().push("put"))
			.with_method(HttpMethod::Put)
			.send()
			.await
			.unwrap()
			.xmap(|res| res.status())
			.xpect_eq(StatusCode::OK);

		Request::get(server.url().clone().push("delete"))
			.with_method(HttpMethod::Delete)
			.send()
			.await
			.unwrap()
			.xmap(|res| res.status())
			.xpect_eq(StatusCode::OK);
	}

	#[beet_core::test]
	async fn body_raw_works() {
		let server = EchoHttpServer::new().await;
		let resp: EchoResponse =
			Request::get(server.url().clone().push("post"))
				.with_method(HttpMethod::Post)
				.with_body(b"rawbytes".to_vec())
				.send()
				.await
				.unwrap()
				.into_result()
				.await
				.unwrap()
				.json()
				.await
				.unwrap();
		resp.body.xpect_contains("rawbytes");
	}

	#[beet_core::test]
	async fn body_stream() {
		use bytes::Bytes;

		let server = EchoHttpServer::new().await;
		let resp: EchoResponse =
			Request::post(server.url().clone().push("post"))
				.with_body_stream(bevy::tasks::futures_lite::stream::iter(
					vec![
						Ok(Bytes::from("chunk1")),
						Ok(Bytes::from("chunk2")),
						Ok(Bytes::from("chunk3")),
					],
				))
				.send()
				.await
				.unwrap()
				.into_result()
				.await
				.unwrap()
				.json()
				.await
				.unwrap();
		resp.body.contains("chunk1").xpect_true();
		resp.body.contains("chunk2").xpect_true();
		resp.body.contains("chunk3").xpect_true();
	}

	#[beet_core::test]
	#[ignore = "requires external network and system CA certs"]
	async fn concurrent_requests_complete_independently() {
		let start = Instant::now();

		let req1 = Request::get("https://example.com").send();
		let req2 = Request::get("https://example.com").send();
		let req3 = Request::get("https://example.com").send();

		let (res1, res2, res3) = async_ext::join3(req1, req2, req3).await;

		res1.unwrap().status().xpect_eq(StatusCode::OK);
		res2.unwrap().status().xpect_eq(StatusCode::OK);
		res3.unwrap().status().xpect_eq(StatusCode::OK);

		// Should complete concurrently in < 3 seconds, not sequentially
		start.elapsed().as_secs().xpect_less_than(3);
	}

	#[beet_core::test]
	async fn query_params_work() {
		let server = EchoHttpServer::new().await;
		let resp: EchoResponse = Request::get(server.url().clone().push("get"))
			.with_param("foo", "bar")
			.with_param("baz", "qux")
			.send()
			.await
			.unwrap()
			.into_result()
			.await
			.unwrap()
			.json()
			.await
			.unwrap();
		resp.query.get("foo").unwrap().xpect_eq("bar");
		resp.query.get("baz").unwrap().xpect_eq("qux");
	}
}

#[cfg(test)]
#[cfg(any(feature = "reqwest", feature = "ureq", target_arch = "wasm32"))]
#[cfg(feature = "json")]
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
mod test_response {
	use crate::prelude::*;
	use beet_core::prelude::*;

	#[beet_core::test]
	async fn post() {
		let server = EchoHttpServer::new().await;
		let resp: EchoResponse =
			Request::post(server.url().clone().push("post"))
				.with_json_body(&value!({"foo": "bar"}))
				.unwrap()
				.send()
				.await
				.unwrap()
				.into_result()
				.await
				.unwrap()
				.json()
				.await
				.unwrap();
		// The echo server returns the raw body string; verify it contains our JSON
		resp.body.xpect_contains("\"foo\":\"bar\"");
	}

	#[beet_core::test]
	async fn stream() {
		let server = EchoHttpServer::new().await;
		let res = Request::get(server.url().clone().push("stream").push("3"))
			.send()
			.await
			.unwrap()
			.into_result()
			.await
			.unwrap();

		matches!(res.body, Body::Stream(_)).xpect_true();

		res.text().await.unwrap().len().xpect_greater_than(10);
	}
}

/// The native loopback rewrite an authority-less [`Request::send`] applies: a
/// site-rooted `/assets/…` becomes a fetch against the canonical server's port.
#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod test_loopback {
	use super::*;

	/// An authority-less URL rewrites to the `127.0.0.1:{port}` loopback origin,
	/// path and query preserved. The pure rewrite, so it is order-independent of
	/// the process-global port other tests set.
	#[beet_core::test]
	fn rewrites_authority_less_to_loopback() {
		loopback_to_port(Request::get("/assets/x.jpg?v=1"), 8339)
			.url()
			.to_string()
			.xpect_eq("http://127.0.0.1:8339/assets/x.jpg?v=1");
	}
}

/// [`Request::send`] is `Send` on every `std` build, the guarantee a provider
/// whose futures must be `Send` relies on.
#[cfg(feature = "std")]
#[allow(dead_code)]
fn send_is_send() {
	fn assert_send(_: impl Send) {}
	assert_send(Request::get("https://beetmania.beet.org").send());
}
