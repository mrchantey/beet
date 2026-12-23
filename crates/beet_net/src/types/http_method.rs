//! HTTP method types for request handling.
//!
//! This module provides [`HttpMethod`], a high-level enum for HTTP methods,
//! and [`MethodFilter`] for specifying which methods a route should respond to.
//!
//! # Why Not `http::Method`?
//!
//! The standard [`http::Method`] type is a low-level representation that is
//! case-sensitive and doesn't implement useful traits like `Copy` or `serde`.
//! This module provides a safer, more ergonomic alternative.

use beet_core::prelude::*;
use core::fmt;

/// A high-level representation of HTTP methods.
///
/// This enum provides a safer alternative to [`http::Method`] with:
/// - Case-insensitive parsing
/// - `Copy` semantics
/// - Serde support
/// - Rusty naming conventions (`Get` instead of `GET`)
///
/// # Example
///
/// ```
/// # use beet_net::prelude::*;
/// let method: HttpMethod = "POST".parse().unwrap();
/// assert_eq!(method, HttpMethod::Post);
/// assert!(method.has_body());
/// ```
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	PartialOrd,
	Ord,
	Hash,
	Copy,
	Component,
	Reflect,
)]
#[reflect(Component)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum HttpMethod {
	/// GET request for retrieving resources.
	#[default]
	Get,
	/// POST request for creating resources.
	Post,
	/// PUT request for replacing resources.
	Put,
	/// PATCH request for partial updates.
	Patch,
	/// DELETE request for removing resources.
	Delete,
	/// OPTIONS request for CORS preflight.
	Options,
	/// HEAD request for metadata only.
	Head,
	/// TRACE request for debugging.
	Trace,
	/// CONNECT request for tunneling.
	Connect,
	/// PROPFIND request for reading a resource's properties
	/// ([RFC 4918](https://www.rfc-editor.org/rfc/rfc4918#section-9.1)).
	Propfind,
	/// REPORT request for querying a resource
	/// ([RFC 3253](https://www.rfc-editor.org/rfc/rfc3253#section-3.6)).
	Report,
}

impl HttpMethod {
	/// All HTTP methods.
	pub const ALL: [HttpMethod; 11] = [
		HttpMethod::Get,
		HttpMethod::Post,
		HttpMethod::Put,
		HttpMethod::Delete,
		HttpMethod::Head,
		HttpMethod::Options,
		HttpMethod::Connect,
		HttpMethod::Trace,
		HttpMethod::Patch,
		HttpMethod::Propfind,
		HttpMethod::Report,
	];

	/// Whether a request made with `method` may dispatch to a route declaring
	/// `self`.
	///
	/// An exact match, except that a `Get` route also answers a `Head`: a HEAD is
	/// a GET whose body is dropped, and edges and crawlers issue them routinely.
	pub fn allows(&self, method: &HttpMethod) -> bool {
		self == method
			|| (*self == HttpMethod::Get && *method == HttpMethod::Head)
	}

	/// Returns whether this method typically has a request body.
	///
	/// Returns `true` for `POST`, `PUT`, `PATCH`, `PROPFIND` and `REPORT`.
	pub fn has_body(&self) -> bool {
		matches!(
			self,
			HttpMethod::Post
				| HttpMethod::Put
				| HttpMethod::Patch
				| HttpMethod::Propfind
				| HttpMethod::Report
		)
	}

	/// The method as the wire spells it, ie `POST`.
	pub const fn as_str(&self) -> &'static str {
		match self {
			HttpMethod::Get => "GET",
			HttpMethod::Post => "POST",
			HttpMethod::Put => "PUT",
			HttpMethod::Patch => "PATCH",
			HttpMethod::Delete => "DELETE",
			HttpMethod::Options => "OPTIONS",
			HttpMethod::Head => "HEAD",
			HttpMethod::Trace => "TRACE",
			HttpMethod::Connect => "CONNECT",
			HttpMethod::Propfind => "PROPFIND",
			HttpMethod::Report => "REPORT",
		}
	}

	/// Returns the method name in lowercase.
	pub fn to_string_lowercase(&self) -> String {
		self.to_string().to_ascii_lowercase()
	}

	/// Converts to the [`http::Method`] type.
	#[cfg(feature = "http")]
	pub fn into_http(self) -> http::Method { self.into() }
}

#[cfg(feature = "http")]
impl From<http::Method> for HttpMethod {
	fn from(value: http::Method) -> Self { Self::from(&value) }
}

#[cfg(feature = "http")]
impl From<&http::Method> for HttpMethod {
	fn from(method: &http::Method) -> Self {
		// case insensitive
		match method.as_str().to_ascii_uppercase().as_str() {
			"GET" => HttpMethod::Get,
			"POST" => HttpMethod::Post,
			"PUT" => HttpMethod::Put,
			"PATCH" => HttpMethod::Patch,
			"DELETE" => HttpMethod::Delete,
			"OPTIONS" => HttpMethod::Options,
			"HEAD" => HttpMethod::Head,
			"TRACE" => HttpMethod::Trace,
			"CONNECT" => HttpMethod::Connect,
			"PROPFIND" => HttpMethod::Propfind,
			"REPORT" => HttpMethod::Report,
			_ => panic!("Unknown HTTP method: {}", method),
		}
	}
}

#[cfg(feature = "http")]
impl Into<http::Method> for HttpMethod {
	fn into(self) -> http::Method {
		match self {
			HttpMethod::Get => http::Method::GET,
			HttpMethod::Post => http::Method::POST,
			HttpMethod::Put => http::Method::PUT,
			HttpMethod::Patch => http::Method::PATCH,
			HttpMethod::Delete => http::Method::DELETE,
			HttpMethod::Options => http::Method::OPTIONS,
			HttpMethod::Head => http::Method::HEAD,
			HttpMethod::Trace => http::Method::TRACE,
			HttpMethod::Connect => http::Method::CONNECT,
			extension => {
				http::Method::from_bytes(extension.as_str().as_bytes())
					.expect("a method's name is a token")
			}
		}
	}
}

impl fmt::Display for HttpMethod {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "{}", match self {
			HttpMethod::Get => "Get",
			HttpMethod::Post => "Post",
			HttpMethod::Put => "Put",
			HttpMethod::Patch => "Patch",
			HttpMethod::Delete => "Delete",
			HttpMethod::Options => "Options",
			HttpMethod::Head => "Head",
			HttpMethod::Trace => "Trace",
			HttpMethod::Connect => "Connect",
			HttpMethod::Propfind => "Propfind",
			HttpMethod::Report => "Report",
		})
	}
}

impl core::str::FromStr for HttpMethod {
	type Err = BevyError;
	fn from_str(s: &str) -> Result<Self, Self::Err> {
		// case insensitive
		Ok(match s.to_ascii_uppercase().as_str() {
			"GET" => HttpMethod::Get,
			"POST" => HttpMethod::Post,
			"PUT" => HttpMethod::Put,
			"PATCH" => HttpMethod::Patch,
			"DELETE" => HttpMethod::Delete,
			"OPTIONS" => HttpMethod::Options,
			"HEAD" => HttpMethod::Head,
			"TRACE" => HttpMethod::Trace,
			"CONNECT" => HttpMethod::Connect,
			"PROPFIND" => HttpMethod::Propfind,
			"REPORT" => HttpMethod::Report,
			_ => bevybail!("Unknown HTTP method: {}", s),
		})
	}
}

/// Specifies which HTTP methods a route should respond to.
///
/// # Example
///
/// ```
/// # use beet_net::prelude::*;
/// // Single method
/// let filter: MethodFilter = HttpMethod::Get.into();
///
/// // Multiple methods
/// let methods = vec![HttpMethod::Get, HttpMethod::Post];
/// let filter = MethodFilter::new(methods);
/// ```
#[derive(
	Debug, Clone, PartialEq, Eq, Hash, Component, Reflect, Deref, DerefMut,
)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct MethodFilter {
	methods: Vec<HttpMethod>,
}

impl Default for MethodFilter {
	fn default() -> Self { HttpMethod::Get.into() }
}

impl Into<MethodFilter> for HttpMethod {
	fn into(self) -> MethodFilter { MethodFilter::new(vec![self]) }
}

impl Into<MethodFilter> for Vec<HttpMethod> {
	fn into(self) -> MethodFilter { MethodFilter::new(self) }
}

impl MethodFilter {
	/// Creates a new [`MethodFilter`] with the given methods.
	pub fn new(methods: Vec<HttpMethod>) -> Self { Self { methods } }

	/// Merges another filter into this one, deduplicating methods.
	pub fn merge(mut self, other: MethodFilter) -> MethodFilter {
		self.extend(other.methods);
		self.sort();
		self.dedup();
		self
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// Each reads back from how the wire spells it, by either way in.
	#[beet_core::test]
	fn round_trips() {
		for method in HttpMethod::ALL {
			method
				.as_str()
				.parse::<HttpMethod>()
				.unwrap()
				.xpect_eq(method);
			#[cfg(feature = "http")]
			HttpMethod::from(method.into_http()).xpect_eq(method);
		}
	}
}
