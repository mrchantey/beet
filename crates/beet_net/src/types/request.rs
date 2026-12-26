//! Generic request type for routing.
//!
//! The [`Request`] type abstracts over different transport mechanisms,
//! allowing the same routing infrastructure to handle HTTP requests,
//! CLI commands, and REPL input.
//!
//! # Example
//!
//! ```
//! # use beet_core::prelude::*;
//! # use beet_net::prelude::*;
//! // Create an HTTP-style request
//! let request = Request::get("/api/users?limit=10");
//! assert_eq!(request.path(), &["api", "users"]);
//! assert_eq!(request.get_param("limit"), Some("10"));
//!
//! // Create from CLI args
//! let cli = CliArgs::parse("users list --limit=10");
//! let request = Request::from(cli);
//! assert_eq!(request.path(), &["users", "list"]);
//! ```
#[cfg(feature = "http")]
use super::http_ext;
use super::*;
use beet_core::prelude::*;
#[cfg(any(feature = "http", test))]
use bytes::Bytes;

/// A generalized request type that can represent HTTP requests, CLI commands,
/// or other request-response patterns.
///
/// This is a [`Component`] that is added to route entities before processing.
/// It contains both the request metadata ([`RequestParts`]) and the body.
///
/// # Deref
///
/// `Request` implements `Deref<Target = RequestParts>`, so all methods on
/// [`RequestParts`] are available directly:
///
/// ```
/// # use beet_net::prelude::*;
/// let request = Request::get("/api/users?limit=10");
/// assert_eq!(request.method(), &HttpMethod::Get);
/// assert_eq!(request.path(), &["api", "users"]);
/// ```
///
/// Reflected but for its body and extensions, so a binding reads its parts.
#[derive(Debug, Default, Component, Get, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = on_add)]
pub struct Request {
	/// The request metadata, including method, path, headers, etc.
	parts: RequestParts,
	/// The request body, which may be bytes or a stream.
	#[reflect(ignore)]
	pub body: Body,
	/// Whether the client follows a `3xx` itself, [`Redirects::Follow`] by
	/// default. Ignored by a server, which never follows anything.
	pub redirects: Redirects,
	/// Which certificates the client accepts from the peer,
	/// [`PeerTrust::PublicRoots`] by default. Ignored by a server.
	pub trust: PeerTrust,
	/// The most of an answer the client takes, all of it by default. Ignored
	/// by a server.
	pub bounds: Option<AnswerBounds>,
	/// What the handlers it threads through carry to the next, never sent.
	#[reflect(ignore)]
	pub extensions: Extensions,
}

/// Whether a client follows a `3xx` itself, and how far.
///
/// Following is the default and is what almost every caller wants. A caller
/// takes [`Self::None`] when it has to see the hops, because a client cannot
/// know which headers are safe to resend across one and so drops them: ureq
/// removes `cookie` on every redirect, same-host included, which silently
/// un-authenticates a session the caller carried. Carrying credentials across
/// a hop is the caller's business; the transport only needs to get out of the
/// way.
///
/// ```no_run
/// # use beet_net::prelude::*;
/// # async fn demo() -> beet_core::prelude::Result {
/// let response = Request::get("https://example.com/download")
/// 	.with_redirects(Redirects::None)
/// 	.send()
/// 	.await?;
/// let next = response.headers().first_raw("location");
/// # let _ = next;
/// # Ok(())
/// # }
/// ```
///
/// On wasm the browser owns the redirect: [`Self::None`] asks `fetch` for a
/// manual redirect, which answers an opaque response with no `location`
/// header, so a caller that must read the hop cannot run there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Reflect)]
#[reflect(Debug, PartialEq, Hash, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Redirects {
	/// Follow up to this many hops.
	Follow(u32),
	/// Answer the `3xx` itself, `location` header and all.
	None,
}

impl Default for Redirects {
	fn default() -> Self { Self::Follow(Self::DEFAULT_MAX) }
}

impl Redirects {
	/// What every client this wraps already defaults to.
	pub const DEFAULT_MAX: u32 = 10;

	/// The hop budget, zero when not following.
	pub fn max(&self) -> u32 {
		match self {
			Self::Follow(max) => *max,
			Self::None => 0,
		}
	}

	/// Whether a `3xx` is answered to the caller rather than followed.
	pub fn is_none(&self) -> bool { *self == Self::None }
}

/// The most of an answer a client takes, for a request to someone it does not
/// trust: past either the request fails, no more read and nothing left
/// waiting. An answer within them arrives whole, never as a stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Reflect)]
#[reflect(Debug, PartialEq, Hash)]
pub struct AnswerBounds {
	/// The bytes of its body.
	pub max_bytes: usize,
	/// The time from sending to the last byte.
	pub timeout: Duration,
}

fn on_add(mut world: DeferredWorld, cx: HookContext) {
	let parts = world
		.entity(cx.entity)
		.get::<Request>()
		.unwrap()
		.parts
		.clone();
	world
		.commands()
		.entity(cx.entity)
		.insert(RequestMeta::new(parts));
}

impl core::ops::Deref for Request {
	type Target = RequestParts;
	fn deref(&self) -> &Self::Target { &self.parts }
}

impl core::ops::DerefMut for Request {
	fn deref_mut(&mut self) -> &mut Self::Target { &mut self.parts }
}

/// Cloned from the [`Request`] when its added, allowing the [`Request`]
/// to be consumed and for these parts to still be accessible.
/// This component should not be removed.
#[derive(Debug, Clone, Component, Get)]
pub struct RequestMeta {
	/// The request metadata, including method, path, headers, etc.
	parts: RequestParts,
	/// Note this is taken the moment the request is inserted. It does not account
	/// for the approx 70us overhead created by using bevy at all.
	started: Instant,
}

impl RequestMeta {
	/// Creates a new [`RequestMeta`] with the given parts and current timestamp.
	pub fn new(parts: RequestParts) -> Self {
		Self {
			parts,
			started: Instant::now(),
		}
	}

	/// Returns the HTTP method of the request.
	pub fn method(&self) -> HttpMethod { *self.parts.method() }

	/// Returns a reference to the request parts
	pub fn request_parts(&self) -> &RequestParts { &self.parts }
}

impl core::ops::Deref for RequestMeta {
	type Target = RequestParts;
	fn deref(&self) -> &Self::Target { &self.parts }
}

impl Request {
	/// The url's path segments, as [`RequestParts::path`], named here so
	/// it reads past the reflected [`GetPath::path`].
	pub fn path(&self) -> &Vec<SmolStr> { self.parts.path() }

	/// Creates a new request with the given method and URL.
	///
	/// Accepts anything that converts [`Into<Url>`], including
	/// `&str`, `String`, and a pre-parsed [`Url`].
	pub fn new(method: HttpMethod, url: impl Into<Url>) -> Self {
		Self {
			parts: RequestParts::new(method, url),
			body: default(),
			redirects: default(),
			trust: default(),
			bounds: None,
			extensions: default(),
		}
	}

	/// Creates a request from parts and body
	pub fn from_parts(parts: RequestParts, body: Body) -> Self {
		Self {
			parts,
			body,
			redirects: default(),
			trust: default(),
			bounds: None,
			extensions: default(),
		}
	}

	/// Sets the most of an answer the client takes.
	pub fn with_bounds(
		mut self,
		bounds: impl Into<Option<AnswerBounds>>,
	) -> Self {
		self.bounds = bounds.into();
		self
	}

	/// Sets whether the client follows a `3xx` itself.
	pub fn with_redirects(mut self, redirects: Redirects) -> Self {
		self.redirects = redirects;
		self
	}

	/// Sets which certificates the client accepts from the peer.
	pub fn with_trust(mut self, trust: PeerTrust) -> Self {
		self.trust = trust;
		self
	}

	/// Creates a GET request for the given URL.
	pub fn get(url: impl Into<Url>) -> Self { Self::new(HttpMethod::Get, url) }

	/// Creates a POST request for the given URL.
	pub fn post(url: impl Into<Url>) -> Self {
		Self::new(HttpMethod::Post, url)
	}

	/// Creates a PUT request for the given URL.
	pub fn put(url: impl Into<Url>) -> Self { Self::new(HttpMethod::Put, url) }

	/// Creates a DELETE request for the given URL.
	pub fn delete(url: impl Into<Url>) -> Self {
		Self::new(HttpMethod::Delete, url)
	}

	/// Creates a PATCH request for the given URL.
	pub fn patch(url: impl Into<Url>) -> Self {
		Self::new(HttpMethod::Patch, url)
	}

	/// Creates a HEAD request for the given URL.
	pub fn head(url: impl Into<Url>) -> Self {
		Self::new(HttpMethod::Head, url)
	}

	/// Creates an OPTIONS request for the given URL.
	pub fn options(url: impl Into<Url>) -> Self {
		Self::new(HttpMethod::Options, url)
	}

	/// Sets the HTTP method
	pub fn with_method(mut self, method: HttpMethod) -> Self {
		self.parts = self.parts.with_method(method);
		self
	}
	/// Adds a header
	pub fn with_header<H: Header>(
		mut self,
		value: impl Into<H::Value>,
	) -> Self {
		self.headers.set::<H>(value);
		self
	}

	/// Adds a header
	pub fn with_header_raw(mut self, key: &str, value: &str) -> Self {
		self.headers.set_raw(key, value);
		self
	}

	/// Sets the request body, an owned buffer moving in without a copy.
	pub fn with_body(mut self, body: impl Into<Body>) -> Self {
		self.body = body.into();
		self
	}

	/// Sets the request body from a stream
	pub fn with_body_stream(
		mut self,
		stream: impl 'static + MaybeSendStream,
	) -> Self {
		self.body = Body::stream(stream);
		self
	}

	/// Creates a POST request with a JSON-serialized body and `content-type` header.
	///
	/// ```
	/// # use beet_net::prelude::*;
	/// # use beet_net::headers;
	/// # use beet_core::prelude::*;
	/// let request = Request::with_json("/api/users", &value!({"name": "Ada"})).unwrap();
	/// let media_type = request.headers.get::<headers::ContentType>().unwrap().unwrap();
	/// assert_eq!(media_type, MediaType::Json);
	/// ```
	#[cfg(feature = "json")]
	pub fn with_json<T: serde::Serialize>(
		url: impl Into<Url>,
		value: &T,
	) -> Result<Self> {
		let body = Body::from_json(value)?;
		let mut request =
			Self::from_parts(RequestParts::new(HttpMethod::Post, url), body);
		request.headers.set_content_type(MediaType::Json);
		request.xok()
	}

	/// Creates a POST request with a raw JSON string body and `content-type` header.
	///
	/// ```
	/// # use beet_net::prelude::*;
	/// # use beet_net::headers;
	/// let request = Request::with_json_str("/api/users", r#"{"name":"Ada"}"#);
	/// let media_type = request.headers.get::<headers::ContentType>().unwrap().unwrap();
	/// assert_eq!(media_type, MediaType::Json);
	/// ```
	#[cfg(feature = "json")]
	pub fn with_json_str(url: impl Into<Url>, json: impl AsRef<str>) -> Self {
		let mut request = Self::post(url).with_body(json.as_ref().as_bytes());
		request.headers.set_content_type(MediaType::Json);
		request
	}

	/// Creates a POST request with a [`MediaBytes`] body and appropriate `content-type` header.
	pub fn with_media(url: impl Into<Url>, bytes: MediaBytes) -> Self {
		let (media_type, bytes) = bytes.take();
		let mut request = Self::post(url).with_body(bytes);
		request.headers.set_content_type(media_type);
		request
	}

	/// Sets a JSON body and content-type header on an existing request.
	#[cfg(feature = "json")]
	pub fn with_json_body<T: serde::Serialize>(self, body: &T) -> Result<Self> {
		self.with_body(Body::from_json(body)?)
			.with_content_type(MediaType::Json)
			.xok()
	}

	/// Mutably sets the request body, an owned buffer moving in without a
	/// copy.
	pub fn set_body(&mut self, body: impl Into<Body>) -> &mut Self {
		self.body = body.into();
		self
	}

	/// Deserializes the request body using the format indicated by
	/// the `content-type` header, defaulting to JSON.
	///
	/// ```ignore
	/// # use beet_net::prelude::*;
	/// # async {
	/// let request = Request::with_json("/test", &42u32).unwrap();
	/// let value: u32 = request.deserialize().await.unwrap();
	/// assert_eq!(value, 42);
	/// # };
	/// ```
	#[cfg(feature = "serde")]
	pub async fn deserialize<T: serde::de::DeserializeOwned>(
		self,
	) -> Result<T> {
		let media_type = self
			.headers
			.get::<header::ContentType>()
			.and_then(|res| res.ok())
			.unwrap_or(MediaType::Json);
		self.body.into_media_type(media_type).await
	}

	/// Deserializes the request body using the format indicated by
	/// the `content-type` header, blocking the current thread.
	///
	/// ```ignore
	/// # use beet_net::prelude::*;
	/// let request = Request::with_json("/test", &42u32).unwrap();
	/// let value: u32 = request.deserialize_blocking().unwrap();
	/// assert_eq!(value, 42);
	/// ```
	#[cfg(all(feature = "serde", feature = "std"))]
	pub fn deserialize_blocking<T: serde::de::DeserializeOwned>(
		self,
	) -> Result<T> {
		async_ext::block_on(self.deserialize())
	}

	/// Shorthand for an `Authorization: Bearer <token>` header
	pub fn with_auth_bearer(self, token: &str) -> Self {
		let mut this = self;
		this.headers
			.set::<header::Authorization>(header::Authorization::bearer(token));
		this
	}

	/// Sets the `Authorization` header to an already-composed value, for a
	/// scheme with no dedicated constructor here. Nothing is encoded: a `Basic`
	/// caller passes `Basic <base64 of user:password>`.
	pub fn with_auth_raw(self, value: &str) -> Self {
		let mut this = self;
		this.headers.set::<header::Authorization>(
			header::Authorization::Other(value.to_string()),
		);
		this
	}

	/// Sets the content type header.
	pub fn with_content_type(self, content_type: MediaType) -> Self {
		let mut this = self;
		this.headers.set_content_type(content_type);
		this
	}

	/// Sets the `Accept` header to the given media type.
	pub fn with_accept(mut self, media_type: MediaType) -> Self {
		self.headers.set::<header::Accept>(vec![media_type]);
		self
	}

	/// Sets the `User-Agent` header.
	pub fn with_user_agent(mut self, agent: impl Into<String>) -> Self {
		self.headers.set::<header::UserAgent>(agent.into());
		self
	}

	/// Appends `key=value`.
	pub fn with_param(mut self, key: &str, value: &str) -> Self {
		self.parts.insert_param(key, value);
		self
	}

	/// Captures `path` under `name`, as a route's `:name` or `*name`
	/// pattern does when it matches: how a test calls a verb the way the
	/// router does.
	pub fn with_capture(mut self, name: &str, path: &str) -> Self {
		let mut captures = self.parts.captures().clone();
		captures.push(name, path.split('/').map(SmolStr::new));
		self.parts.set_captures(captures);
		self
	}

	/// Appends the bare `key`, a flag.
	pub fn with_flag(mut self, key: &str) -> Self {
		self.parts.insert_flag(key);
		self
	}

	/// Replaces every occurrence of `key` with `key=value`: a value minted
	/// for the request, which no earlier caller value may shadow.
	pub fn set_param(mut self, key: &str, value: &str) -> Self {
		self.parts.set_param(key, value);
		self
	}

	/// Appends every occurrence of the encoded `query`, read by the one query
	/// parser ([`RequestParams::parse_query`]).
	pub fn with_query_string(mut self, query: &str) -> Self {
		self.parts
			.params_mut()
			.extend(RequestParams::parse_query(query));
		self
	}

	/// The most bytes a form's body may hold ([`Self::read_form`]).
	pub const FORM_MAX: usize = 64 * 1024;

	/// A posted urlencoded form's fields appended to the request's params, so
	/// a route reads a `<form method="post">` as it reads a link's query, its
	/// body kept for a handler reading the form itself, ie OAuth's. Any other
	/// request is answered back unchanged.
	///
	/// ```
	/// # use beet_net::prelude::*;
	/// # use beet_core::prelude::*;
	/// # async_ext::block_on(async {
	/// let request = Request::post("/answer?plan=chat")
	/// 	.with_content_type(MediaType::FormUrlEncoded)
	/// 	.with_body("option=1b&note=and+rename+it")
	/// 	.read_form()
	/// 	.await
	/// 	.unwrap();
	/// request.params().get("note").xpect_eq(Some("and rename it"));
	/// request.params().get("plan").xpect_eq(Some("chat"));
	/// request
	/// 	.into_parts()
	/// 	.1
	/// 	.into_string()
	/// 	.await
	/// 	.unwrap()
	/// 	.xpect_eq("option=1b&note=and+rename+it");
	/// # });
	/// ```
	///
	/// ## Errors
	///
	/// Errors with a `413` [`HttpError`] for a form past [`Self::FORM_MAX`]
	/// bytes, and a `400` for one that is not UTF-8.
	pub async fn read_form(mut self) -> Result<Self> {
		let is_form = *self.parts.method() == HttpMethod::Post
			&& self
				.headers()
				.get::<header::ContentType>()
				.and_then(Result::ok)
				== Some(MediaType::FormUrlEncoded);
		if !is_form {
			return Ok(self);
		}
		let bytes = core::mem::take(&mut self.body)
			.into_bytes_within(Self::FORM_MAX)
			.await?;
		let query = core::str::from_utf8(&bytes).map_err(|err| {
			HttpError::bad_request(format!("the form is not UTF-8: {err}"))
		})?;
		self.parts
			.params_mut()
			.extend(RequestParams::parse_query(query));
		self.body = Body::Bytes(bytes);
		Ok(self)
	}

	/// Returns a reference to the request parts
	pub fn request_parts(&self) -> &RequestParts { &self.parts }

	/// Returns a mutable reference to the request parts
	pub fn request_parts_mut(&mut self) -> &mut RequestParts { &mut self.parts }

	/// Consumes the request and returns the parts and body, dropping its
	/// [`Extensions`].
	pub fn into_parts(self) -> (RequestParts, Body) { (self.parts, self.body) }

	/// Creates a request from an http::Request
	///
	/// ## Errors
	/// Errors where its method is no [`HttpMethod`].
	#[cfg(feature = "http")]
	pub fn from_http<T: Into<Bytes>>(
		request: http::Request<T>,
	) -> Result<Self> {
		let (http_parts, body) = request.into_parts();
		let has_body = http_ext::has_body(&http_parts);
		let parts = RequestParts::try_from(http_parts)?;
		let body = if has_body {
			Bytes::from(body.into()).into()
		} else {
			default()
		};
		Ok(Self {
			parts,
			body,
			redirects: default(),
			trust: default(),
			bounds: None,
			extensions: default(),
		})
	}

	/// Creates a request from CLI arguments.
	///
	/// A `--body=<value>` argument is lifted out of the params and set as the
	/// request body with a JSON `content-type`, mirroring an HTTP request
	/// carrying a payload. A request has one body, so more than one `--body`
	/// is lifted out not at all, and the router refuses the request naming
	/// them ([`ParamsPattern::refusal`]).
	///
	/// no_std-clean (the boot verbs build a request from argv on every platform):
	/// `CliArgs` and its `RequestParts` conversion need no std.
	pub fn from_cli_args(mut args: CliArgs) -> Self {
		let body = match args.params.inputs(ParamsPattern::BODY).count() {
			1 => args.params.get(ParamsPattern::BODY).map(SmolStr::from),
			_ => None,
		};
		if body.is_some() {
			args.params.remove(ParamsPattern::BODY);
		}
		let request = Self {
			parts: RequestParts::from(args),
			body: default(),
			redirects: default(),
			trust: default(),
			bounds: None,
			extensions: default(),
		};
		match body {
			Some(body) => request
				.with_body(body.as_bytes())
				.with_content_type(MediaType::Json),
			None => request,
		}
	}

	/// Creates a request by parsing a CLI-style string.
	pub fn from_cli_str(args: &str) -> Self {
		Self::from_cli_args(CliArgs::parse(args))
	}

	/// Converts this request into an http::Request
	#[cfg(feature = "http")]
	pub async fn into_http_request(self) -> Result<http::Request<Bytes>> {
		let bytes = self.body.into_bytes().await?;
		let http_parts: http::request::Parts = self.parts.try_into()?;
		Ok(http::Request::from_parts(http_parts, bytes))
	}

	/// Creates a response that mirrors this request's headers and body,
	/// with a [`StatusCode::OK`]
	pub fn mirror(self) -> Response {
		let mut res_parts = ResponseParts::ok();
		res_parts.headers = self.parts.headers().clone();
		Response::new(res_parts, self.body)
	}

	/// Creates a response that mirrors this request's headers,
	/// with an empty body.
	pub fn mirror_parts(&self) -> Response {
		let mut res_parts = ResponseParts::ok();
		res_parts.headers = self.parts.headers().clone();
		Response::new(res_parts, default())
	}

	/// Converts the request body into [`MediaBytes`], consuming the request.
	///
	/// Uses the request's `content-type` header, defaulting to [`MediaType::Json`]
	/// when absent (so a typed route with no declared type deserializes as JSON).
	pub async fn into_media_bytes(self) -> Result<MediaBytes> {
		let content_type = self
			.headers
			.get::<header::ContentType>()
			.and_then(|res| res.ok())
			.or(Some(MediaType::Json));
		self.body.into_media_bytes(content_type).await
	}

	/// Converts the request body into a [`Value`], consuming the request.
	///
	/// A string or bytes per the `content-type` (or UTF-8 validity when none); see
	/// [`Body::into_value`].
	pub async fn into_value(self) -> Result<Value> {
		let content_type = self
			.headers
			.get::<header::ContentType>()
			.and_then(|res| res.ok());
		self.body.into_value(content_type).await
	}
}

impl From<&str> for Request {
	fn from(path: &str) -> Self { Request::get(path) }
}

impl From<CliArgs> for Request {
	fn from(args: CliArgs) -> Self { Self::from_cli_args(args) }
}

/// Types that can be extracted from a [`Request`], consuming its body.
///
/// Implement this trait for types that need access to the request body,
/// which may be a stream. For types that only need request metadata,
/// implement [`FromRequestMeta`] instead.
///
/// A failure answers as a route's own error does: an [`HttpError`] keeps its
/// status, and a [`ParamError`] reaches the router, which explains it as the
/// route's `--help` lists the param.
pub trait FromRequest<M>: Sized {
	/// Extracts the type from the request asynchronously.
	fn from_request(
		request: Request,
	) -> MaybeSendBoxedFuture<'static, Result<Self>>;

	/// The params the extraction reads, which a route converting its input
	/// through this declares. Nothing by default.
	fn params() -> ParamsDeclaration { ParamsDeclaration::empty::<Self>() }
}

/// The request an action input carries, for the `#[action]` macro to read
/// params through whatever shape the input takes.
pub trait RequestPartsRef {
	/// The request parts.
	fn request_parts(&self) -> &RequestParts;
}

impl RequestPartsRef for RequestParts {
	fn request_parts(&self) -> &RequestParts { self }
}

impl RequestPartsRef for Request {
	fn request_parts(&self) -> &RequestParts { Request::request_parts(self) }
}

#[cfg(feature = "action")]
impl RequestPartsRef
	for (Request, beet_action::prelude::Next<Request, Response>)
{
	fn request_parts(&self) -> &RequestParts { self.0.request_parts() }
}

#[cfg(feature = "action")]
impl RequestPartsRef
	for (
		RequestParts,
		beet_action::prelude::Next<RequestParts, Response>,
	)
{
	fn request_parts(&self) -> &RequestParts { &self.0 }
}

/// Marker type for [`FromRequest`] implementations via [`serde::de::DeserializeOwned`].
/// This type also matches primitives: `(), String, u32 etc`
#[derive(TypePath)]
pub struct SerdeFromRequestMarker;
#[cfg(feature = "serde")]
impl<T> FromRequest<SerdeFromRequestMarker> for T
where
	T: serde::de::DeserializeOwned + Send + 'static,
{
	fn from_request(
		request: Request,
	) -> MaybeSendBoxedFuture<'static, Result<Self>> {
		Box::pin(async move { request.into_media_bytes().await?.deserialize() })
	}
}

impl FromRequest<Self> for Request {
	fn from_request(
		request: Request,
	) -> MaybeSendBoxedFuture<'static, Result<Self>> {
		Box::pin(async move { Ok(request) })
	}
}

impl FromRequest<Self> for RequestParts {
	fn from_request(
		request: Request,
	) -> MaybeSendBoxedFuture<'static, Result<Self>> {
		Box::pin(async move { Ok(request.parts) })
	}
}

/// Marker for the [`FromRequest`] impl shaping a request into a script `input`.
///
/// Distinct from [`SerdeFromRequestMarker`], which would deserialize the *body*
/// into a [`Value`]: a script wants the whole request, so it selects this one.
#[derive(TypePath)]
pub struct ScriptInputMarker;

/// The request as a script's `input`: a `{ path, params, occurrences, body }`
/// [`Value`] map. `params` groups each key's values in order, the first
/// occurrence of each key first, a bare key an empty list, and
/// `occurrences` is every one in request order as a `[key, value]` pair: a
/// text its string, a JSON input its value, a bare key `true` and a removal
/// `null`.
///
/// The body is awaited and bound at `input.body` via [`Request::into_value`], as
/// a string or bytes per its `content-type` (a text media type is a string,
/// otherwise bytes; with no `content-type` the bytes are a string if valid
/// UTF-8, else bytes).
impl FromRequest<ScriptInputMarker> for Value {
	fn from_request(
		request: Request,
	) -> MaybeSendBoxedFuture<'static, Result<Self>> {
		Box::pin(async move {
			let path = request
				.path_string()
				.split('/')
				.filter(|segment| !segment.is_empty())
				.map(Value::str)
				.xmap(Value::new_list);
			let (params, occurrences) =
				ScriptInputMarker::script_params(request.params());
			// consumes the request, awaiting and decoding the body; path/params
			// are already owned above, so the borrow is released before this.
			let body = request.into_value().await?;
			let mut input = Map::default();
			input.insert("path", path);
			input.insert("params", Value::Map(params));
			input.insert("occurrences", occurrences);
			input.insert("body", body);
			Ok(Value::Map(input))
		})
	}

	/// The script reads whichever params it likes, so it takes any.
	fn params() -> ParamsDeclaration {
		ParamsDeclaration::new::<Self, AnyParams>()
	}
}

impl ScriptInputMarker {
	/// A script's `params` and `occurrences`, see the [`FromRequest`] impl
	/// this marker selects.
	fn script_params(params: &RequestParams) -> (Map, Value) {
		let value = |input: &ParamInput| match input {
			ParamInput::Text(text) => Value::Str(text.clone()),
			ParamInput::Json(json) => Value::parse_json(json)
				.unwrap_or_else(|_| Value::Str(json.clone())),
			ParamInput::Bare => Value::Bool(true),
			ParamInput::Remove => Value::Null,
		};
		let mut grouped = Map::default();
		for entry in params.iter() {
			let values = grouped
				.0
				.entry(entry.key.clone())
				.or_insert_with(Value::list);
			if let (Value::List(values), false) =
				(values, entry.input == ParamInput::Bare)
			{
				values.push(value(&entry.input));
			}
		}
		let occurrences = params
			.iter()
			.map(|entry| {
				Value::List(vec![
					Value::Str(entry.key.clone()),
					value(&entry.input),
				])
			})
			.collect::<Vec<_>>();
		(grouped, Value::List(occurrences))
	}
}

/// Types that can be extracted from request metadata without consuming the body.
///
/// Implement this trait for types that only need access to request headers,
/// path, query parameters, etc. For types that need the body, implement
/// [`FromRequest`] instead.
pub trait FromRequestMeta<M>: Sized {
	/// Extracts the type from the request metadata, failing as
	/// [`FromRequest::from_request`] does.
	fn from_request_meta(request: &RequestMeta) -> Result<Self>;

	/// The params the extraction reads, see [`FromRequest::params`].
	fn params() -> ParamsDeclaration { ParamsDeclaration::empty::<Self>() }
}

/// Marker type for [`FromRequest`] implementations via [`FromRequestMeta`].
#[derive(TypePath)]
pub struct FromRequestMetaMarker;

impl<T, M> FromRequest<(FromRequestMetaMarker, M)> for T
where
	T: FromRequestMeta<M>,
{
	fn from_request(
		request: Request,
	) -> MaybeSendBoxedFuture<'static, Result<Self>> {
		let meta = RequestMeta::new(request.parts);
		Box::pin(async move { T::from_request_meta(&meta) })
	}

	fn params() -> ParamsDeclaration { <T as FromRequestMeta<M>>::params() }
}

#[cfg(feature = "http")]
impl<T: Into<Bytes>> TryFrom<http::Request<T>> for Request {
	type Error = BevyError;
	fn try_from(request: http::Request<T>) -> Result<Self> {
		Self::from_http(request)
	}
}

#[cfg(test)]
mod test {
	use super::*;

	#[beet_core::test]
	fn request_get() {
		// basic smoke-test; header access goes through parts.headers
		let request = Request::get("/api/users");
		(*request.method()).xpect_eq(HttpMethod::Get);
		request
			.path()
			.xpect_eq(vec!["api".to_string(), "users".to_string()]);
	}

	#[beet_core::test]
	fn request_post() {
		let request = Request::post("/api/users");
		(*request.method()).xpect_eq(HttpMethod::Post);
	}

	#[beet_core::test]
	fn request_with_method() {
		let request =
			Request::get("/api/users").with_method(HttpMethod::Delete);
		(*request.method()).xpect_eq(HttpMethod::Delete);
	}

	#[beet_core::test]
	fn request_with_body() {
		let request = Request::post("/api/users").with_body(b"hello");
		request
			.body
			.bytes_eq(&Body::Bytes(Bytes::from("hello")))
			.xpect_true();
	}

	#[beet_core::test]
	fn request_deref_to_parts() {
		let request = Request::get("/api/users");
		// Should be able to call Parts methods via Deref
		request.path().len().xpect_eq(2);
		request.path_string().xpect_eq("/api/users");
		request.scheme().clone().xpect_eq(Scheme::None);
	}

	#[beet_core::test]
	fn request_from_cli_args() {
		let cli = CliArgs::parse("users list --limit=10");
		let request = Request::from(cli);

		(*request.method()).xpect_eq(HttpMethod::Get);
		request.scheme().clone().xpect_eq(Scheme::None);
		request
			.path()
			.xpect_eq(vec!["users".to_string(), "list".to_string()]);
		request.get_param("limit").unwrap().xpect_eq("10");
	}

	#[beet_core::test]
	fn from_cli_args_body() {
		// a shell would single-quote the json, preserving its inner quotes
		let request =
			Request::from_cli_str(r#"create --body='{"done":false}'"#);

		request.path_string().xpect_eq("/create");
		// the body arg is lifted out of the query params
		request.get_param("body").xpect_none();
		request
			.headers
			.get::<header::ContentType>()
			.unwrap()
			.unwrap()
			.xpect_eq(MediaType::Json);
		String::from_utf8(request.body.try_into_bytes().unwrap().to_vec())
			.unwrap()
			.xpect_eq(r#"{"done":false}"#);
	}

	#[beet_core::test]
	#[cfg(feature = "http")]
	fn request_from_http() {
		let http_request = http::Request::builder()
			.method(http::Method::POST)
			.uri("/api/users?page=1")
			.header("content-type", "application/json")
			.body(Bytes::from("{}"))
			.unwrap();

		let request = Request::from_http(http_request).unwrap();

		(*request.method()).xpect_eq(HttpMethod::Post);
		request
			.path()
			.xpect_eq(vec!["api".to_string(), "users".to_string()]);
		request.get_param("page").unwrap().xpect_eq("1");
	}

	#[beet_core::test]
	fn request_with_query_param() {
		let request = Request::get("/api/users")
			.with_param("limit", "10")
			.with_param("offset", "20");

		request.get_param("limit").unwrap().xpect_eq("10");
		request.get_param("offset").unwrap().xpect_eq("20");
	}

	/// A query string is read by the one query parser: decoded, a bare key
	/// kept, order kept.
	#[beet_core::test]
	fn with_query_string_decodes() {
		let request =
			Request::get("/").with_query_string("q=a+b&r=a%2Bb&flag&s=%C3%A9");
		request.get_param("q").xpect_eq(Some("a b"));
		request.get_param("r").xpect_eq(Some("a+b"));
		request.get_param("s").xpect_eq(Some("é"));
		request
			.params()
			.last("flag")
			.xpect_eq(Some(&ParamInput::Bare));
		request
			.url()
			.query_string()
			.xpect_eq("q=a%20b&r=a%2Bb&flag&s=%C3%A9");
	}

	/// The argv a request came from comes back from it, order exact.
	#[beet_core::test]
	fn cli_args_round_trip_in_order() {
		let argv = "deploy --zz:= --yy --xx= --bb=2 -a=1 -- tail --x";
		Request::from_cli_str(argv)
			.request_parts()
			.to_cli_args()
			.into_args()
			.join(" ")
			.xpect_eq(argv);
	}

	/// More than one `--body` is lifted out not at all, left for the router
	/// to refuse.
	#[beet_core::test]
	fn a_second_body_is_not_lifted() {
		Request::from_cli_str("x --body=1")
			.get_param("body")
			.xpect_none();
		Request::from_cli_str("x --body=1 --body=2")
			.params()
			.get_all("body")
			.xpect_eq(vec!["1", "2"]);
	}

	#[beet_core::test]
	fn request_from_str() {
		let request: Request = "/api/users".into();
		(*request.method()).xpect_eq(HttpMethod::Get);
		request.path_string().xpect_eq("/api/users");
	}

	#[beet_core::test]
	fn request_into_parts() {
		let request = Request::post("/api/users").with_body(b"data");
		let (parts, body) = request.into_parts();

		(*parts.method()).xpect_eq(HttpMethod::Post);
		body.bytes_eq(&Body::Bytes(Bytes::from("data")))
			.xpect_true();
	}

	#[cfg(feature = "json")]
	#[beet_core::test]
	fn request_with_json() {
		// headers accessed directly on parts.headers
		use serde::Deserialize;
		use serde::Serialize;

		#[derive(Debug, PartialEq, Serialize, Deserialize)]
		struct Payload {
			name: String,
		}

		let payload = Payload { name: "Ada".into() };
		let request = Request::with_json("/api/users", &payload).unwrap();

		(*request.method()).xpect_eq(HttpMethod::Post);
		request.path_string().xpect_eq("/api/users");
		request
			.headers
			.get::<header::ContentType>()
			.unwrap()
			.unwrap()
			.xpect_eq(MediaType::Json);

		let body_bytes = request.body.try_into_bytes().unwrap();
		let roundtrip: Payload =
			MediaType::Json.deserialize(&body_bytes).unwrap();
		roundtrip.xpect_eq(payload);
	}

	#[cfg(feature = "json")]
	#[beet_core::test]
	fn request_with_json_str() {
		let request = Request::with_json_str("/api/users", r#"{"name":"Ada"}"#);
		(*request.method()).xpect_eq(HttpMethod::Post);
		request
			.headers
			.get::<header::ContentType>()
			.unwrap()
			.unwrap()
			.xpect_eq(MediaType::Json);

		let body_bytes = request.body.try_into_bytes().unwrap();
		String::from_utf8(body_bytes.to_vec())
			.unwrap()
			.xpect_eq(r#"{"name":"Ada"}"#);
	}

	#[cfg(feature = "json")]
	#[beet_core::test]
	fn request_with_media() {
		let mb = MediaBytes::serialize(MediaType::Json, &42u32).unwrap();
		let request = Request::with_media("/api/data", mb);
		(*request.method()).xpect_eq(HttpMethod::Post);
		request
			.headers
			.get::<header::ContentType>()
			.unwrap()
			.unwrap()
			.xpect_eq(MediaType::Json);
	}
}
