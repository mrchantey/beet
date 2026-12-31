//! Application-friendly URL type for routing and request construction.
//!
//! [`Url`] is a structured URI-reference: scheme, authority, rootedness, path
//! segments, query params and fragment, each held **decoded** and re-encoded on
//! [`Display`](core::fmt::Display). So `url.path()` yields the text an author
//! meant (`my file.txt`) while `url.to_string()` yields the text a wire wants
//! (`my%20file.txt`), and the round trip is stable.
//!
//! Rootedness is a field of its own, because `blog/post-1` and `/blog/post-1`
//! are different references and a type that cannot tell them apart cannot carry
//! a relative link. An authority always implies a rooted path.
//!
//! Three entry points, by how much they promise:
//!
//! - [`Url::coerce`] never fails, repairing what it can (a raw space becomes
//!   `%20`). For internal strings that are already valid.
//! - [`Url::parse`] rejects what cannot be repaired: an empty input or an ASCII
//!   control character. The authoring seam, ie the [`LiteralParser`] entry.
//! - [`Url::parse_absolute`] additionally requires a scheme and an authority.
//!   For a url that will be resolved against nothing, ie a sitemap `<loc>`.
//!
//! Data URIs (RFC 2397) and the other non-hierarchical schemes (`mailto:`,
//! `tel:`, `javascript:`, ...) hold their payload verbatim as a single opaque
//! path segment, neither split on `/` nor percent-coded. A data url's bytes
//! are a [`MediaBytes`] both ways: [`from_media_bytes`](Url::from_media_bytes)
//! and [`media_bytes`](Url::media_bytes), so a document holds what it shows
//! without a reference elsewhere.
//!
//! A url is the form a request is sent by, never the one a stored field
//! holds: **a field you store or compare is a [`Uri`], a request you send is a
//! `Url`**, since the parse normalizes and a value read through it and written
//! back can differ from what was read.
//!
//! # Example
//!
//! ```
//! # use beet_core::prelude::*;
//! let url = Url::coerce("https://example.com/api/users?limit=10#results");
//! assert_eq!(url.scheme(), &Scheme::Https);
//! assert_eq!(url.authority(), Some("example.com"));
//! assert_eq!(url.path(), &["api", "users"]);
//! assert!(url.is_rooted());
//! assert_eq!(url.get_param("limit"), Some("10"));
//! assert_eq!(url.fragment(), Some("results"));
//! assert_eq!(url.to_string(), "https://example.com/api/users?limit=10#results");
//! ```

use crate::prelude::*;
use alloc::borrow::Cow;

/// An application-friendly URI-reference. See the [module docs](self) for the
/// model and the three parsing entry points.
///
/// Reflect-opaque: a url is a scalar to whoever authors one, not a struct to
/// edit field by field, so a schema UI renders it as a text input and the
/// [`LiteralParser`] owns its spelling. Its serde form is that same string.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect)]
#[reflect(opaque)]
#[reflect(Default)]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub struct Url {
	/// ie `https://`, `mailto:`
	scheme: Scheme,
	/// ie `example.com`
	authority: Option<SmolStr>,
	/// Whether the path begins at `/`. See [`is_rooted`](Self::is_rooted).
	root: bool,
	/// ie `path/to/page`
	path: Vec<SmolStr>,
	/// Whether a non-empty path ends in `/`, ie `/blog/`. See
	/// [`has_trailing_slash`](Self::has_trailing_slash).
	trailing_slash: bool,
	/// ie `?foo=bar&bazz`, in the order written
	params: RequestParams,
	/// ie `#some-heading`
	fragment: Option<SmolStr>,
	/// Whether it is written with every reserved character escaped. See
	/// [`with_strict_escapes`](Self::with_strict_escapes).
	strict_escapes: bool,
}

/// The root url `/`: rooted, with no scheme, authority, path, params or
/// fragment.
impl Default for Url {
	fn default() -> Self { Self::ROOT }
}

impl Url {
	/// The root url `/`, ie a rooted empty path.
	pub const ROOT: Url = Url {
		scheme: Scheme::None,
		authority: None,
		root: true,
		path: Vec::new(),
		trailing_slash: false,
		params: RequestParams::new(),
		fragment: None,
		strict_escapes: false,
	};

	/// Read `input` as a url, repairing whatever it can rather than failing.
	///
	/// A raw space (or any other character illegal unescaped) is percent-coded
	/// on the way out, and a malformed `%` escape is kept as a literal `%` and
	/// re-emitted as `%25`. Use it for a string this codebase produced; use
	/// [`parse`](Self::parse) for one a human wrote.
	pub fn coerce(input: impl AsRef<str>) -> Self {
		let input = input.as_ref();

		// a data URI is fully opaque: `#`, `?` and `/` inside the payload are
		// content, not delimiters, so it short-circuits every rule below.
		if let Some(payload) = input.strip_prefix("data:") {
			return Self {
				scheme: Scheme::Data,
				authority: None,
				root: false,
				path: match payload.is_empty() {
					true => Vec::new(),
					false => vec![payload.into()],
				},
				trailing_slash: false,
				params: default(),
				fragment: None,
				strict_escapes: false,
			};
		}

		// fragment first, then query: each ends the part before it
		let (before_fragment, fragment) = match input.split_once('#') {
			Some((before, fragment)) if !fragment.is_empty() => {
				(before, Some(percent_ext::decode(fragment, false)))
			}
			Some((before, _)) => (before, None),
			None => (input, None),
		};
		let (before_query, query) = match before_fragment.split_once('?') {
			Some((before, query)) => (before, Some(query)),
			None => (before_fragment, None),
		};
		let params = query.map(RequestParams::parse_query).unwrap_or_default();

		let (scheme, rest) = split_scheme(before_query);

		// a hierarchical scheme's authority runs to the first `/`; a
		// non-hierarchical one has none and keeps its payload in the path.
		let (authority, path) = match (&scheme, scheme.is_hierarchical()) {
			(Scheme::None, _) => (None, rest),
			(_, false) => (None, rest),
			(_, true) => match rest.split_once('/') {
				Some((authority, path)) if !authority.is_empty() => {
					(Some(SmolStr::from(authority)), path)
				}
				// the whole rest is the authority, with no path at all
				_ if !rest.is_empty() && !rest.starts_with('/') => {
					(Some(SmolStr::from(rest)), "")
				}
				_ => (None, rest),
			},
		};

		let hierarchical = scheme.is_hierarchical() || scheme == Scheme::None;
		Self {
			// an authority is always followed by a rooted path, and a
			// non-hierarchical payload is neither rooted nor relative
			root: authority.is_some() || path.starts_with('/'),
			path: match hierarchical {
				true => Self::split_path(path),
				// opaque payload: one segment, verbatim
				false if path.is_empty() => Vec::new(),
				false => vec![path.into()],
			},
			trailing_slash: hierarchical && Self::ends_in_slash(path),
			scheme,
			authority,
			params,
			fragment,
			strict_escapes: false,
		}
	}

	/// Read `input` as a url, rejecting what no encoding can repair: an empty
	/// input, or an ASCII control character (a newline, a tab, a stray byte).
	///
	/// The authoring seam. A space is NOT rejected, since its repair is
	/// unambiguous: `image_url = "/assets/my card.png"` is honored rather than
	/// scolded.
	///
	/// # Errors
	/// Errors naming the offending input, so a malformed frontmatter value
	/// fails loudly rather than landing as a url nobody meant.
	pub fn parse(input: impl AsRef<str>) -> Result<Self> {
		let input = input.as_ref();
		if input.is_empty() {
			bevybail!("invalid url: expected a url, found an empty string");
		}
		if let Some(char) = input.chars().find(|char| char.is_control()) {
			bevybail!(
				"invalid url {input:?}: contains the control character {char:?}"
			);
		}
		Self::coerce(input).xok()
	}

	/// [`parse`](Self::parse) for a url that will be resolved against nothing:
	/// it must additionally name a scheme and an authority.
	///
	/// # Errors
	/// Errors when the url is relative or names no host, which is the failure a
	/// sitemap `<loc>`, a feed `<link>` and a social-card image each need to be
	/// loud about: a crawler resolving one has no base to resolve it against.
	pub fn parse_absolute(input: impl AsRef<str>) -> Result<Self> {
		let url = Self::parse(input.as_ref())?;
		if url.scheme == Scheme::None || url.authority.is_none() {
			bevybail!(
				"invalid absolute url {:?}: expected a scheme and a host, ie `https://example.com/path`",
				input.as_ref()
			);
		}
		url.xok()
	}

	/// Create a rooted url from individual components, ie the decomposed parts
	/// of a request an http or cli transport already split for us.
	pub fn new(
		scheme: Scheme,
		authority: Option<SmolStr>,
		path: Vec<SmolStr>,
		params: RequestParams,
		fragment: Option<SmolStr>,
	) -> Self {
		Self {
			scheme,
			authority,
			root: true,
			path,
			trailing_slash: false,
			params,
			fragment,
			strict_escapes: false,
		}
	}

	/// The scheme of the URL.
	pub fn scheme(&self) -> &Scheme { &self.scheme }

	/// A `data:` url carrying `bytes` as base64, ie
	/// `data:image/png;base64,iVBORw0K..`.
	pub fn from_media_bytes(bytes: &MediaBytes) -> Self {
		use base64::Engine;
		let payload = format!(
			"{};base64,{}",
			bytes.media_type(),
			base64::engine::general_purpose::STANDARD.encode(bytes.bytes())
		);
		Self::new(Scheme::Data, None, vec![payload.into()], default(), None)
			.with_rooted(false)
	}

	/// The bytes a `data:` url carries and their media type: a payload
	/// marked `;base64` decoded as base64, any other percent-decoded, and
	/// `text/plain` where the url names no type. Refuses any other scheme.
	pub fn media_bytes(&self) -> Result<MediaBytes> {
		use base64::Engine;
		if self.scheme != Scheme::Data {
			bevybail!("`{}:` is no `data:` url", self.scheme.as_str());
		}
		let payload = self.path.first().map(SmolStr::as_str).unwrap_or("");
		let Some((header, data)) = payload.split_once(',') else {
			bevybail!("a `data:` url has no `,` between its type and data");
		};
		let (media_type, base64) = match header.strip_suffix(";base64") {
			Some(media_type) => (media_type, true),
			None => (header, false),
		};
		let bytes = match base64 {
			// a payload may be wrapped, so whitespace is dropped; a no_std
			// decode error is no `Error`, so it is named here
			true => base64::engine::general_purpose::STANDARD
				.decode(
					data.bytes()
						.filter(|byte| !byte.is_ascii_whitespace())
						.collect::<Vec<_>>(),
				)
				.map_err(|err| {
					bevyhow!("a `data:` url holds malformed base64: {err}")
				})?,
			false => Self::percent_decode_bytes(data),
		};
		let media_type = match media_type.trim() {
			"" => MediaType::Text,
			media_type => MediaType::from_content_type(media_type),
		};
		MediaBytes::new(media_type, bytes).xok()
	}

	/// `text` with every `%XX` escape decoded as a byte, a malformed one
	/// kept, so a payload need not be utf-8.
	fn percent_decode_bytes(text: &str) -> Vec<u8> {
		let bytes = text.as_bytes();
		let mut out = Vec::with_capacity(bytes.len());
		let mut index = 0;
		while index < bytes.len() {
			let escaped = bytes
				.get(index + 1..index + 3)
				.and_then(|hex| core::str::from_utf8(hex).ok())
				.and_then(|hex| u8::from_str_radix(hex, 16).ok());
			match (bytes[index], escaped) {
				(b'%', Some(byte)) => {
					out.push(byte);
					index += 3;
				}
				(byte, _) => {
					out.push(byte);
					index += 1;
				}
			}
		}
		out
	}

	/// Set the scheme.
	pub fn with_scheme(mut self, scheme: Scheme) -> Self {
		self.scheme = scheme;
		self
	}

	/// Whether the path begins at `/`, ie the reference is resolved against the
	/// origin rather than against the document that holds it.
	///
	/// The difference between `<a href="/blog/x">` and `<a href="x">`, which is
	/// what lets a relative link (a redirect target resolved against its route's
	/// scope, a markdown link beside its page) survive as a url rather than
	/// being silently rooted.
	pub fn is_rooted(&self) -> bool { self.root }

	/// The url `text` names from the root, rooted however it is written, ie a
	/// route of a runtime.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// Url::from_root("docs/intro?tab=2").to_string().xpect_eq("/docs/intro?tab=2");
	/// ```
	pub fn from_root(text: impl AsRef<str>) -> Self {
		Self::coerce(text).with_rooted(true)
	}

	/// Whether this url leads out of the runtime it is written in, ie it
	/// carries an authority or a scheme.
	///
	/// A bare path (`/about`, `next`) is internal; `https://other.example/x`
	/// and `mailto:ada@example.org` are external. The classification a link
	/// handler uses to decide whether to navigate in-world or leave it.
	pub fn is_external(&self) -> bool {
		self.authority.is_some() || self.scheme != Scheme::None
	}

	/// Set whether the path is rooted.
	pub fn with_rooted(mut self, root: bool) -> Self {
		self.root = root;
		self
	}

	/// Root the path in place, ie what a transport does to a url it is about to
	/// put on the wire, where only an absolute-path form is legal.
	pub fn set_rooted(&mut self, root: bool) -> &mut Self {
		self.root = root;
		self
	}

	/// The authority (host and optional port), if present.
	pub fn authority(&self) -> Option<&str> { self.authority.as_deref() }

	/// The authority split into host and explicit port. An ipv6 host keeps its
	/// brackets, ie `[::1]:80` -> `("[::1]", Some(80))`.
	pub fn host_and_port(&self) -> Option<(&str, Option<u16>)> {
		let authority = self.authority.as_deref()?;
		// bracketed ipv6: the port is whatever follows the closing bracket
		if let Some(end) = authority.find(']') {
			let (host, rest) = authority.split_at(end + 1);
			let port =
				rest.strip_prefix(':').and_then(|port| port.parse().ok());
			return Some((host, port));
		}
		match authority.rsplit_once(':') {
			Some((host, port)) => match port.parse().ok() {
				Some(port) => Some((host, Some(port))),
				None => Some((authority, None)),
			},
			None => Some((authority, None)),
		}
	}

	/// The host portion of the authority, without the port.
	pub fn host(&self) -> Option<&str> {
		self.host_and_port().map(|(host, _)| host)
	}

	/// Whether this url's host is the machine reading it, see
	/// [`is_loopback_host`](Self::is_loopback_host).
	pub fn is_loopback(&self) -> bool {
		self.authority()
			.is_some_and(|authority| !authority.contains('@'))
			&& self.host().is_some_and(Self::is_loopback_host)
	}

	/// The host this url is sent to, `None` where it goes in the clear past this
	/// machine, or is spelled so that a browser may read another in it.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// let host = |url: &str| {
	/// 	Url::parse(url).unwrap().secured_host().map(str::to_string)
	/// };
	/// host("https://pds.example:8443/x").xpect_eq(Some("pds.example".into()));
	/// host("http://localhost:3000").xpect_eq(Some("localhost".into()));
	/// host("http://pds.example").xpect_none();
	/// host("https://pds.example@evil.example").xpect_none();
	/// ```
	pub fn secured_host(&self) -> Option<&str> {
		let safe = matches!(self.scheme(), Scheme::Https | Scheme::Wss)
			|| self.is_loopback();
		let plain = self.authority().is_some_and(|authority| {
			authority.chars().all(|char| {
				char.is_ascii_alphanumeric()
					|| matches!(char, '.' | '-' | '_' | ':' | '[' | ']')
			})
		});
		self.host().filter(|_| safe && plain)
	}

	/// Whether `host`, with no port, is the machine reading it: `localhost`,
	/// a name beneath it or a loopback address, an ipv6 one bracketed or not.
	pub fn is_loopback_host(host: &str) -> bool {
		let host = host
			.strip_prefix('[')
			.and_then(|host| host.strip_suffix(']'))
			.unwrap_or(host);
		host.eq_ignore_ascii_case("localhost")
			|| host.to_ascii_lowercase().ends_with(".localhost")
			|| host
				.parse::<core::net::IpAddr>()
				.is_ok_and(|address| address.is_loopback())
	}

	/// The explicit port in the authority, if any.
	pub fn port(&self) -> Option<u16> {
		self.host_and_port().and_then(|(_, port)| port)
	}

	/// The explicit port, or the scheme's well-known default
	/// (see [`Scheme::default_port`]).
	pub fn port_or_default(&self) -> Option<u16> {
		self.port().or_else(|| self.scheme.default_port())
	}

	/// The last path segment's file extension, eg `Some("jpg")` for
	/// `/assets/x.jpg`, `Some("css")` for `/style.css`, `None` for a page route
	/// (`/about`, `/blog/post-6`).
	///
	/// The link handler keys off this: a link to a served file is handed off /
	/// opened rather than navigating the in-world router to a path that has no
	/// page route. An extension is a final `.` with a non-empty alphanumeric
	/// stem and suffix, so a dotted route segment without a real suffix is not
	/// mistaken for a file.
	pub fn file_extension(&self) -> Option<&str> {
		self.last_segment()
			.and_then(|segment| segment.rsplit_once('.'))
			.filter(|(stem, ext)| {
				!stem.is_empty()
					&& !ext.is_empty()
					&& ext.chars().all(|char| char.is_ascii_alphanumeric())
			})
			.map(|(_, ext)| ext)
	}

	/// Set the authority, which also roots the path: a host is always followed
	/// by an absolute path.
	pub fn with_authority(mut self, authority: impl Into<SmolStr>) -> Self {
		self.authority = Some(authority.into());
		self.root = true;
		self
	}

	/// The path segments, decoded.
	pub fn path(&self) -> &Vec<SmolStr> { &self.path }

	/// The path below this url's root, ie `blog/post` for `/blog/post`: a
	/// url's path is rooted at its origin, a router or a store, so the root is
	/// the container the [`FwdPath`] names a location within.
	///
	/// # Errors
	/// Errors on a `..` segment, which would climb out of the origin.
	pub fn fwd_path(&self) -> Result<FwdPath> {
		FwdPath::from_segments(&self.path)
	}

	/// A mutable reference to the path segments.
	pub fn path_mut(&mut self) -> &mut Vec<SmolStr> { &mut self.path }

	/// Set the path segments, dropping any trailing slash.
	pub fn with_path(mut self, path: Vec<SmolStr>) -> Self {
		self.set_path(path);
		self
	}

	/// Set the path segments, dropping any trailing slash.
	pub fn set_path(&mut self, path: Vec<SmolStr>) -> &mut Self {
		self.path = path;
		self.trailing_slash = false;
		self
	}

	/// Whether the path names a folder, ie `/blog/` rather than `/blog`.
	///
	/// Never for an empty path: the root `/` is a rooted empty path, not a
	/// slash after nothing. The two addresses are distinct urls, so a server
	/// answering one can redirect the other to it, and a relative reference
	/// resolves inside a slashed path rather than beside its last segment
	/// ([`join`](Self::join)).
	pub fn has_trailing_slash(&self) -> bool {
		self.trailing_slash && !self.path.is_empty()
	}

	/// Set whether the path ends in `/`, ignored while the path is empty.
	pub fn with_trailing_slash(mut self, trailing_slash: bool) -> Self {
		self.trailing_slash = trailing_slash;
		self
	}

	/// Write each segment, param and fragment with everything but letters,
	/// digits and `-._~` escaped, ie `urn:li:share:1` as `urn%3Ali%3Ashare%3A1`,
	/// for a server that reads a bare `:`, `(` or `,` as its own grammar, ie a
	/// Rest.li one.
	///
	/// Kept by whatever is built from this url and by no string of it, so given
	/// to the base of an api it covers every request beneath.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// Url::coerce("https://api.beet.example/boards")
	/// 	.with_strict_escapes()
	/// 	.push("urn:board:1")
	/// 	.with_param("owner", "urn:person:(1,2)")
	/// 	.to_string()
	/// 	.xpect_eq(
	/// 		"https://api.beet.example/boards/urn%3Aboard%3A1\
	/// 		 ?owner=urn%3Aperson%3A%281%2C2%29",
	/// 	);
	/// ```
	pub fn with_strict_escapes(mut self) -> Self {
		self.strict_escapes = true;
		self
	}

	/// What this url leaves unescaped, `safe` unless its escapes are strict.
	fn safe<'a>(&self, safe: &'a str) -> &'a str {
		match self.strict_escapes {
			true => percent_ext::UNRESERVED,
			false => safe,
		}
	}

	/// Whether an encoded path string ends in a `/` after at least one
	/// segment, ie `/blog/` but not `/` or `//`.
	pub fn ends_in_slash(path: &str) -> bool {
		path.ends_with('/')
			&& path.split('/').any(|segment| !segment.is_empty())
	}

	/// The query params, decoded, in the order written.
	pub fn params(&self) -> &RequestParams { &self.params }

	/// The query params, mutably.
	pub fn params_mut(&mut self) -> &mut RequestParams { &mut self.params }

	/// The text of the last occurrence of `key`, see [`RequestParams::get`].
	pub fn get_param(&self, key: &str) -> Option<&str> { self.params.get(key) }

	/// Whether any occurrence names `key`.
	pub fn has_param(&self, key: &str) -> bool { self.params.contains(key) }

	/// Append `key=value`, returning self for chaining.
	pub fn with_param(
		mut self,
		key: impl Into<SmolStr>,
		value: impl Into<SmolStr>,
	) -> Self {
		self.params.push_text(key, value);
		self
	}

	/// Replace every occurrence of `key` with `key=value`, a value minted for
	/// the request that no earlier caller value may shadow.
	pub fn set_param(
		mut self,
		key: impl Into<SmolStr>,
		value: impl Into<SmolStr>,
	) -> Self {
		self.params.set(key, ParamInput::Text(value.into()));
		self
	}

	/// Append the bare `key`, a flag.
	pub fn with_flag(mut self, key: impl Into<SmolStr>) -> Self {
		self.params.push_bare(key);
		self
	}

	/// The fragment identifier, if present.
	pub fn fragment(&self) -> Option<&str> { self.fragment.as_deref() }

	/// Whether this is a place within the document at `page`, so a browser there
	/// goes to it and loads nothing.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// let within = Url::coerce("https://example.org/rules#parking");
	/// within
	/// 	.is_within(&Url::coerce("https://example.org/rules#pets"))
	/// 	.xpect_true();
	/// within
	/// 	.is_within(&Url::coerce("https://example.org/"))
	/// 	.xpect_false();
	/// ```
	pub fn is_within(&self, page: &Self) -> bool {
		let without = |url: &Self| Self {
			fragment: None,
			..url.clone()
		};
		self.fragment.is_some() && without(self) == without(page)
	}

	/// Set the fragment identifier.
	pub fn with_fragment(mut self, fragment: impl Into<SmolStr>) -> Self {
		self.fragment = Some(fragment.into());
		self
	}

	/// The path as it appears in the url, percent-encoded, with its leading `/`
	/// when [rooted](Self::is_rooted).
	///
	/// A rooted empty path is `/`; a relative empty path is the empty string.
	pub fn path_string(&self) -> String {
		let encoded = match self.scheme.is_opaque() {
			// an opaque payload is carried verbatim
			true => self.path.join("/"),
			false => self
				.path
				.iter()
				.map(|segment| {
					percent_ext::encode(
						segment,
						self.safe(percent_ext::PATH_SAFE),
					)
				})
				.collect::<Vec<_>>()
				.join("/"),
		};
		let slash = match self.has_trailing_slash() {
			true => "/",
			false => "",
		};
		match self.root {
			true => format!("/{encoded}{slash}"),
			false => format!("{encoded}{slash}"),
		}
	}

	/// The query string, percent-encoded, every occurrence in order.
	pub fn query_string(&self) -> String {
		self.params.to_query_escaping(
			self.safe(percent_ext::PARAM_KEY_SAFE),
			self.safe(percent_ext::PARAM_VALUE_SAFE),
		)
	}

	/// The address within an origin, the path and any query, ie
	/// `/edit?document=page.bsx`, what a tab's address bar shows past its
	/// origin.
	pub fn path_and_query(&self) -> String {
		match self.query_string() {
			query if query.is_empty() => self.path_string(),
			query => format!("{}?{query}", self.path_string()),
		}
	}

	/// The first path segment, if any.
	pub fn first_segment(&self) -> Option<&str> {
		self.path.first().map(|seg| seg.as_str())
	}

	/// The last path segment, if any.
	pub fn last_segment(&self) -> Option<&str> {
		self.path.last().map(|seg| seg.as_str())
	}

	/// Path segments starting from the given index.
	pub fn path_from(&self, index: usize) -> &[SmolStr] {
		if index >= self.path.len() {
			&[]
		} else {
			&self.path[index..]
		}
	}

	/// Resolve `other` against this url as a base, the RFC 3986 reference
	/// resolution a browser applies to an `href`.
	///
	/// `other` wins outright when it names another scheme or another host, and
	/// a rooted `other` replaces the path. A RELATIVE `other` merges: it is
	/// appended beside this url's last segment, so `next` from `/docs/intro`
	/// resolves to `/docs/next`, or inside a [slashed](Self::has_trailing_slash)
	/// one, so `next` from `/docs/` resolves to `/docs/next`, and `.`/`..`
	/// segments collapse.
	pub fn join(&self, other: Url) -> Url {
		if other.scheme != Scheme::None && other.scheme != self.scheme {
			return other;
		}
		if other.authority.is_some() {
			return other;
		}
		let mut resolved = self.clone();
		resolved.fragment = other.fragment;
		// an empty relative reference (`?q`, `#top`) keeps the base path whole,
		// and its query too unless it names one
		if !other.root && other.path.is_empty() {
			if !other.params.is_empty() {
				resolved.params = other.params;
			}
			return resolved;
		}
		resolved.params = other.params;
		resolved.trailing_slash = other.trailing_slash;
		resolved.path = match other.root {
			true => other.path,
			false => {
				// merge beside the base's last segment, as a relative `href`
				// does, or inside it when the base names a folder
				let mut merged = self.path.clone();
				if !self.has_trailing_slash() {
					merged.pop();
				}
				merged.extend(other.path);
				normalize_segments(merged)
			}
		};
		resolved
	}

	/// Push a path segment to the end of the path, which then ends in that
	/// segment rather than any trailing slash.
	pub fn push(mut self, segment: impl Into<SmolStr>) -> Self {
		self.path.push(segment.into());
		self.trailing_slash = false;
		self
	}

	/// Redirect this URL onto another's destination: a copy of `self` whose
	/// scheme, authority and path are taken from `other`, keeping `self`'s query
	/// params and fragment.
	///
	/// Used to forward a request to a new target without losing its existing
	/// query/body semantics, ie pointing a `run` command at a remote device:
	/// the caller's params survive, only the destination changes.
	pub fn forward(&self, other: &Url) -> Url {
		Url {
			scheme: other.scheme.clone(),
			authority: other.authority.clone(),
			root: other.root,
			path: other.path.clone(),
			trailing_slash: other.trailing_slash,
			params: self.params.clone(),
			fragment: self.fragment.clone(),
			strict_escapes: other.strict_escapes,
		}
	}

	/// Split an encoded path string into decoded segments, dropping the empty
	/// ones a `//` or a trailing `/` leaves behind.
	pub fn split_path(path: &str) -> Vec<SmolStr> {
		path.split('/')
			.filter(|segment| !segment.is_empty())
			.map(|segment| percent_ext::decode(segment, false))
			.collect()
	}
}

/// Split a leading `scheme:` off `input`, along with the `//` that may follow
/// it. A scheme is an alphanumeric word (plus `+-.`) before the first `:`, so a
/// relative path carrying a colon is not mistaken for one.
fn split_scheme(input: &str) -> (Scheme, &str) {
	let Some((maybe_scheme, rest)) = input.split_once(':') else {
		return (Scheme::None, input);
	};
	let is_scheme = !maybe_scheme.is_empty()
		&& maybe_scheme.bytes().all(|byte| {
			byte.is_ascii_alphanumeric()
				|| byte == b'+'
				|| byte == b'-'
				|| byte == b'.'
		});
	match is_scheme {
		true => (
			Scheme::from_str(maybe_scheme),
			rest.strip_prefix("//").unwrap_or(rest),
		),
		false => (Scheme::None, input),
	}
}

/// Collapse the `.` and `..` segments a merged relative reference leaves
/// behind. A `..` past the root is dropped, as a browser drops it.
fn normalize_segments(segments: Vec<SmolStr>) -> Vec<SmolStr> {
	let mut out: Vec<SmolStr> = Vec::with_capacity(segments.len());
	for segment in segments {
		match segment.as_str() {
			"." => {}
			".." => {
				out.pop();
			}
			_ => out.push(segment),
		}
	}
	out
}

/// Percent-coding, the wire form of every character a url component may not
/// carry literally.
///
/// Each component has its own safe set, since `&` delimits a query pair but is
/// ordinary in a path, and `?` begins a query but is ordinary in a fragment.
pub mod percent_ext {
	use crate::prelude::*;

	/// What is never escaped but for letters and digits, the unreserved marks
	/// of RFC 3986.
	pub const UNRESERVED: &str = "-._~";
	/// Legal unescaped in a path segment: the RFC 3986 unreserved set, the
	/// sub-delims, and the `:@` a segment may carry. `/` is absent, so a
	/// segment can never split itself in two.
	pub const PATH_SAFE: &str = "-._~!$&'()*+,;=:@";
	/// Legal unescaped in a query key: the path set minus the `&=+` that
	/// delimit pairs and encode spaces and the `:` that marks a param's JSON
	/// form, plus the `/?` that are ordinary once a query has begun. So a key
	/// ending in a bare `:` is always the marker.
	pub const PARAM_KEY_SAFE: &str = "-._~!$'()*,;@/?";
	/// Legal unescaped in a query value: the key set plus `:`, which marks
	/// nothing after the `=`. So `did:plc:x` stays readable and `{"w":1}`
	/// writes as `%7B%22w%22:1%7D`.
	pub const PARAM_VALUE_SAFE: &str = "-._~!$'()*,;:@/?";
	/// Legal unescaped in a fragment: the query set plus `&=+:`, none of which
	/// delimit anything after the `#`.
	pub const FRAGMENT_SAFE: &str = "-._~!$&'()*+,;=:@/?";

	/// `text` with every character outside the unreserved set and `safe`
	/// written as its `%XX` bytes.
	pub fn encode(text: &str, safe: &str) -> String {
		let mut out = String::with_capacity(text.len());
		for char in text.chars() {
			if char.is_ascii_alphanumeric() || safe.contains(char) {
				out.push(char);
			} else {
				push_escaped(&mut out, char);
			}
		}
		out
	}

	/// `segment` as the name of a file or a folder, no other's on any
	/// filesystem, and read back by [`decode`]: `%`, whatever is `reserved`
	/// and what one may not hold or keep as written is its `%XX` bytes.
	///
	/// - A letter that is another once its case is ignored, as a Mac's disk and
	///   a Windows one do: every capital.
	/// - A dot that hides the name, climbs out of its folder or is dropped from
	///   its end, as a space there is.
	/// - The first letter of a Windows device, ie `aux`.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// percent_ext::encode_name("notes", "").xpect_eq("notes");
	/// percent_ext::encode_name("Notes", "").xpect_eq("%4Eotes");
	/// percent_ext::encode_name("a:b", ":").xpect_eq("a%3Ab");
	/// ```
	pub fn encode_name(segment: &str, reserved: &str) -> String {
		let is_device = is_device(segment);
		let mut out = String::with_capacity(segment.len());
		for (index, char) in segment.char_indices() {
			let is_first = index == 0;
			let is_last = index + char.len_utf8() == segment.len();
			let is_escaped = match char {
				'%' => true,
				'.' if is_first || is_last => true,
				' ' if is_last => true,
				char => {
					(is_first && is_device)
						|| char.is_control()
						|| reserved.contains(char)
						|| !char
							.to_uppercase()
							.flat_map(char::to_lowercase)
							.eq([char])
				}
			};
			match is_escaped {
				true => push_escaped(&mut out, char),
				false => out.push(char),
			}
		}
		out
	}

	/// Whether Windows keeps `segment` for a device, whatever its extension.
	fn is_device(segment: &str) -> bool {
		let stem = segment.split('.').next().unwrap_or_default().trim_end();
		matches!(stem, "con" | "prn" | "aux" | "nul")
			|| ["com", "lpt"].iter().any(|device| {
				stem.strip_prefix(device).is_some_and(|number| {
					matches!(number.as_bytes(), [b'0'..=b'9'])
				})
			})
	}

	/// Write `char` as its `%XX` bytes.
	fn push_escaped(out: &mut String, char: char) {
		let mut buffer = [0u8; 4];
		for byte in char.encode_utf8(&mut buffer).as_bytes() {
			out.push_str(&format!("%{byte:02X}"));
		}
	}

	/// `text` with its `%XX` escapes decoded, and (when `plus_is_space`) `+`
	/// read as a space, the form-encoding convention a query carries.
	///
	/// Lenient: a malformed escape (`%zz`, a trailing `%`) is kept as the
	/// literal text it is, which [`encode`] then writes back as `%25zz`. Better
	/// a stable round trip than a rejected url at a seam that cannot fail.
	pub fn decode(text: &str, plus_is_space: bool) -> SmolStr {
		if !text.contains('%') && !(plus_is_space && text.contains('+')) {
			return SmolStr::new(text);
		}
		let bytes = text.as_bytes();
		let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
		let mut index = 0;
		while index < bytes.len() {
			match bytes[index] {
				b'+' if plus_is_space => {
					out.push(b' ');
					index += 1;
				}
				b'%' if index + 2 < bytes.len() => {
					match hex_pair(bytes[index + 1], bytes[index + 2]) {
						Some(byte) => {
							out.push(byte);
							index += 3;
						}
						None => {
							out.push(b'%');
							index += 1;
						}
					}
				}
				byte => {
					out.push(byte);
					index += 1;
				}
			}
		}
		// the decoded bytes may not be valid utf8 (a `%FF`), in which case the
		// text stands as written rather than becoming a replacement character
		match String::from_utf8(out) {
			Ok(decoded) => SmolStr::new(decoded),
			Err(_) => SmolStr::new(text),
		}
	}

	/// The byte two hex digits name, `None` if either is not a hex digit.
	fn hex_pair(high: u8, low: u8) -> Option<u8> {
		let digit = |byte: u8| (byte as char).to_digit(16);
		Some((digit(high)? * 16 + digit(low)?) as u8)
	}
}

impl core::fmt::Display for Url {
	fn fmt(
		&self,
		formatter: &mut core::fmt::Formatter<'_>,
	) -> core::fmt::Result {
		match (&self.scheme, &self.authority) {
			(Scheme::None, _) => write!(formatter, "{}", self.path_string())?,
			// an opaque scheme writes `scheme:payload`, never `scheme://`
			(scheme, _) if scheme.is_opaque() => {
				write!(formatter, "{scheme}:{}", self.path.join("/"))?
			}
			(scheme, Some(authority)) => write!(
				formatter,
				"{scheme}://{authority}{}",
				self.path_string()
			)?,
			(scheme, None) => {
				write!(formatter, "{scheme}://{}", self.path_string())?
			}
		};

		let query = self.query_string();
		if !query.is_empty() {
			write!(formatter, "?{query}")?;
		}
		if let Some(fragment) = &self.fragment {
			write!(
				formatter,
				"#{}",
				percent_ext::encode(
					fragment,
					self.safe(percent_ext::FRAGMENT_SAFE)
				)
			)?;
		}
		Ok(())
	}
}

/// A url's serde form is the string it displays as, so a scene, a frontmatter
/// block and a json payload all carry `"https://beetmania.beet.org/blog"` rather than a
/// struct nobody authored.
#[cfg(feature = "serde")]
impl serde::Serialize for Url {
	fn serialize<S: serde::Serializer>(
		&self,
		serializer: S,
	) -> core::result::Result<S::Ok, S::Error> {
		serializer.serialize_str(&self.to_string())
	}
}

#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for Url {
	fn deserialize<D: serde::Deserializer<'de>>(
		deserializer: D,
	) -> core::result::Result<Self, D::Error> {
		let text = alloc::string::String::deserialize(deserializer)?;
		Ok(Url::coerce(text))
	}
}

impl From<&str> for Url {
	fn from(value: &str) -> Self { Url::coerce(value) }
}

impl From<String> for Url {
	fn from(value: String) -> Self { Url::coerce(value) }
}
impl From<&String> for Url {
	fn from(value: &String) -> Self { Url::coerce(value) }
}
impl From<SmolStr> for Url {
	fn from(value: SmolStr) -> Self { Url::coerce(value.as_str()) }
}
impl From<&Url> for Url {
	fn from(value: &Url) -> Self { value.clone() }
}

/// A path url, rooted exactly when the [`SmolPath`] is.
impl From<SmolPath> for Url {
	fn from(value: SmolPath) -> Url { Url::coerce(value.as_str()) }
}

/// A key is a RELATIVE url: a [`FwdPath`] has no root by design, so rooting
/// one here would invent a distinction it never carried.
impl From<FwdPath> for Url {
	fn from(value: FwdPath) -> Url {
		Url::coerce(value.as_str()).with_rooted(false)
	}
}

impl From<Cow<'_, str>> for Url {
	fn from(value: Cow<'_, str>) -> Self { Url::coerce(value) }
}
impl From<&Cow<'_, str>> for Url {
	fn from(value: &Cow<'_, str>) -> Self { Url::coerce(value) }
}

/// The transport scheme of a URL.
#[derive(Debug, Default, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Scheme {
	/// No scheme specified, ie an absolute or relative path.
	#[default]
	None,
	/// `http`
	Http,
	/// `https`
	Https,
	/// `file`
	File,
	/// `ws`
	Ws,
	/// `wss`
	Wss,
	/// `data` — inline data URIs (RFC 2397).
	Data,
	/// `mailto` — email addresses.
	MailTo,
	/// `tel` — telephone numbers.
	Tel,
	/// `javascript` — inline script execution.
	JavaScript,
	/// `blob` — binary large object references.
	Blob,
	/// `cid` — content identifiers (RFC 2392).
	Cid,
	/// `about` — browser internal pages, ie `about:blank`.
	About,
	/// `chrome` — browser internal pages.
	Chrome,
	/// A scheme not covered by the named variants.
	Other(String),
}

impl Scheme {
	/// Parse a scheme from a string.
	pub fn from_str(scheme: &str) -> Self {
		match scheme.to_ascii_lowercase().as_str() {
			"http" => Self::Http,
			"https" => Self::Https,
			"file" => Self::File,
			"ws" => Self::Ws,
			"wss" => Self::Wss,
			"data" => Self::Data,
			"mailto" => Self::MailTo,
			"tel" => Self::Tel,
			"javascript" => Self::JavaScript,
			"blob" => Self::Blob,
			"cid" => Self::Cid,
			"about" => Self::About,
			"chrome" => Self::Chrome,
			"" => Self::None,
			other => Self::Other(other.to_string()),
		}
	}

	/// The canonical string representation of the scheme.
	pub fn as_str(&self) -> &str {
		match self {
			Self::None => "",
			Self::Http => "http",
			Self::Https => "https",
			Self::File => "file",
			Self::Ws => "ws",
			Self::Wss => "wss",
			Self::Data => "data",
			Self::MailTo => "mailto",
			Self::Tel => "tel",
			Self::JavaScript => "javascript",
			Self::Blob => "blob",
			Self::Cid => "cid",
			Self::About => "about",
			Self::Chrome => "chrome",
			Self::Other(scheme) => scheme.as_str(),
		}
	}

	/// Whether this is an HTTP-based scheme.
	pub fn is_http(&self) -> bool { matches!(self, Self::Http | Self::Https) }

	/// Whether this is a WebSocket scheme.
	pub fn is_ws(&self) -> bool { matches!(self, Self::Ws | Self::Wss) }

	/// The scheme's well-known default port, if any.
	pub fn default_port(&self) -> Option<u16> {
		match self {
			Self::Http | Self::Ws => Some(80),
			Self::Https | Self::Wss => Some(443),
			_ => None,
		}
	}

	/// Whether this scheme uses TLS.
	pub fn is_secure(&self) -> bool { matches!(self, Self::Https | Self::Wss) }

	/// Whether this scheme uses a hierarchical authority (host) component.
	///
	/// Non-hierarchical schemes like `mailto:`, `tel:`, `data:`, `about:`,
	/// `blob:` place their content directly in the path with no authority.
	pub fn is_hierarchical(&self) -> bool {
		matches!(
			self,
			Self::Http
				| Self::Https
				| Self::File | Self::Ws
				| Self::Wss | Self::Chrome
		) || self.is_extension()
	}

	/// Whether this is a browser extension's own pages, ie `chrome-extension`
	/// or `moz-extension`, each naming the extension as its host.
	pub fn is_extension(&self) -> bool {
		matches!(self, Self::Other(scheme) if scheme.ends_with("-extension"))
	}

	/// Whether this scheme's payload is opaque, ie carried verbatim as one path
	/// segment, neither split on `/` nor percent-coded.
	///
	/// Every named scheme but [`None`](Self::None) that is not
	/// [hierarchical](Self::is_hierarchical): a `data:` payload, a `mailto:`
	/// address and a `javascript:` expression are content, not paths.
	pub fn is_opaque(&self) -> bool {
		!self.is_hierarchical() && *self != Self::None
	}
}

impl core::fmt::Display for Scheme {
	fn fmt(
		&self,
		formatter: &mut core::fmt::Formatter<'_>,
	) -> core::fmt::Result {
		write!(formatter, "{}", self.as_str())
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// No two names are one to a disk ignoring case or dropping what ends a
	/// name, and each reads back.
	#[crate::test]
	fn encodes_a_name_of_its_own() {
		let names = [
			"notes", "Notes", "NOTES", "notes.", "notes ", ".notes", "%4Eotes",
			"été", "Été", "ς", "σ", "Σ", "aux", "AUX", "aux.md", "com1",
			"comb", "\u{7}", "日本", ".", "..",
		];
		let mut encoded = HashSet::<String>::default();
		for name in names {
			let file = percent_ext::encode_name(name, "");
			percent_ext::decode(&file, false).xpect_eq(name);
			file.to_lowercase()
				.to_uppercase()
				.xpect_eq(file.to_uppercase());
			file.ends_with(['.', ' ']).xpect_false();
			file.starts_with("aux").xpect_false();
			encoded.insert(file.to_uppercase()).xpect_true();
		}
		percent_ext::encode_name("comb", "").xpect_eq("comb");
		percent_ext::encode_name("日本", "").xpect_eq("日本");
	}

	// -- Scheme tests --

	#[crate::test]
	fn scheme_parsing() {
		Scheme::from_str("http").xpect_eq(Scheme::Http);
		Scheme::from_str("HTTPS").xpect_eq(Scheme::Https);
		Scheme::from_str("file").xpect_eq(Scheme::File);
		Scheme::from_str("ws").xpect_eq(Scheme::Ws);
		Scheme::from_str("wss").xpect_eq(Scheme::Wss);
		Scheme::from_str("data").xpect_eq(Scheme::Data);
		Scheme::from_str("mailto").xpect_eq(Scheme::MailTo);
		Scheme::from_str("tel").xpect_eq(Scheme::Tel);
		Scheme::from_str("javascript").xpect_eq(Scheme::JavaScript);
		Scheme::from_str("blob").xpect_eq(Scheme::Blob);
		Scheme::from_str("cid").xpect_eq(Scheme::Cid);
		Scheme::from_str("about").xpect_eq(Scheme::About);
		Scheme::from_str("chrome").xpect_eq(Scheme::Chrome);
		Scheme::from_str("").xpect_eq(Scheme::None);
		Scheme::from_str("custom")
			.xpect_eq(Scheme::Other("custom".to_string()));
	}

	/// An extension's page names the extension as its host, not in its path.
	#[crate::test]
	fn parses_an_extension_page() {
		for page in [
			"chrome-extension://abcdef/sites/take-back?site=a",
			"moz-extension://0-1-2/sites/take-back?site=a",
		] {
			let url = Url::coerce(page);
			url.path().join("/").xpect_eq("sites/take-back");
			url.host().is_some().xpect_true();
			url.to_string().xpect_eq(page);
		}
	}

	#[crate::test]
	fn scheme_classification() {
		Scheme::Http.is_http().xpect_true();
		Scheme::Https.is_http().xpect_true();
		Scheme::Ws.is_http().xpect_false();
		Scheme::Ws.is_ws().xpect_true();
		Scheme::Https.is_secure().xpect_true();
		Scheme::Http.is_secure().xpect_false();
		Scheme::Http.to_string().xpect_eq("http");
		Scheme::None.to_string().xpect_eq("");
		for scheme in [
			Scheme::Http,
			Scheme::Https,
			Scheme::File,
			Scheme::Ws,
			Scheme::Wss,
			Scheme::Chrome,
		] {
			scheme.is_hierarchical().xpect_true();
			scheme.is_opaque().xpect_false();
		}
		for scheme in [
			Scheme::Blob,
			Scheme::MailTo,
			Scheme::Tel,
			Scheme::Data,
			Scheme::About,
			Scheme::Cid,
			Scheme::JavaScript,
		] {
			scheme.is_hierarchical().xpect_false();
			scheme.is_opaque().xpect_true();
		}
		// a scheme-less reference is neither: it is a plain path
		Scheme::None.is_opaque().xpect_false();
	}

	// -- Url parsing tests --

	#[crate::test]
	fn parses_full_url() {
		let url = Url::coerce("https://example.com/api/users?limit=10#results");
		url.scheme().clone().xpect_eq(Scheme::Https);
		url.authority().unwrap().xpect_eq("example.com");
		url.path()
			.clone()
			.xpect_eq(vec!["api".to_string(), "users".to_string()]);
		url.is_rooted().xpect_true();
		url.is_external().xpect_true();
		url.get_param("limit").unwrap().xpect_eq("10");
		url.fragment().unwrap().xpect_eq("results");
	}

	#[crate::test]
	fn parses_the_shorthands() {
		// the `//` after the scheme is optional
		let url = Url::coerce("http:example.com/api/users");
		url.scheme().clone().xpect_eq(Scheme::Http);
		url.authority().unwrap().xpect_eq("example.com");
		url.path()
			.clone()
			.xpect_eq(vec!["api".to_string(), "users".to_string()]);
		// an authority with no path at all
		let url = Url::coerce("https://example.com");
		url.authority().unwrap().xpect_eq("example.com");
		url.path().xpect_empty();
		url.is_rooted().xpect_true();
		// a port rides the authority
		Url::coerce("http://localhost:8080/api")
			.authority()
			.unwrap()
			.xpect_eq("localhost:8080");
		// an empty fragment is no fragment
		Url::coerce("/path#").fragment().xpect_none();
		// `file:` has no host, so its path starts at the third slash
		let url = Url::coerce("file:///home/user/doc.txt");
		url.scheme().clone().xpect_eq(Scheme::File);
		url.authority().xpect_none();
		url.last_segment().unwrap().xpect_eq("doc.txt");
	}

	/// The distinction a type without a `root` field cannot carry: an authority
	/// implies a rooted path, a leading `/` declares one, and anything else is
	/// a reference resolved against the document that holds it.
	#[crate::test]
	fn tracks_rootedness() {
		Url::coerce("/blog/post-1").is_rooted().xpect_true();
		Url::coerce("blog/post-1").is_rooted().xpect_false();
		Url::coerce("https://beetmania.beet.org/blog")
			.is_rooted()
			.xpect_true();
		// ..and it survives the round trip in both directions
		Url::coerce("blog/post-1")
			.to_string()
			.xpect_eq("blog/post-1");
		Url::coerce("/blog/post-1")
			.to_string()
			.xpect_eq("/blog/post-1");
		// a rooted empty path is the root itself; a relative one is nothing
		Url::default().to_string().xpect_eq("/");
		Url::default().with_rooted(false).to_string().xpect_eq("");
	}

	/// Components are held decoded and written encoded, so a segment carrying a
	/// space, a slash or a `&` survives the round trip intact.
	#[crate::test]
	fn round_trips_percent_encoding() {
		let url = Url::coerce("/assets/my%20card.png");
		url.last_segment().unwrap().xpect_eq("my card.png");
		url.to_string().xpect_eq("/assets/my%20card.png");
		// a raw space is repaired rather than carried
		Url::coerce("/assets/my card.png")
			.to_string()
			.xpect_eq("/assets/my%20card.png");
		// a `/` inside a segment can never split it back in two
		Url::default().push("a/b").to_string().xpect_eq("/a%2Fb");
		// query values decode `%XX` and the form-encoded `+`, and render back
		// in the order written, a bare key bare
		let url = Url::coerce("/search?q=tom+%26+jerry&empty");
		url.get_param("q").unwrap().xpect_eq("tom & jerry");
		url.has_param("empty").xpect_true();
		url.to_string()
			.xpect_eq("/search?q=tom%20%26%20jerry&empty");
		// non-ascii is utf8 bytes, and decodes back
		let url = Url::coerce("/caf\u{e9}");
		url.to_string().xpect_eq("/caf%C3%A9");
		Url::coerce("/caf%C3%A9")
			.last_segment()
			.unwrap()
			.xpect_eq("caf\u{e9}");
		// a malformed escape stays literal, then encodes to a stable form
		Url::coerce("/a%zz").to_string().xpect_eq("/a%25zz");
	}

	/// What a base escapes is escaped in every url built from it, and names the
	/// same thing to whoever reads it.
	#[crate::test]
	fn escapes_strictly() {
		let base = Url::coerce("https://a.example/v1").with_strict_escapes();
		let url = base.push("urn:li:share:1").with_param("q", "(a,b):*'c'");
		url.to_string().xpect_eq(
			"https://a.example/v1/urn%3Ali%3Ashare%3A1?q=%28a%2Cb%29%3A%2A%27c%27",
		);
		let read = Url::coerce(url.to_string());
		read.path().xpect_eq(url.path().clone());
		read.params().xpect_eq(url.params().clone());
	}

	/// A bare key is one urls agree on however it was made, and order is
	/// meaning.
	#[crate::test]
	fn params_keep_bare_keys_and_order() {
		Url::coerce("/a")
			.with_flag("v")
			.xpect_eq(Url::coerce("/a?v"));
		Url::coerce("/a?v").xpect_not_eq(Url::coerce("/a?v="));
		Url::coerce("/a?b=1&a=2").xpect_not_eq(Url::coerce("/a?a=2&b=1"));
		Url::coerce("/a?b=1&a=2").to_string().xpect_eq("/a?b=1&a=2");
		Url::coerce("/a?k=1&j&k=2")
			.set_param("k", "3")
			.to_string()
			.xpect_eq("/a?k=3&j");
	}

	/// The opaque schemes carry their payload verbatim: never split on `/`,
	/// never percent-coded, and `?`/`#` inside a data payload are content.
	#[crate::test]
	fn round_trips_media_bytes() {
		let bytes =
			MediaBytes::new(MediaType::Png, vec![0x89, b'P', b'N', b'G']);
		let url = Url::from_media_bytes(&bytes);
		url.to_string().xpect_eq("data:image/png;base64,iVBORw==");
		Url::coerce(url.to_string())
			.media_bytes()
			.unwrap()
			.xpect_eq(bytes);
		let plain = Url::coerce("data:,a%20b").media_bytes().unwrap();
		plain.media_type().clone().xpect_eq(MediaType::Text);
		plain.bytes().to_vec().xpect_eq(b"a b".to_vec());
		Url::coerce("data:image/svg+xml;charset=utf-8;base64,PHN2Zy8+")
			.media_bytes()
			.unwrap()
			.media_type()
			.clone()
			.xpect_eq(MediaType::Svg);
		Url::coerce("https://example.com").media_bytes().xpect_err();
		Url::coerce("data:image/png;base64")
			.media_bytes()
			.xpect_err();
	}

	#[crate::test]
	fn keeps_opaque_payloads_verbatim() {
		let url = Url::coerce("data:text/plain;base64,SGVsbG8=");
		url.scheme().clone().xpect_eq(Scheme::Data);
		url.path()
			.clone()
			.xpect_eq(vec!["text/plain;base64,SGVsbG8=".to_string()]);
		let raw = "data:text/html,<h1>Hello!</h1><p>not-query-param=no</p>";
		Url::coerce(raw).to_string().xpect_eq(raw);
		for raw in [
			"about:blank",
			"mailto:user@example.com",
			"tel:+1-555-0100",
			"javascript:void(0)",
			"cid:part1@example.com",
		] {
			Url::coerce(raw).to_string().xpect_eq(raw);
		}
		// a mailto still carries an ordinary query
		let url = Url::coerce("mailto:user@example.com?subject=Hello");
		url.get_param("subject").unwrap().xpect_eq("Hello");
		url.to_string()
			.xpect_eq("mailto:user@example.com?subject=Hello");
		// `blob:` keeps its origin in the opaque payload, not the authority
		let url = Url::coerce("blob:https://example.com/abc-123");
		url.authority().xpect_none();
		url.to_string().xpect_eq("blob:https://example.com/abc-123");
		// `chrome:` IS hierarchical, so its first segment is a host
		Url::coerce("chrome://settings/privacy")
			.authority()
			.unwrap()
			.xpect_eq("settings");
	}

	/// A url leads out of its runtime by naming a host or a scheme.
	#[crate::test]
	fn classifies_what_leads_out() {
		for (url, is_external) in [
			("https://example.org/a", true),
			("mailto:ada@example.org", true),
			("tel:+61255501234", true),
			("/about", false),
			("./next", false),
			("?page=2", false),
			("#sowing", false),
		] {
			(url, Url::coerce(url).is_external()).xpect_eq((url, is_external));
		}
	}

	/// The three entry points, by what each promises.
	#[crate::test]
	fn gates_authored_urls() {
		// `parse` rejects only what no encoding repairs
		Url::parse("/blog").unwrap().to_string().xpect_eq("/blog");
		Url::parse("/my file.png")
			.unwrap()
			.to_string()
			.xpect_eq("/my%20file.png");
		Url::parse("")
			.unwrap_err()
			.to_string()
			.xpect_contains("empty string");
		Url::parse("/a\nb")
			.unwrap_err()
			.to_string()
			.xpect_contains("control character");
		// `parse_absolute` additionally demands a scheme and a host
		Url::parse_absolute("https://beetmania.beet.org/blog")
			.unwrap()
			.is_external()
			.xpect_true();
		for relative in ["/blog", "blog", "beetmania.beet.org/blog"] {
			Url::parse_absolute(relative)
				.unwrap_err()
				.to_string()
				.xpect_contains("expected a scheme and a host");
		}
	}

	#[crate::test]
	fn file_extension_classification() {
		let extension =
			|url: &str| Url::coerce(url).file_extension().map(str::to_string);
		// served files carry a real extension
		extension("/assets/blog/x.jpg").unwrap().xpect_eq("jpg");
		extension("/style.css").unwrap().xpect_eq("css");
		extension("/index.html").unwrap().xpect_eq("html");
		// page routes do not
		extension("/about").xpect_none();
		extension("/blog/post-6").xpect_none();
		extension("/").xpect_none();
		// a leading-dot segment is not an extension (empty stem)
		extension("/.gitignore").xpect_none();
	}

	/// Reference resolution: another origin wins outright, a rooted path
	/// replaces, and a relative one merges beside the base's last segment.
	#[crate::test]
	fn resolves_references() {
		let base = Url::coerce("https://beetmania.beet.org/docs/intro?stale=1");
		let join = |href: &str| base.join(Url::coerce(href)).to_string();
		join("next").xpect_eq("https://beetmania.beet.org/docs/next");
		join("/blog").xpect_eq("https://beetmania.beet.org/blog");
		join("../blog/x").xpect_eq("https://beetmania.beet.org/blog/x");
		join("./sibling").xpect_eq("https://beetmania.beet.org/docs/sibling");
		join("https://other.example/x").xpect_eq("https://other.example/x");
		// the base's query does not leak onto the resolved reference
		join("next?fresh=1")
			.xpect_eq("https://beetmania.beet.org/docs/next?fresh=1");
		// an empty path keeps the base path, and its query unless replaced
		join("#top")
			.xpect_eq("https://beetmania.beet.org/docs/intro?stale=1#top");
		join("?fresh=1")
			.xpect_eq("https://beetmania.beet.org/docs/intro?fresh=1");
		// a slashed base is a folder, so a reference resolves inside it
		Url::coerce("/docs/")
			.join(Url::coerce("next/"))
			.to_string()
			.xpect_eq("/docs/next/");
	}

	/// A trailing slash survives the round trip, distinguishing `/blog/` from
	/// `/blog`, while the root and an empty path never carry one.
	#[crate::test]
	fn keeps_trailing_slash() {
		let slashed = Url::coerce("https://beetmania.beet.org/blog/foo/?q=1");
		slashed.has_trailing_slash().xpect_true();
		slashed.path().xpect_eq(["blog", "foo"]);
		slashed
			.to_string()
			.xpect_eq("https://beetmania.beet.org/blog/foo/?q=1");
		(slashed == Url::coerce("https://beetmania.beet.org/blog/foo?q=1"))
			.xpect_false();
		slashed
			.clone()
			.with_trailing_slash(false)
			.to_string()
			.xpect_eq("https://beetmania.beet.org/blog/foo?q=1");
		slashed
			.push("bar")
			.to_string()
			.xpect_eq("https://beetmania.beet.org/blog/foo/bar?q=1");
		for unslashed in ["/", "//", "https://beetmania.beet.org/", "/blog"] {
			Url::coerce(unslashed).has_trailing_slash().xpect_false();
		}
		Url::default()
			.with_trailing_slash(true)
			.to_string()
			.xpect_eq("/");
	}

	#[crate::test]
	fn forward_keeps_query_swaps_destination() {
		// caller's params survive, destination scheme/authority/path are replaced.
		Url::coerce("/run/led?bright=on#top")
			.forward(&Url::coerce("https://device.local:8080/led"))
			.to_string()
			.xpect_eq("https://device.local:8080/led?bright=on#top");
	}

	#[crate::test]
	fn builder_chaining() {
		Url::default()
			.with_scheme(Scheme::Https)
			.with_authority("example.com")
			.with_path(vec!["api".into()])
			.with_param("key", "val")
			.with_fragment("top")
			.to_string()
			.xpect_eq("https://example.com/api?key=val#top");
		// a flag renders bare and parses back as one, so it survives the wire
		let flagged = Url::coerce("/package").with_flag("verbose");
		flagged.has_param("verbose").xpect_true();
		flagged.to_string().xpect_eq("/package?verbose");
		Url::coerce(flagged.to_string())
			.has_param("verbose")
			.xpect_true();
		let url: Url = "https://example.com/path".into();
		url.scheme().clone().xpect_eq(Scheme::Https);
	}

	#[crate::test]
	fn splits_paths_and_queries() {
		Url::split_path("").xpect_empty();
		Url::split_path("/").xpect_empty();
		Url::split_path("//").xpect_empty();
		Url::split_path("/a//b/")
			.xpect_eq(vec!["a".to_string(), "b".to_string()]);
		Url::coerce("/api/users/123")
			.path_string()
			.xpect_eq("/api/users/123");
		Url::default().path_string().xpect_eq("/");
		let url = Url::coerce("/api/users/123");
		url.first_segment().unwrap().xpect_eq("api");
		url.last_segment().unwrap().xpect_eq("123");
		url.path_from(1).xpect_eq(["users", "123"]);
		url.path_from(10).len().xpect_eq(0);
	}
}
