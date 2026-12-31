use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// The `Cache-Control` policy for a route or subtree, written by
/// [`CacheHeadersMiddleware`]: the counterpart of [`NoCacheHeaders`] for a
/// site behind a purgeable edge cache (a CDN).
///
/// Pure config, resolved from the handled route by nearest self-or-ancestor
/// (like [`AnalyticsConfig`] gates [`AnalyticsMiddleware`]): add one to the
/// router for a site-wide default, and to any route or subtree for a more
/// specific policy. Config-not-action matters: a route entity carries its
/// handler's [`ActionMeta`], which a second action component would clobber.
///
/// By default only `text/html` responses are marked cacheable and every other
/// media type gets `no-store`: routes content-negotiate on `Accept` (a page
/// serves html to a browser and markdown to a terminal from the same URL), and
/// most edges key their cache on the URL alone, so a cached non-html variant
/// would answer browser requests too. The html that is cached says `Vary:
/// Accept`, so an edge honoring it (Workers Cache does) never answers a
/// request for markdown with it. Single-media routes (static files) opt out
/// with [`media_agnostic`](Self::media_agnostic).
///
/// Browsers cannot be purged, so [`browser_max_age`](Self::browser_max_age)
/// stays short and the edge revalidates on their behalf. What the edge holds for
/// [`edge_max_age`](Self::edge_max_age) is refreshed early by a release, a
/// Worker's cache being keyed per version, or by a purge.
#[derive(Debug, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub struct CacheHeaders {
	/// How long a shared cache (the CDN edge) may hold the response
	/// (`s-maxage`). Long by default: a release refreshes it earlier.
	pub edge_max_age: Duration,
	/// How long a browser may reuse the response without revalidating
	/// (`max-age`). Zero by default: browsers cannot be purged.
	pub browser_max_age: Duration,
	/// Apply the policy to every media type rather than only `text/html`.
	pub media_agnostic: bool,
	/// Emit the [`NoCacheHeaders`] value instead: the route-level opt-out for
	/// live responses (diagnostics, upgrade handshakes) under a cacheable
	/// default.
	pub no_store: bool,
}

impl Default for CacheHeaders {
	/// The site-wide default: html edge-cacheable, browsers revalidate, every
	/// other media type `no-store`.
	fn default() -> Self {
		Self {
			edge_max_age: Duration::from_secs(7 * 24 * 60 * 60),
			browser_max_age: Duration::ZERO,
			media_agnostic: false,
			no_store: false,
		}
	}
}

impl CacheHeaders {
	/// The single-media policy: every media type edge-cacheable, browsers
	/// revalidate. For routes that never content-negotiate (a compiled-in
	/// script, a single-format API).
	pub fn any_media() -> Self {
		Self {
			media_agnostic: true,
			..default()
		}
	}

	/// The static-file policy: every media type cacheable, browsers may hold
	/// for an hour (files are not content-hashed, so browser TTL stays modest).
	pub fn assets() -> Self {
		Self {
			browser_max_age: Duration::from_secs(60 * 60),
			media_agnostic: true,
			..default()
		}
	}

	/// The live-response policy: never stored anywhere.
	pub fn no_store() -> Self {
		Self {
			no_store: true,
			..default()
		}
	}

	/// `response`, kept for good by whoever asked, its address naming what it
	/// holds.
	pub fn forever(response: Response) -> Response {
		response
			.with_header("cache-control", "public, max-age=31536000, immutable")
	}

	/// `response`, stored by no cache whatever policy it declared.
	pub fn never(mut response: Response) -> Response {
		response
			.parts
			.headers
			.set::<header::CacheControl>(Self::no_store().value(None));
		response
	}

	/// `response` as an edge that stores what declares nothing should see
	/// it: one declaring no `Cache-Control` gains `no-store`. Workers Cache
	/// holds an undeclared response for hours (RFC 9111 heuristic freshness)
	/// and keys it without `Accept`, so a route the site never declared
	/// cacheable would be cached, and one content-negotiated variant would
	/// answer for another; a Worker's fetch handler passes every response
	/// through this, so what is cached is what a [`CacheHeaders`] declared.
	pub fn or_no_store(mut response: Response) -> Response {
		let headers = &mut response.parts.headers;
		if headers.get::<header::CacheControl>().is_none() {
			headers.set::<header::CacheControl>("no-store".to_string());
		}
		response
	}

	/// Whether a response of `media_type` is stored as one answer of several
	/// its URL gives, so must say which header chose it.
	fn varies(&self, media_type: Option<&MediaType>) -> bool {
		!self.no_store
			&& !self.media_agnostic
			&& media_type == Some(&MediaType::Html)
	}

	/// The `Cache-Control` value for a response of `media_type` under this
	/// policy.
	pub(crate) fn value(&self, media_type: Option<MediaType>) -> String {
		if self.no_store {
			return "no-cache, no-store, must-revalidate".to_string();
		}
		if !self.media_agnostic && media_type != Some(MediaType::Html) {
			// a non-html negotiated variant (markdown for terminals) must never
			// be edge-cached where a browser could receive it
			return "no-store".to_string();
		}
		let browser_secs = self.browser_max_age.as_secs();
		// browsers holding nothing must revalidate rather than heuristically cache
		let revalidate = if browser_secs == 0 {
			", must-revalidate"
		} else {
			""
		};
		format!(
			"public, max-age={browser_secs}{revalidate}, s-maxage={}",
			self.edge_max_age.as_secs()
		)
	}
}

/// Middleware writing `Cache-Control` per the handled route's nearest
/// self-or-ancestor [`CacheHeaders`]: attach once at the router (alongside the
/// site-wide [`CacheHeaders`] default), the way [`AnalyticsMiddleware`] pairs
/// with [`AnalyticsConfig`]. Without a resolved policy it is a pass-through,
/// so the pair is opt-in.
///
/// Set-if-absent: a response that already carries `Cache-Control` (an explicit
/// [`NoCacheHeaders`] layer, a handler-set value) is left untouched.
#[action]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
#[component(on_add = MiddlewareList::<Request, Response>::on_add::<Self>)]
pub async fn CacheHeadersMiddleware(
	cx: ActionContext<(Request, Next<Request, Response>)>,
) -> Result<Response> {
	let caller = cx.caller.clone();
	let (request, next) = cx.take();
	let mut response = next.call(request).await?;
	let headers = &mut response.parts.headers;
	// set-if-absent: an explicit header wins
	if headers.get::<header::CacheControl>().is_some() {
		return Ok(response);
	}
	// the handled route's nearest policy; none resolved is a pass-through
	let Some(policy) = caller
		.with_state::<AncestorQuery<&CacheHeaders>, Option<CacheHeaders>>(
			|entity, query| query.get(entity).ok().cloned(),
		)
		.await?
	else {
		return Ok(response);
	};
	let media_type = headers
		.get::<header::ContentType>()
		.and_then(|result| result.ok());
	if policy.varies(media_type.as_ref()) {
		headers.set_raw("vary", "Accept");
	}
	headers.set::<header::CacheControl>(policy.value(media_type));
	Ok(response)
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	fn router_world() -> World { (AsyncPlugin, RouterPlugin).into_world() }

	#[action]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component)]
	async fn HelloHtml(_cx: ActionContext<RequestParts>) -> Response {
		Response::ok_body("<p>Hello</p>", MediaType::Html)
	}

	#[action]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component)]
	async fn HelloMarkdown(_cx: ActionContext<RequestParts>) -> Response {
		Response::ok_body("# Hello", MediaType::Markdown)
	}

	async fn cache_control(
		world: &mut World,
		root: Entity,
		path: &str,
	) -> String {
		world
			.entity_mut(root)
			.exchange(Request::get(path))
			.await
			.headers
			.get::<header::CacheControl>()
			.unwrap()
			.unwrap()
	}

	/// The site-wide pair: the middleware + the html-only default policy.
	fn caching_router() -> impl Bundle {
		(
			Router::with_defaults(),
			CacheHeaders::default(),
			CacheHeadersMiddleware::default(),
		)
	}

	/// A router-level default marks html cacheable and other media `no-store`.
	#[beet_core::test]
	async fn html_only_default() {
		let mut world = router_world();
		let root = world
			.spawn((caching_router(), children![
				route::exchange("page", HelloHtml),
				route::exchange("page.md", HelloMarkdown),
			]))
			.flush();
		cache_control(&mut world, root, "page")
			.await
			.as_str()
			.xpect_eq("public, max-age=0, must-revalidate, s-maxage=604800");
		cache_control(&mut world, root, "page.md")
			.await
			.as_str()
			.xpect_eq("no-store");
	}

	/// A cached page names the header that chose it, beside any other its
	/// handler named, and what is stored for every request or not at all
	/// names none.
	///
	/// REGRESSION: Workers Cache answered a request for markdown with the
	/// html a browser had it store.
	#[beet_core::test]
	async fn cached_html_varies_on_accept() {
		let mut world = router_world();
		let root = world
			.spawn((caching_router(), children![
				route::exchange("page", HelloHtml),
				route::exchange("page.md", HelloMarkdown),
				(route::exchange("file", HelloHtml), CacheHeaders::assets()),
				(route::exchange("live", HelloHtml), CacheHeaders::no_store()),
			]))
			.flush();
		for (path, expected) in [
			("page", Some("Accept")),
			("page.md", None),
			("file", None),
			("live", None),
		] {
			world
				.entity_mut(root)
				.exchange(Request::get(path))
				.await
				.headers
				.first_raw("vary")
				.xpect_eq(expected);
		}
	}

	/// A response declaring nothing leaves as `no-store`, and one declaring
	/// its own policy keeps it.
	#[beet_core::test]
	fn an_undeclared_response_stores_nothing() {
		CacheHeaders::or_no_store(Response::ok_text("undeclared"))
			.headers
			.get::<header::CacheControl>()
			.unwrap()
			.unwrap()
			.xpect_eq("no-store");
		let declared = CacheHeaders::default().value(Some(MediaType::Html));
		CacheHeaders::or_no_store(
			Response::ok_text("declared")
				.with_header(header::CacheControl::KEY, &declared),
		)
		.headers
		.get::<header::CacheControl>()
		.unwrap()
		.unwrap()
		.xpect_eq(declared);
	}

	/// The assets policy applies to every media type with a browser TTL.
	#[beet_core::test]
	async fn assets_policy() {
		let mut world = router_world();
		let root = world
			.spawn((
				Router::with_defaults(),
				CacheHeaders::assets(),
				CacheHeadersMiddleware::default(),
				children![route::exchange("style", HelloMarkdown)],
			))
			.flush();
		cache_control(&mut world, root, "style")
			.await
			.as_str()
			.xpect_eq("public, max-age=3600, s-maxage=604800");
	}

	/// A route-level policy shadows the router default: nearest wins.
	#[beet_core::test]
	async fn route_policy_shadows_default() {
		let mut world = router_world();
		let root = world
			.spawn((caching_router(), children![
				(
					route::exchange("file", HelloMarkdown),
					CacheHeaders::assets()
				),
				(route::exchange("live", HelloHtml), CacheHeaders::no_store()),
			]))
			.flush();
		cache_control(&mut world, root, "file")
			.await
			.as_str()
			.xpect_eq("public, max-age=3600, s-maxage=604800");
		cache_control(&mut world, root, "live")
			.await
			.as_str()
			.xpect_eq("no-cache, no-store, must-revalidate");
	}

	/// Without a resolved policy the middleware is a pass-through: no header.
	#[beet_core::test]
	async fn no_policy_is_passthrough() {
		let mut world = router_world();
		let root = world
			.spawn((
				Router::with_defaults(),
				CacheHeadersMiddleware::default(),
				children![route::exchange("page", HelloHtml)],
			))
			.flush();
		world
			.entity_mut(root)
			.exchange(Request::get("page"))
			.await
			.headers
			.get::<header::CacheControl>()
			.xpect_none();
	}
}
