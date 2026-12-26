//! [`Outbound`]: the requests made to addresses others gave.
use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;

/// Requests to an address someone else chose: the host a did or a handle
/// names, an app's metadata, a syncer's endpoint. It must be a public https
/// host, unless whoever asks is on this machine alone, no redirect is followed
/// unseen, an answer is bounded in size and time, and what a refusal said is
/// never repeated, since it may be of somewhere only this machine reaches.
///
/// A name resolving to a private address is not caught here, the resolver
/// being the platform's: a host on a network with something to protect gives
/// the process no route to it.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub(crate) struct Outbound {
	/// Whether this machine's own addresses are let through.
	pub local: bool,
}

impl Outbound {
	/// The most taken of an answer read here.
	pub const BOUNDS: AnswerBounds = AnswerBounds {
		max_bytes: 1_000_000,
		timeout: Duration::from_secs(10),
	};
	/// The most of a document kept in memory, one of thousands: what an app
	/// or a did says of itself.
	pub const NAMED: AnswerBounds = AnswerBounds {
		max_bytes: 64_000,
		..Self::BOUNDS
	};
	/// How many redirects [`follow`](Self::follow) takes.
	const MAX_HOPS: usize = 3;

	/// The requests of whoever is at `url`, or asks a service there.
	pub fn of(url: &str) -> Self {
		Self {
			local: Url::parse(url).is_ok_and(|url| {
				url.authority().is_some_and(Self::is_loopback)
			}),
		}
	}

	/// `request` with no redirect followed and its answer bounded, by
	/// [`BOUNDS`](Self::BOUNDS) where it says nothing of its own.
	pub fn bounded(request: Request) -> Request {
		let bounds = request.bounds.unwrap_or(Self::BOUNDS);
		request.with_redirects(Redirects::None).with_bounds(bounds)
	}

	/// Send `request`, its answer bounded.
	pub async fn send(&self, request: Request) -> Result<Response> {
		self.check(request.url())?;
		Self::bounded(request).send().await
	}

	/// Send `request` for the bytes it answers.
	#[cfg(feature = "pds_host")]
	pub async fn bytes(&self, request: Request) -> Result<Bytes> {
		let url = request.url().to_string();
		Self::answered(&url, self.send(request).await?).await
	}

	/// Send `request` for the json it answers.
	#[cfg(feature = "pds_host")]
	pub async fn json(&self, request: Request) -> Result<Value> {
		Value::parse_json(core::str::from_utf8(&self.bytes(request).await?)?)
	}

	/// The bytes at `url`, through a few redirects, each address checked as
	/// the first is.
	pub async fn follow(&self, url: &str) -> Result<Bytes> {
		let mut url = url.to_string();
		for _ in 0..=Self::MAX_HOPS {
			let response = self.send(Request::get(url.as_str())).await?;
			let next = response
				.status()
				.is_redirect()
				.then(|| response.headers().first_raw("location"))
				.flatten();
			match next {
				// one within the same host names no address to check
				Some(next) if next.starts_with('/') => {
					let from = Url::parse(&url)?;
					url = format!(
						"{}://{}{next}",
						from.scheme(),
						from.authority().unwrap_or_default()
					);
				}
				Some(next) => url = next.to_string(),
				None => return Self::answered(&url, response).await,
			}
		}
		bevybail!("more than {} redirects", Self::MAX_HOPS)
	}

	/// The body `response` holds, `url` having answered it.
	pub async fn answered(url: &str, response: Response) -> Result<Bytes> {
		match response.status().is_ok() {
			true => response.body.into_bytes().await,
			false => bevybail!("`{url}` answered {}", response.status()),
		}
	}

	/// Refuse a url that is no public https address.
	pub fn check(&self, url: &Url) -> Result {
		let refusal =
			|| PdsRefusal::invalid(format!("`{url}` is no public https url"));
		let authority = url.authority().ok_or_else(refusal)?;
		if self.local && Self::is_loopback(authority) {
			return OK;
		}
		let host = Self::host(authority);
		let named = host.contains('.')
			&& !host.ends_with(".local")
			&& !host.ends_with(".internal")
			&& !host.ends_with(".localhost")
			// a last label with no letter is an address, never a name
			&& host
				.rsplit('.')
				.next()
				.is_some_and(|label| {
					label.starts_with(|char: char| char.is_ascii_alphabetic())
				});
		match url.scheme() == &Scheme::Https
			&& !authority.contains('@')
			&& named
		{
			true => OK,
			false => Err(refusal().into()),
		}
	}

	/// The scheme `authority` is asked by: `http` for this machine's own where
	/// that is let through, as atproto's development servers are, else `https`.
	pub fn scheme(&self, authority: &str) -> &'static str {
		match self.local && Self::is_loopback(authority) {
			true => "http",
			false => "https",
		}
	}

	fn host(authority: &str) -> &str {
		match authority.strip_prefix('[') {
			Some(rest) => rest.split(']').next().unwrap_or_default(),
			None => authority.split(':').next().unwrap_or_default(),
		}
	}

	fn is_loopback(authority: &str) -> bool {
		matches!(Self::host(authority), "127.0.0.1" | "localhost" | "::1")
	}
}

#[cfg(test)]
mod test {
	use super::*;

	#[beet_core::test]
	fn reaches_only_public_names() {
		let public = Outbound::of("https://pds.example");
		for (url, allowed) in [
			("https://app.example/client.json", true),
			("http://app.example/client.json", false),
			("https://127.0.0.1/", false),
			("https://10.0.0.8:8443/", false),
			("https://169.254.169.254/latest", false),
			("https://[::1]/", false),
			("https://localhost:80/", false),
			("https://printer.local/", false),
			("https://metadata.google.internal/", false),
			("https://user@app.example/", false),
		] {
			public
				.check(&Url::parse(url).unwrap())
				.is_ok()
				.xpect_eq(allowed);
		}
		Outbound::of("http://127.0.0.1:2583")
			.check(&Url::parse("http://127.0.0.1:9000/").unwrap())
			.unwrap();
	}
}
