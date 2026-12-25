use beet_core::prelude::*;

/// A site as both browsers name one, their match pattern with every path, ie
/// `https://www.example.org/*`. A `*` in place of the scheme is `http` and
/// `https`, and a leading `*.` is the host and every name below it. No pattern
/// tells a port apart.
///
/// ```
/// # use beet_browser::prelude::*;
/// # use beet_core::prelude::*;
/// let site = SitePattern::new("https://*.example.org/*");
/// let covers = |inner: &str| site.covers(&SitePattern::new(inner));
/// covers("https://www.example.org/*").xpect_true();
/// covers("https://example.org/*").xpect_true();
/// covers("http://example.org/*").xpect_false();
/// covers("https://example.org.elsewhere.example/*").xpect_false();
/// SitePattern::parse("https://example.org/inbox").unwrap_err();
/// ```
#[derive(
	Debug,
	Clone,
	PartialEq,
	Eq,
	Hash,
	Reflect,
	serde::Serialize,
	serde::Deserialize,
	StringPrimitive,
)]
#[serde(try_from = "SmolStr", into = "SmolStr")]
pub struct SitePattern(SmolStr);

impl SitePattern {
	/// Parse a match pattern, refusing one a browser would and one naming less
	/// than a site, held lowercase.
	pub fn parse(pattern: &str) -> Result<Self> {
		let Some((scheme, rest)) = pattern.split_once("://") else {
			bevybail!("a site names its scheme, ie `https://`: {pattern:?}");
		};
		if !matches!(scheme, "http" | "https" | "*") {
			bevybail!("a site is on http or https: {pattern:?}");
		}
		let Some(host) = rest.strip_suffix("/*") else {
			bevybail!("a site is every path of its host, `/*`: {pattern:?}");
		};
		let name = host.strip_prefix("*.").unwrap_or(host);
		let valid = |ch: char| {
			ch.is_ascii_alphanumeric()
				|| matches!(ch, '.' | '-' | '_' | ':' | '[' | ']')
		};
		// `*` alone is every host there is
		if host != "*" && (name.is_empty() || !name.chars().all(valid)) {
			bevybail!("not the host of a site: {pattern:?}");
		}
		if name.contains(':') && !name.starts_with('[') {
			bevybail!("no site is told apart by its port: {pattern:?}");
		}
		Self(pattern.to_ascii_lowercase().into()).xok()
	}

	/// A pattern written in code; authored input goes through
	/// [`parse`](Self::parse).
	///
	/// # Panics
	///
	/// Panics if the pattern is invalid.
	pub fn new(pattern: &str) -> Self { Self::parse(pattern).unwrap() }

	/// The site `url` is on, whatever its port, which no pattern tells apart.
	///
	/// ## Errors
	/// Errors where the url is on no site, ie a file's.
	pub fn of(url: &Url) -> Result<Self> {
		match (url.scheme(), url.host()) {
			(Scheme::Http, Some(host)) => {
				Self::parse(&format!("http://{host}/*"))
			}
			(Scheme::Https, Some(host)) => {
				Self::parse(&format!("https://{host}/*"))
			}
			_ => bevybail!("{url} is on no site"),
		}
	}

	/// The scheme and the host.
	fn parts(&self) -> (&str, &str) {
		self.0
			.strip_suffix("/*")
			.and_then(|site| site.split_once("://"))
			.unwrap_or_default()
	}

	/// The host, with its `*.` where it has one.
	pub fn host(&self) -> &str { self.parts().1 }

	/// Whether every page of `inner` is one of this.
	pub fn covers(&self, inner: &SitePattern) -> bool {
		let (scheme, host) = self.parts();
		let (inner_scheme, inner_host) = inner.parts();
		(scheme == "*" || scheme == inner_scheme)
			&& (host == "*"
				|| host == inner_host
				|| host.strip_prefix("*.").is_some_and(|domain| {
					let inner =
						inner_host.strip_prefix("*.").unwrap_or(inner_host);
					inner == domain
						|| inner
							.strip_suffix(domain)
							.is_some_and(|below| below.ends_with('.'))
				}))
	}

	/// The [partition](beet_net::prelude::PartitionId) what is kept of this
	/// site lives in, within the alphabet of one.
	pub fn partition(&self) -> SmolStr {
		let (scheme, host) = self.parts();
		format!("{scheme}:{host}")
			// what no host holds, so no two sites share one
			.replace(['*', '[', ']'], "~")
			.into()
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use beet_net::prelude::*;

	#[beet_core::test]
	fn refuses_less_than_a_site() {
		for pattern in [
			"example.org",
			"ftp://example.org/*",
			"https://example.org",
			"https://example.org/inbox/*",
			"https://example.org:8080/*",
			"https://user@example.org/*",
			"https://example.org\\@elsewhere.example/*",
			"https://a.*.example.org/*",
			"https:///*",
		] {
			SitePattern::parse(pattern).unwrap_err();
		}
	}

	#[beet_core::test]
	fn covers_what_is_within_it() {
		let covers = |outer: &str, inner: &str| {
			SitePattern::new(outer).covers(&SitePattern::new(inner))
		};
		covers("*://*/*", "http://example.org/*").xpect_true();
		covers("https://example.org/*", "https://www.example.org/*")
			.xpect_false();
		covers("https://*.example.org/*", "https://badexample.org/*")
			.xpect_false();
		covers("https://www.example.org/*", "https://*.example.org/*")
			.xpect_false();
	}

	/// Each site is kept apart, whatever its host is written as.
	#[beet_core::test]
	fn names_a_partition() {
		for pattern in [
			"https://example.org/*",
			"*://*.example.org/*",
			"http://[::1]/*",
			"*://*/*",
		] {
			PartitionId::parse(&SitePattern::new(pattern).partition()).unwrap();
		}
	}
}
