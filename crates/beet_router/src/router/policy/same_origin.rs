//! [`SameOrigin`]: refusing a browser request another site's page sent.
use beet_core::prelude::*;
use beet_net::prelude::*;

/// The check a public mutation route makes that a browser sent its request
/// from the route's own origin, so another site's page cannot submit to it
/// on a visitor's behalf.
///
/// A browser says where a request came from: `Sec-Fetch-Site` wherever it
/// supports fetch metadata, and `Origin` on every cross-origin request and
/// every `POST`. A request naming another site by either is refused. One
/// carrying neither came from no browser page (`curl`, an in-world exchange)
/// and passes, since its sender could write either header anyway: this
/// guards against cross-site submission and authenticates nobody.
///
/// ```
/// # use beet_router::prelude::*;
/// # use beet_net::prelude::*;
/// let request = Request::post("/xrpc/org.beet.records.changeRecord")
/// 	.with_header_raw("host", "beetmania.beet.org")
/// 	.with_header_raw("origin", "https://elsewhere.example");
/// SameOrigin::check(request.parts()).unwrap_err();
/// ```
pub struct SameOrigin;

impl SameOrigin {
	/// The fetch metadata header naming the request's relation to its
	/// initiator.
	pub const FETCH_SITE: &'static str = "sec-fetch-site";

	/// Refuse `parts` when a browser sent it from another origin.
	///
	/// ## Errors
	///
	/// Errors with a `403` [`HttpError`] naming where it came from.
	pub fn check(parts: &RequestParts) -> Result {
		let headers = parts.headers();
		if let Some(site) = headers
			.get_raw(Self::FETCH_SITE)
			.and_then(|values| values.first())
		{
			return match site.as_str() {
				"same-origin" => Ok(()),
				site => Self::refuse(format!("a {site} request")),
			};
		}
		let origin = headers.get::<header::Origin>().and_then(Result::ok);
		let host = headers.get::<header::Host>().and_then(Result::ok);
		match (origin, host) {
			(Some(origin), Some(host))
				if origin.split_once("://").map(|(_, authority)| authority)
					!= Some(host.as_str()) =>
			{
				Self::refuse(format!("a request from {origin} to {host}"))
			}
			_ => Ok(()),
		}
	}

	/// Whether `request` is of whoever is at this machine: it came straight from
	/// it ([`PeerAddr::is_local`]) and addresses it by a name of its own, so
	/// neither a tunnel to it nor a page of another site's name rebound to it
	/// passes. Any account of the machine's does, which none can be told from.
	pub fn is_from_this_machine(request: &Request) -> bool {
		PeerAddr::is_local(request) && Self::is_loopback(request.parts())
	}

	/// Whether `parts` addresses this machine by its own name, `localhost`, a
	/// name beneath it or a loopback address, with any port: another site's
	/// name rebound to this machine is none, though its page is of the
	/// origin it asks.
	fn is_loopback(parts: &RequestParts) -> bool {
		let host = parts
			.headers()
			.get::<header::Host>()
			.and_then(Result::ok)
			.unwrap_or_default();
		let name = match host.strip_prefix('[') {
			Some(bracketed) => bracketed
				.split_once(']')
				.map_or(bracketed, |(name, _)| name),
			None => host
				.rsplit_once(':')
				.map_or(host.as_str(), |(name, _)| name),
		};
		Url::is_loopback_host(name)
	}

	fn refuse(from: String) -> Result {
		Err(HttpError::new(
			StatusCode::FORBIDDEN,
			format!("{from} is refused, only this origin may send it"),
		)
		.into())
	}
}

#[cfg(test)]
mod test {
	use super::*;

	fn post(headers: &[(&str, &str)]) -> Request {
		headers.iter().fold(
			Request::post("/xrpc/org.beet.records.changeRecord"),
			|request, (key, value)| request.with_header_raw(key, value),
		)
	}

	/// Fetch metadata decides where a browser sends it, else the origin
	/// against the host; a request naming neither passes.
	#[beet_core::test]
	fn refuses_another_origin() {
		for passes in [
			post(&[]),
			post(&[("sec-fetch-site", "same-origin")]),
			post(&[
				("host", "beetmania.beet.org"),
				("origin", "https://beetmania.beet.org"),
			]),
			post(&[("origin", "https://elsewhere.example")]),
		] {
			SameOrigin::check(passes.parts()).unwrap();
		}
		for refused in [
			post(&[("sec-fetch-site", "cross-site")]),
			post(&[("sec-fetch-site", "same-site")]),
			post(&[
				("sec-fetch-site", "none"),
				("host", "beetmania.beet.org"),
				("origin", "https://beetmania.beet.org"),
			]),
			post(&[
				("host", "beetmania.beet.org"),
				("origin", "https://elsewhere.example"),
			]),
			post(&[("host", "beetmania.beet.org"), ("origin", "null")]),
		] {
			SameOrigin::check(refused.parts())
				.unwrap_err()
				.to_string()
				.xpect_contains("only this origin may send it");
		}
	}
}
