use crate::prelude::*;
use beet_core::prelude::*;
use beet_core::web_utils::document_ext::LeavingPage;
use bytes::Bytes;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
	/// Global fetch function available in both browsers and Deno
	#[wasm_bindgen(js_name = fetch)]
	fn global_fetch(input: &web_sys::Request) -> js_sys::Promise;
}

pub(super) async fn send_wasm(request: Request) -> Result<Response> {
	let request: web_sys::Request = into_request(request)?;
	LeavingPage::listen();
	let res = answered(global_fetch(&request)).await?;
	let res = res.dyn_into::<web_sys::Response>().map_jserr()?;

	into_response(res).await
}

/// What the network answers `promise` with, a connection the browser broke off
/// as the page was left never said to be lost ([`LeavingPage::outlast`]).
async fn answered(promise: js_sys::Promise) -> Result<JsValue> {
	let answer = wasm_bindgen_futures::JsFuture::from(promise).await;
	if answer.is_err() {
		LeavingPage::outlast().await;
	}
	answer.map_jserr()
}

#[cfg(feature = "atproto")]
impl Request {
	/// Whether the host of `url` answers a page at all, though it tells it
	/// nothing: what is left to ask of a request that failed, a browser
	/// giving no reason, since one the host refuses other origins is sent
	/// and answered all the same.
	pub(crate) fn answers_a_page(
		url: &str,
	) -> impl Send + Future<Output = bool> {
		let admitted = Url::parse(url)
			.and_then(|url| OutboundHosts::admit(&url))
			.is_ok();
		let init = web_sys::RequestInit::new();
		init.set_mode(web_sys::RequestMode::NoCors);
		let request = web_sys::Request::new_with_str_and_init(url, &init);
		// wasm is single threaded, so the js future never leaves its thread
		send_wrapper::SendWrapper::new(async move {
			let Ok(request) = request
				.map_err(drop)
				.and_then(|request| admitted.then_some(request).ok_or(()))
			else {
				return false;
			};
			wasm_bindgen_futures::JsFuture::from(global_fetch(&request))
				.await
				.is_ok()
		})
	}
}

fn into_request(req: Request) -> Result<web_sys::Request> {
	if let PeerTrust::PinnedKey(pin) = &req.trust {
		bevybail!(
			"a browser trusts only its own roots, so a request pinning `{pin}` \
			 runs on a native client"
		);
	}
	let init = web_sys::RequestInit::new();
	init.set_method(req.method().as_str());
	// the browser owns the hop: `manual` answers an opaque response, so a
	// caller here can refuse to follow but cannot read where it was sent
	if req.redirects.is_none() {
		init.set_redirect(web_sys::RequestRedirect::Manual);
	}

	let (parts, body) = req.into_parts();
	match &body {
		Body::Bytes(bytes) if !bytes.is_empty() => {
			init.set_body(&js_sys::Uint8Array::from(bytes.as_ref()));
		}
		Body::Stream(_) => {
			init.set_body(ReadableStreamSource::readable(body)?.as_ref());
			// what a browser requires of a request whose body streams, the
			// response read only once the body is sent
			js_sys::Reflect::set(&init, &"duplex".into(), &"half".into())
				.map_jserr()?;
		}
		Body::Bytes(_) => {
			// Empty bytes, no body to set
		}
	}

	let url = parts.uri().to_string();
	let request =
		web_sys::Request::new_with_str_and_init(&url, &init).map_jserr()?;

	// a range is http's: asked for one of an extension's own file, Chromium
	// answers the part as though it were the whole, a `200` naming no range
	let has_ranges = request.url().starts_with("http");

	// Set headers from our multimap
	for (name, values) in parts.headers().iter_all() {
		if name.eq_ignore_ascii_case("range") && !has_ranges {
			continue;
		}
		for value in values {
			request.headers().set(name, value).map_jserr()?;
		}
	}
	Ok(request)
}

async fn into_response(res: web_sys::Response) -> Result<Response> {
	let status = StatusCode::new(res.status() as u16);

	// Build ResponseParts with headers
	let mut parts = ResponseParts::new(status);

	let headers_iter = res.headers();
	let js_iter = js_sys::try_iter(&headers_iter)
		.map_jserr()?
		.ok_or_else(|| bevyhow!("no iterator"))?;
	for entry in js_iter {
		let entry = entry.map_jserr()?;
		let arr = js_sys::Array::from(&entry);
		if arr.length() == 2 {
			let key = arr.get(0).as_string().unwrap_or_default();
			let value = arr.get(1).as_string().unwrap_or_default();
			parts.headers.set_raw(key.to_lowercase(), value);
		}
	}

	// Check if this is an SSE response which must always be streamed
	let is_event_stream = parts
		.headers
		.get::<header::ContentType>()
		.and_then(|res| res.ok())
		.map_or(false, |media_type| media_type == MediaType::EventStream);

	let is_bytes = !is_event_stream
		&& parts
			.headers
			.get::<header::ContentLength>()
			.and_then(|res| res.ok())
			.map_or(false, |val| val <= Body::MAX_BUFFER_SIZE as u64);

	let body: Body = if res.body().is_none() {
		// a `HEAD` or a `204`, whatever length its headers name
		Body::default()
	} else if is_bytes {
		// body is bytes
		let js_array_buffer = answered(res.array_buffer().map_jserr()?).await?;
		let array_buffer = js_sys::Uint8Array::new(&js_array_buffer);
		let mut bytes_vec = vec![0; array_buffer.length() as usize];
		array_buffer.copy_to(&mut bytes_vec);
		Body::Bytes(Bytes::from(bytes_vec))
	} else if let Some(body) = res.body() {
		// body is stream
		use futures_lite::stream;
		use web_sys::ReadableStreamDefaultReader;
		let reader: ReadableStreamDefaultReader =
			body.get_reader().dyn_into().unwrap();

		// a failed read is the body's error, never its end: a response cut
		// short is not a whole one
		let byte_stream = stream::unfold(Some(reader), |reader| async move {
			let reader = reader?;
			match read_chunk(&reader).await {
				Ok(Some(chunk)) => Some((Ok(chunk), Some(reader))),
				Ok(None) => None,
				Err(err) => Some((Err(err), None)),
			}
		});

		Body::stream(byte_stream)
	} else {
		// a `HEAD`, a `204`, and whatever else a browser gives no body
		Body::default()
	};

	Ok(Response::from_parts(parts, Bytes::new()).with_body(body))
}

/// The next chunk `reader` answers, `None` at the end of its stream.
async fn read_chunk(
	reader: &web_sys::ReadableStreamDefaultReader,
) -> Result<Option<Bytes>> {
	let read = answered(reader.read()).await?;
	let field =
		|name: &str| js_sys::Reflect::get(&read, &name.into()).map_jserr();
	if field("done")?.is_truthy() {
		return Ok(None);
	}
	js_sys::Uint8Array::new(&field("value")?)
		.to_vec()
		.xmap(Bytes::from)
		.xsome()
		.xok()
}

impl Request {
	/// A browser's request as a beet [`Request`], its body read up front:
	/// what a service worker hands its world for a fetch it answers.
	///
	/// ## Errors
	/// Errors when the method, a header or the body cannot be read.
	pub async fn from_web_sys(request: &web_sys::Request) -> Result<Self> {
		let method = request.method().parse::<HttpMethod>()?;
		let mut parts = RequestParts::new(method, Url::coerce(&request.url()));
		for (key, value) in header_pairs(&request.headers())? {
			parts.headers.set_raw(key, value);
		}
		let buffer = wasm_bindgen_futures::JsFuture::from(
			request.array_buffer().map_jserr()?,
		)
		.await
		.map_jserr()?;
		let body = js_sys::Uint8Array::new(&buffer).to_vec();
		let body = match body.is_empty() {
			true => Body::default(),
			false => Body::Bytes(body.into()),
		};
		Request::from_parts(parts.with_arrived_by(ArrivedBy::Server), body)
			.xok()
	}
}

impl Response {
	/// This response as a browser's, a streamed body read as the page takes
	/// it: what a service worker answers a fetch with.
	///
	/// ## Errors
	/// Errors when a header is refused, or the body streams and the browser
	/// has no `ReadableStream`.
	pub async fn into_web_sys(self) -> Result<web_sys::Response> {
		let (parts, body) = self.into_parts();
		let init = web_sys::ResponseInit::new();
		init.set_status(parts.status().as_u16());
		let headers = web_sys::Headers::new().map_jserr()?;
		for (key, values) in parts.headers.iter_all() {
			for value in values {
				headers.append(key, value).map_jserr()?;
			}
		}
		init.set_headers(&headers);
		match body {
			// a null body status (`204`, `304`) refuses any body, even an
			// empty one
			Body::Bytes(bytes) if bytes.is_empty() => {
				web_sys::Response::new_with_opt_str_and_init(None, &init)
			}
			Body::Bytes(bytes) => {
				web_sys::Response::new_with_opt_u8_array_and_init(
					Some(&mut bytes.to_vec()),
					&init,
				)
			}
			Body::Stream(stream) => {
				web_sys::Response::new_with_opt_readable_stream_and_init(
					Some(&ReadableStreamSource::readable(stream)?),
					&init,
				)
			}
		}
		.map_jserr()
	}
}

/// Every `(name, value)` pair of a browser's headers, names lowercased.
fn header_pairs(headers: &web_sys::Headers) -> Result<Vec<(String, String)>> {
	js_sys::try_iter(headers)
		.map_jserr()?
		.ok_or_else(|| bevyhow!("headers are not iterable"))?
		.filter_map(|entry| entry.ok())
		.map(|entry| js_sys::Array::from(&entry))
		.filter(|pair| pair.length() == 2)
		.map(|pair| {
			(
				pair.get(0).as_string().unwrap_or_default().to_lowercase(),
				pair.get(1).as_string().unwrap_or_default(),
			)
		})
		.collect::<Vec<_>>()
		.xok()
}

#[cfg(test)]
mod test {
	use super::*;

	/// A response's streamed body reaches the page whole, its error the
	/// page's, and one with no body is one a `204` may have.
	#[beet_core::test]
	async fn streams_a_response_body() {
		let read = async |chunks: Vec<Result<Bytes>>| {
			let response = Response::ok()
				.with_body(Body::stream(futures_lite::stream::iter(chunks)))
				.into_web_sys()
				.await
				.unwrap();
			wasm_bindgen_futures::JsFuture::from(
				response.array_buffer().unwrap(),
			)
			.await
			.map_jserr()
			.map(|buffer| js_sys::Uint8Array::new(&buffer).to_vec())
		};
		read(vec![Ok("one ".into()), Ok("two".into())])
			.await
			.unwrap()
			.xpect_eq(b"one two".to_vec());
		read(vec![Ok("one ".into()), Err(bevyhow!("cut short"))])
			.await
			.unwrap_err();
		Response::from_status(StatusCode::NO_CONTENT)
			.into_web_sys()
			.await
			.unwrap()
			.status()
			.xpect_eq(204);
	}

	/// A streamed body reaches the browser whole, and its error fails the
	/// request's body rather than ending it.
	#[beet_core::test]
	async fn streams_a_request_body() {
		let read = async |chunks: Vec<Result<Bytes>>| {
			let request = Request::put("https://example.com/file")
				.with_body(Body::stream(futures_lite::stream::iter(chunks)))
				.xmap(into_request)
				.unwrap();
			Request::from_web_sys(&request).await
		};
		read(vec![Ok("one ".into()), Ok("two".into())])
			.await
			.unwrap()
			.body
			.into_string()
			.await
			.unwrap()
			.xpect_eq("one two");
		read(vec![Ok("one ".into()), Err(bevyhow!("the disk is gone"))])
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("the disk is gone");
	}

	/// A response cut short is an error, never a shorter whole.
	#[beet_core::test]
	async fn a_response_cut_short_is_an_error() {
		let body =
			ReadableStreamSource::readable(futures_lite::stream::iter([
				Ok(Bytes::from("one ")),
				Err(bevyhow!("the connection is gone")),
			]))
			.unwrap();
		let response =
			web_sys::Response::new_with_opt_readable_stream(Some(&body))
				.unwrap();
		into_response(response)
			.await
			.unwrap()
			.body
			.into_bytes()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("the connection is gone");
	}

	/// Only http answers a part of a file as one, so elsewhere the whole is
	/// asked for.
	#[beet_core::test]
	fn asks_only_http_for_a_range() {
		let range = |url: &str| {
			Request::get(url)
				.with_header_raw("range", "bytes=0-0")
				.xmap(into_request)
				.unwrap()
				.headers()
				.get("range")
				.unwrap()
		};
		range("https://example.com/file").xpect_eq(Some("bytes=0-0".into()));
		range("chrome-extension://example/file").xpect_none();
	}

	/// Firefox gives a `HEAD` of an extension's own file no body at all, where
	/// others give an empty one.
	#[beet_core::test]
	async fn reads_a_response_with_no_body() {
		web_sys::Response::new()
			.unwrap()
			.xmap(into_response)
			.await
			.unwrap()
			.bytes()
			.await
			.unwrap()
			.is_empty()
			.xpect_true();
	}
}
