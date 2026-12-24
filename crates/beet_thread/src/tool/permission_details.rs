//! [`PermissionDetails`]: what a permission shows of the call it gates.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// What a permission for a route shows beneath its question
/// ([`Choice::details`]), ie the order a refund names, as the arguments of a
/// call are often ids that say nothing to a person.
///
/// Beside the route's own action. [`AskPermission`] calls it with a copy of
/// the request the route would be given, whether the agent's tool is the
/// route or a [`RouteTool`] forwarding to it. It only reads, since the call
/// may yet be refused, and its error is the call's, nobody asked.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # use beet_action::prelude::*;
/// # use beet_thread::prelude::*;
/// async fn describe_order(cx: ActionContext<Request>) -> Result<String> {
/// 	format!("Order {:?}, $20, to Ann", cx.input.get_param("order")).xok()
/// }
/// let _details = PermissionDetails::new(describe_order);
/// ```
#[derive(Clone, Component)]
pub struct PermissionDetails(Action<Request, String>);

impl PermissionDetails {
	/// Show what `action` answers of a call's request.
	pub fn new<M>(
		action: impl IntoAction<M, In = Request, Out = String>,
	) -> Self {
		Self(action.into_action())
	}

	/// The details of `request`, about to be answered by `route`, `None`
	/// where neither it nor the route it forwards to shows any.
	pub(crate) async fn read(
		route: &AsyncEntity,
		request: &mut Request,
	) -> Result<Option<String>> {
		let forwards = route.get_cloned::<RouteToolCall>().await.ok();
		if forwards.is_none() && !route.contains::<Self>().await {
			return Ok(None);
		}
		let copy = Self::copy(request).await?;
		let (route, copy) = match forwards {
			Some(tool) => {
				let forwarded = tool.forward(route, copy).await?;
				(
					route.world().entity(forwarded.route.entity),
					forwarded.request,
				)
			}
			None => (route.clone(), copy),
		};
		let Ok(details) = route.get_cloned::<Self>().await else {
			return Ok(None);
		};
		route.call_detached(details.0, copy).await?.xsome().xok()
	}

	/// A copy of `request`, its body read so both hold it.
	async fn copy(request: &mut Request) -> Result<Request> {
		let bytes = core::mem::take(&mut request.body).into_bytes().await?;
		request.body = bytes.clone().into();
		let mut copy =
			Request::from_parts(request.parts().clone(), bytes.into());
		copy.extensions = request.extensions.clone();
		copy.xok()
	}
}

#[cfg(test)]
mod test {
	use super::PermissionDetails;
	use crate::prelude::*;
	use beet_action::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_router::prelude::*;
	use beet_scene::prelude::*;

	/// Stands in for a verb whose order is a path param.
	#[action(exchange)]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component)]
	async fn Refund(
		/// The order refunded.
		#[param(path)]
		order: SmolStr,
	) -> Result<MediaBytes> {
		MediaBytes::new_text(format!("/refund/{order}")).xok()
	}

	/// The order a refund's path names.
	async fn describe_order(cx: ActionContext<Request>) -> Result<String> {
		format!("Order {:?}", cx.input.captures().joined("order")).xok()
	}

	/// An agent's route tool shows what the route it forwards to says of the
	/// call, which is given the request as that route would be, and the call
	/// is left whole.
	#[beet_core::test]
	async fn a_route_tool_shows_its_targets() {
		let mut app = App::new();
		app.add_plugins(MinimalPlugins)
			.install_types::<ThreadPlugin>();
		let router = app
			.world_mut()
			.spawn((Router, children![(
				route::new("refund", Refund::default()),
				PermissionDetails::new(describe_order),
			)]))
			.flush();
		let thread = BsxParser::spawn(
			app.world_mut(),
			r#"
<Thread>
	<CreateActor name="Agent" kind="Agent" {MockPostStreamer}>
		<Router><RouteTool path="refund"/></Router>
	</CreateActor>
</Thread>
"#,
		)
		.unwrap();
		app.world_mut().entity_mut(router).add_child(thread);
		app.update();
		let tool = app
			.world_mut()
			.query_filtered::<Entity, With<RouteToolCall>>()
			.single(app.world())
			.unwrap();
		let (details, body) = app
			.world_mut()
			.run_async_local_then(async move |world: AsyncWorld| {
				let mut call = Request::get("refund")
					.with_body(r#"{"order":"42"}"#)
					.with_header::<header::ContentType>(MediaType::Json);
				let details =
					PermissionDetails::read(&world.entity(tool), &mut call)
						.await?;
				(details, call.body.into_string().await?).xok::<BevyError>()
			})
			.await
			.unwrap();
		details.unwrap().xpect_contains("42");
		body.xpect_eq(r#"{"order":"42"}"#);
	}
}
