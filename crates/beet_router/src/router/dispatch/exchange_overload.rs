//! The typed-route adapter layer: an [`ActionOverload<Request, Response>`] that
//! bridges a typed handler into the router's request/response dispatch.
//!
//! A route handler is a typed `Action<In, Out>` where `In: FromRequest` and
//! `Out: IntoResponseWithRequestParts`. Dispatch speaks `Request -> Response`, so
//! [`route::exchange_overload`] builds the adapter serving that pair: it extracts the input
//! from the request, calls the entity's canonical typed action, and converts the
//! output into a response. A handler that is already `Request -> Response` is its
//! own route action, and resolution prefers the canonical action, so its
//! coinciding overload is simply never invoked. [`IntoResponseWithRequestParts`] is the
//! output half of the conversion. The macro, [`route::exchange`], and
//! [`ExchangeScript`] all build the adapter through this one layer.
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
#[cfg(feature = "serde")]
use serde::Serialize;

/// The route dispatch overload: an [`ActionOverload`] serving
/// `Request -> Response` on top of a typed handler's canonical action.
pub type ExchangeOverload = ActionOverload<Request, Response>;

/// Trait for converting a typed handler's output into a [`Response`], the output
/// half of the [`ExchangeOverload`] conversion.
///
/// Blanket impls cover the main cases:
/// - Types implementing [`Serialize`] (serde content negotiation)
///
/// Concrete impls exist for [`MediaBytes`] and [`PageRequest`] (a render root).
pub trait IntoResponseWithRequestParts<M>
where
	Self: Sized,
{
	/// Converts this output value into a response.
	fn into_response_with_request_parts(
		self,
		caller: AsyncEntity,
		parts: RequestParts,
	) -> MaybeSendBoxedFuture<'static, Result<Response>>;

	/// The params the conversion reads, which a route answering with this
	/// type declares ([`route::exchange_params`]). Nothing by default.
	fn params() -> ParamsDeclaration { ParamsDeclaration::empty::<Self>() }
}

/// Concrete impl for [`Response`] — an action that already produced a
/// fully-formed response (eg a redirect) passes it through unchanged.
impl IntoResponseWithRequestParts<Self> for Response {
	fn into_response_with_request_parts(
		self,
		_caller: AsyncEntity,
		_parts: RequestParts,
	) -> MaybeSendBoxedFuture<'static, Result<Response>> {
		Box::pin(async move { Ok(self) })
	}
}

/// Concrete impl for [`MediaBytes`] — wraps the bytes directly
/// into a response without content negotiation.
impl IntoResponseWithRequestParts<Self> for MediaBytes {
	fn into_response_with_request_parts(
		self,
		_caller: AsyncEntity,
		_parts: RequestParts,
	) -> MaybeSendBoxedFuture<'static, Result<Response>> {
		Box::pin(async move { Response::ok().with_media(self).xok() })
	}
}

/// Marker for the [`IntoResponseWithRequestParts`] impl answering with a
/// script's value.
///
/// Distinct from [`SerdeIntoResponseMarker`], which would negotiate a [`Value`]
/// against `Accept`: a script's answer is already the body the author meant.
#[derive(TypePath)]
pub struct ScriptAnswerMarker;

/// What a script returned, as a response.
///
/// A string answers as plain text, so `'signed: ada'` reads back verbatim over
/// http and cli alike; anything else answers as JSON, and a script that returned
/// nothing answers JSON `null` rather than an empty body, so a caller can tell
/// "nothing to say" from "no answer".
#[cfg(feature = "json")]
impl IntoResponseWithRequestParts<ScriptAnswerMarker> for Value {
	fn into_response_with_request_parts(
		self,
		_caller: AsyncEntity,
		_parts: RequestParts,
	) -> MaybeSendBoxedFuture<'static, Result<Response>> {
		Box::pin(async move {
			match self {
				Value::Str(text) => Response::ok()
					.with_media(MediaBytes::new_text(text.to_string())),
				answer => Response::ok().with_media(MediaBytes::serialize(
					MediaType::Json,
					&answer,
				)?),
			}
			.xok()
		})
	}
}

/// Marker type for the [`Serialize`] blanket impl of [`IntoResponseWithRequestParts`].
#[cfg(feature = "serde")]
#[derive(TypePath)]
pub struct SerdeIntoResponseMarker;
#[cfg(feature = "serde")]
impl<T> IntoResponseWithRequestParts<SerdeIntoResponseMarker> for T
where
	T: 'static + Send + Sync + Serialize,
{
	fn into_response_with_request_parts(
		self,
		_caller: AsyncEntity,
		parts: RequestParts,
	) -> MaybeSendBoxedFuture<'static, Result<Response>> {
		Box::pin(async move {
			let accept = match parts.headers.get_or_default::<header::Accept>()
			{
				Ok(accept) => accept,
				Err(err) => {
					return HttpError::new(
						StatusCode::BAD_REQUEST,
						format!("failed to parse accept headers: {}", err),
					)
					.into_response()
					.xok();
				}
			};
			match MediaType::serialize_accepts(&accept, &self) {
				Ok(bytes) => Response::ok().with_media(bytes).xok(),
				// a type asked for by name is answered with a reason, never
				// an empty body
				Err(err) => HttpError::new(
					StatusCode::NOT_ACCEPTABLE,
					format!(
						"cannot serialize the response to any accepted media type: {err}"
					),
				)
				.into_response()
				.xok(),
			}
		})
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// An `In = Request` route handler is its own route action, so its overload
	/// pair coincides with its canonical one. Resolution prefers the canonical
	/// action, so the overload is never invoked and cannot recurse.
	#[beet_core::test]
	async fn request_route_dispatches_through_its_canonical_action() {
		(AsyncPlugin, RouterPlugin)
			.into_world()
			.spawn((Router::with_defaults(), children![route::exchange(
				"echo",
				exchange_ext::handler(|req| {
					Response::ok().with_body(req.take().path_string())
				})
			)]))
			.exchange(Request::get("echo"))
			.await
			.unwrap_str()
			.await
			.xpect_contains("echo");
	}

	/// Shouts the request path back, a typed `RequestParts -> MediaBytes` handler.
	#[action]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component)]
	async fn Shout(cx: ActionContext<RequestParts>) -> MediaBytes {
		MediaBytes::new_text(cx.take().path_string().to_uppercase())
	}

	/// A typed handler dispatches through its overload: the request becomes the
	/// typed input and the typed output becomes the response.
	#[beet_core::test]
	async fn typed_route_dispatches_through_its_overload() {
		(AsyncPlugin, RouterPlugin)
			.into_world()
			.spawn((Router::with_defaults(), children![route::exchange(
				"shout", Shout
			)]))
			.exchange(Request::get("shout"))
			.await
			.unwrap_str()
			.await
			.xpect_contains("SHOUT");
	}

	/// Answers with a plain `String`, a typed handler whose output rides the
	/// `Serialize` blanket into a response.
	#[action]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component)]
	async fn Greet(_cx: ActionContext<RequestParts>) -> String {
		"hello world".to_string()
	}

	/// A `String` output is plain text as itself when `text/plain` is asked for
	/// by name, which a command's default accept leads with, so a command reads
	/// it unquoted, while an http request that asks for nothing still gets JSON,
	/// and a named type the string cannot be is refused, never an empty body.
	/// Regression for the own-program migration's content-negotiation wall: a
	/// named `text/plain` came back with nothing and a command showed quotes.
	#[beet_core::test]
	async fn string_is_plain_text_where_asked() {
		let greet = async |accept: Option<MediaType>| {
			let mut request = Request::get("greet");
			if let Some(accept) = accept {
				request = request.with_accept(accept);
			}
			(AsyncPlugin, RouterPlugin)
				.into_world()
				.spawn((Router::with_defaults(), children![route::exchange(
					"greet", Greet
				)]))
				.exchange(request)
				.await
		};
		// text/plain by name: the string itself, not the empty body of before
		greet(Some(MediaType::Text))
			.await
			.unwrap_str()
			.await
			.xpect_eq("hello world");
		// an http request that asks for nothing still gets JSON
		greet(None)
			.await
			.unwrap_str()
			.await
			.xpect_eq("\"hello world\"");
		// a named type the string cannot be is refused, never an empty body
		greet(Some(MediaType::Markdown))
			.await
			.status()
			.xpect_eq(StatusCode::NOT_ACCEPTABLE);
	}
}
