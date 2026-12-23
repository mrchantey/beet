//! Generic request/response parts for routing.
//!
//! This module provides [`RequestParts`] and [`ResponseParts`] types
//! that abstract over different transport mechanisms (HTTP, CLI, etc.).
//!
//! These types allow the same routing infrastructure to handle:
//! - HTTP requests from a web server
//! - CLI commands parsed from arguments
//!
//! # Example
//!
//! ```
//! # use beet_core::prelude::*;
//! # use beet_net::prelude::*;
//! // From HTTP
//! let request = Request::get("/api/users?limit=10");
//! assert_eq!(request.path(), &["api", "users"]);
//! assert_eq!(request.get_param("limit"), Some("10"));
//! assert!(request.headers.get::<header::ContentType>().is_none());
//!
//! // From CLI: `myapp users list --limit=10`
//! let cli = CliArgs::parse("users list --limit=10");
//! let parts = RequestParts::from(cli);
//! assert_eq!(parts.path(), &["users", "list"]);
//! assert_eq!(parts.get_param("limit"), Some("10"));
//! ```

use super::*;
use beet_core::prelude::*;
use bevy::reflect::FromReflect;
use bevy::reflect::Typed;

/// The default HTTP version string.
const DEFAULT_HTTP_VERSION: &str = "1.1";

/// Internal header carrying the direct connection's peer address, set
/// server-side after parsing so a router middleware (eg analytics) can read the
/// client address a transport would otherwise discard. Analytics prefers a
/// proxy's `x-forwarded-for` when present, falling back to this.
#[cfg(feature = "std")]
pub(crate) const PEER_ADDR_HEADER: &str = "x-beet-peer-addr";

/// The default CLI version string.
const DEFAULT_CLI_VERSION: &str = "0.1.0";

/// Request-specific parts including HTTP method, URL, headers, and version.
///
/// # Example
///
/// ```
/// # use beet_net::prelude::*;
/// let parts = RequestParts::get("/api/users");
/// assert_eq!(parts.path(), &["api", "users"]);
/// assert_eq!(parts.method(), &HttpMethod::Get);
/// ```
///
/// Reflected but for the router's captures, so a binding reads it.
#[derive(Debug, Clone, PartialEq, Eq, Reflect)]
#[reflect(Debug, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct RequestParts {
	/// The HTTP method (GET, POST, etc.),
	///
	/// Note: body constraints may be enforced at the protocol level but they
	/// are not at the framework level, ie a GET request may have a body.
	method: HttpMethod,
	/// The URL components of the request.
	url: Url,
	/// HTTP headers or CLI environment variables.
	pub headers: HeaderMap,
	/// The HTTP version or CLI command version.
	version: SmolStr,
	/// What the matched route's path pattern captured, a source of its own
	/// beside the url's params, set by the router once a route matches.
	#[cfg_attr(feature = "serde", serde(skip))]
	#[reflect(ignore)]
	captures: PathCaptures,
	/// The path a forwarding route stripped before handing this request to
	/// the url space answering it, ie `/@beetmania.beet.org`, empty for none,
	/// so a page that url space renders roots its own urls under it.
	#[cfg_attr(feature = "serde", serde(skip))]
	mount: SmolStr,
	/// How the request reached this process.
	#[cfg_attr(feature = "serde", serde(skip))]
	arrived_by: ArrivedBy,
}

impl Default for RequestParts {
	fn default() -> Self {
		Self {
			method: HttpMethod::Get,
			url: Url::default(),
			headers: default(),
			version: SmolStr::new_static(DEFAULT_HTTP_VERSION),
			captures: default(),
			mount: default(),
			arrived_by: default(),
		}
	}
}

impl RequestParts {
	/// Creates a new `RequestParts` with the given method and URL.
	///
	/// Accepts anything that converts [`Into<Url>`], including
	/// `&str`, `String`, and a pre-parsed [`Url`].
	///
	/// The url is [rooted](Url::is_rooted) here whatever it arrived as: a
	/// request names a resource on a host, so there is no document for a
	/// relative reference to resolve against, and the wire form of a request
	/// target is absolute-path. So `Request::get("about")` and
	/// `Request::get("/about")` are the same request.
	pub fn new(method: HttpMethod, url: impl Into<Url>) -> Self {
		Self {
			method,
			url: url.into().with_rooted(true),
			headers: HeaderMap::default(),
			version: SmolStr::new_static(DEFAULT_HTTP_VERSION),
			captures: default(),
			mount: default(),
			arrived_by: default(),
		}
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

	/// How the request reached this process, [`ArrivedBy::InProcess`] unless
	/// a server or the command line read it.
	pub fn arrived_by(&self) -> ArrivedBy { self.arrived_by }

	/// Says how the request reached this process.
	pub fn with_arrived_by(mut self, arrived_by: ArrivedBy) -> Self {
		self.arrived_by = arrived_by;
		self
	}

	/// Says how the request reached this process, in place.
	pub fn set_arrived_by(&mut self, arrived_by: ArrivedBy) {
		self.arrived_by = arrived_by;
	}

	/// Returns the HTTP method.
	pub fn method(&self) -> &HttpMethod { &self.method }

	/// Sets the method.
	pub fn with_method(mut self, method: HttpMethod) -> Self {
		self.method = method;
		self
	}

	/// Returns the scheme.
	pub fn scheme(&self) -> &Scheme { self.url.scheme() }

	/// Returns the authority (host:port for HTTP).
	pub fn authority(&self) -> &str { self.url.authority().unwrap_or_default() }

	/// Returns the path segments.
	pub fn path(&self) -> &Vec<SmolStr> { self.url.path() }

	/// Returns the version string.
	pub fn version(&self) -> &str { &self.version }

	/// The url's params, in the order written.
	pub fn params(&self) -> &RequestParams { self.url.params() }

	/// The url's params, mutably.
	pub fn params_mut(&mut self) -> &mut RequestParams { self.url.params_mut() }

	/// Returns a mutable reference to the headers.
	pub fn headers_mut(&mut self) -> &mut HeaderMap { &mut self.headers }

	/// Appends the bare `key`, a flag, returning self for chaining.
	pub fn with_flag(mut self, key: impl Into<SmolStr>) -> Self {
		self.insert_flag(key);
		self
	}

	/// Appends `key=value`, returning self for chaining.
	pub fn with_param(
		mut self,
		key: impl Into<SmolStr>,
		value: impl Into<SmolStr>,
	) -> Self {
		self.insert_param(key, value);
		self
	}

	/// Appends the bare `key`, a flag.
	pub fn insert_flag(&mut self, key: impl Into<SmolStr>) {
		self.url.params_mut().push_bare(key);
	}

	/// Appends `key=value`.
	pub fn insert_param(
		&mut self,
		key: impl Into<SmolStr>,
		value: impl Into<SmolStr>,
	) {
		self.url.params_mut().push_text(key, value);
	}

	/// Replaces every occurrence of `key` with `key=value`: a value minted
	/// for the request, which no earlier caller value may shadow.
	pub fn set_param(
		&mut self,
		key: impl Into<SmolStr>,
		value: impl Into<SmolStr>,
	) {
		self.url
			.params_mut()
			.set(key, ParamInput::Text(value.into()));
	}

	/// Returns all headers.
	pub fn headers(&self) -> &HeaderMap { &self.headers }

	/// The text of the last occurrence of `key`, see [`RequestParams::get`].
	pub fn get_param(&self, key: &str) -> Option<&str> {
		self.url.get_param(key)
	}

	/// The texts of every occurrence of `key`, in order.
	pub fn get_params<'a>(&'a self, key: &'a str) -> Vec<&'a str> {
		self.url.params().get_all(key)
	}

	/// Whether any occurrence names `key` (useful for CLI flags).
	pub fn has_param(&self, key: &str) -> bool { self.url.has_param(key) }

	/// What the matched route's path pattern captured, ie the segments of
	/// `check/*entry`.
	pub fn captures(&self) -> &PathCaptures { &self.captures }

	/// Sets what the matched route's path pattern captured.
	pub fn set_captures(&mut self, captures: PathCaptures) {
		self.captures = captures;
	}

	/// The path a forwarding route stripped before handing this request to
	/// the url space answering it, ie `/@beetmania.beet.org`, empty for none.
	pub fn mount(&self) -> &str { &self.mount }

	/// Forward this request into the url space below `segment`, which its
	/// path no longer names: the mount grows by it, within any mount the
	/// request already carries.
	pub fn push_mount(&mut self, segment: &str) {
		self.mount = format!("{}/{segment}", self.mount).into();
	}

	/// The params this request carries, read into `T` through the contract
	/// its fields declare ([`ParamContract::of`]): the read behind an
	/// `#[action]`'s `#[param]` and [`Params`] arguments, which declare what
	/// they read in the same signature.
	///
	/// The captures apply first and the occurrences in order after them,
	/// each decoded by the schema at its path, defaults fill what is absent
	/// and every required param must be present. A param the caller got
	/// wrong is a [`ParamError`], answered `400`. The contract is
	/// [`ParamResolver`]'s.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_net::prelude::*;
	/// #[derive(Reflect)]
	/// struct Params {
	/// 	store: Option<StoreUri>,
	/// 	raw_only: bool,
	/// }
	/// let params = Request::from_cli_str("--store=s3://bucket --raw-only")
	/// 	.parse_params::<Params>()
	/// 	.unwrap();
	/// params.raw_only.xpect_true();
	/// params.store.unwrap().to_string().xpect_eq("s3://bucket");
	/// ```
	pub fn parse_params<T: FromReflect + Typed>(&self) -> Result<T> {
		ParamContract::of::<T>()?
			.resolver()
			.with_captures(&self.captures)
			.resolve(self.params())?
			.into_reflect()
	}

	/// The params this request carries written over `base`, leaving every
	/// param they do not name as `base` holds it: the read for a
	/// markup-authored preset that request params override, see
	/// [`ParamResolver::apply`].
	pub fn apply_params<T: Reflect + FromReflect + Typed>(
		&self,
		base: &mut T,
	) -> Result {
		ParamContract::of::<T>()?
			.resolver()
			.with_captures(&self.captures)
			.apply(self.params(), base)
	}

	/// Check if this request indicates a body is present based on headers.
	pub fn has_body(&self) -> bool {
		self.headers
			.get::<header::ContentLength>()
			.and_then(|res| res.ok())
			.map(|len| len > 0)
			.unwrap_or(false)
			|| self
				.headers
				.get::<header::TransferEncoding>()
				.and_then(|res| res.ok())
				.map(|enc| {
					matches!(enc, header::TransferEncodingValue::Chunked)
				})
				.unwrap_or(false)
	}

	/// The `Accept` header's media types, highest priority first. Empty for a
	/// request with no (or an unparseable) `Accept` header, which accepts
	/// anything.
	pub fn accept(&self) -> Vec<MediaType> {
		self.headers
			.get::<header::Accept>()
			.and_then(|result| result.ok())
			.unwrap_or_default()
	}

	/// Sets the `Accept` header to accept only `media_type`.
	pub fn with_accept(mut self, media_type: MediaType) -> Self {
		self.headers.set::<header::Accept>(vec![media_type]);
		self
	}

	/// Whether the request's `Accept` header lists the given media type or a
	/// wildcard (`*/*`, the curl/bot default, or `text/*`). A request with no
	/// (or unparseable) `Accept` header is treated as accepting anything,
	/// returning `true`.
	pub fn accepts(&self, media: MediaType) -> bool {
		match self.headers.get::<header::Accept>() {
			Some(Ok(types)) => {
				types.contains(&media) || MediaType::any_wildcard(&types)
			}
			_ => true,
		}
	}

	/// Returns the path as a joined string with leading slash.
	pub fn path_string(&self) -> String { self.url.path_string() }

	/// Returns the query string built from params.
	/// This is the canonical way to get the query string.
	pub fn query_string(&self) -> String { self.url.query_string() }

	/// Returns the full URI string, lazily constructed from scheme, authority, path, and params.
	pub fn uri(&self) -> String { self.url.to_string() }

	/// Returns the first path segment, if any.
	pub fn first_segment(&self) -> Option<&str> { self.url.first_segment() }

	/// Returns the last path segment, if any.
	pub fn last_segment(&self) -> Option<&str> { self.url.last_segment() }

	/// Returns path segments starting from the given index.
	pub fn path_from(&self, index: usize) -> &[SmolStr] {
		self.url.path_from(index)
	}

	/// Reconstructs the structured [`CliArgs`] these parts were derived from: path
	/// segments as positionals, params as named args.
	///
	/// The inverse of the [`CliArgs`] → [`RequestParts`] conversion. Mutate the
	/// returned value for finer control, then [`CliArgs::into_args`] for the argv
	/// (eg forwarding a request to a subprocess).
	#[cfg(feature = "std")]
	pub fn to_cli_args(&self) -> CliArgs {
		CliArgs {
			path: self.path().clone(),
			params: self.params().clone(),
		}
	}

	/// Returns a reference to the inner [`Url`].
	pub fn url(&self) -> &Url { &self.url }

	/// Returns a mutable reference to the inner [`Url`].
	pub fn url_mut(&mut self) -> &mut Url { &mut self.url }
}

/// Response-specific parts including HTTP status code, headers, and version.
///
/// Reflected but for its report and extensions, so a binding reads it.
#[derive(Debug, Clone, Reflect)]
#[reflect(Debug, Default)]
pub struct ResponseParts {
	/// The HTTP status code of the response.
	pub status: StatusCode,
	/// HTTP headers.
	pub headers: HeaderMap,
	/// The HTTP version.
	pub version: SmolStr,
	/// An internal error's unredacted report, which never goes on the wire:
	/// the CLI claims it, a remote client's response logs it once sent.
	#[reflect(ignore)]
	pub report: Option<FailureReport>,
	/// What the handlers it threads back through carry, never sent, ie the
	/// [`Answer`] a CLI streams to stdout whatever the status.
	#[reflect(ignore)]
	pub extensions: Extensions,
}

/// What goes on the wire: the report and the extensions are for the
/// process, not the response.
impl PartialEq for ResponseParts {
	fn eq(&self, other: &Self) -> bool {
		self.status == other.status
			&& self.headers == other.headers
			&& self.version == other.version
	}
}

impl Eq for ResponseParts {}

impl Default for ResponseParts {
	fn default() -> Self { Self::new(StatusCode::OK) }
}

impl ResponseParts {
	/// Creates a new `ResponseParts` with the given status.
	pub fn new(status: StatusCode) -> Self {
		Self {
			status,
			headers: default(),
			version: SmolStr::new_static(DEFAULT_HTTP_VERSION),
			report: None,
			extensions: default(),
		}
	}

	/// Creates an OK (200) response.
	pub fn ok() -> Self { Self::new(StatusCode::OK) }

	/// Creates a Not Found (404) response.
	pub fn not_found() -> Self { Self::new(StatusCode::NOT_FOUND) }

	/// Creates an Internal Server Error (500) response.
	pub fn internal_error() -> Self {
		Self::new(StatusCode::INTERNAL_SERVER_ERROR)
	}

	/// Creates a Bad Request (400) response.
	pub fn bad_request() -> Self { Self::new(StatusCode::BAD_REQUEST) }

	/// Returns the status code.
	pub fn status(&self) -> StatusCode { self.status }

	/// Use exit code conventions to map a status to an exit code.
	pub fn status_to_exit_code(&self) -> Result<(), core::num::NonZeroU8> {
		self.status().to_exit_code()
	}

	/// Returns the version string.
	pub fn version(&self) -> &str { &self.version }

	/// Returns all headers.
	pub fn headers(&self) -> &HeaderMap { &self.headers }

	/// Returns a mutable reference to the headers.
	pub fn headers_mut(&mut self) -> &mut HeaderMap { &mut self.headers }

	/// Sets the status code.
	pub fn with_status(mut self, status: StatusCode) -> Self {
		self.status = status;
		self
	}

	/// Sets the status code, the body the program's [`Answer`] whatever it
	/// is.
	pub fn with_answer_status(mut self, status: StatusCode) -> Self {
		self.status = status;
		self.extensions.insert(Answer);
		self
	}

	/// Whether the body is the program's [`Answer`] whatever the status.
	pub fn is_answer(&self) -> bool {
		self.extensions.get::<Answer>().is_some()
	}
}

// ============================================================================
// Conversion: http::request::Parts -> RequestParts
// ============================================================================

#[cfg(feature = "http")]
impl From<http::request::Parts> for RequestParts {
	fn from(http_parts: http::request::Parts) -> Self {
		let uri = &http_parts.uri;

		let scheme = scheme_from_http(uri.scheme());
		let authority =
			uri.authority().map(|auth| SmolStr::from(auth.as_str()));
		let path = Url::split_path(uri.path());
		let params = uri
			.query()
			.map(RequestParams::parse_query)
			.unwrap_or_default();
		let headers = http_header_map_to_header_map(&http_parts.headers);
		let version =
			SmolStr::new_static(http_ext::version_str(http_parts.version));
		let method = HttpMethod::from(http_parts.method);

		let url = Url::new(scheme, authority, path, params, None)
			.with_trailing_slash(Url::ends_in_slash(uri.path()));

		RequestParts {
			method,
			url,
			headers,
			version,
			captures: default(),
			mount: default(),
			arrived_by: default(),
		}
	}
}

#[cfg(feature = "http")]
impl From<&http::request::Parts> for RequestParts {
	fn from(http_parts: &http::request::Parts) -> Self {
		let uri = &http_parts.uri;

		let scheme = scheme_from_http(uri.scheme());
		let authority =
			uri.authority().map(|auth| SmolStr::from(auth.as_str()));
		let path = Url::split_path(uri.path());
		let params = uri
			.query()
			.map(RequestParams::parse_query)
			.unwrap_or_default();
		let headers = http_header_map_to_header_map(&http_parts.headers);
		let version =
			SmolStr::new_static(http_ext::version_str(http_parts.version));
		let method = HttpMethod::from(&http_parts.method);

		let url = Url::new(scheme, authority, path, params, None)
			.with_trailing_slash(Url::ends_in_slash(uri.path()));

		RequestParts {
			method,
			url,
			headers,
			version,
			captures: default(),
			mount: default(),
			arrived_by: default(),
		}
	}
}

// ============================================================================
// Conversion: http::response::Parts -> ResponseParts
// ============================================================================

#[cfg(feature = "http")]
impl From<http::response::Parts> for ResponseParts {
	fn from(http_parts: http::response::Parts) -> Self {
		let headers = http_header_map_to_header_map(&http_parts.headers);
		let version =
			SmolStr::new_static(http_ext::version_str(http_parts.version));

		ResponseParts {
			status: StatusCode::from(http_parts.status),
			headers,
			version,
			report: None,
			extensions: default(),
		}
	}
}

#[cfg(feature = "http")]
impl From<&http::response::Parts> for ResponseParts {
	fn from(http_parts: &http::response::Parts) -> Self {
		let headers = http_header_map_to_header_map(&http_parts.headers);
		let version =
			SmolStr::new_static(http_ext::version_str(http_parts.version));

		ResponseParts {
			status: StatusCode::from(http_parts.status),
			headers,
			version,
			report: None,
			extensions: default(),
		}
	}
}

// ============================================================================
// Conversion: CliArgs -> RequestParts
// ============================================================================

impl From<CliArgs> for RequestParts {
	fn from(cli: CliArgs) -> Self {
		// `cli.path` segments are carried verbatim, so an absolute-path positional
		// (kept whole with its leading `/` by `CliArgs::parse_tokens`) round-trips
		// as absolute: a `*scene`/`*entry` wildcard rejoins it to `/abs/...` rather
		// than a cwd-relative path. See `parts.rs`'s `absolute_positional_round_trips`.
		let url = Url::new(Scheme::None, None, cli.path, cli.params, None);
		RequestParts {
			method: HttpMethod::Get,
			url,
			headers: HeaderMap::default(),
			version: env_ext::var("CARGO_PKG_VERSION")
				.as_deref()
				.unwrap_or(DEFAULT_CLI_VERSION)
				.into(),
			captures: default(),
			mount: default(),
			arrived_by: ArrivedBy::CommandLine,
		}
	}
}

// ============================================================================
// Conversion: RequestParts/ResponseParts -> http types
// ============================================================================

#[cfg(feature = "http")]
impl TryFrom<RequestParts> for http::request::Parts {
	type Error = http::Error;

	fn try_from(parts: RequestParts) -> Result<Self, Self::Error> {
		let method: http::Method = parts.method.into();

		// Build URI from path and params
		let uri_str = parts.uri();

		let mut builder = http::Request::builder()
			.method(method)
			.uri(&uri_str)
			.version(http_ext::parse_version(&parts.version));

		// Add headers
		if let Ok(header_map) = header_map_to_http(&parts.headers) {
			for (key, value) in header_map.iter() {
				builder = builder.header(key, value);
			}
		}

		let (http_parts, _) = builder.body(())?.into_parts();
		Ok(http_parts)
	}
}

#[cfg(feature = "http")]
impl TryFrom<ResponseParts> for http::response::Parts {
	type Error = http::Error;

	fn try_from(parts: ResponseParts) -> Result<Self, Self::Error> {
		let mut builder = http::Response::builder()
			.status(parts.status)
			.version(http_ext::parse_version(&parts.version));

		// Add headers
		if let Ok(header_map) = header_map_to_http(&parts.headers) {
			for (key, value) in header_map.iter() {
				builder = builder.header(key, value);
			}
		}

		let (http_parts, _) = builder.body(())?.into_parts();
		Ok(http_parts)
	}
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod test {
	use super::*;

	/// A wildcard `Accept` (`*/*`, the curl/bot default) accepts every media
	/// type, an exact entry accepts only itself, and no header accepts anything.
	#[beet_core::test]
	fn accepts_honors_wildcards() {
		let mut parts = RequestParts::get("");
		parts.accepts(MediaType::Html).xpect_true();
		parts
			.headers_mut()
			.set::<header::Accept>(vec![MediaType::from_content_type("*/*")]);
		parts.accepts(MediaType::Html).xpect_true();
		parts.accepts(MediaType::Json).xpect_true();
		parts
			.headers_mut()
			.set::<header::Accept>(vec![MediaType::Markdown]);
		parts.accepts(MediaType::Markdown).xpect_true();
		parts.accepts(MediaType::Html).xpect_false();
	}

	#[beet_core::test]
	fn request_parts_default() {
		let parts = RequestParts::default();
		parts.path().xpect_empty();
		parts.uri().xpect_eq("/");
		parts.scheme().clone().xpect_eq(Scheme::None);
		parts.version().xpect_eq("1.1");
	}

	#[beet_core::test]
	fn request_parts_with_headers_and_params() {
		let mut parts = RequestParts::new(
			HttpMethod::Get,
			"http://example.com/api/users/123?limit=10",
		);
		parts.headers.set_content_type(MediaType::Json);

		parts.scheme().clone().xpect_eq(Scheme::Http);
		parts.authority().xpect_eq("example.com");
		parts.path().xpect_eq(vec![
			"api".to_string(),
			"users".to_string(),
			"123".to_string(),
		]);
		parts.get_param("limit").unwrap().xpect_eq("10");
		parts
			.headers
			.get::<header::ContentType>()
			.unwrap()
			.unwrap()
			.xpect_eq(MediaType::Json);
	}

	#[beet_core::test]
	fn request_parts_with_params() {
		let parts = RequestParts::new(HttpMethod::Post, "/api/users?page=1");

		(*parts.method()).xpect_eq(HttpMethod::Post);
		parts
			.path()
			.xpect_eq(vec!["api".to_string(), "users".to_string()]);
		parts.get_param("page").unwrap().xpect_eq("1");
	}

	#[beet_core::test]
	fn response_parts_with_headers() {
		let mut parts = ResponseParts::new(StatusCode::OK);
		parts.headers.set_content_type(MediaType::Html);

		parts.status().xpect_eq(StatusCode::OK);
		parts
			.headers
			.get::<header::ContentType>()
			.unwrap()
			.unwrap()
			.xpect_eq(MediaType::Html);
	}

	#[beet_core::test]
	fn request_parts_new() {
		let parts = RequestParts::get("/api/users");
		(*parts.method()).xpect_eq(HttpMethod::Get);
		parts
			.path()
			.xpect_eq(vec!["api".to_string(), "users".to_string()]);
	}

	#[beet_core::test]
	fn request_parts_post() {
		let parts = RequestParts::post("/api/users");
		(*parts.method()).xpect_eq(HttpMethod::Post);
	}

	#[beet_core::test]
	fn response_parts_default() {
		let parts = ResponseParts::default();
		parts.status().xpect_eq(StatusCode::OK);
	}

	#[beet_core::test]
	fn response_parts_not_found() {
		let parts = ResponseParts::not_found();
		parts.status().xpect_eq(StatusCode::NOT_FOUND);
	}

	#[beet_core::test]
	#[cfg(feature = "http")]
	fn from_http_request_parts() {
		let http_parts = http::Request::builder()
			.method(http::Method::POST)
			.uri("https://example.com/api/users?limit=10&offset=20")
			.header("content-type", "application/json")
			.body(())
			.unwrap()
			.into_parts()
			.0;

		let parts = RequestParts::from(http_parts);

		(*parts.method()).xpect_eq(HttpMethod::Post);
		parts.scheme().clone().xpect_eq(Scheme::Https);
		parts.authority().xpect_eq("example.com");
		parts
			.path()
			.xpect_eq(vec!["api".to_string(), "users".to_string()]);
		parts.get_param("limit").unwrap().xpect_eq("10");
		parts.get_param("offset").unwrap().xpect_eq("20");
		parts
			.headers
			.get::<header::ContentType>()
			.unwrap()
			.unwrap()
			.xpect_eq(MediaType::Json);
	}

	#[beet_core::test]
	#[cfg(feature = "http")]
	fn from_http_response_parts() {
		let http_parts = http::Response::builder()
			.status(http::StatusCode::CREATED)
			.header("content-type", "application/json")
			.body(())
			.unwrap()
			.into_parts()
			.0;

		let parts = ResponseParts::from(http_parts);

		parts.status().xpect_eq(StatusCode::CREATED);
		parts
			.headers
			.get::<header::ContentType>()
			.unwrap()
			.unwrap()
			.xpect_eq(MediaType::Json);
	}

	#[beet_core::test]
	fn from_cli_args() {
		let cli = CliArgs::parse("users list --limit=10 --verbose");
		let parts = RequestParts::from(cli);

		parts.scheme().clone().xpect_eq(Scheme::None);
		(*parts.method()).xpect_eq(HttpMethod::Get);
		parts
			.path()
			.xpect_eq(vec!["users".to_string(), "list".to_string()]);
		parts.get_param("limit").unwrap().xpect_eq("10");
		parts.has_param("verbose").xpect_true();
	}

	#[beet_core::test]
	fn from_cli_args_flags_only() {
		let cli = CliArgs::parse("--verbose --debug");
		let parts = RequestParts::from(cli);

		parts.path().xpect_empty();
		parts.has_param("verbose").xpect_true();
		parts.has_param("debug").xpect_true();
	}

	/// An absolute-path positional (eg `load /abs/scene.json`) keeps its leading
	/// `/` through the conversion, so a greedy `*scene` wildcard rejoins it to the
	/// original absolute path rather than a cwd-relative one. This is the
	/// round-trip an absolute-path command argument depends on.
	#[beet_core::test]
	fn absolute_positional_round_trips() {
		let parts = RequestParts::from(CliArgs::parse("load /abs/scene.json"));
		// the absolute path stays a single intact segment, not split on `/`
		parts
			.path()
			.xpect_eq(vec!["load".to_string(), "/abs/scene.json".to_string()]);
		// the way a `load/*scene` handler reconstructs its captured value
		parts.path_from(1).join("/").xpect_eq("/abs/scene.json");
		// a relative positional still splits into route segments
		RequestParts::from(CliArgs::parse("serve examples/beetmania"))
			.path()
			.xpect_eq(vec![
				"serve".to_string(),
				"examples".to_string(),
				"beetmania".to_string(),
			]);
	}

	#[beet_core::test]
	fn path_string() {
		let parts = RequestParts::get("/api/users/123");
		parts.path_string().xpect_eq("/api/users/123");

		let empty_parts = RequestParts::default();
		empty_parts.path_string().xpect_eq("/");
	}

	#[beet_core::test]
	fn query_string() {
		let parts = RequestParts::get("/?limit=10&offset=20");
		let query = parts.query_string();
		// Order may vary, so check both params are present
		(&query).xpect_contains("limit=10");
		(&query).xpect_contains("offset=20");
	}

	#[beet_core::test]
	fn uri_construction() {
		let parts = RequestParts::get("/api/users?page=1");
		let uri = parts.uri();
		(&uri).xpect_starts_with("/api/users?");
		(&uri).xpect_contains("page=1");
	}

	#[beet_core::test]
	fn path_segments() {
		let parts = RequestParts::get("/api/users/123");

		parts.first_segment().unwrap().xpect_eq("api");
		parts.last_segment().unwrap().xpect_eq("123");
		parts.path_from(1).xpect_eq(["users", "123"]);
		parts.path_from(10).len().xpect_eq(0);
	}

	#[beet_core::test]
	fn to_cli_args_roundtrip() {
		let cli = CliArgs::parse("run-wasm bin extra --flag --key=value");
		let args = RequestParts::from(cli).to_cli_args().into_args();
		// positionals lead, in order
		args[..3].to_vec().xpect_eq(vec![
			"run-wasm".to_string(),
			"bin".to_string(),
			"extra".to_string(),
		]);
		// flags follow (order not guaranteed)
		args.contains(&"--flag".to_string()).xpect_true();
		args.contains(&"--key=value".to_string()).xpect_true();
	}

	#[beet_core::test]
	#[cfg(feature = "http")]
	fn request_parts_to_http() {
		let mut parts = RequestParts::post("/api/users?limit=10");
		parts.headers.set_content_type(MediaType::Json);

		let http_parts: http::request::Parts = parts.try_into().unwrap();

		http_parts.method.xpect_eq(http::Method::POST);
		http_parts.uri.path().xpect_eq("/api/users");
	}

	#[beet_core::test]
	#[cfg(feature = "http")]
	fn response_parts_to_http() {
		let mut parts = ResponseParts::new(StatusCode::CREATED);
		parts.headers.set_content_type(MediaType::Json);

		let http_parts: http::response::Parts = parts.try_into().unwrap();

		http_parts.status.xpect_eq(http::StatusCode::CREATED);
	}

	#[beet_core::test]
	fn request_parts_access() {
		let parts = RequestParts::get("/api/users");
		// Access RequestParts methods directly
		parts.path().len().xpect_eq(2);
		parts.path_string().xpect_eq("/api/users");
	}

	#[beet_core::test]
	fn response_parts_headers() {
		let mut parts = ResponseParts::ok();
		parts.headers.set_raw("x-custom", "value");
		parts
			.headers
			.first_raw("x-custom")
			.unwrap()
			.xpect_eq("value");
	}

	#[beet_core::test]
	fn has_body_detection() {
		let mut parts = RequestParts::default();
		parts.has_body().xpect_false();

		parts.headers.set::<header::ContentLength>(5u64);
		parts.has_body().xpect_true();

		let mut parts2 = RequestParts::default();
		parts2.headers.set::<header::TransferEncoding>(
			header::TransferEncodingValue::Chunked,
		);
		parts2.has_body().xpect_true();
	}
}
