use crate::prelude::*;
use beet_core::prelude::*;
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
	let promise = global_fetch(&request);
	let res = wasm_bindgen_futures::JsFuture::from(promise)
		.await
		.map_jserr()?;
	let res = res.dyn_into::<web_sys::Response>().map_jserr()?;

	into_response(res).await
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
			let stream = create_readable_stream_from_body(body)?;
			init.set_body(&stream);
		}
		Body::Bytes(_) => {
			// Empty bytes, no body to set
		}
	}

	let url = parts.uri().to_string();
	let request =
		web_sys::Request::new_with_str_and_init(&url, &init).map_jserr()?;

	// Set headers from our multimap
	for (name, values) in parts.headers().iter_all() {
		for value in values {
			request.headers().set(name, value).map_jserr()?;
		}
	}
	Ok(request)
}

fn create_readable_stream_from_body(
	body: Body,
) -> Result<web_sys::ReadableStream> {
	use std::cell::RefCell;
	use std::rc::Rc;
	use wasm_bindgen::prelude::*;
	use wasm_bindgen_futures::spawn_local;

	let body_rc = Rc::new(RefCell::new(body));

	let start = {
		let body_rc = body_rc.clone();
		Closure::wrap(Box::new(
			move |controller: web_sys::ReadableStreamDefaultController| {
				let body_rc = body_rc.clone();
				spawn_local(async move {
					let mut body_ref = body_rc.borrow_mut();
					while let Ok(Some(chunk)) = body_ref.next().await {
						let uint8_array =
							js_sys::Uint8Array::from(chunk.as_ref());
						if controller.enqueue_with_chunk(&uint8_array).is_err()
						{
							break;
						}
					}
					let _ = controller.close();
				});
			},
		)
			as Box<dyn FnMut(web_sys::ReadableStreamDefaultController)>)
	};

	let underlying_source = js_sys::Object::new();
	js_sys::Reflect::set(
		&underlying_source,
		&JsValue::from_str("start"),
		start.as_ref().unchecked_ref(),
	)
	.map_jserr()?;

	start.forget(); // Prevent the closure from being dropped

	let stream =
		web_sys::ReadableStream::new_with_underlying_source(&underlying_source)
			.map_jserr()?;

	Ok(stream)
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

	let body: Body = if is_bytes {
		// body is bytes
		let js_array_buffer = wasm_bindgen_futures::JsFuture::from(
			res.array_buffer().map_jserr()?,
		)
		.await
		.map_jserr()?;
		let array_buffer = js_sys::Uint8Array::new(&js_array_buffer);
		let mut bytes_vec = vec![0; array_buffer.length() as usize];
		array_buffer.copy_to(&mut bytes_vec);
		Body::Bytes(Bytes::from(bytes_vec))
	} else {
		// body is stream
		use bytes::Bytes;
		use futures_lite::stream;
		use js_sys::Uint8Array;
		use wasm_bindgen::prelude::*;
		use wasm_bindgen_futures::JsFuture;
		use web_sys::ReadableStreamDefaultReader;
		let body = res.body().ok_or_else(|| bevyhow!("No body"))?;

		let reader: ReadableStreamDefaultReader =
			body.get_reader().dyn_into().unwrap();

		let byte_stream = stream::unfold(reader, |reader| async move {
			let chunk = JsFuture::from(reader.read()).await.ok()?;
			let done = js_sys::Reflect::get(&chunk, &JsValue::from_str("done"))
				.ok()?
				.as_bool()?;
			if done {
				return None;
			}

			let value =
				js_sys::Reflect::get(&chunk, &JsValue::from_str("value"))
					.ok()?;
			let bytes = Uint8Array::new(&value).to_vec();
			Some((Ok(Bytes::from(bytes)), reader))
		});

		Body::stream(byte_stream)
	};

	Ok(Response::from_parts(parts, Bytes::new()).with_body(body))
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
	/// This response as a browser's, its body collected: what a service
	/// worker answers a fetch with.
	///
	/// ## Errors
	/// Errors when the body cannot be collected or a header is refused.
	pub async fn into_web_sys(self) -> Result<web_sys::Response> {
		let (parts, body) = self.into_parts();
		let bytes = body.into_bytes().await?;
		let init = web_sys::ResponseInit::new();
		init.set_status(parts.status().as_u16());
		let headers = web_sys::Headers::new().map_jserr()?;
		for (key, values) in parts.headers.iter_all() {
			for value in values {
				headers.append(key, value).map_jserr()?;
			}
		}
		init.set_headers(&headers);
		// a null body status (`204`, `304`) refuses any body, even an empty one
		let mut body = bytes.to_vec();
		match body.is_empty() {
			true => web_sys::Response::new_with_opt_str_and_init(None, &init),
			false => web_sys::Response::new_with_opt_u8_array_and_init(
				Some(&mut body),
				&init,
			),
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
