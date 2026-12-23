use crate::prelude::*;
use beet_core::prelude::*;
use reqwest::Client;
use reqwest::RequestBuilder;
use std::sync::LazyLock;

/// Send a request using the reqwest client.
pub(super) async fn send_reqwest(req: Request) -> Result<Response> {
	super::send::check_https_features(&req)?;
	let redirects = req.redirects;
	let client = match &req.trust {
		PeerTrust::PublicRoots => client(redirects),
		PeerTrust::PinnedKey(pin) => pinned_client(redirects, pin)?,
	};
	let req: reqwest::Request = into_request(req)?;
	async_ext::on_tokio(async move {
		let res = RequestBuilder::from_parts(client, req)
			.send()
			.await
			.map_err(|err| match err.is_connect() {
				true => BevyError::from(RequestNotSent::new(err.to_string())),
				false => err.into(),
			})?;
		into_response(res).await
	})
	.await
}

/// The client for `redirects`. The two policies every caller uses are shared
/// statics, so the connection pool is shared with them; an unusual hop budget
/// pays for its own client rather than making a third static nobody reuses.
fn client(redirects: Redirects) -> Client {
	static FOLLOW: LazyLock<Client> =
		LazyLock::new(|| builder().build().unwrap_or_else(|_| Client::new()));
	static MANUAL: LazyLock<Client> = LazyLock::new(|| {
		builder()
			.redirect(reqwest::redirect::Policy::none())
			.build()
			.unwrap_or_else(|_| Client::new())
	});
	match redirects {
		Redirects::None => MANUAL.clone(),
		Redirects::Follow(Redirects::DEFAULT_MAX) => FOLLOW.clone(),
		Redirects::Follow(max) => builder()
			.redirect(reqwest::redirect::Policy::limited(max as usize))
			.build()
			.unwrap_or_else(|_| FOLLOW.clone()),
	}
}

/// What every client shares: header names written in their title case
/// (`Content-Type`), as the ureq client writes them, since some embedded
/// servers compare names exactly.
fn builder() -> reqwest::ClientBuilder {
	Client::builder().http1_title_case_headers()
}

/// A client pinned to `pin`, its tls a [`PeerTrust`] rustls config. Built
/// per request: a pinned peer is a LAN device, rarely called in bulk.
#[cfg(feature = "rustls-tls")]
fn pinned_client(redirects: Redirects, pin: &PublicKeyPin) -> Result<Client> {
	let policy = match redirects {
		Redirects::None => reqwest::redirect::Policy::none(),
		Redirects::Follow(max) => {
			reqwest::redirect::Policy::limited(max as usize)
		}
	};
	builder()
		.redirect(policy)
		.use_preconfigured_tls(
			PeerTrust::PinnedKey(pin.clone()).rustls_client_config()?,
		)
		.build()?
		.xok()
}

#[cfg(not(feature = "rustls-tls"))]
fn pinned_client(_redirects: Redirects, pin: &PublicKeyPin) -> Result<Client> {
	bevybail!(
		"pinning a peer's key (`{pin}`) needs the `rustls-tls` feature, \
		 which checks a certificate by its key alone"
	)
}

fn into_request(request: Request) -> Result<reqwest::Request> {
	let (parts, body) = request.into_parts();
	match body {
		Body::Bytes(bytes) => {
			// Convert our parts to http parts, then to reqwest
			let http_parts: http::request::Parts = parts.try_into()?;
			let http_req = http::Request::from_parts(http_parts, bytes);
			http_req.try_into().map_err(BevyError::from)
		}
		Body::Stream(stream) => {
			use reqwest::Body as ReqwestBody;

			let reqwest_body = ReqwestBody::wrap_stream(stream.map(|res| {
				res.map_err(|err| std::io::Error::other(err.to_string()))
			}));

			// Build the method
			let method: http::Method = (*parts.method()).into();

			// Build the URL from the URI
			let url: reqwest::Url =
				parts.uri().parse().map_err(BevyError::from)?;

			let mut builder = reqwest::Request::new(method, url);

			// Convert our headers to http::HeaderMap
			let mut headers = http::HeaderMap::new();
			for (key, values) in parts.headers().iter_all() {
				if let Ok(header_name) =
					http::header::HeaderName::from_bytes(key.as_bytes())
				{
					for value in values {
						if let Ok(header_value) =
							http::header::HeaderValue::from_str(value)
						{
							headers.append(header_name.clone(), header_value);
						}
					}
				}
			}

			*builder.headers_mut() = headers;
			*builder.body_mut() = Some(reqwest_body);

			Ok(builder)
		}
	}
}

async fn into_response(res: reqwest::Response) -> Result<Response> {
	let status = res.status();

	// Copy headers to our ResponseParts
	let mut parts = ResponseParts::new(status.into());
	for (key, value) in res.headers().iter() {
		if let Ok(value_str) = value.to_str() {
			parts.headers.set_raw(key.to_string(), value_str);
		}
	}

	let is_bytes = res
		.headers()
		.get("content-length")
		.and_then(|val| val.to_str().ok())
		.and_then(|str| str.parse::<u64>().ok())
		.map_or(false, |val| val <= Body::MAX_BUFFER_SIZE as u64);

	let body = if is_bytes {
		Body::Bytes(res.bytes().await?.into())
	} else {
		Body::stream(res.bytes_stream().map(|res| res.map_err(BevyError::from)))
	};

	Ok(Response::from_parts(parts, bytes::Bytes::new()).with_body(body))
}
