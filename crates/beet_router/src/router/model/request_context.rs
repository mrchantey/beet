//! Request-scoped facts threaded into a render, read by layout scene systems.
//!
//! A render needs three handles it cannot reach by traversal: the matched
//! [`route`](RequestContext::route), the [`router`](RequestContext::router) that
//! owns its [`RouteTree`](crate::prelude::RouteTree), and the
//! [`content`](RequestContext::content) entity holding the rendered body. The
//! layout is built *detached* (the content is transcluded into a `<slot>` by a
//! `Portal`, never reparented), so a layout widget has no `ChildOf` path back to
//! any of them. The layout middleware resolves them once and threads them here,
//! letting each widget do a direct read instead of re-deriving facts by a walk.
//! A route's own content build adds the request's
//! [`extensions`](RequestContext::extensions), what the process said of the
//! request that no client can claim: the
//! [`surface`](RequestContext::surface) the page is built for, or a value the
//! handler rendering it committed.
//!
//! These facts live on a [`RequestContextStack`] resource, not an ancestor
//! component, because scene systems run during the build *before* their
//! `ChildOf` edge is wired, so an ancestor walk would not yet reach the layout
//! root. A *stack* (rather than a lone resource) keeps renders re-entrant: a
//! render may synchronously dispatch a nested render, which pushes its own
//! context and pops it on completion, leaving the outer context intact on top.
//!
//! Per-route metadata is **not** carried here: it lives on the route/content
//! entity (eg [`DocMeta`](beet_core::prelude::DocMeta) from frontmatter).
//! Widgets query whatever components they need off
//! [`content`](RequestContext::content), keeping this fixed type decoupled from
//! the user-extensible metadata mapped from frontmatter.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// A re-entrant stack of [`RequestContext`]s: the active render's context is the
/// top, pushed when a render begins and popped when it ends.
///
/// Installed as a resource by [`RouterPlugin`](crate::prelude::RouterPlugin).
/// Route-aware `#[template(system)]` widgets read the active context with
/// [`current`](Self::current) through a `Res<RequestContextStack>` parameter,
/// whether they sit in the page content or in the layout around it.
#[derive(Debug, Default, Clone, Resource)]
pub struct RequestContextStack(Vec<RequestContext>);

impl RequestContextStack {
	/// Push `cx` as the active context for the duration of a render.
	pub fn push(&mut self, cx: RequestContext) { self.0.push(cx); }

	/// Pop the active context when its render completes, restoring any outer
	/// render's context as the new top.
	pub fn pop(&mut self) -> Option<RequestContext> { self.0.pop() }

	/// Run `build` with `cx` as the active context, popping it however `build`
	/// ends.
	///
	/// The one push site: a request renders its CONTENT and then its LAYOUT, and
	/// widgets in either read these facts (`<FolderIndex/>` in a page,
	/// `<RouteSidebar/>` in a layout), so both go through here rather than each
	/// hand-rolling the pair. Content built for a surface is
	/// shown on it first ([`LiveSurface::link`]), so its records are its
	/// user's from the first one read.
	pub fn scoped<O>(
		world: &mut World,
		cx: RequestContext,
		build: impl FnOnce(&mut World) -> O,
	) -> O {
		// only the navigator binds a surface, which a bare target has none of
		#[cfg(feature = "std")]
		if let Some(surface) = cx.surface() {
			LiveSurface::link(world, surface, cx.content());
		}
		world.resource_mut::<Self>().push(cx);
		let out = build(world);
		world.resource_mut::<Self>().pop();
		out
	}

	/// The active (top) context.
	///
	/// # Errors
	///
	/// Errors outside a request, ie a widget in a `PrefabPage`'s `<template>`,
	/// built once for every request. A page or layout built per request always
	/// has one (see [`scoped`](Self::scoped)).
	pub fn current(&self) -> Result<&RequestContext> {
		self.try_current().ok_or_else(|| {
			bevyhow!(
				"no request is being rendered: a widget reading its request builds in a page built per request, ie a `ScenePage` document"
			)
		})
	}

	/// The active (top) context, if a request is being built for.
	pub fn try_current(&self) -> Option<&RequestContext> { self.0.last() }
}

/// The request a page is rendered for, as each render middleware around it
/// receives it, ie a [`Layout`](crate::prelude::Layout): its parts and its
/// extensions, its body read by the page's own content.
#[derive(Debug, Clone)]
pub struct RenderRequest {
	/// The request's parts.
	pub parts: RequestParts,
	/// What the process said of the request, see
	/// [`RequestContext::extensions`].
	pub extensions: Extensions,
}

/// A request's context is ambient to its render, so a build deferred past
/// an async load, ie an `<Instance>` in a page, resumes inside the request
/// that parked it, its widgets reading the request as the rest of its page's
/// did.
impl BuildScopeLayer for RequestContext {
	fn capture(world: &World) -> Option<Self> {
		world
			.get_resource::<RequestContextStack>()
			.and_then(RequestContextStack::try_current)
			.cloned()
	}
	fn enter(&self, world: &mut World) {
		world
			.resource_mut::<RequestContextStack>()
			.push(self.clone());
	}
	fn exit(&self, world: &mut World) {
		world.resource_mut::<RequestContextStack>().pop();
	}
}

/// Request-scoped facts available to layout scene systems during a render. Held
/// on the [`RequestContextStack`]; see its docs for the re-entrancy model.
#[derive(Debug, Clone, SetWith)]
#[set_with(skip)]
pub struct RequestContext {
	/// The parts of the request being rendered (method, url, headers, query).
	parts: RequestParts,
	/// The request's path below the router's root, checked as the context is
	/// built.
	path: FwdPath,
	/// The rendered content entity for this route, carrying any per-route
	/// components (eg [`DocMeta`](beet_core::prelude::DocMeta)) for widgets
	/// to query. This may be a *detached* render root (a per-request page built
	/// by `spawn_template`), so it is not a reliable route-tree anchor.
	content: Entity,
	/// The matched route entity in the [`RouteTree`](crate::prelude::RouteTree)
	/// (the action the router dispatched to). Always lives in the served tree
	/// (unlike [`content`](Self::content), which may be detached), so it is the
	/// in-tree anchor the [`router`](Self::router) is resolved from at build time.
	route: Entity,
	/// The entity owning this request's [`RouteTree`](crate::prelude::RouteTree),
	/// resolved once as the nearest tree-bearing ancestor of [`route`](Self::route).
	/// Tree-scoped widgets (eg [`RouteSidebar`](crate::prelude::RouteSidebar))
	/// read the tree directly off this handle, never re-deriving it by an ancestor
	/// walk, so the nav is scoped to *this* request's tree even when other
	/// [`RouteTree`]s share the world.
	router: Entity,
	/// The request's extensions, see [`extensions`](Self::extensions).
	#[set_with]
	extensions: Extensions,
	/// The request's body, see [`body`](Self::body).
	#[set_with]
	body: Option<MediaBytes>,
}

impl RequestContext {
	/// Build a context for the given request, rendered content entity, matched
	/// route entity, and the [`router`](Self::router) owning its route tree.
	///
	/// # Errors
	/// Errors, a bad request, when the request's path climbs out of the
	/// router's root.
	pub fn new(
		parts: RequestParts,
		content: Entity,
		route: Entity,
		router: Entity,
	) -> Result<Self> {
		let path = parts.url().fwd_path().map_err(|err| {
			HttpError::new(StatusCode::BAD_REQUEST, err.to_string())
		})?;
		Self {
			parts,
			path,
			content,
			route,
			router,
			extensions: default(),
			body: None,
		}
		.xok()
	}

	/// [`new`](Self::new), the [`router`](Self::router) resolved as the
	/// nearest self or ancestor of `route` owning a
	/// [`RouteTree`](crate::prelude::RouteTree), else `route` itself.
	pub fn of_route(
		world: &mut World,
		parts: RequestParts,
		content: Entity,
		route: Entity,
	) -> Result<Self> {
		let router = world
			.with_state::<AncestorQuery<&RouteTree>, _>(|trees| {
				trees.get_entity(route)
			})
			.unwrap_or(route);
		Self::new(parts, content, route, router)
	}

	/// The parts of the request being rendered.
	pub fn parts(&self) -> &RequestParts { &self.parts }

	/// The rendered content entity, off which per-route components are queried.
	/// May be detached from the route tree (a per-request render root).
	pub fn content(&self) -> Entity { self.content }

	/// The matched route entity in the served tree, the in-tree anchor the
	/// [`router`](Self::router) handle was resolved from.
	pub fn route(&self) -> Entity { self.route }

	/// The entity owning this request's [`RouteTree`](crate::prelude::RouteTree).
	/// A tree-scoped widget reads the tree directly off this handle (an O(1)
	/// component get, no ancestor walk).
	pub fn router(&self) -> Entity { self.router }

	/// The surface the page is built for, the request's
	/// [`LiveSurface`](crate::prelude::LiveSurface): `Some` is a page a
	/// surface will hold and repaint, `None` a page rendered once and
	/// released.
	///
	/// Read off the [`extensions`](Self::extensions).
	pub fn surface(&self) -> Option<Entity> {
		LiveSurface::of(&self.extensions)
	}

	/// The request's extensions, what the process said of it, never a
	/// client: the [`surface`](Self::surface) the page is built for, or a
	/// value the handler rendering it committed, the same in the route's own
	/// content and in each layout around it ([`RenderRequest`]).
	pub fn extensions(&self) -> &Extensions { &self.extensions }

	/// The request's body, read by a route's own content build where it
	/// carries one, ie the typed body a [`RequestProps`] takes, so a layout
	/// reads none.
	pub fn body(&self) -> Option<&MediaBytes> { self.body.as_ref() }

	/// The body `request` carries, read whole, `None` where it is empty: what
	/// a page route sets as its content build's [`body`](Self::body).
	pub async fn read_body(request: Request) -> Result<Option<MediaBytes>> {
		let body = request.into_media_bytes().await?;
		(!body.bytes().is_empty()).then_some(body).xok()
	}

	/// The current request path below the router's root, eg `docs/intro`.
	pub fn current_path(&self) -> &FwdPath { &self.path }
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	#[beet_core::test]
	fn current_reads_top_of_stack() {
		// scene systems read the active context off the top of the stack.
		let mut world = World::new();
		let route = world.spawn_empty().id();
		let mut stack = RequestContextStack::default();
		stack.push(
			RequestContext::new(
				RequestParts::get("docs/intro"),
				route,
				route,
				route,
			)
			.unwrap(),
		);
		world.insert_resource(stack);
		world
			.run_system_cached(|stack: Res<RequestContextStack>| {
				stack.current().unwrap().current_path().clone()
			})
			.unwrap()
			.xpect_eq(fwd_path!("docs/intro"));
	}

	#[beet_core::test]
	fn stack_is_re_entrant() {
		// a nested render pushes its own context and pops it on completion,
		// leaving the outer render's context intact on top.
		let mut world = World::new();
		let outer = world.spawn_empty().id();
		let inner = world.spawn_empty().id();
		let mut stack = RequestContextStack::default();
		stack.push(
			RequestContext::new(
				RequestParts::get("outer"),
				outer,
				outer,
				outer,
			)
			.unwrap(),
		);
		stack.push(
			RequestContext::new(
				RequestParts::get("inner"),
				inner,
				inner,
				inner,
			)
			.unwrap(),
		);
		stack.current().unwrap().route().xpect_eq(inner);
		stack.pop();
		stack.current().unwrap().route().xpect_eq(outer);
	}
}
