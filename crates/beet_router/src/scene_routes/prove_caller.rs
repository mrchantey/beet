//! [`ProveCaller`]: who calls a route, proved before the route is asked.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Middleware proving who calls the handled route, left as the [`Caller`] in
/// the request's extensions for the route to read ([`of`](ProveCaller::of)),
/// so a route answering by who asks proves nothing itself:
///
/// - whoever an in-world exchange already carries there, since no client can
///   write one,
/// - an account by the service auth token its PDS signed for this very method
///   ([`ServiceAuth`]), read from `Authorization: Bearer`, which only a route
///   whose path ends in an xrpc method's name can be called with,
/// - one of the package's own runtimes by its runtime key signature
///   ([`RuntimeKey::resolve`]), the body it covers then buffered,
/// - anyone else as [`Caller::Anonymous`], for the route to refuse.
///
/// A proof that does not hold is a `401`, and one that cannot be checked now a
/// `503`, the route never asked.
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component)]
#[component(on_add = MiddlewareList::<Request, Response>::on_add::<Self>)]
pub async fn ProveCaller(
	cx: ActionContext<(Request, Next<Request, Response>)>,
) -> Result<Response> {
	let route = cx.caller.clone();
	let (request, next) = cx.take();
	match ProveCaller::prove(&route, request).await? {
		Ok(request) => next.call(request).await,
		Err(refusal) => refusal.xok(),
	}
}

impl ProveCaller {
	/// Who calls, as this middleware proved it, anonymous where none ran.
	pub fn of(request: &Request) -> Caller {
		request
			.extensions
			.get::<Caller>()
			.cloned()
			.unwrap_or_default()
	}

	/// The account calling `method` with `request`, else the `401` refusing a
	/// call that proves none.
	pub fn account_of(
		request: &Request,
		method: &Nsid,
	) -> Result<Did, Response> {
		match Self::of(request) {
			Caller::Account(did) => Ok(did),
			_ => Err(Self::unauthorized(&format!(
				"`{method}` answers an account about its own records, and \
				 this call proves none"
			))),
		}
	}

	/// `request` with who it proves it is in its extensions, its body buffered
	/// where a signature covered it, or the refusal of a proof that does not
	/// hold.
	pub(crate) async fn prove(
		route: &AsyncEntity,
		mut request: Request,
	) -> Result<Result<Request, Response>> {
		if request.extensions.get::<Caller>().is_some() {
			return Ok(Ok(request));
		}
		if let Some(token) = request
			.headers()
			.first_raw("authorization")
			.and_then(|value| value.strip_prefix("Bearer "))
			.map(|token| token.trim().to_string())
		{
			let Some(method) = request
				.url()
				.path()
				.last()
				.and_then(|method| Nsid::parse(method).ok())
			else {
				return Ok(Err(Self::unauthorized(
					"an account's token is signed for one xrpc method, and \
					 this route is none",
				)));
			};
			return match Self::account(route, &method, &token).await {
				Ok(did) => {
					request.extensions.insert(Caller::Account(did));
					Ok(request)
				}
				Err(err) if HttpError::is_refusal(&err) => Err(
					Self::unauthorized(&HttpError::from_opaque(err).message),
				),
				Err(err) => return Err(err),
			}
			.xok();
		}
		let signed = request
			.headers()
			.first_raw(HttpSignature::INPUT)
			.is_some_and(|input| input.contains(RuntimeKeySignature::TAG));
		if !signed {
			request.extensions.insert(Caller::Anonymous);
			return Ok(Ok(request));
		}
		let keyring = match RuntimeKey::resolve(route).await {
			Ok(keyring) => keyring,
			Err(err) => {
				return Ok(Err(RuntimeKeyRefusal::NoKey {
					why: err.to_string().into(),
				}
				.into_response()));
			}
		};
		match keyring.verify(request).await {
			Ok(mut request) => {
				request.extensions.insert(Caller::Package);
				Ok(request)
			}
			Err(refusal) => Err(refusal.into_response()),
		}
		.xok()
	}

	/// The account the service auth `token` proves for a call of `method`, its
	/// `aud` the package's records service.
	///
	/// ## Errors
	/// Errors with a `401` where it proves none here, as where the package
	/// declares no homepage or the build links no `atproto`, and with a `503`
	/// where whose it is cannot be read now.
	pub(crate) async fn account(
		route: &AsyncEntity,
		method: &Nsid,
		token: &str,
	) -> Result<Did> {
		cfg_if! {
			if #[cfg(feature = "atproto")] {
				let host = ServeRecords::host(route).await?.ok_or_else(|| {
					HttpError::new(
						StatusCode::UNAUTHORIZED,
						"the package declares no homepage (`<RuntimeConfig \
						 homepage>`), so names no records service an account \
						 calls",
					)
				})?;
				let resolver = route
					.world()
					.with(|world: &mut World| {
						world
							.get_resource::<DidResolver>()
							.cloned()
							.unwrap_or_default()
					})
					.await;
				ServiceAuth::verify(
					token,
					&RecordsClient::service(&host),
					method,
					&resolver,
					Timestamp::now(),
				)
				.await
				.map(|auth| auth.iss)
				.map_err(|err| match HttpError::find(&err) {
					Some(_) => err,
					None => HttpError::new(
						StatusCode::UNAUTHORIZED,
						BevyhowError::unlocated(&err.to_string()),
					)
					.into(),
				})
			} else {
				let _ = (route, method, token);
				Err(HttpError::new(
					StatusCode::UNAUTHORIZED,
					"this build identifies no account, linking no `atproto` \
					 feature",
				)
				.into())
			}
		}
	}

	/// The `401` refusing a caller's proof, as an xrpc error.
	fn unauthorized(message: &str) -> Response {
		Response::with_json(&value!({
			"error": "InvalidToken",
			"message": message,
		}))
		.unwrap_or_else(|_| Response::from_status(StatusCode::UNAUTHORIZED))
		.with_status(StatusCode::UNAUTHORIZED)
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// Any route declaring it is told who calls: whoever an exchange carries
	/// and nobody where none is proved, a proof that does not hold never
	/// reaching the route.
	#[beet_core::test]
	async fn any_route_may_ask() {
		let mut world = RouterPlugin::world();
		let router = world
			.spawn((Router::default(), children![(
				PathPartial::new("who"),
				ProveCaller,
				exchange_ext::handler(|cx| {
					Response::ok_text(match ProveCaller::of(&cx.input) {
						Caller::Package => "the package",
						Caller::Account(_) => "an account",
						_ => "nobody",
					})
				}),
			)]))
			.id();
		world.flush();
		let mut ask = async |request: Request| {
			let response = world.entity_mut(router).exchange(request).await;
			(response.status(), response.text().await.unwrap())
		};
		ask(Request::get("who"))
			.await
			.xpect_eq((StatusCode::OK, "nobody".into()));
		let mut carried = Request::get("who");
		carried.extensions.insert(Caller::Package);
		ask(carried)
			.await
			.xpect_eq((StatusCode::OK, "the package".into()));
		let (status, refusal) = ask(Request::get("who")
			.with_header_raw("authorization", "Bearer forged"))
		.await;
		status.xpect_eq(StatusCode::UNAUTHORIZED);
		refusal.xpect_contains("InvalidToken");
	}
}
