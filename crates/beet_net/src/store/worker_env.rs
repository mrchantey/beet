//! The Cloudflare Worker runtime as the stores see it: the ambient
//! [`worker::Env`] each invocation carries, and the request and response
//! conversions between the runtime's types and beet's.
use crate::prelude::*;
use beet_core::exports::futures_lite::StreamExt;
use beet_core::prelude::*;
use std::cell::RefCell;

thread_local! {
	/// The ambient Worker [`Env`](worker::Env), set at the top of each
	/// handler so a binding resolves for the invocation. The runtime is
	/// single-threaded, so a thread-local is the isolate-global slot.
	static WORKER_ENV: RefCell<Option<worker::Env>> = const { RefCell::new(None) };
	/// The invocation's execution context, the `ctx` its cache is reached
	/// through, set beside the env.
	static WORKER_CONTEXT: RefCell<Option<wasm_bindgen::JsValue>> = const { RefCell::new(None) };
}

/// The ambient Worker runtime: the [`worker::Env`] an invocation carries, so
/// a store declared by binding name ([`R2WorkersStore`],
/// [`DurableObjectStore`]) resolves its live binding, and the conversions a
/// handler crosses at its edges.
pub struct WorkerEnv;

/// The socket an answer hands to whoever asked to upgrade.
#[derive(Clone)]
struct JoinedSocket(worker::WebSocket);

impl WorkerEnv {
	/// Stash the invocation's [`worker::Env`] for every binding resolved
	/// during it. Call at the top of each handler, before building or driving
	/// the world.
	pub fn set(env: worker::Env) {
		WORKER_ENV.with(|slot| *slot.borrow_mut() = Some(env));
	}

	/// Stash the invocation's execution context, what
	/// [`purge_cache`](Self::purge_cache) reaches the Worker's cache through.
	/// Call beside [`set`](Self::set) in a fetch handler.
	pub fn set_context(ctx: &worker::Context) {
		let ctx: &wasm_bindgen::JsValue = ctx.as_ref().as_ref();
		WORKER_CONTEXT.with(|slot| *slot.borrow_mut() = Some(ctx.clone()));
	}

	/// Purge what `selector` names from the Worker's cache
	/// (`ctx.cache.purge`), refused when this Worker renders no
	/// `cache.enabled` or Cloudflare answers a failure, naming its errors.
	pub async fn purge_cache(selector: &CachePurge) -> Result {
		use js_sys::Reflect;
		use wasm_bindgen::JsCast;
		use wasm_bindgen::JsValue;
		selector.validate()?;
		let ctx = WORKER_CONTEXT
			.with(|slot| slot.borrow().clone())
			.ok_or_else(|| {
				bevyhow!(
					"no Worker context set: call `WorkerEnv::set_context` at \
					 the top of the Worker's fetch handler"
				)
			})?;
		let cache = Reflect::get(&ctx, &"cache".into()).map_jserr()?;
		if cache.is_undefined() {
			bevybail!(
				"this Worker has no cache to purge: its deploy renders \
				 `cache.enabled`"
			);
		}
		let purge = Reflect::get(&cache, &"purge".into())
			.map_jserr()?
			.dyn_into::<js_sys::Function>()
			.map_err(|_| bevyhow!("`ctx.cache.purge` is no function"))?;
		let strings = |values: &[SmolStr]| {
			values
				.iter()
				.map(|value| JsValue::from_str(value))
				.collect::<js_sys::Array>()
		};
		let options = js_sys::Object::new();
		match selector {
			CachePurge::Everything => {
				Reflect::set(&options, &"purgeEverything".into(), &true.into())
			}
			CachePurge::Tags(tags) => {
				Reflect::set(&options, &"tags".into(), &strings(tags))
			}
			CachePurge::PathPrefixes(prefixes) => Reflect::set(
				&options,
				&"pathPrefixes".into(),
				&strings(prefixes),
			),
		}
		.map_jserr()?;
		let promise = purge
			.call1(&cache, &options)
			.map_jserr()?
			.dyn_into::<js_sys::Promise>()
			.map_err(|_| bevyhow!("`ctx.cache.purge` answered no promise"))?;
		let result = wasm_bindgen_futures::JsFuture::from(promise)
			.await
			.map_jserr()?;
		let success = Reflect::get(&result, &"success".into())
			.map_jserr()?
			.as_bool()
			.unwrap_or(false);
		if !success {
			let errors = Reflect::get(&result, &"errors".into())
				.ok()
				.and_then(|errors| js_sys::JSON::stringify(&errors).ok())
				.and_then(|errors| errors.as_string())
				.unwrap_or_default();
			bevybail!("the cache purge failed: {errors}");
		}
		OK
	}

	/// Run `func` with the ambient env, refused when no handler set one.
	pub fn with<T>(func: impl FnOnce(&worker::Env) -> Result<T>) -> Result<T> {
		WORKER_ENV.with(|slot| match slot.borrow().as_ref() {
			Some(env) => func(env),
			None => bevybail!(
				"no `worker::Env` set: call `WorkerEnv::set` at the top of the \
				 Worker's handler"
			),
		})
	}

	/// A [`worker::Request`] as a beet [`Request`]: method, full url,
	/// headers and the body bytes. The [`ClientOrigin::COUNTRY_HEADER`] is
	/// the edge's own `request.cf.country`, on every plan, replacing any the
	/// client sent, since a Worker's request reaches it from no proxy that
	/// would have overwritten a forged one; unset where the runtime gives no
	/// `cf` object. Stamped with its [`Arrival`] first, before its body is
	/// read or it waits for a turn with a world.
	pub async fn to_request(mut req: worker::Request) -> Result<Request> {
		let arrival = Arrival::now();
		let url = req.url()?;
		let country = req.cf().and_then(|cf| cf.country());
		// `worker::Method` displays as its uppercase name, which `HttpMethod` parses
		let method = req.method().to_string().parse::<HttpMethod>()?;
		// the body is read up front, a Worker request being consumed once
		let body = req.bytes().await.unwrap_or_default();
		let mut parts = RequestParts::new(method, Url::coerce(url.as_str()));
		for (key, value) in req.headers() {
			parts.headers.set_raw(key, value);
		}
		parts.headers.remove_raw(ClientOrigin::COUNTRY_HEADER);
		if let Some(country) = country {
			parts.headers.set_raw(ClientOrigin::COUNTRY_HEADER, country);
		}
		let body = match body.is_empty() {
			true => Body::default(),
			false => Body::Bytes(body.into()),
		};
		Request::from_parts(parts, body)
			.xmap(|request| arrival.stamp(request))
			.xok()
	}

	/// A beet [`Request`] as a [`worker::Request`] to `url`, ie a Durable
	/// Object's stub fetch.
	pub async fn to_worker_request(
		request: Request,
		url: &str,
	) -> Result<worker::Request> {
		let (parts, body) = request.into_parts();
		let body = body.into_bytes().await?;
		let headers = worker::Headers::new();
		for (key, values) in parts.headers.iter_all() {
			for value in values {
				headers.append(key, value)?;
			}
		}
		let mut init = worker::RequestInit::new();
		init.with_method(worker::Method::from(
			parts.method().as_str().to_string(),
		))
		.with_headers(headers);
		if !body.is_empty() {
			init.with_body(Some(
				js_sys::Uint8Array::from(body.as_ref()).into(),
			));
		}
		worker::Request::new_with_init(url, &init)?.xok()
	}

	/// A beet [`Response`] as a [`worker::Response`]: the body, the status
	/// and the headers. A streamed body is piped as it arrives, at the length
	/// its `content-length` declares. An empty body is no body at all, as a `204`
	/// or `304` must be: workerd warns on a null body status carrying a
	/// zero-length one.
	pub async fn to_worker_response(
		response: Response,
	) -> Result<worker::Response> {
		let (parts, body) = response.into_parts();
		if let Some(JoinedSocket(socket)) = parts.extensions.get() {
			return worker::Response::from_websocket(socket.clone())?.xok();
		}
		let mut worker_response = match body {
			Body::Bytes(bytes) if bytes.is_empty() => {
				worker::Response::from_body(worker::ResponseBody::Empty)?
			}
			Body::Bytes(bytes) => worker::Response::from_body(
				worker::ResponseBody::Body(bytes.to_vec()),
			)?,
			body => {
				let stream = body.map(|chunk| match chunk {
					Ok(chunk) => Ok(chunk.to_vec()),
					Err(err) => Err(worker::Error::RustError(err.to_string())),
				});
				match parts
					.headers
					.first_raw("content-length")
					.and_then(|length| length.parse::<u64>().ok())
				{
					Some(length) => {
						let fixed = worker::worker_sys::FixedLengthStream::from(
							worker::FixedLengthStream::wrap(stream, length),
						);
						worker::Response::from_body(
							worker::ResponseBody::Stream(fixed.readable()),
						)?
					}
					None => worker::Response::from_stream(stream)?,
				}
			}
		}
		.with_status(parts.status().as_u16());
		let headers = worker_response.headers_mut();
		for (key, values) in parts.headers.iter_all() {
			for value in values {
				headers.append(key, value)?;
			}
		}
		worker_response.xok()
	}

	/// The answer handing whoever asked to upgrade `socket`, the other end of
	/// one this Worker or an object of its holds: a `101` carrying the socket
	/// itself, which nothing but
	/// [`to_worker_response`](Self::to_worker_response) reads.
	pub(crate) fn socket_response(socket: worker::WebSocket) -> Response {
		let mut response =
			Response::from_status(StatusCode::SWITCHING_PROTOCOLS);
		response.extensions.insert(JoinedSocket(socket));
		response
	}

	/// A [`worker::Response`] as a beet [`Response`], one handing over a
	/// socket carrying it on.
	pub async fn to_response(
		mut response: worker::Response,
	) -> Result<Response> {
		let status = StatusCode::new(response.status_code());
		if status == StatusCode::SWITCHING_PROTOCOLS {
			return response
				.websocket()
				.map(Self::socket_response)
				.ok_or_else(|| bevyhow!("a `101` handing over no socket"));
		}
		let bytes = response.bytes().await?;
		let mut out = Response::from_status(status).with_body(bytes);
		for (key, value) in response.headers() {
			out = out.with_header(&key, &value);
		}
		out.xok()
	}
}
