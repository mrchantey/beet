use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Middleware refusing a route to an agent, whatever tool it is given as: its
/// user's alone to ask, ie starting again what they stopped.
///
/// ```bsx
/// <Route path="debugger/start" {(StartDebugger, UserAlone)}/>
/// ```
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = MiddlewareList::<Request, Response>::on_add::<Self>)]
pub async fn UserAlone(
	cx: ActionContext<(Request, Next<Request, Response>)>,
) -> Result<Response> {
	let (request, next) = cx.input;
	if MadeByAgent::of(&request) {
		return HttpError::new(
			StatusCode::FORBIDDEN,
			"only the user asks this, and an agent never does",
		)
		.xinto::<BevyError>()
		.xerr();
	}
	next.call(request).await
}

/// Among a request's [`extensions`](Request::extensions) where an agent made
/// it, which whoever runs one says of each of its calls.
#[derive(Debug, Clone, Copy)]
pub struct MadeByAgent;

impl MadeByAgent {
	/// Whether an agent made `request`.
	pub fn of(request: &Request) -> bool {
		request.extensions.get::<Self>().is_some()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	#[action]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component)]
	async fn Restart(_cx: ActionContext<RequestParts>) -> Response {
		Response::ok_text("restarted")
	}

	#[beet_core::test]
	async fn refuses_an_agent() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let router = world
			.spawn((Router::with_defaults(), children![(
				route::exchange("restart", Restart),
				UserAlone
			)]))
			.id();
		let mut ask = async |request: Request| {
			world.entity_mut(router).exchange(request).await.status()
		};
		ask(Request::get("restart")).await.xpect_eq(StatusCode::OK);
		let mut request = Request::get("restart");
		request.extensions.insert(MadeByAgent);
		ask(request).await.xpect_eq(StatusCode::FORBIDDEN);
	}
}
