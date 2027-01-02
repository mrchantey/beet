use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Markup component for an entry that routes: it fills the entity's
/// `Action<Request, Response>` slot with [`Router::action`], the route-tree dispatch
/// reached via [`exchange`](beet_net::prelude::AsyncExchangeExt::exchange).
///
/// `Router` is pure dispatch and observes nothing; booting belongs to the server
/// it is a child of (a [`CliServer`] resolves its boot by routing down into this
/// dispatch, an [`HttpServer`] parks and routes each socket request into it).
///
/// Beet's own files a page loads, ie the document its scripts run in, are answered
/// ahead of any route ([`BeetFile`]). Every answer names its type as final
/// (`x-content-type-options: nosniff`), and one a browser opens as a page the
/// scripts it runs (`PagePolicy`).
///
/// Middleware is opt-in, [`HelpHandler`] included: a router that should answer
/// `--help` / `?help` declares it, as a spread in markup (`<Router {HelpHandler}>`)
/// or through [`Router::with_defaults`] in Rust. An api-only router is entitled to
/// serve no help at all.
///
/// `Reflect` is derived unconditionally: reflection works on no_std and is wanted
/// there for scene loading.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default, SceneMeta)]
#[require(Action<Request, Response> = Router::action().with_meta(ActionMeta::of::<Self, Request, Response>()))]
// a router is a url space: its subtree's routes are rooted at it and no ancestor
// segment prepends, so a site mounted under a command route keeps its own urls
// and a dispatching surface cannot reach routes outside the namespace it serves.
#[require(PathPartial = PathPartial::root())]
// where a page it serves runs its scripts, a document it answers itself
#[cfg_attr(feature = "std", require(ScriptSandbox))]
#[component(on_add = Action::<Request, Response>::assert_provider::<Self>)]
pub struct Router;

/// The [`Router`] at or under `root`, the entity a request is dispatched to.
///
/// A built entry root is its *server*, which parks on its boot action rather than
/// dispatching, so a caller holding that root (the pdf export) addresses
/// the router beneath it. A bare router root resolves to itself.
///
/// Each `Router` is a url space of its own, and an entry can hold several (a
/// command dispatcher whose site is one of its routes), so the one that serves
/// PAGES wins: that is the site a caller holding the entry root means. Absent
/// any, the first router found. A thin wrapper over [`RouteTree::resolve`],
/// the shared "which url space is THE site" pick — this lives in the no_std
/// core, so it takes plain queries rather than the std-only `RouteQuery`.
///
/// # Errors
/// Errors when no [`Router`] is at or under `root`.
pub fn find_router(
	In(root): In<Entity>,
	ancestors: Query<&ChildOf>,
	paths: Query<&PathPartial>,
	children: Query<&Children>,
	trees: Query<&RouteTree>,
) -> Result<Entity> {
	RouteTree::resolve(root, &ancestors, &paths, &children, &trees)
		.map(|(entity, _)| entity)
}

/// A markup-spawnable route: its `path` prop becomes a [`PathPartial`], and its
/// declared children slot in, so a handler and any sub-content can be nested inside.
///
/// The url and the behavior are separate concerns, both declared at the call site:
/// the `path` prop names the place, and the handler rides a component spread on
/// the same entity. The handler's own path params follow the path, so
/// `<Route path="assets" {ServeBlobs}/>` answers everything beneath `assets/`.
///
/// A `path` names a capture of its own only where no handler reads it, ie one
/// its content does, `<Route path="review/:document" ..>` over a
/// `<RequestPost text="review {document}"/>`, or an app shell's catch-all,
/// `<Route path="*page?" {PrefabPage}>`, answering one page at any path.
///
/// The Rust equivalent is the [`route::new`](crate::prelude::route) helper. It is a
/// [`template`](macro@template) rather than a marker component, so it expands to a
/// [`PathPartial`] (carrying a default [`Slot`](beet_core::prelude::SlotTarget) for
/// the declared children) at build time, with no component left to re-fire on reload.
#[template]
#[reflect(SceneMeta)]
pub fn Route(
	/// Where the route is mounted, ie `docs/intro`; defaults to the root.
	#[prop]
	path: String,
) -> impl Bundle {
	(PathPartial::new(path), children![SlotTarget::new()])
}

impl Router {
	/// The route-tree dispatch behind a router's `Action<Request, Response>` slot:
	/// matches the request against the ancestor [`RouteTree`] and applies ancestor
	/// [`MiddlewareList`] around the matched action.
	///
	/// When no route matches, the std build renders contextual not-found help through
	/// the beet_ui scene pipeline; the no_std build falls back to a plain-text `404`
	/// listing the available routes. Middleware such as [`HelpHandler`] and
	/// [`NavigateHandler`] wrap the inner action so they can intercept before dispatch.
	pub fn action() -> Action<Request, Response> {
		Action::new_async(
			async move |cx: ActionContext<Request>| -> Result<Response> {
				Self::dispatch(cx).await?.xmap(Self::finish).xok()
			},
		)
	}

	/// Refuse, as dispatch would, a typed address ([`TypedAddress`]) misspelling
	/// a param or a route of a strict url space, for a surface building the page
	/// in place rather than dispatching it. A draft in production is left to be
	/// answered as an unknown url.
	#[cfg(feature = "std")]
	pub(crate) async fn refuse_typed(
		router: &AsyncEntity,
		request: &Request,
	) -> Result {
		let FoundRoute {
			node,
			rejects_unknown_params,
			incomplete,
			unreachable,
			..
		} = find_route(
			router.world(),
			router.id(),
			request.path().clone(),
			Vec::new(),
			TypedAddress::of(request),
			request.params().contains("help"),
		)
		.await;
		if !rejects_unknown_params {
			return OK;
		}
		let mut parts = request.parts().clone();
		match (node?, incomplete, unreachable) {
			(Some(node), _, _)
				if hides_draft(
					router.world(),
					node.entity,
					BootstrapConfig::get().is_prod(),
				)
				.await =>
			{
				OK
			}
			(Some(node), _, _) => {
				node.capture_path(&mut parts);
				node.validate_params(&parts, ParamsValidation::Strict)
			}
			(None, Some(node), _) => {
				Err(node.missing_positional(&parts).into())
			}
			(None, None, Some(refusal)) => Err(refusal.into()),
			(None, None, None) => OK,
		}
	}

	/// What every answer of a router carries: a browser takes its type as it is
	/// named, so a file of another type is never run as a script, and runs in a
	/// page the scripts its policy names alone.
	fn finish(mut response: Response) -> Response {
		response
			.parts
			.headers
			.set_raw("x-content-type-options", "nosniff");
		PagePolicy::write(&mut response);
		response
	}

	/// Answer the request by the route its path matches.
	async fn dispatch(cx: ActionContext<Request>) -> Result<Response> {
		let caller = cx.caller.clone();
		let world = cx.world();
		let mut request = cx.input;
		let path = request.path().clone();
		// a file of beet's own, whatever routes the url space holds
		#[cfg(feature = "std")]
		if let Some(response) = beet_file(&world, &request).await {
			return response.xok();
		}
		// a url spells its whole path, so only a command line's tail
		// joins it
		let nested = match request.arrived_by() {
			ArrivedBy::CommandLine => request
				.params()
				.nested_args()
				.into_iter()
				.map(SmolStr::from)
				.collect(),
			ArrivedBy::InProcess | ArrivedBy::Server => Vec::new(),
		};

		// find the matching route in the tree, holding it in flight in
		// the same access so a swap landing before the handler answers
		// retires the route rather than despawning it mid-call
		let FoundRoute {
			node,
			answered,
			in_flight: _in_flight,
			rejects_unknown_params,
			incomplete,
			unreachable,
		} = find_route(
			&world,
			caller.id(),
			path.clone(),
			nested,
			TypedAddress::of(&request),
			request.params().contains("help"),
		)
		.await;
		// the tail after a `--` filled the route's greedy capture, so
		// it is path from here on
		if let Some(answered) = answered {
			let parts = request.request_parts_mut();
			parts.url_mut().set_path(answered);
			parts.params_mut().remove(RequestParams::NESTED_ARGS);
		}

		// a draft page never reaches production, live-served as well as
		// exported: it is answered exactly as an unknown url, so a 404
		// never confirms that the page exists.
		#[cfg(feature = "std")]
		let node = match node {
			Ok(Some(matched))
				if hides_draft(
					&world,
					matched.entity,
					BootstrapConfig::get().is_prod(),
				)
				.await =>
			{
				Ok(None)
			}
			node => node,
		};

		// resolve the inner action and dispatch entity from the matched route
		let (inner_action, dispatch_entity) = match &node {
			Ok(Some(node)) => {
				// a route declaring a method answers 405 to any other,
				// rather than running the handler against a request shape
				// it never expected: a `GET` on the POST-only analytics
				// beacon reached the body parser and logged an internal
				// error for every bot probe.
				match node.method {
					Some(allowed) if !allowed.allows(request.method()) => {
						return HttpError::from_status(
							StatusCode::METHOD_NOT_ALLOWED,
						)
						.xmap(Response::from)
						.xok();
					}
					_ => {}
				}
				// one address per page: a slashed path answers a 301 to
				// the slashless one it matched
				if let Some(location) = slashless_location(&request) {
					return Response::permanent_redirect(location).xok();
				}
				// a posted form's fields are params, as a link's query is
				request = match request.read_form().await {
					Ok(request) => request,
					Err(err) => return err.into_response().xok(),
				};
				// the matched dynamic segments (`:id`) are the
				// request's captures, a source of their own
				node.capture_path(request.request_parts_mut());
				// refuse a param the route cannot take before it runs,
				// a command line in a strict url space an undeclared
				// one too, the captures validated with the params
				let validation = match rejects_unknown_params {
					true => ParamsValidation::Strict,
					false => ParamsValidation::Readable,
				};
				if let Err(err) =
					node.validate_params(request.request_parts(), validation)
				{
					return Response::from(err).xok();
				}
				let entity = world.entity(node.entity);
				// dispatch through call resolution: the route's canonical
				// `Action<Request, Response>`, else the `ActionOverload`
				// adapting a typed handler or a `Sequence`
				let action = Action::<Request, Response>::new_async(
					async |cx: ActionContext<Request>| -> Result<Response> {
						cx.caller.call::<Request, Response>(cx.input).await
					},
				);
				(action, entity)
			}
			Ok(None) => {
				// a strict url space refuses a command line's misspelt
				// route exactly as its misspelt param
				if incomplete.is_none()
					&& let Some(refusal) = unreachable
				{
					return Response::from(refusal).xok();
				}
				let action = match incomplete {
					// a strict url space names the positional a path stops
					// short of, behind the middleware so `--help` is
					// answered first
					Some(node) => Action::<Request, Response>::new_async(
						async move |cx: ActionContext<Request>| -> Result<Response> {
							node.missing_positional(cx.input.request_parts())
								.xmap(Response::from)
								.xok()
						},
					),
					// no matching route — std builds a not-found response through the
					// contextual help system so middleware still applies; no_std falls
					// back to a plain-text route listing (no scene pipeline).
					#[cfg(feature = "std")]
					None => ContextualNotFound.into_action(),
					#[cfg(not(feature = "std"))]
					None => not_found_action(),
				};
				(action, cx.caller.clone())
			}
			Err(err) => return Ok(bevyhow!("{err}").into_response()),
		};

		let err = match dispatch_entity
			.call_with_middleware(inner_action, request)
			.await
		{
			Ok(response) => {
				match with_sources(&dispatch_entity, response).await {
					Ok(response) => return response.xok(),
					Err(err) => err,
				}
			}
			Err(err) => err,
		};
		// a param the request got wrong is the caller's error, named as
		// the route's `--help` lists it
		match (err.downcast_ref::<ParamError>().cloned(), node) {
			(Some(param), Ok(Some(node))) => refuse_param(&node, &param),
			_ => err.into_response(),
		}
		.xok()
	}
}

/// `response`, the answer of `route`, with what it may load of other sites where a
/// browser opens it as a page, one a router within it answered keeping its own.
async fn with_sources(
	route: &AsyncEntity,
	mut response: Response,
) -> Result<Response> {
	if !response.parts.is_page()
		|| response.parts.extensions.get::<PageSources>().is_some()
	{
		return response.xok();
	}
	let sources = route
		.with_state::<PageSourcesQuery, _>(|route, query| query.get(route))
		.await??;
	if sources != default() {
		response.parts.extensions.insert(sources);
	}
	response.xok()
}

/// The answer to a page asking for one of beet's own files ([`BeetFile`]), `None`
/// where `request` is for no installed one, ie a command line's. An address
/// naming what the file holds now is cached for good, any other never.
#[cfg(feature = "std")]
async fn beet_file(world: &AsyncWorld, request: &Request) -> Option<Response> {
	let [folder, name] = request.path().as_slice() else {
		return None;
	};
	if folder != BeetFile::FOLDER
		|| request.arrived_by() == ArrivedBy::CommandLine
		|| !matches!(request.method(), HttpMethod::Get | HttpMethod::Head)
	{
		return None;
	}
	let name = name.clone();
	let file = world
		.with(move |world: &mut World| {
			world
				.get_resource::<BeetFiles>()
				.and_then(|files| files.get(&name))
				.cloned()
		})
		.await?;
	let is_current = request
		.get_param(BeetFile::VERSION_PARAM)
		.is_some_and(|version| version == file.version());
	let mut response =
		Response::ok_body(file.body().to_string(), file.media_type().clone())
			.xmap(match is_current {
				true => CacheHeaders::forever,
				false => CacheHeaders::never,
			});
	if let Some(policy) = file.policy() {
		response.parts.extensions.insert(OwnPolicy);
		response
			.parts
			.headers
			.set::<header::ContentSecurityPolicy>(policy.clone());
	}
	response.xsome()
}

/// The `Location` a matched `GET`/`HEAD` with a trailing slash redirects to,
/// ie `/blog/foo/?q=1` to `/blog/foo?q=1`: rooted and server-relative like a
/// [`Redirect`]'s, so it holds on every host. `None` for any other request,
/// which keeps its usual handling.
fn slashless_location(request: &Request) -> Option<String> {
	let url = request.url();
	(url.has_trailing_slash()
		&& matches!(request.method(), HttpMethod::Get | HttpMethod::Head))
	.then(|| {
		Url::new(
			Scheme::None,
			None,
			url.path().clone(),
			url.params().clone(),
			None,
		)
		.to_string()
	})
}

/// A [`ParamError`] the matched route raised, as the `400` naming the param
/// with its type and doc line, and pointing at the route's help.
fn refuse_param(node: &ActionNode, err: &ParamError) -> Response {
	HttpError::bad_request(format!(
		"{}\n{}\n",
		node.params.explain(err),
		node.help_hint()
	))
	.into()
}

/// What [`find_route`] resolved for one request.
struct FoundRoute {
	/// The matched route, `None` for no match.
	node: Result<Option<ActionNode>>,
	/// The path it answers at, where the tail after a `--` joined the
	/// request's own ([`RouteTree::find_nested`]).
	answered: Option<Vec<SmolStr>>,
	/// The matched route held in flight.
	in_flight: Option<InFlightGuard>,
	/// Whether the address was typed ([`TypedAddress`]) in a url space
	/// carrying a [`RejectUnknownParams`].
	rejects_unknown_params: bool,
	/// For no match of a command line in a strict url space, the route the
	/// path stops short of
	/// ([`RouteTree::incomplete`]).
	incomplete: Option<ActionNode>,
	/// For no match of a command line in a strict url space, the refusal
	/// naming the route the path means ([`RouteTree::unreachable`]).
	unreachable: Option<HttpError>,
}

/// The route matching `path` and the `nested` tail after a `--`
/// ([`RouteTree::find_nested`]) in the tree above `router`, with its
/// [`InFlightGuard`] taken in the same world access (`None` for no match or
/// no tree), so the route is held from the moment it is resolved. `is_typed`
/// is whether a command line wrote the address ([`TypedAddress`]) and
/// `asks_help` whether the request carries a `--help`.
async fn find_route(
	world: &AsyncWorld,
	router: Entity,
	path: Vec<SmolStr>,
	nested: Vec<SmolStr>,
	is_typed: bool,
	asks_help: bool,
) -> FoundRoute {
	world
		.with_state::<(
			AncestorQuery<&RouteTree>,
			Query<&RouteInFlight>,
			RejectUnknownParamsQuery,
		), _>(move |(trees, in_flight, strict)| {
			let rejects_unknown_params = is_typed && strict.governs(router);
			let Ok(tree) = trees.get(router) else {
				return FoundRoute {
					node: Err(bevyhow!(
						"Route tree not found. Was the `ActionMeta` added? was the `RouterPlugin` added?"
					)),
					answered: None,
					in_flight: None,
					rejects_unknown_params,
					incomplete: None,
					unreachable: None,
				};
			};
			let (node, answered) = tree.find_nested(&path, &nested).unzip();
			FoundRoute {
				answered: answered.filter(|answered| *answered != path),
				in_flight: node.and_then(|node| {
					in_flight.get(node.entity).ok().map(RouteInFlight::begin)
				}),
				incomplete: (rejects_unknown_params && node.is_none())
					.then(|| tree.incomplete(&path).cloned())
					.flatten(),
				unreachable: (rejects_unknown_params && node.is_none())
					.then(|| tree.unreachable(&path, asks_help))
					.flatten(),
				node: Ok(node.cloned()),
				rejects_unknown_params,
			}
		})
		.await
}

/// Whether the matched route is a page this process must not serve: a
/// [`draft`](DocMeta::draft) in production, its package not asking for them
/// ([`PageFilter`](beet_ui::prelude::PageFilter)).
///
/// The dispatch half of the one draft rule
/// ([`ActionNode::is_public_page`](crate::prelude::ActionNode::is_public_page),
/// which the sitemap, the feeds and the pdf export read), so a draft is
/// invisible in production wherever a page is listed or served.
///
/// Takes the stage rather than reading it, both because the caller's read
/// short-circuits the world roundtrip in dev and because the process stage is
/// an immutable global, so the prod branch is only reachable from a test here.
#[cfg(feature = "std")]
pub(crate) async fn hides_draft(
	world: &AsyncWorld,
	entity: Entity,
	is_prod: bool,
) -> bool {
	use beet_ui::prelude::PageFilter;
	is_prod
		&& world
			.with_state::<(Query<&DocMeta>, Res<DraftPolicy>), _>(
				move |(metas, drafts)| {
					!PageFilter::new(is_prod, *drafts)
						.serves(metas.get(entity).ok())
				},
			)
			.await
}

/// Builds the no_std not-found fallback: a plain-text `404` listing the
/// available routes, queried from the ancestor [`RouteTree`].
///
/// The std build instead uses `ContextualNotFound`, which renders the help
/// scene through the beet_ui pipeline.
#[cfg(not(feature = "std"))]
fn not_found_action() -> Action<Request, Response> {
	Action::new_async(
		async move |cx: ActionContext<Request>| -> Result<Response> {
			let path = cx.input.path_string();
			let fallback = format!("Route {path} not found.");
			let body = cx
				.caller
				.with_state::<AncestorQuery<&RouteTree>, String>(
					move |entity, query| match query.get(entity) {
						Ok(tree) => {
							format!(
								"Route {path} not found.\n\n{}",
								format_route_help(tree)
							)
						}
						Err(_) => format!("Route {path} not found."),
					},
				)
				.await
				.unwrap_or(fallback);
			let mut response = Response::ok().with_body(body);
			response.parts.status = StatusCode::NOT_FOUND;
			Ok(response)
		},
	)
}

/// Format a [`RouteTree`] as a plain-text route listing (no_std help fallback).
/// The `help` route itself is excluded from the listing.
#[cfg(not(feature = "std"))]
fn format_route_help(tree: &RouteTree) -> String {
	let mut output = String::from("Available routes:\n");
	let nodes: Vec<&ActionNode> = tree
		.flatten_nodes()
		.into_iter()
		.filter(|node| {
			node.path.annotated_path().last_segment() != Some("help")
		})
		.collect();
	if nodes.is_empty() {
		output.push_str("  (none)\n");
		return output;
	}
	for node in nodes {
		let path = node.path.annotated_path();
		match &node.method {
			Some(method) => output.push_str(&format!("  /{path} [{method}]\n")),
			None => output.push_str(&format!("  /{path}\n")),
		}
		if let Some(description) = node.description() {
			output.push_str(&format!("    {description}\n"));
		}
	}
	output
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	#[cfg(feature = "scene")]
	use beet_scene::prelude::*;
	use beet_ui::prelude::*;

	fn router_world() -> World { (AsyncPlugin, RouterPlugin).into_world() }

	/// Test handler that echoes the request's captures as `name=a/b` pairs
	/// then its params in order, as a query.
	#[action]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component)]
	async fn EchoParams(cx: ActionContext<RequestParts>) -> MediaBytes {
		let captures = cx.input.captures().iter().map(|capture| {
			format!("{}={}", capture.name, capture.segments.join("/"))
		});
		let params = cx.input.params().iter().map(ParamEntry::to_query_pair);
		MediaBytes::new_text(
			captures.chain(params).collect::<Vec<_>>().join("&"),
		)
	}

	/// A route declaring an [`HttpMethod`] only dispatches to that method, and a
	/// `Get` route also answers `Head`.
	///
	/// Regression guard: the declared method was display-only, so a `GET` on the
	/// POST-only analytics beacon reached the body parser and answered `500` with
	/// an `Internal Error` logged for every bot probe.
	#[beet_core::test]
	async fn declared_method_gates_dispatch() {
		async fn status(
			method: HttpMethod,
			declared: HttpMethod,
		) -> StatusCode {
			router_world()
				.spawn((Router::with_defaults(), children![(
					route::exchange("beacon", EchoParams),
					declared
				)]))
				.exchange(Request::new(method, "beacon"))
				.await
				.status()
		}
		status(HttpMethod::Post, HttpMethod::Post)
			.await
			.xpect_eq(StatusCode::OK);
		status(HttpMethod::Get, HttpMethod::Post)
			.await
			.xpect_eq(StatusCode::METHOD_NOT_ALLOWED);
		status(HttpMethod::Get, HttpMethod::Get)
			.await
			.xpect_eq(StatusCode::OK);
		// a HEAD is a GET with the body dropped, so a Get route serves it
		status(HttpMethod::Head, HttpMethod::Get)
			.await
			.xpect_eq(StatusCode::OK);
	}

	/// A slashed path answers a 301 to the slashless one, query kept, so a page
	/// has one address; the root never redirects, a slashed path matching no
	/// route still 404s, and a method other than `GET`/`HEAD` is dispatched as
	/// before.
	#[beet_core::test]
	async fn redirects_trailing_slash() {
		let mut world = router_world();
		let router = world
			.spawn((Router::with_defaults(), children![
				route::exchange("", EchoParams),
				route::exchange("blog/foo", EchoParams),
			]))
			.flush();
		let mut exchange = async |request: Request| {
			world.entity_mut(router).exchange(request).await
		};
		// the query kept as written, its order and a bare key included
		let response = exchange(Request::get("/blog/foo/?page=2&b&a=1")).await;
		response.status().xpect_eq(StatusCode::MOVED_PERMANENTLY);
		response
			.parts
			.headers
			.get::<header::Location>()
			.unwrap()
			.unwrap()
			.to_string()
			.xpect_eq("/blog/foo?page=2&b&a=1");
		exchange(Request::new(HttpMethod::Head, "/blog/foo/"))
			.await
			.status()
			.xpect_eq(StatusCode::MOVED_PERMANENTLY);
		exchange(Request::get("/blog/foo?page=2"))
			.await
			.status()
			.xpect_eq(StatusCode::OK);
		exchange(Request::get("/"))
			.await
			.status()
			.xpect_eq(StatusCode::OK);
		exchange(Request::get("/blog/missing/"))
			.await
			.status()
			.xpect_eq(StatusCode::NOT_FOUND);
		exchange(Request::post("/blog/foo/"))
			.await
			.status()
			.xpect_eq(StatusCode::OK);
	}

	/// A browser is told to take an answer's type as named whatever the answer
	/// is, a refusal holding what a request sent among them.
	#[beet_core::test]
	async fn every_answer_is_taken_as_the_type_it_names() {
		#[action]
		#[derive(Default, Clone, Component, Reflect)]
		#[reflect(Component)]
		async fn Fail(_cx: ActionContext<RequestParts>) -> Result<Response> {
			bevybail!("nothing to answer")
		}
		let mut world = router_world();
		let router = world
			.spawn((Router::with_defaults(), children![
				route::exchange("page", EchoParams),
				(route::exchange("post", EchoParams), HttpMethod::Post),
				route::exchange("fail", Fail),
			]))
			.flush();
		for (path, status) in [
			("page", StatusCode::OK),
			("page/", StatusCode::MOVED_PERMANENTLY),
			("missing", StatusCode::NOT_FOUND),
			("post", StatusCode::METHOD_NOT_ALLOWED),
			("fail", StatusCode::INTERNAL_SERVER_ERROR),
		] {
			let response =
				world.entity_mut(router).exchange(Request::get(path)).await;
			response.status().xpect_eq(status);
			response
				.headers
				.first_raw("x-content-type-options")
				.xpect_eq(Some("nosniff"));
		}
	}

	/// A draft page serves in dev and 404s in prod, unless its package asks for
	/// drafts, the live-serving half of the rule the listings apply.
	///
	/// The process stage is an immutable global, so the dev side runs through
	/// real dispatch and the prod side is asserted against [`hides_draft`], the
	/// one gate dispatch consults.
	#[beet_core::test]
	async fn prod_hides_draft_pages() {
		let mut world = router_world();
		let router = world
			.spawn((Router::with_defaults(), children![(
				render_action::fixed_func_route(
					"secret",
					|| rsx! { <p>"Secret"</p> }
				),
				HttpMethod::Get,
				PageRoute,
				DocMeta {
					draft: true,
					..default()
				},
			)]))
			.flush();
		let entity = RouteTree::of(&world, router)
			.unwrap()
			.find(&["secret"])
			.unwrap()
			.entity;

		world
			.entity_mut(router)
			.exchange(Request::get("secret"))
			.await
			.status()
			.xpect_eq(StatusCode::OK);
		world
			.run_async_then(async move |world| {
				let hidden = (
					hides_draft(&world, entity, true).await,
					hides_draft(&world, entity, false).await,
				);
				world
					.with(|world: &mut World| {
						world.insert_resource(DraftPolicy {
							in_production: true,
						})
					})
					.await;
				(hidden, hides_draft(&world, entity, true).await)
			})
			.await
			.xpect_eq(((true, false), false));
	}

	#[beet_core::test]
	async fn dynamic_segment_reaches_handler() {
		router_world()
			.spawn((Router::with_defaults(), children![route::exchange(
				"users/:id",
				EchoParams
			)]))
			.exchange(Request::get("users/42"))
			.await
			.unwrap_str()
			.await
			.xpect_contains("id=42");
	}

	#[beet_core::test]
	async fn greedy_segment_reaches_handler() {
		router_world()
			.spawn((Router::with_defaults(), children![route::exchange(
				"files/*path",
				EchoParams
			)]))
			.exchange(Request::get("files/a/b/c.txt"))
			.await
			.unwrap_str()
			.await
			.xpect_contains("path=a/b/c.txt");
	}

	/// An optional segment that matched nothing sets no param, so a query
	/// param of the same name survives and an absent one reads absent.
	#[beet_core::test]
	async fn absent_optional_segment_sets_no_param() {
		let mut world = router_world();
		let router = world
			.spawn((Router::with_defaults(), children![route::exchange(
				"blocks/:name?",
				EchoParams
			)]))
			.id();
		world
			.entity_mut(router)
			.exchange(Request::get("blocks"))
			.await
			.unwrap_str()
			.await
			.xnot()
			.xpect_contains("name");
		world
			.entity_mut(router)
			.exchange(Request::get("blocks?name=x"))
			.await
			.unwrap_str()
			.await
			.xpect_contains("name=x");
	}

	/// A capture is a source of its own, beside the params: neither merges
	/// into the other.
	#[beet_core::test]
	async fn captures_are_their_own_source() {
		router_world()
			.spawn((Router::with_defaults(), children![route::exchange(
				"users/:id",
				EchoParams
			)]))
			.exchange(Request::get("users/42?id=99"))
			.await
			.unwrap_str()
			.await
			.xpect_eq("id=42&id=99");
	}

	/// Stands in for an action capturing a typed `:id`.
	#[action]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component)]
	async fn UserId(#[param(path)] id: u32) -> Result<String> {
		Ok(id.to_string())
	}

	/// A path param is read through its type, and the request can neither set
	/// it as a flag, nor give a segment its type refuses.
	#[beet_core::test]
	async fn a_captured_param_is_validated_and_refuses_a_collision() {
		let mut world = router_world();
		let router = world
			.spawn((Router::with_defaults(), children![route::exchange(
				"users", UserId
			)]))
			.id();
		let mut exchange = async |path: &str| {
			world.entity_mut(router).exchange(Request::get(path)).await
		};
		// the captured param echoes as plain text, the string as itself
		exchange("users/42").await.unwrap_str().await.xpect_eq("42");
		let collision = exchange("users/42?id=99").await;
		collision.status().xpect_eq(StatusCode::BAD_REQUEST);
		collision
			.text()
			.await
			.unwrap()
			.xpect_contains("`--id` is positional");
		exchange("users/abc")
			.await
			.status()
			.xpect_eq(StatusCode::BAD_REQUEST);
	}

	#[beet_core::test]
	async fn route_renders_scene() {
		router_world()
			.spawn((Router::with_defaults(), children![
				render_action::fixed_func_route(
					"about",
					|| rsx! { <p>"About page"</p> }
				),
			]))
			.exchange(Request::get("about"))
			.await
			.unwrap_str()
			.await
			.contains("About page")
			.xpect_true();
	}

	#[beet_core::test]
	async fn route_renders_root_scene_on_empty_path() {
		router_world()
			.spawn((Router::with_defaults(), children![
				render_action::fixed_func_route(
					"",
					|| rsx! { <p>"Root content"</p> }
				),
			]))
			.exchange(Request::get(""))
			.await
			.unwrap_str()
			.await
			.xpect_contains("Root content");
	}

	#[beet_core::test]
	async fn route_renders_root_scene_child() {
		let body = router_world()
			.spawn((Router::with_defaults(), children![
				render_action::fixed_func_route(
					"",
					|| rsx! { <h1>"My Server"</h1> <p>"welcome!"</p> }
				),
				render_action::fixed_func_route(
					"about",
					|| rsx! { <p>"about"</p> }
				),
			]))
			.exchange(Request::get(""))
			.await
			.unwrap_str()
			.await;
		body.contains("My Server").xpect_true();
		body.contains("welcome!").xpect_true();
	}

	#[beet_core::test]
	async fn help_flag_returns_route_list() {
		router_world()
			.spawn((Router::with_defaults(), children![
				(
					FieldRef::new("count"),
					route::exchange("increment", Increment)
				),
				render_action::fixed_func_route(
					"about",
					|| rsx! { <p>"about"</p> }
				),
			]))
			.exchange(Request::from_cli_str("--help"))
			.await
			.unwrap_str()
			.await
			.xpect_contains("  increment ");
	}

	#[beet_core::test]
	async fn dispatches_help_request() {
		router_world()
			.spawn((Router::with_defaults(), children![
				(
					FieldRef::new("count"),
					route::exchange("increment", Increment)
				),
				render_action::fixed_func_route(
					"about",
					|| rsx! { <p>"about"</p> }
				),
			]))
			.exchange(Request::from_cli_str("--help"))
			.await
			.status()
			.xpect_eq(StatusCode::OK);
	}

	#[beet_core::test]
	async fn not_found() {
		router_world()
			.spawn((Router::with_defaults(), children![(
				FieldRef::new("count"),
				route::exchange("increment", Increment)
			),]))
			.exchange(Request::from_cli_str("nonexistent"))
			.await
			.status()
			.xpect_eq(StatusCode::NOT_FOUND);
	}

	/// A route whose action spread this binary never linked keeps its url but
	/// gets no `ActionMeta`, so it never enters the [`RouteTree`] and dispatch
	/// 404s rather than half-serving. The lean-binary shape in miniature:
	/// structure loads, behavior does not.
	#[beet_core::test]
	async fn unregistered_action_spread_is_not_a_route() {
		let mut world = router_world();
		let root = world
			.spawn((Router::with_defaults(), children![
				render_action::fixed_func_route("serve", || rsx! {
					<p>"site"</p>
				}),
			]))
			.flush();
		// built from markup so the spread takes the real warn-and-skip path.
		let body = BsxParser::body(
			&world,
			r#"<Route path="deploy" {NotRegistered}/>"#,
		)
		.unwrap();
		world.spawn(ChildOf(root)).insert_template(body).unwrap();
		world.flush();
		// the sibling route still serves, so the router has a tree..
		world
			.entity_mut(root)
			.exchange(Request::get("serve"))
			.await
			.status()
			.xpect_eq(StatusCode::OK);
		// ..which the actionless route never entered.
		world
			.entity_mut(root)
			.exchange(Request::get("deploy"))
			.await
			.status()
			.xpect_eq(StatusCode::NOT_FOUND);
	}

	/// A route despawned after its tree was built drops out of dispatch: its
	/// [`PathPartial`] leaving wakes the rebuild that prunes the dead route,
	/// rather than leaving it dispatchable from a stale tree.
	#[beet_core::test]
	async fn despawned_route_not_found() {
		let mut world = router_world();
		let root = world
			.spawn((Router::with_defaults(), children![route::exchange(
				"keep", EchoParams
			)]))
			.flush();
		let gone = world
			.spawn((ChildOf(root), route::exchange("gone", EchoParams)))
			.flush();
		world
			.entity_mut(root)
			.exchange(Request::get("gone"))
			.await
			.status()
			.xpect_eq(StatusCode::OK);

		world.entity_mut(gone).despawn();
		world.flush();

		world
			.entity_mut(root)
			.exchange(Request::get("gone"))
			.await
			.status()
			.xpect_eq(StatusCode::NOT_FOUND);
		// the sibling route survives the rebuild
		world
			.entity_mut(root)
			.exchange(Request::get("keep"))
			.await
			.status()
			.xpect_eq(StatusCode::OK);
	}

	/// A [`RouteHidden`] inserted after the tree was built hides the route from
	/// dispatch immediately, without a manual rebuild: the insert observer
	/// wakes the reconciler ([`RouteTreeBuilder::rebuild_subtree`]), which excludes a
	/// hidden route the same way a fresh build always has.
	#[beet_core::test]
	async fn late_route_hidden_hides() {
		let mut world = router_world();
		let root = world.spawn(Router::with_defaults()).flush();
		let secret = world
			.spawn((ChildOf(root), route::exchange("secret", EchoParams)))
			.flush();
		world
			.entity_mut(root)
			.exchange(Request::get("secret"))
			.await
			.status()
			.xpect_eq(StatusCode::OK);

		world.entity_mut(secret).insert(RouteHidden);
		world.flush();

		world
			.entity_mut(root)
			.exchange(Request::get("secret"))
			.await
			.status()
			.xpect_eq(StatusCode::NOT_FOUND);
	}

	#[beet_core::test]
	async fn renders_root_scene_on_empty_args() {
		router_world()
			.spawn((Router::with_defaults(), children![
				render_action::fixed_func_route(
					"",
					|| rsx! { <h1>"My Server"</h1> <p>"welcome!"</p> }
				),
				render_action::fixed_func_route(
					"about",
					|| rsx! { <p>"about"</p> }
				),
			]))
			.exchange(Request::from_cli_str(""))
			.await
			.unwrap_str()
			.await
			.xpect_contains("My Server")
			.xpect_contains("welcome!");
	}

	#[beet_core::test]
	async fn scoped_help_for_subcommand() {
		let mut world = router_world();

		let root = world
			.spawn((Router::with_defaults(), children![
				(
					render_action::fixed_func_route("counter", || {
						Element::new("p").with_inner_text("counter")
					}),
					children![(
						FieldRef::new("count"),
						route::exchange("increment", Increment)
					),],
				),
				render_action::fixed_func_route(
					"about",
					|| rsx! { <p>"about"</p> }
				),
			]))
			.flush();

		let res = world
			.entity_mut(root)
			.exchange(Request::from_cli_str("counter --help"))
			.await;

		let body = res.unwrap_str().await;
		body.contains("increment").xpect_true();
		body.contains("about").xpect_false();
	}

	/// A miss at the root points at the root help, and does not list it: the
	/// listing is `?help`/`--help`'s job alone (see `NotFoundPage`).
	#[beet_core::test]
	async fn not_found_points_at_the_root_help() {
		router_world()
			.spawn((Router::with_defaults(), children![(
				FieldRef::new("count"),
				route::exchange("increment", Increment)
			),]))
			.exchange(Request::get("nonexistent"))
			.await
			.text()
			.await
			.unwrap()
			.xpect_contains("not found")
			.xpect_contains("/?help")
			.xnot()
			.xpect_contains("Available routes");
	}

	/// A url space serving no help names the miss alone, rather than linking
	/// to a listing nothing answers.
	#[beet_core::test]
	async fn not_found_links_to_no_help_nobody_serves() {
		router_world()
			.spawn((Router, children![(
				FieldRef::new("count"),
				route::exchange("increment", Increment)
			),]))
			.exchange(Request::from_cli_str("nonexistent"))
			.await
			.text()
			.await
			.unwrap()
			.xpect_contains("not found")
			.xnot()
			.xpect_contains("help");
	}

	/// A miss UNDER a scene route points at that route's help rather than the
	/// root's, so the link lands on the help that covers it.
	#[beet_core::test]
	async fn not_found_points_at_the_nearest_ancestor_help() {
		router_world()
			.spawn((Router::with_defaults(), children![
				(
					render_action::fixed_func_route("counter", || {
						Element::new("p").with_inner_text("counter")
					}),
					children![(
						FieldRef::new("count"),
						route::exchange("increment", Increment)
					),],
				),
				render_action::fixed_func_route(
					"about",
					|| rsx! { <p>"about"</p> }
				),
			]))
			.exchange(Request::get("counter/nonsense"))
			.await
			.text()
			.await
			.unwrap()
			.xpect_contains("not found")
			.xpect_contains("/counter?help")
			// neither the ancestor's routes nor its siblings are listed here
			.xnot()
			.xpect_contains("increment")
			.xnot()
			.xpect_contains("about");
	}

	/// A route can stream Server-Sent Events by returning a streaming
	/// [`Response`] via [`Response::sse`] — no special router needed. `Response::sse`
	/// and [`SseBody`] live behind `beet_net/http` (pulled by `native`); the json
	/// payload behind `beet_net/json` (pulled by `json`), so the test needs both.
	#[cfg(all(feature = "json", feature = "native"))]
	#[beet_core::test]
	async fn sse_route_streams_events() {
		#[derive(serde::Serialize)]
		struct Tick {
			index: u32,
		}

		#[action]
		#[derive(Default, Clone, Component, Reflect)]
		#[reflect(Component)]
		async fn Ticks(_cx: ActionContext<RequestParts>) -> Response {
			Response::sse(bevy::tasks::futures_lite::stream::iter(
				(0..3).map(|index| Ok(SseBody::message(Tick { index }))),
			))
		}

		router_world()
			.spawn((Router::with_defaults(), children![route::exchange(
				"ticks", Ticks
			)]))
			.exchange(Request::get("ticks"))
			.await
			.text()
			.await
			.unwrap()
			.xpect_contains("data: {\"index\":0}")
			.xpect_contains("data: {\"index\":2}");
	}

	/// Answers the port its required `--port` names.
	#[action]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component)]
	async fn Serve(
		/// The port to listen on.
		#[param]
		port: u16,
	) -> Result<String> {
		port.to_string().xok()
	}

	/// The params [`Bind`] takes as its input.
	#[derive(Reflect)]
	struct BindParams {
		/// The port to bind.
		port: u16,
	}

	/// [`Serve`] taking its params as its input rather than an argument.
	#[action]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component)]
	async fn Bind(cx: ActionContext<Params<BindParams>>) -> Result<String> {
		cx.input.port.to_string().xok()
	}

	/// Exchange `args` with a router serving [`Serve`] and [`Bind`].
	async fn exchange_cli(args: &str) -> Response {
		router_world()
			.spawn((Router::with_defaults(), children![
				route::exchange("serve", Serve),
				route::exchange("bind", Bind)
			]))
			.exchange(Request::from_cli_str(args))
			.await
	}

	/// A param the request got wrong is the caller's error: a `400` naming the
	/// param with its type and doc line, pointing at the route's help, where a
	/// request carrying it is served.
	#[beet_core::test]
	async fn param_errors_are_bad_requests() {
		let missing = exchange_cli("serve").await;
		missing.status().xpect_eq(StatusCode::BAD_REQUEST);
		missing.text().await.unwrap().xpect_eq(
			"missing required param `--port`\n`--port` (u16): The port to listen on.\n`serve --help` lists the params it takes\n",
		);
		let malformed = exchange_cli("serve --port=abc").await;
		malformed.status().xpect_eq(StatusCode::BAD_REQUEST);
		malformed
			.text()
			.await
			.unwrap()
			.xpect_contains(
				"invalid param `--port` (occurrence 1, `--port=abc`): expected an unsigned integer",
			)
			.xpect_contains("`--port` (u16): The port to listen on.")
			.xpect_contains("`serve --help`");
		exchange_cli("serve --port=8080")
			.await
			.unwrap_str()
			.await
			.xpect_contains("8080");
	}

	/// A malformed [`Params`] input is explained as a `#[param]` argument is.
	#[beet_core::test]
	async fn params_input_errors_are_explained() {
		let malformed = exchange_cli("bind --port=abc").await;
		malformed.status().xpect_eq(StatusCode::BAD_REQUEST);
		malformed
			.text()
			.await
			.unwrap()
			.xpect_contains(
				"invalid param `--port` (occurrence 1, `--port=abc`): expected an unsigned integer",
			)
			.xpect_contains("`--port` (u16): The port to bind.")
			.xpect_contains("`bind --help`");
		exchange_cli("bind --port=8080")
			.await
			.unwrap_str()
			.await
			.xpect_contains("8080");
	}
}
