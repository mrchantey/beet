//! [`Outbound`]: the requests a host makes to addresses others gave it.
use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;

/// Requests to an address someone else chose: a client's metadata, a
/// syncer's endpoint, the service a did names. It must be a public https
/// host, unless this host is itself on this machine alone, no redirect is
/// followed, and an answer is bounded in size and time.
///
/// A name resolving to a private address is not caught here, the resolver
/// being the platform's: a host on a network with something to protect gives
/// the process no route to it.
#[derive(Debug, Clone, Copy)]
pub(super) struct Outbound {
	/// Whether this machine's own addresses are let through.
	pub local: bool,
}

impl Outbound {
	const TIMEOUT: Duration = Duration::from_secs(10);
	/// The bytes of an answer.
	pub const MAX_ANSWER: usize = 1_000_000;

	/// The outbound requests of a host at `url`.
	pub fn of(url: &str) -> Self {
		Self {
			local: Url::parse(url)
				.is_ok_and(|url| url.authority().is_some_and(Self::is_loopback)),
		}
	}

	/// Send `request`, whose answer the caller reads within
	/// [`MAX_ANSWER`](Self::MAX_ANSWER).
	pub async fn send(&self, request: Request) -> Result<Response> {
		self.check(request.url())?;
		let request = request.with_redirects(Redirects::None);
		futures_lite::future::or(async { request.send().await }, async {
			time_ext::sleep(Self::TIMEOUT).await;
			bevybail!("no answer within {:?}", Self::TIMEOUT)
		})
		.await
	}

	/// Send `request` for the json it answers.
	pub async fn json(&self, request: Request) -> Result<Value> {
		let bytes: Bytes = self
			.send(request)
			.await?
			.into_result()
			.await?
			.body
			.into_bytes_within(Self::MAX_ANSWER)
			.await?;
		Value::parse_json(core::str::from_utf8(&bytes)?)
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
			public.check(&Url::parse(url).unwrap()).is_ok().xpect_eq(allowed);
		}
		Outbound::of("http://127.0.0.1:2583")
			.check(&Url::parse("http://127.0.0.1:9000/").unwrap())
			.unwrap();
	}
}
