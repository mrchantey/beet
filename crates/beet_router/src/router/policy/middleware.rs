use beet_action::prelude::*;
use beet_core::prelude::*;

/// Declare an action to be registered as route middleware.
/// The component is serializable via reflect and registers
/// itself into [`MiddlewareList`] on add.
#[derive(Debug, Clone, Component)]
#[component(on_add=on_add::<T, In, Out>)]
pub struct Middleware<T, In, Out>(T)
where
	In: 'static,
	Out: 'static,
	T: Component
		+ Clone
		+ IntoAction<T, In = (In, Next<In, Out>), Out = Out>
		+ Default;

impl<T, In, Out> Default for Middleware<T, In, Out>
where
	In: 'static,
	Out: 'static,
	T: Component
		+ Clone
		+ IntoAction<T, In = (In, Next<In, Out>), Out = Out>
		+ Default,
{
	fn default() -> Self { Self(default()) }
}

impl<T, In, Out> Middleware<T, In, Out>
where
	In: 'static,
	Out: 'static,
	T: Component
		+ Clone
		+ IntoAction<T, In = (In, Next<In, Out>), Out = Out>
		+ Default,
{
	pub fn new(inner: T) -> Self { Self(inner) }
}

fn on_add<T, In, Out>(mut world: DeferredWorld, cx: HookContext)
where
	In: 'static,
	Out: 'static,
	T: Component
		+ Clone
		+ IntoAction<T, In = (In, Next<In, Out>), Out = Out>
		+ Default,
{
	let action = world
		.entity(cx.entity)
		.get::<Middleware<T, In, Out>>()
		.unwrap()
		.0
		.clone();
	world
		.commands()
		.entity(cx.entity)
		.insert(action.clone())
		.queue(move |mut entity: EntityWorldMut| {
			entity
				.get_mut_or_default::<MiddlewareList<In, Out>>()
				.0
				.push(action.into_action());
		});
}

/// Type-erased collection of middleware actions declared on an ancestor.
///
/// Each entry wraps descendants sharing the same `In`/`Out` signature.
/// Currently used for `Request`/`Response` middleware but generic
/// to support future middleware signatures.
#[derive(Debug, Clone, Component)]
pub struct MiddlewareList<In: 'static, Out: 'static>(
	pub Vec<Action<(In, Next<In, Out>), Out>>,
);

impl<In, Out> Default for MiddlewareList<In, Out>
where
	In: 'static,
	Out: 'static,
{
	fn default() -> Self { Self(default()) }
}

impl<In, Out> MiddlewareList<In, Out>
where
	In: 'static,
	Out: 'static,
{
	pub fn new() -> Self { Self(vec![]) }

	/// Component on-add hook for a self-registering middleware action,
	/// appending `T`'s action to its entity's list:
	/// `#[component(on_add = MiddlewareList::<Request, Response>::on_add::<Self>)]`.
	///
	/// This lets reflect-friendly middleware components (eg
	/// [`RequestLogger`](crate::prelude::RequestLogger),
	/// [`HelpHandler`](crate::prelude::HelpHandler)) avoid the
	/// [`Middleware<T, _, _>`] wrapper, so they survive scene round-tripping
	/// unchanged.
	pub fn on_add<T>(mut world: DeferredWorld, cx: HookContext)
	where
		T: Component
			+ Clone
			+ IntoAction<T, In = (In, Next<In, Out>), Out = Out>,
	{
		let action = world.entity(cx.entity).get::<T>().unwrap().clone();
		world.commands().entity(cx.entity).queue(
			move |mut entity: EntityWorldMut| {
				entity
					.get_mut_or_default::<Self>()
					.0
					.push(action.into_action());
			},
		);
	}

	pub fn add<T, M>(&mut self, action: T)
	where
		T: IntoAction<M, In = (In, Next<In, Out>), Out = Out>,
	{
		self.0.push(action.into_action());
	}

	/// Apply all middleware in this collection to the given action,
	/// returning a new action with each middleware layered on top.
	pub fn wrap(&self, action: &Action<In, Out>) -> Action<In, Out>
	where
		In: 'static + Send + Sync,
		Out: 'static + Send + Sync,
	{
		let mut action = action.clone();
		for wrapper in &self.0 {
			action = wrapper.clone().wrap(action);
		}
		action
	}
}

/// System parameter for resolving ancestor middleware on an entity.
#[derive(SystemParam)]
pub(crate) struct MiddlewareQuery<'w, 's, In, Out>
where
	In: 'static,
	Out: 'static,
{
	middleware: AncestorQuery<'w, 's, &'static MiddlewareList<In, Out>>,
}

impl<In, Out> MiddlewareQuery<'_, '_, In, Out>
where
	In: 'static,
	Out: 'static,
{
	/// Wraps an action with all ancestor middleware for the given entity.
	///
	/// Applied leaf-first, so the FURTHEST ancestor's middleware ends up the
	/// outermost wrapper: a router's request logger sees a call before a route's
	/// own middleware does, and a router's [`Layout`](crate::prelude::Layout)
	/// wraps the layout a nested route declares.
	pub fn resolve_action<M>(
		&self,
		entity: Entity,
		action: impl IntoAction<M, In = In, Out = Out>,
	) -> Action<In, Out>
	where
		In: 'static + Send + Sync,
		Out: 'static + Send + Sync,
	{
		let mut wrapped = action.into_action();
		// `get_all` yields nearest first, and each wrap lands outside the last,
		// leaving the outermost ancestor's outermost.
		for list in self.middleware.get_all(entity) {
			wrapped = list.wrap(&wrapped);
		}
		wrapped
	}

	/// [`resolve_action`](Self::resolve_action) less the middleware `handled`
	/// shares, for an exchange already wrapped as that entity's.
	pub fn resolve_action_beyond<M>(
		&self,
		entity: Entity,
		handled: Entity,
		action: impl IntoAction<M, In = In, Out = Out>,
	) -> Action<In, Out>
	where
		In: 'static + Send + Sync,
		Out: 'static + Send + Sync,
	{
		let handled = self.middleware.get_entities(handled);
		let mut wrapped = action.into_action();
		for list in self
			.middleware
			.get_entities(entity)
			.into_iter()
			.filter(|scope| !handled.contains(scope))
			.filter_map(|scope| self.middleware.query().get(scope).ok())
		{
			wrapped = list.wrap(&wrapped);
		}
		wrapped
	}
}

#[extend::ext(name=AsyncEntityMiddleware)]
pub impl AsyncEntity {
	fn call_with_middleware<In, Out>(
		&self,
		action: Action<In, Out>,
		input: In,
	) -> MaybeSendBoxedFuture<'_, Result<Out>>
	where
		In: 'static + Send + Sync,
		Out: 'static + Send + Sync,
	{
		Box::pin(async move {
			let action = self
				.with_state::<MiddlewareQuery<In, Out>, _>(
					move |entity, query| query.resolve_action(entity, action),
				)
				.await?;
			self.call_detached(action, input).await
		})
	}

	/// [`call_with_middleware`](Self::call_with_middleware) for a route
	/// answering within the exchange of `handled`, ie an island's route for the
	/// page holding it: what wraps both ran for `handled` and runs once.
	fn call_with_middleware_beyond<In, Out>(
		&self,
		handled: Entity,
		action: Action<In, Out>,
		input: In,
	) -> MaybeSendBoxedFuture<'_, Result<Out>>
	where
		In: 'static + Send + Sync,
		Out: 'static + Send + Sync,
	{
		Box::pin(async move {
			let action = self
				.with_state::<MiddlewareQuery<In, Out>, _>(
					move |entity, query| {
						query.resolve_action_beyond(entity, handled, action)
					},
				)
				.await?;
			self.call_detached(action, input).await
		})
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_action::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// Answers with its own label, ahead of the route.
	#[action]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component, Default)]
	#[component(on_add = MiddlewareList::<Request, Response>::on_add::<Self>)]
	async fn Label(
		#[field] label: String,
		_cx: ActionContext<(Request, Next<Request, Response>)>,
	) -> Result<Response> {
		Response::ok_text(label).xok()
	}

	#[action]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component)]
	async fn Hello(_cx: ActionContext<RequestParts>) -> Response {
		Response::ok_text("hello")
	}

	/// Middleware on a router reads its own fields for each route beneath it,
	/// the nearest where a route declares it again.
	#[beet_core::test]
	async fn fields_are_the_nearest_declared() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let label = |label: &str| Label {
			label: label.into(),
		};
		let root = world
			.spawn((Router, label("router"), children![
				route::exchange("beneath", Hello),
				(route::exchange("own", Hello), label("route")),
			]))
			.flush();
		for (path, expected) in [("beneath", "router"), ("own", "route")] {
			world
				.entity_mut(root)
				.exchange(Request::get(path))
				.await
				.unwrap_str()
				.await
				.xpect_eq(expected.to_string());
		}
	}
}
