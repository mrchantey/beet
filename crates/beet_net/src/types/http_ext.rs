//! HTTP parsing and wire utilities.
//!
//! This module is split into three groups:
//!
//! - **`no_std` wire helpers** ([`find_header_end`], [`BodyFraming`],
//!   [`parse_http_request`], [`serialize_http_response`]): operate only on byte
//!   buffers and beet's [`Request`]/[`Response`] wire types, so they are
//!   `no_std` and shared by the std `mini_http_server` and any downstream
//!   embedded backend (eg an esp/embassy WiFi server) installed via
//!   [`HttpServer::set_backend`]. Only the *pure* parse/serialise half is shareable; the
//!   connection + streaming half differs per transport (std `async-io` vs an
//!   embassy `TcpSocket`) and stays in each backend.
//! - **websocket upgrade helpers**: the transport-agnostic, mostly-pure
//!   handshake seam. [`is_websocket_upgrade`]/[`is_websocket_response`] are
//!   `no_std`; the accept-key digest (`sec_websocket_accept`) and the
//!   `WebSocketUpgrade` response type a route returns are gated behind
//!   `tungstenite` (they pull `sha1`/`base64`). A backend lands the upgraded
//!   stream as a `Socket` (see `mini_http_server`/`hyper_server`).
//! - **`http`-crate helpers** ([`has_body`], [`version_str`],
//!   [`parse_version`]): convert to/from the `http` crate types and are gated
//!   per-function behind the `http` feature, so the module itself still compiles
//!   `no_std` without that feature.

use crate::prelude::*;
use beet_core::prelude::*;
use core::fmt::Write;

/// Find the byte offset just past the blank line ending the HTTP headers.
///
/// Returns the position immediately after `\r\n\r\n` (or a lenient `\n\n`), or
/// `None` if the header block has not arrived yet.
pub fn find_header_end(buf: &[u8]) -> Option<usize> {
	split_header_body(buf).map(|(_, body)| buf.len() - body.len())
}

/// Split raw request bytes at the blank line ending the headers, into the
/// header block (without its terminator) and the body.
///
/// Returns `None` if that line has not arrived yet. This splits on the BYTES
/// deliberately: a request carrying invalid utf8 widens under
/// [`String::from_utf8_lossy`] (every bad byte becomes a three-byte replacement
/// char), so an offset found in the lossy string overshoots `buf`.
fn split_header_body(buf: &[u8]) -> Option<(&[u8], &[u8])> {
	if let Some(pos) = buf.windows(4).position(|window| window == b"\r\n\r\n") {
		return Some((&buf[..pos], &buf[pos + 4..]));
	}
	if let Some(pos) = buf.windows(2).position(|window| window == b"\n\n") {
		return Some((&buf[..pos], &buf[pos + 2..]));
	}
	None
}

/// The first value `name` has in raw header bytes, trimmed.
pub(crate) fn raw_header(header_bytes: &[u8], name: &str) -> Option<String> {
	String::from_utf8_lossy(header_bytes)
		.lines()
		.filter_map(|line| line.split_once(':'))
		.find(|(key, _)| key.trim().eq_ignore_ascii_case(name))
		.map(|(_, value)| value.trim().to_string())
}

/// Parse raw HTTP/1.1 request bytes into a beet [`Request`].
pub fn parse_http_request(raw: &[u8]) -> Result<Request> {
	// split on the raw bytes, then decode only the header block: splitting the
	// lossy string instead would index `raw` with an offset that grew by two
	// bytes per invalid byte
	let (header_bytes, body_bytes) =
		split_header_body(raw).unwrap_or((raw, &[][..]));
	let header_section = String::from_utf8_lossy(header_bytes);

	let mut lines = header_section.lines();

	// Parse request line: METHOD PATH HTTP/VERSION
	let request_line = lines.next().ok_or_else(|| bevyhow!("empty request"))?;
	let mut parts_iter = request_line.split_whitespace();
	let method_str = parts_iter
		.next()
		.ok_or_else(|| bevyhow!("missing HTTP method"))?;
	let path = parts_iter
		.next()
		.ok_or_else(|| bevyhow!("missing HTTP path"))?;

	let method = method_str.parse::<HttpMethod>()?;

	let mut request = Request::new(method, path);

	// Parse headers
	for line in lines {
		if line.is_empty() {
			break;
		}
		if let Some((key, value)) = line.split_once(':') {
			request
				.headers
				.set_raw(key.trim(), value.trim().to_string());
		}
	}

	// Set body if present
	if !body_bytes.is_empty() {
		request.set_body(body_bytes);
	}

	Ok(request)
}

/// Options controlling [`encode_request`]'s framing headers, so an upgrade
/// handshake (`Connection: Upgrade`, no body) can reuse the same encoder as a
/// one-shot request.
#[derive(Debug, Clone, Copy)]
pub struct EncodeRequestOptions {
	/// Emit `Connection: close` (a one-shot request). When false no `Connection`
	/// is forced, so the request's own (eg `Upgrade`) is written from its headers.
	pub close_connection: bool,
	/// Emit a `Content-Length` for the body. When false (eg a WebSocket upgrade
	/// with no body) it is omitted.
	pub content_length: bool,
}

impl Default for EncodeRequestOptions {
	/// A one-shot request: `Connection: close` with a `Content-Length`.
	fn default() -> Self {
		Self {
			close_connection: true,
			content_length: true,
		}
	}
}

/// Serialize a beet [`Request`] into raw HTTP/1.1 bytes (origin-form target).
///
/// The inverse of [`parse_http_request`]: writes the request line, a `Host`
/// header from the request authority, the user headers, and the body. Framing
/// (`Content-Length`, `Connection: close`) is controlled by `options`, so a
/// WebSocket upgrade reuses this encoder with `close_connection: false` and
/// `content_length: false` (see [`ws_ext`](super::ws_ext)). Returns an error for
/// a [`Body::Stream`], which can't be buffered here; drain it to [`Body::Bytes`]
/// first.
pub fn encode_request(
	request: &Request,
	options: EncodeRequestOptions,
) -> Result<Vec<u8>> {
	let body = match &request.body {
		Body::Bytes(bytes) => bytes,
		Body::Stream(_) => {
			return Err(bevyhow!(
				"cannot encode a streaming request body; collect it into bytes first"
			));
		}
	};

	let path = request.path_string();
	let query = request.query_string();
	let target = if query.is_empty() {
		path
	} else {
		format!("{path}?{query}")
	};

	let mut head = String::new();
	write!(
		head,
		"{} {} HTTP/1.1\r\n",
		request.method().as_str(),
		target
	)
	.ok();
	write!(head, "Host: {}\r\n", request.authority()).ok();
	for (key, values) in request.headers().iter_all() {
		// Host and Content-Length are always encoder-managed; a user `Connection`
		// is skipped only when we force `close` below (an upgrade writes its own).
		let managed = key.eq_ignore_ascii_case("host")
			|| key.eq_ignore_ascii_case("content-length")
			|| (options.close_connection
				&& key.eq_ignore_ascii_case("connection"));
		if managed {
			continue;
		}
		for value in values {
			write!(head, "{key}: {value}\r\n").ok();
		}
	}
	if options.content_length {
		write!(head, "Content-Length: {}\r\n", body.len()).ok();
	}
	if options.close_connection {
		head.push_str("Connection: close\r\n");
	}
	head.push_str("\r\n");

	let mut bytes = head.into_bytes();
	bytes.extend_from_slice(body);
	Ok(bytes)
}

/// Parse raw HTTP/1.1 response bytes into a beet [`Response`].
///
/// The inverse of [`serialize_http_response`]: reads the status line, the
/// headers, and the remaining bytes as the body. Reuses [`find_header_end`] to
/// locate the header/body boundary, mirroring [`parse_http_request`].
///
/// ## Errors
/// Errors where the body stops before the end the head declares. One with none
/// of its body is taken as the answer to a `HEAD`, which declares what a `GET`
/// would have been sent.
pub fn parse_response(raw: &[u8]) -> Result<Response> {
	let (header_bytes, body_bytes) = match find_header_end(raw) {
		Some(end) => (&raw[..end], &raw[end..]),
		None => (raw, &[][..]),
	};
	let header_str = String::from_utf8_lossy(header_bytes);
	let mut lines = header_str.lines();

	// Parse the status line: HTTP/VERSION CODE [REASON]
	let status_line = lines.next().ok_or_else(|| bevyhow!("empty response"))?;
	let status = status_line
		.split_whitespace()
		.nth(1)
		.and_then(|code| code.parse::<u16>().ok())
		.ok_or_else(|| bevyhow!("missing or invalid HTTP status code"))?;

	let mut parts = ResponseParts::new(StatusCode::new(status));
	for line in lines {
		if line.is_empty() {
			break;
		}
		if let Some((key, value)) = line.split_once(':') {
			parts.headers.set_raw(key.trim(), value.trim().to_string());
		}
	}

	// a body declaring no end is whatever came before the connection closed
	let mut body = body_bytes.to_vec();
	let declares_end = ["content-length", "transfer-encoding"]
		.into_iter()
		.any(|name| raw_header(header_bytes, name).is_some());
	if declares_end && !body.is_empty() {
		let mut framing = BodyFraming::parse(header_bytes)?;
		body = framing.decode(body)?;
		if !framing.is_done() {
			bevybail!("the response ended inside its body");
		}
	}

	Ok(Response::new(parts, body.into()))
}

/// How a response says where its body ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResponseFraming {
	/// It is this many bytes long, its `content-length`.
	Length(u64),
	/// It is sent `transfer-encoding: chunked`.
	Chunked,
	/// It has no body and says nothing of one, ie a `HEAD` of a stream.
	Unstated,
}

impl ResponseFraming {
	/// The framing of a response with `parts` and `body`: a body in memory is
	/// as long as it is, and a streamed one as long as its `content-length`
	/// says, else chunked. A `HEAD` is framed as its `GET` would be, by the
	/// length its headers name where it has no body to count.
	pub fn of(parts: &ResponseParts, body: &Body, is_head: bool) -> Self {
		let declared = parts
			.headers()
			.first_raw("content-length")
			.and_then(|length| length.trim().parse().ok());
		match (body.as_bytes(), declared) {
			(Some(bytes), Some(declared)) if is_head && bytes.is_empty() => {
				Self::Length(declared)
			}
			(Some(bytes), _) => Self::Length(bytes.len() as u64),
			(None, Some(declared)) => Self::Length(declared),
			(None, None) if is_head => Self::Unstated,
			(None, None) => Self::Chunked,
		}
	}
}

/// The raw HTTP/1.1 head of a response with `parts`, up to and including its
/// blank line, its body framed by `framing` whatever its headers say, the
/// connection closing after it.
pub fn serialize_response_head(
	parts: &ResponseParts,
	framing: ResponseFraming,
) -> Vec<u8> {
	let status = parts.status();
	let mut head = String::new();
	write!(
		head,
		"HTTP/1.1 {} {}\r\n",
		status.as_u16(),
		status.message()
	)
	.ok();
	for (key, values) in parts.headers().iter_all() {
		// the framing is written once, below
		if key.eq_ignore_ascii_case("content-length")
			|| key.eq_ignore_ascii_case("transfer-encoding")
		{
			continue;
		}
		for value in values {
			write!(head, "{key}: {value}\r\n").ok();
		}
	}
	match framing {
		ResponseFraming::Length(length) => {
			write!(head, "content-length: {length}\r\n").ok();
		}
		ResponseFraming::Chunked => {
			head.push_str("transfer-encoding: chunked\r\n");
		}
		ResponseFraming::Unstated => {}
	}
	head.push_str("connection: close\r\n\r\n");
	head.into_bytes()
}

/// Serialize a beet [`Response`] into raw HTTP/1.1 bytes.
///
/// Drains the response body (collecting any stream into a single buffer) and
/// writes it after its [head](serialize_response_head). Streaming is left to
/// backends that can drive it incrementally over their own socket type.
pub async fn serialize_http_response(response: Response) -> Result<Vec<u8>> {
	let (parts, body) = response.into_parts();
	let body = body.into_bytes().await?;
	let mut output = serialize_response_head(
		&parts,
		ResponseFraming::Length(body.len() as u64),
	);
	output.extend_from_slice(&body);
	Ok(output)
}

/// Whether request headers ask to upgrade the connection to a WebSocket.
///
/// Pure and transport-agnostic: `Connection` must list `upgrade` (it may carry
/// other tokens, eg `keep-alive, Upgrade`) and `Upgrade` must name `websocket`,
/// both matched case-insensitively per [RFC 6455 §4.2.1].
pub fn is_websocket_upgrade(headers: &HeaderMap) -> bool {
	let connection_upgrades = headers
		.first_raw("connection")
		.map(|val| {
			val.split(',')
				.any(|token| token.trim().eq_ignore_ascii_case("upgrade"))
		})
		.unwrap_or(false);
	let upgrade_websocket = headers
		.first_raw("upgrade")
		.map(|val| {
			val.split(',')
				.any(|token| token.trim().eq_ignore_ascii_case("websocket"))
		})
		.unwrap_or(false);
	connection_upgrades && upgrade_websocket
}

/// The client's `Sec-WebSocket-Key` header value, required to compute the
/// handshake response (see [`sec_websocket_accept`]).
pub fn sec_websocket_key(headers: &HeaderMap) -> Option<&str> {
	headers.first_raw("sec-websocket-key")
}

/// Compute the `Sec-WebSocket-Accept` value for a client's `Sec-WebSocket-Key`,
/// `base64(SHA1(key + GUID))` per [RFC 6455 §4.2.2].
///
/// Reuses the workspace `sha1` (the RustCrypto sibling of `sha2`) and
/// `base64` crates, so no new crypto dependency is added.
///
/// Rides the no_std `sockets` feature (not `tungstenite`): the bare-metal client
/// (`ws_ext`) computes it to validate the server's `101` handshake response.
#[cfg(feature = "sockets")]
pub fn sec_websocket_accept(key: &str) -> String {
	/// The GUID concatenated with `Sec-WebSocket-Key` before hashing, per
	/// [RFC 6455 §1.3](https://datatracker.ietf.org/doc/html/rfc6455#section-1.3).
	const WEBSOCKET_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

	use base64::Engine as _;
	use sha1::Digest;
	let mut hasher = sha1::Sha1::new();
	hasher.update(key.as_bytes());
	hasher.update(WEBSOCKET_GUID.as_bytes());
	base64::engine::general_purpose::STANDARD.encode(hasher.finalize())
}

/// A response that signals the backend to upgrade the connection to a WebSocket
/// rather than write a normal body.
///
/// A route returns `WebSocketUpgrade::new(request)` (or `from_request`); it
/// lowers to a `101 Switching Protocols` [`Response`] carrying the computed
/// `Sec-WebSocket-Accept` and the required `Upgrade`/`Connection` headers. The
/// `101` status is the backend's signal to keep the raw stream and hand it to
/// the socket layer (see `mini_http_server`/`hyper_server`), instead of closing
/// the connection after the body.
#[cfg(all(feature = "tungstenite", not(target_arch = "wasm32")))]
#[derive(Debug, Clone)]
pub struct WebSocketUpgrade {
	/// The computed `Sec-WebSocket-Accept` value, or `None` when the request was
	/// not a valid upgrade (a missing/invalid `Sec-WebSocket-Key`).
	accept: Option<String>,
}

#[cfg(all(feature = "tungstenite", not(target_arch = "wasm32")))]
impl WebSocketUpgrade {
	/// Build the upgrade from request headers, computing the accept key.
	pub fn from_request(request: &Request) -> Self {
		Self::new(request.headers())
	}

	/// Build the upgrade from request headers, computing the accept key.
	pub fn new(headers: &HeaderMap) -> Self {
		let accept = is_websocket_upgrade(headers)
			.then(|| sec_websocket_key(headers))
			.flatten()
			.map(sec_websocket_accept);
		Self { accept }
	}

	/// Whether the request was a valid upgrade (had the headers and a key).
	pub fn is_valid(&self) -> bool { self.accept.is_some() }

	/// Lower into the `101 Switching Protocols` handshake [`Response`], or a
	/// `400 Bad Request` if the request was not a valid upgrade.
	pub fn into_response(self) -> Response {
		let Some(accept) = self.accept else {
			return Response::from_status(StatusCode::BAD_REQUEST);
		};
		let mut parts = ResponseParts::new(StatusCode::SWITCHING_PROTOCOLS);
		parts.headers.set_raw("upgrade", "websocket");
		parts.headers.set_raw("connection", "Upgrade");
		parts.headers.set_raw("sec-websocket-accept", accept);
		Response::new(parts, Body::default())
	}
}

#[cfg(all(feature = "tungstenite", not(target_arch = "wasm32")))]
impl From<WebSocketUpgrade> for Response {
	fn from(upgrade: WebSocketUpgrade) -> Self { upgrade.into_response() }
}

/// Whether a [`Response`] is a WebSocket upgrade handshake (a `101` with the
/// `upgrade: websocket` header), ie a backend should keep the raw stream and
/// hand it to the socket layer instead of closing after the body.
pub fn is_websocket_response(response: &Response) -> bool {
	response.status() == StatusCode::SWITCHING_PROTOCOLS
		&& response
			.headers()
			.first_raw("upgrade")
			.map(|val| val.eq_ignore_ascii_case("websocket"))
			.unwrap_or(false)
}

/// Check if HTTP request parts indicate a body is present based on headers.
#[cfg(feature = "http")]
pub fn has_body(parts: &http::request::Parts) -> bool {
	has_body_by_content_length(&parts.headers)
		|| has_body_by_transfer_encoding(&parts.headers)
}

/// Check if headers indicate a body by content-length > 0.
#[cfg(feature = "http")]
pub fn has_body_by_content_length(headers: &http::HeaderMap) -> bool {
	headers
		.get("content-length")
		.and_then(|val| val.to_str().ok())
		.and_then(|str| str.parse::<usize>().ok())
		.map(|len| len > 0)
		.unwrap_or(false)
}

/// Check if headers indicate a body by chunked transfer encoding.
#[cfg(feature = "http")]
pub fn has_body_by_transfer_encoding(headers: &http::HeaderMap) -> bool {
	headers
		.get("transfer-encoding")
		.and_then(|val| val.to_str().ok())
		.map(|str| str.contains("chunked"))
		.unwrap_or(false)
}

/// The string form of an http version, ie `1.1`, the inverse of [`parse_version`].
#[cfg(feature = "http")]
pub fn version_str(version: http::Version) -> &'static str {
	match version {
		http::Version::HTTP_09 => "0.9",
		http::Version::HTTP_10 => "1.0",
		http::Version::HTTP_2 => "2",
		http::Version::HTTP_3 => "3",
		_ => "1.1",
	}
}

/// Parse a version string into an http::Version.
#[cfg(feature = "http")]
pub fn parse_version(version: &str) -> http::Version {
	match version {
		"0.9" => http::Version::HTTP_09,
		"1.0" => http::Version::HTTP_10,
		"1.1" => http::Version::HTTP_11,
		"2" | "2.0" => http::Version::HTTP_2,
		"3" | "3.0" => http::Version::HTTP_3,
		_ => http::Version::HTTP_11,
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::header;

	// -- parse_http_request --

	#[beet_core::test]
	fn parse_get_request() {
		let raw = b"GET /hello HTTP/1.1\r\nHost: localhost\r\n\r\n";
		let request = parse_http_request(raw).unwrap();
		request.method().xpect_eq(HttpMethod::Get);
		request.path_string().as_str().xpect_eq("/hello");
	}

	#[beet_core::test]
	fn parse_post_with_body() {
		let raw =
			b"POST /api HTTP/1.1\r\nContent-Type: text/plain\r\n\r\nhello body";
		let request = parse_http_request(raw).unwrap();
		request.method().xpect_eq(HttpMethod::Post);
		request.path_string().as_str().xpect_eq("/api");
	}

	#[beet_core::test]
	fn parse_with_accept_header() {
		let raw =
			b"GET / HTTP/1.1\r\nAccept: text/html\r\nHost: localhost\r\n\r\n";
		let request = parse_http_request(raw).unwrap();
		let accepted =
			request.headers.get::<header::Accept>().unwrap().unwrap();
		accepted.len().xpect_eq(1);
		accepted[0].xpect_eq(MediaType::Html);
	}

	#[beet_core::test]
	fn parse_query_string() {
		let raw = b"GET /search?q=hello HTTP/1.1\r\n\r\n";
		let request = parse_http_request(raw).unwrap();
		request.path_string().as_str().xpect_eq("/search");
	}

	#[beet_core::test]
	fn parse_empty_returns_error() { parse_http_request(b"").xpect_err(); }

	/// A public port 22/80 is scanned continuously with binary junk, and a
	/// header carrying invalid utf8 used to panic the slice: the split offset
	/// was found in the `from_utf8_lossy` string, which is two bytes longer per
	/// bad byte, so it ran off the end of `raw`.
	#[beet_core::test]
	fn parse_invalid_utf8_headers() {
		let mut raw = b"GET / HTTP/1.1\r\nX-Junk: ".to_vec();
		raw.extend_from_slice(&[0xff, 0xfe, 0xfd, 0xfc]);
		raw.extend_from_slice(b"\r\nHost: localhost\r\n\r\nbody");
		let request = parse_http_request(&raw).unwrap();
		request.method().xpect_eq(HttpMethod::Get);
		request.path_string().as_str().xpect_eq("/");
		request.headers.get_raw("host").unwrap()[0]
			.as_str()
			.xpect_eq("localhost");
		request
			.body
			.try_into_bytes()
			.unwrap()
			.xpect_eq(&b"body"[..]);
	}

	/// The lenient `\n\n` split is the same trap, and the body must still start
	/// at the byte after the blank line rather than a widened offset.
	#[beet_core::test]
	fn parse_invalid_utf8_lenient_split() {
		let mut raw = b"POST /api HTTP/1.1\nX-Junk: ".to_vec();
		raw.extend_from_slice(&[0x80, 0x81]);
		raw.extend_from_slice(b"\n\nhello body");
		let request = parse_http_request(&raw).unwrap();
		request.method().xpect_eq(HttpMethod::Post);
		request
			.body
			.try_into_bytes()
			.unwrap()
			.xpect_eq(&b"hello body"[..]);
	}

	#[beet_core::test]
	fn find_header_end_points_past_the_blank_line() {
		find_header_end(b"GET / HTTP/1.1\r\n\r\nbody")
			.unwrap()
			.xpect_eq(18);
		find_header_end(b"GET / HTTP/1.1\n\nbody")
			.unwrap()
			.xpect_eq(16);
		find_header_end(b"GET / HTTP/1.1\r\n").xpect_none();
	}

	// -- encode_request --

	#[beet_core::test]
	fn encode_get_roundtrips_through_parse() {
		let request = Request::get("http://localhost/hello?q=world");
		let raw = encode_request(&request, Default::default()).unwrap();
		let raw_str = String::from_utf8(raw.clone()).unwrap();
		raw_str
			.as_str()
			.xpect_contains("GET /hello?q=world HTTP/1.1");
		raw_str.as_str().xpect_contains("Host: localhost");
		raw_str.as_str().xpect_contains("Content-Length: 0");

		// the encoder's output parses back into an equivalent request
		let parsed = parse_http_request(&raw).unwrap();
		parsed.method().xpect_eq(HttpMethod::Get);
		parsed.path_string().as_str().xpect_eq("/hello");
	}

	#[beet_core::test]
	fn encode_post_with_body() {
		let mut request = Request::post("http://localhost/api");
		request.set_body("hello body");
		let raw = encode_request(&request, Default::default()).unwrap();
		let raw_str = String::from_utf8(raw.clone()).unwrap();
		raw_str.as_str().xpect_contains("POST /api HTTP/1.1");
		raw_str.as_str().xpect_contains("Content-Length: 10");
		raw_str.as_str().xpect_contains("hello body");

		let parsed = parse_http_request(&raw).unwrap();
		parsed.method().xpect_eq(HttpMethod::Post);
	}

	#[cfg(feature = "std")]
	#[beet_core::test]
	fn encode_rejects_streaming_body() {
		let stream = futures_lite::stream::once(Ok(bytes::Bytes::from("x")));
		let mut request = Request::post("http://localhost/api");
		request.body = Body::stream(stream);
		encode_request(&request, Default::default()).xpect_err();
	}

	// -- parse_response --

	#[beet_core::test]
	fn parse_ok_response() {
		let raw = b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\nhello";
		let response = parse_response(raw).unwrap();
		response.status().as_u16().xpect_eq(200);
		let body = response.body.try_into_bytes().unwrap();
		core::str::from_utf8(&body).unwrap().xpect_eq("hello");
	}

	#[beet_core::test]
	fn parse_response_whole_or_not_at_all() {
		let body = |raw: &str| {
			parse_response(format!("HTTP/1.1 200 OK\r\n{raw}").as_bytes())
				.map(|response| response.body.try_into_bytes().unwrap())
		};
		body("Content-Length: 5\r\n\r\nhello")
			.unwrap()
			.xpect_eq("hello");
		body("Transfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n")
			.unwrap()
			.xpect_eq("hello");
		body("Content-Length: 9\r\n\r\nhello").unwrap_err();
		body("Transfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n").unwrap_err();
		// the answer to a `HEAD`
		body("Content-Length: 9\r\n\r\n")
			.unwrap()
			.is_empty()
			.xpect_true();
	}

	#[beet_core::test]
	fn parse_response_no_body() {
		let raw = b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n";
		let response = parse_response(raw).unwrap();
		response.status().as_u16().xpect_eq(404);
	}

	#[beet_core::test]
	fn parse_response_empty_returns_error() { parse_response(b"").xpect_err(); }

	// -- serialize_http_response --

	#[beet_core::test]
	async fn serialize_ok_response() {
		let response = Response::ok_body("hello", MediaType::Text);
		let raw = serialize_http_response(response).await.unwrap();
		let raw_str = String::from_utf8(raw).unwrap();
		raw_str.as_str().xpect_contains("HTTP/1.1 200 OK");
		raw_str.as_str().xpect_contains("content-length: 5");
		raw_str.as_str().xpect_contains("hello");
	}

	#[beet_core::test]
	async fn serialize_empty_response() {
		let response = Response::ok();
		let raw = serialize_http_response(response).await.unwrap();
		let raw_str = String::from_utf8(raw).unwrap();
		raw_str.as_str().xpect_contains("HTTP/1.1 200 OK");
		raw_str.as_str().xpect_contains("content-length: 0");
	}

	// -- websocket upgrade --

	/// Headers carrying a valid upgrade request, with the RFC 6455 example key.
	fn upgrade_headers() -> HeaderMap {
		let mut headers = HeaderMap::new();
		headers.set_raw("upgrade", "websocket");
		headers.set_raw("connection", "Upgrade");
		headers.set_raw("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==");
		headers
	}

	#[beet_core::test]
	fn detects_upgrade_headers() {
		is_websocket_upgrade(&upgrade_headers()).xpect_true();
	}

	#[beet_core::test]
	fn detects_upgrade_case_insensitively_with_extra_tokens() {
		let mut headers = HeaderMap::new();
		// real browsers send a multi-token Connection and mixed casing
		headers.set_raw("upgrade", "WebSocket");
		headers.set_raw("connection", "keep-alive, Upgrade");
		is_websocket_upgrade(&headers).xpect_true();
	}

	#[beet_core::test]
	fn rejects_non_upgrade_headers() {
		let mut headers = HeaderMap::new();
		headers.set_raw("connection", "keep-alive");
		is_websocket_upgrade(&headers).xpect_false();
		is_websocket_upgrade(&HeaderMap::new()).xpect_false();
	}

	// RFC 6455 §1.3 worked example: key `dGhlIHNhbXBsZSBub25jZQ==` hashes to the
	// accept value `s3pPLMBiTxaQ9kYGzzhZRbK+xOo=`.
	#[cfg(all(feature = "tungstenite", not(target_arch = "wasm32")))]
	#[beet_core::test]
	fn computes_rfc_accept_key() {
		sec_websocket_accept("dGhlIHNhbXBsZSBub25jZQ==")
			.xpect_eq("s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
	}

	#[cfg(all(feature = "tungstenite", not(target_arch = "wasm32")))]
	#[beet_core::test]
	fn upgrade_lowers_to_101_handshake() {
		let upgrade = WebSocketUpgrade::new(&upgrade_headers());
		upgrade.is_valid().xpect_true();
		let response = upgrade.into_response();
		response.status().xpect_eq(StatusCode::SWITCHING_PROTOCOLS);
		response
			.headers()
			.first_raw("sec-websocket-accept")
			.unwrap()
			.xpect_eq("s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
		is_websocket_response(&response).xpect_true();
	}

	#[cfg(all(feature = "tungstenite", not(target_arch = "wasm32")))]
	#[beet_core::test]
	fn invalid_upgrade_lowers_to_400() {
		// no `Sec-WebSocket-Key`: not a valid handshake
		let mut headers = HeaderMap::new();
		headers.set_raw("upgrade", "websocket");
		headers.set_raw("connection", "Upgrade");
		let upgrade = WebSocketUpgrade::new(&headers);
		upgrade.is_valid().xpect_false();
		upgrade
			.into_response()
			.status()
			.xpect_eq(StatusCode::BAD_REQUEST);
	}

	// -- http-crate helpers --

	#[cfg(feature = "http")]
	#[beet_core::test]
	fn has_body_with_content_length() {
		let parts = http::Request::builder()
			.method(http::Method::POST)
			.uri("/test")
			.header("content-length", "5")
			.body(())
			.unwrap()
			.into_parts()
			.0;

		has_body(&parts).xpect_true();
	}

	#[cfg(feature = "http")]
	#[beet_core::test]
	fn has_body_without_headers() {
		let parts = http::Request::builder()
			.method(http::Method::GET)
			.uri("/test")
			.body(())
			.unwrap()
			.into_parts()
			.0;

		has_body(&parts).xpect_false();
	}

	#[cfg(feature = "http")]
	#[beet_core::test]
	fn has_body_with_chunked_encoding() {
		let parts = http::Request::builder()
			.method(http::Method::POST)
			.uri("/test")
			.header("transfer-encoding", "chunked")
			.body(())
			.unwrap()
			.into_parts()
			.0;

		has_body(&parts).xpect_true();
	}

	#[cfg(feature = "http")]
	#[beet_core::test]
	fn version_conversions() {
		version_str(http::Version::HTTP_11).xpect_eq("1.1");
		version_str(http::Version::HTTP_2).xpect_eq("2");
		parse_version("1.1").xpect_eq(http::Version::HTTP_11);
		parse_version("2").xpect_eq(http::Version::HTTP_2);
	}
}
