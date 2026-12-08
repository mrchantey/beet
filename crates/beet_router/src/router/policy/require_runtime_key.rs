use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Middleware refusing every request the handled route's runtime key did
/// not sign ([`RuntimeKeyring::verify`]): a mount a package keeps to its own
/// runtimes, ie `<ServeTables/>`, which carries it. The key is the one
/// [`RuntimeKey::resolve`] finds for the route, the declaration its
/// [`RuntimeKeyRef`] names or its package's one.
///
/// A refused request is answered `401` with `Accept-Signature` advertising
/// the profile and the [`RuntimeKeyRefusal`] as json, and the route's
/// handler is never invoked. A verified one reaches it with its body
/// buffered.
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component)]
#[component(on_add = MiddlewareList::<Request, Response>::on_add::<Self>)]
pub async fn RequireRuntimeKey(
	cx: ActionContext<(Request, Next<Request, Response>)>,
) -> Result<Response> {
	let caller = cx.caller.clone();
	let (request, next) = cx.take();
	let keyring = match RuntimeKey::resolve(&caller).await {
		Ok(keyring) => keyring,
		Err(err) => {
			return RuntimeKeyRefusal::NoKey {
				why: err.to_string().into(),
			}
			.into_response()
			.xok();
		}
	};
	match keyring.verify(request).await {
		Ok(request) => next.call(request).await,
		Err(refusal) => refusal.into_response().xok(),
	}
}
