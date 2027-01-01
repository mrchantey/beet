//! Server islands: a named region of a page whose content renders live, so a
//! static, edge cached page shows live content without booting a runtime.
//!
//! An island contains its content, held unbuilt, and is never a route of its
//! own. It is addressed by its page and its name, `/_server-islands/<page
//! path>/<name>` (the home page's `/_server-islands/<name>`), which the one
//! [`ServerIslands`] route at the router root answers by building the page as
//! its own route does and rendering the island alone.
//!
//! ```bsx
//! <ServerIsland name="comments" {CacheHeaders{edge_max_age: "60s"}}>
//! 	<Comments/>
//! 	<p slot="fallback">Comments load live.</p>
//! </ServerIsland>
//! ```
//!
//! One declaration renders three ways, the caller's choice
//! (the island step's module docs):
//!
//! - The http page handler's html leaves each island a placeholder:
//!   `<beet-island name="<name>">` around the fallback, a custom element so it
//!   sits in a paragraph as well as a block, carrying the island's fixi
//!   attributes ([`IslandControl`]), and the page ends with the island script
//!   ([`IslandScript`]) once. fixi fetches the island's html as it binds the
//!   placeholder and swaps it in. The content never builds, so a page the
//!   edge holds for a week holds nothing live.
//! - The island route builds the one island inline and answers it alone, led
//!   by a `<style>` of the rules its own subtree selects, with a `beet-island`
//!   header naming it, which the island script checks before it swaps.
//! - A page painted into a browser tab resolves placeholders too, the page
//!   it adopts having been served with them: the wrapper is
//!   [`ForeignChildren`], so the tab adopts it whole, whatever fixi already
//!   swapped in, and a wrapper the tab paints fresh is bound by fixi as it
//!   lands in the document. Nothing in the world fetches an island.
//! - Every other render (a live surface, a scoped render, a non-html
//!   response) builds every island inline, like any other content, its
//!   browser options ignored.
//!
//! The island route's response carries the island's own [`CacheHeaders`],
//! `no-store` when it has none, never the page's or the router's.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// A named region of its page whose content renders live, held unbuilt until
/// its page's preparation resolves it. See the [module docs](self).
///
/// In BSX the tag's children are its content and a `slot="fallback"` child
/// its fallback; in `rsx!` both are closures:
///
/// ```
/// # use beet_router::prelude::*;
/// # use beet_core::prelude::*;
/// let island = rsx! {
/// 	<ServerIsland
/// 		name="visits"
/// 		content={|| rsx! { <span>"42 visits"</span> }}
/// 		fallback={|| rsx! { <span>"counting"</span> }}
/// 	/>
/// };
/// ```
///
/// Its remaining fields are its placeholder's browser options, attributes in
/// markup (`<ServerIsland name="visits" ignore>`), each as [`IslandControl`]
/// describes it, and ignored by every inline render.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default, HoldChildren)]
pub struct ServerIsland {
	/// The island's name, one path segment unique on its page and the last
	/// segment of its address.
	pub name: SmolStr,
	/// The content rendered live, built only when the island resolves.
	pub content: HeldTemplate,
	/// What the placeholder shows until the island swaps in, and for good with
	/// scripts off. Empty by default.
	pub fallback: HeldTemplate,
	/// The address the placeholder requests, absent the island's own.
	pub action: Option<SmolStr>,
	/// The placeholder's request method.
	pub method: IslandMethod,
	/// The DOM event sending the request, absent as fixi binds it.
	pub trigger: Option<SmolStr>,
	/// A selector for the island the answer lands in, absent this one.
	pub target: Option<SmolStr>,
	/// How the answer lands.
	pub swap: IslandSwap,
	/// Leave the placeholder unbound, so only another control fills it.
	pub ignore: bool,
	/// Swap inside a view transition.
	pub transition: bool,
}

impl HoldChildren for ServerIsland {
	const SLOTS: &'static [(Option<&'static str>, &'static str)] =
		&[(None, "content"), (Some("fallback"), "fallback")];
}

impl ServerIsland {
	/// The reserved first segment of every island's address.
	pub const PREFIX: &str = "_server-islands";

	/// The response header naming the island a response renders, which the
	/// island script requires before it swaps.
	pub const HEADER: &str = "beet-island";

	/// The address of the island `name` on the page at `page`, ie
	/// `/_server-islands/blog/ecs-router/comments`.
	pub fn address(page: &[SmolStr], name: &str) -> String {
		core::iter::once(Self::PREFIX)
			.chain(page.iter().map(SmolStr::as_str))
			.chain(core::iter::once(name))
			.fold(String::new(), |path, segment| path + "/" + segment)
	}

	/// The placeholder's browser options.
	pub fn control(&self) -> IslandControl {
		IslandControl {
			action: self.action.clone(),
			method: self.method,
			ops: None,
			trigger: self.trigger.clone(),
			target: self.target.clone(),
			optional_target: false,
			swap: self.swap,
			ignore: self.ignore,
			transition: self.transition,
		}
	}

	/// The placeholder's fixi attributes on the page at `page`, its action
	/// the island's own address unless it names another.
	pub fn fx_attributes(&self, page: &[SmolStr]) -> Vec<(SmolStr, Value)> {
		self.control()
			.attributes(Some(&Self::address(page, &self.name)))
	}

	/// Refuse a name that is not one non-empty path segment, or is the
	/// island script's own file.
	pub(crate) fn assert_name(name: &str) -> Result {
		if name == IslandScript::FILE {
			bevybail!(
				"a server island cannot be named `{name}`, the island script's \
				 own address"
			);
		}
		match name.is_empty() || name.contains('/') {
			false => Ok(()),
			true => bevybail!(
				"a server island's name is one path segment, the last of its \
				 address, not `{name}`"
			),
		}
	}
}

/// Marks the route [`ServerIslands`] spawns, so a placeholder can tell its
/// router answers islands rather than a catch-all matching the prefix.
#[derive(Debug, Default, Clone, Copy, Component, Reflect)]
#[reflect(Component)]
pub(crate) struct ServerIslandsRoute;

/// The island route, `/_server-islands/<page path>/<name>`: builds the page
/// at the path as its own route does and answers the named [`ServerIsland`]
/// alone, as the request accepts. It also serves the island script's library
/// at [`IslandScript::src`].
///
/// Declared once at a router's root, like [`Sitemap`]. A glob with no
/// [`PageRoute`], so the sitemap, a folder index and syndication never list
/// it. A path no page matches, or a page with no island of
/// that name, is a `404`.
#[template]
pub fn ServerIslands() -> impl Bundle {
	(
		route::new(ServerIsland::PREFIX, RespondIsland),
		HttpMethod::Get,
		ServerIslandsRoute,
	)
}

/// The handler behind [`ServerIslands`]: answers the island the path
/// addresses, or the script's library.
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub(crate) async fn RespondIsland(
	/// The page's path, then the island's name.
	#[param(path)]
	island_path: Vec<SmolStr>,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let route = cx.caller.clone();
	let mut request = cx.take();
	if island_path.len() == 1 && island_path[0] == IslandScript::FILE {
		return IslandScript::respond().xok();
	}
	let Some((name, page)) = island_path.split_last() else {
		return Err(HttpError::not_found().into());
	};
	let (name, page) = (name.clone(), page.to_vec());
	// the page's own request, never the island route's capture
	request.request_parts_mut().set_captures(default());
	ServerIsland::respond(&route, page, name, request).await
}

impl ServerIsland {
	/// Build the page at `page` as its own route does for `request`, matched
	/// in the route tree `router` sits in, and answer its island `name`
	/// alone: led by its fragment styles, named in [`Self::HEADER`] and
	/// carrying the island's own [`CacheHeaders`], `no-store` when it has
	/// none or is for somebody in particular ([`PageCaller::is_proven`]). The island route's one renderer, shared by an action answering
	/// with an island it changed (`ServeRecords`), whose `request` carries
	/// what it committed in its extensions.
	///
	/// The page's own middleware runs as for the page itself, so whoever is
	/// refused a page is refused its islands.
	///
	/// ## Errors
	///
	/// Errors with a `404` when no page is at `page`, the page is a draft
	/// hidden here, or it holds no island `name`, and as the page's own
	/// middleware does.
	pub(crate) async fn respond(
		router: &AsyncEntity,
		page: Vec<SmolStr>,
		name: SmolStr,
		mut request: Request,
	) -> Result<Response> {
		Self::assert_name(&name)?;
		request.url_mut().set_path(page.clone());
		let not_found = || {
			HttpError::new(
				StatusCode::NOT_FOUND,
				format!("no page at `/{}` to hold an island", page.join("/")),
			)
		};
		let node = LivePage::find_served_route(router, page.clone())
			.await?
			.filter(ActionNode::is_scene)
			.ok_or_else(not_found)?;
		let handled = router.id();
		let page = router.world().entity(node.entity);
		let router = router.clone();
		let render = Action::<Request, Response>::new_async(
			async move |cx: ActionContext<Request>| -> Result<Response> {
				Self::render(&router, node.clone(), name.clone(), cx.input)
					.await
			},
		);
		page.call_with_middleware_beyond(handled, render, request)
			.await
	}

	/// The island `name` of the page `node`, matched for `request`, alone.
	async fn render(
		router: &AsyncEntity,
		node: ActionNode,
		name: SmolStr,
		request: Request,
	) -> Result<Response> {
		let media_type =
			LivePage::negotiate(router.world(), request.parts()).await?;
		let scope = IslandScope::Only(name.clone());
		let (bytes, policy) =
			LivePage::prepare_route_with(router, node, request, scope)
				.await?
				.release_after(async |live| {
					let bytes = live.render(&media_type).await?;
					let is_proven = live.is_proven().await;
					let policy = live
						.root_component::<CacheHeaders>()
						.await
						.filter(|_| !is_proven);
					(bytes, policy).xok()
				})
				.await?;
		let cache_control = policy
			.unwrap_or_else(CacheHeaders::no_store)
			.value(Some(media_type));
		let mut response = Response::ok().with_media(bytes);
		response
			.parts
			.headers
			.set_raw(Self::HEADER, name.to_string());
		response
			.parts
			.headers
			.set::<header::CacheControl>(cache_control);
		response.xok()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_action::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_scene::prelude::*;
	use beet_ui::prelude::*;
	use beet_ui::style::Length;
	use beet_ui::style::properties::MaxWidth;
	use std::sync::Arc;
	use std::sync::atomic::AtomicUsize;
	use std::sync::atomic::Ordering;

	/// The page it renders on, read off the request context as a layout
	/// widget reads it.
	#[template(system)]
	fn PagePath(stack: Res<RequestContextStack>) -> impl Bundle {
		let path = stack.current().unwrap().current_path();
		rsx! { <span>"island on /"{path}</span> }
	}

	/// A document shell carrying an island of its own beside the page.
	#[template]
	fn IslandShell() -> impl Bundle {
		rsx! {
			<html><body>
				<main><slot/></main>
				<ServerIsland name="where" content={|| rsx! { <PagePath/> }}/>
			</body></html>
		}
	}

	/// The island named `name`, its content `text` in a styled span, counting
	/// each build of it into `builds`, with a fallback and a minute's policy.
	fn island(
		name: &str,
		text: &'static str,
		builds: &Arc<AtomicUsize>,
	) -> Snippet {
		let builds = builds.clone();
		rsx! {
			<ServerIsland
				name={name}
				content={move || {
					builds.fetch_add(1, Ordering::SeqCst);
					rsx! { <span {inline_class![(MaxWidth, Length::Px(42.))]}>{text}</span> }
				}}
				fallback={|| rsx! { <em>"counting"</em> }}
				{CacheHeaders { edge_max_age: Duration::from_secs(60), ..default() }}
			/>
		}
	}

	/// A page route at `path` holding `body`.
	fn page_with(
		path: &str,
		body: impl 'static + Send + Sync + Clone + Fn() -> Snippet,
	) -> impl Bundle {
		render_action::fixed_func_route(path, move || {
			let body = body();
			rsx! { <article>{body}</article> }
		})
	}

	/// The fixture: a home page and a post each holding a `visits` island, a
	/// page living at the post's path plus `visits` holding its own, a
	/// `docs/intro` page under [`IslandShell`] and a `docs/live` page holding
	/// an island of its own under it, and the island route, under a router
	/// edge caching html for seven days.
	fn site(builds: &Arc<AtomicUsize>) -> (World, Entity) {
		let mut app = App::new().with_plugins((AsyncPlugin, RouterPlugin));
		app.install_types::<(PagePath, IslandShell)>();
		let mut world = core::mem::take(app.world_mut());
		let (home, post, nested) =
			(builds.clone(), builds.clone(), builds.clone());
		let router = world
			.spawn((
				Router,
				CacheHeaders::default(),
				CacheHeadersMiddleware,
				children![
					page_with("", move || island(
						"visits",
						"home visits",
						&home
					)),
					page_with("blog/post", move || island(
						"visits",
						"post visits",
						&post
					)),
					page_with("blog/post/visits", move || {
						island("visits", "nested visits", &nested)
					}),
					(
						PathPartial::new("docs"),
						Layout::of::<IslandShell>(),
						children![
							page_with("intro", || rsx! { <p>"intro"</p> }),
							page_with("live", move || island(
								"visits",
								"docs visits",
								&default()
							)),
						]
					),
					rsx! { <ServerIslands/> },
				],
			))
			.flush();
		(world, router)
	}

	async fn get(
		world: &mut World,
		router: Entity,
		path: &str,
		accept: MediaType,
	) -> Response {
		world
			.entity_mut(router)
			.exchange(Request::get(path).with_accept(accept))
			.await
	}

	async fn html(world: &mut World, router: Entity, path: &str) -> String {
		get(world, router, path, MediaType::Html)
			.await
			.unwrap_str()
			.await
	}

	/// The error `path` answers, as its body reads.
	async fn error(
		world: &mut World,
		router: Entity,
		path: &str,
		accept: MediaType,
	) -> String {
		get(world, router, path, accept)
			.await
			.into_result()
			.await
			.unwrap_err()
			.to_string()
	}

	/// The island address [`ServerIsland::address`] composes.
	#[beet_core::test]
	fn composes_the_address() {
		ServerIsland::address(&[], "visits")
			.xpect_eq("/_server-islands/visits");
		ServerIsland::address(&["blog".into(), "post".into()], "comments")
			.xpect_eq("/_server-islands/blog/post/comments");
	}

	/// The whole page's html carries the wrapper, its fixi attributes and
	/// its fallback, then the island script once, and builds none of the
	/// island's content.
	#[beet_core::test]
	async fn page_renders_the_placeholder() {
		let builds = Arc::new(AtomicUsize::new(0));
		let (mut world, router) = site(&builds);
		html(&mut world, router, "/blog/post")
			.await
			.xpect_contains(
				"<beet-island name=\"visits\" data-beet-fx \
				 fx-action=\"/_server-islands/blog/post/visits\" \
				 fx-method=\"GET\" fx-trigger=\"fx:inited\" \
				 fx-swap=\"innerHTML\"><em>counting</em></beet-island>",
			)
			.xpect_contains(&format!(
				"<script src=\"{}\" integrity=\"{}\" defer data-beet-fixi></script>",
				IslandScript::src(),
				IslandScript::INTEGRITY
			))
			.xpect_contains(&format!(
				"<script src=\"{}\" data-beet-islands></script>",
				IslandScript::adapter_src()
			))
			.xnot()
			.xpect_contains("post visits");
		builds.load(Ordering::SeqCst).xpect_eq(0);
	}

	/// A page holding islands in its layout and its body carries the island
	/// script once, at the end of its body; a page holding none carries none.
	#[beet_core::test]
	async fn the_script_ends_the_page_once() {
		let (mut world, router) = site(&default());
		let page = html(&mut world, router, "/docs/live").await;
		page.matches("defer data-beet-fixi").count().xpect_eq(1);
		page.matches("data-beet-islands").count().xpect_eq(1);
		page.as_str()
			.xpect_contains("</script></body>")
			.xpect_contains("<beet-island name=\"where\"")
			.xpect_contains("<beet-island name=\"visits\"");
		let (mut world, router) = serving(|| rsx! { <p>"no islands"</p> });
		html(&mut world, router, "/")
			.await
			.xnot()
			.xpect_contains("<script");
	}

	/// A page whose only managed control is authored, aimed at an island it
	/// may lack, carries the island script too, and needs the island route
	/// that serves it.
	#[beet_core::test]
	async fn an_authored_control_carries_the_script() {
		let control = || {
			rsx! {
				<beet-visit hidden {OnSpawn::new(|entity: &mut EntityWorldMut| {
					IslandControl {
						action: Some("/xrpc/org.beet.records.changeRecord".into()),
						method: IslandMethod::Post,
						trigger: Some(IslandControl::PAGE_LOAD.into()),
						target: Some("beet-island[name=visits]".into()),
						optional_target: true,
						swap: IslandSwap::InnerHtml,
						..default()
					}
					.insert(entity, None);
				})}/>
			}
		};
		let (mut world, router) = serving(control);
		html(&mut world, router, "/")
			.await
			.xpect_contains(
				"<beet-visit hidden data-beet-fx fx-action=\"/xrpc/org.beet.records.changeRecord\" \
				 fx-method=\"POST\" fx-trigger=\"beet:page-load\" \
				 fx-target=\"beet-island[name=visits]\" \
				 data-beet-target=\"optional\" fx-swap=\"innerHTML\">",
			)
			.xpect_contains("defer data-beet-fixi");
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let router = world
			.spawn((Router, children![page_with("", control)]))
			.flush();
		error(&mut world, router, "/", MediaType::Html)
			.await
			.xpect_contains("declares no `<ServerIslands/>`");
	}

	/// The island route serves the vendored library unchanged, cached for
	/// good, and no island may take its name.
	#[beet_core::test]
	async fn serves_the_library() {
		let (mut world, router) = site(&default());
		let response =
			get(&mut world, router, &IslandScript::src(), MediaType::Html)
				.await;
		response
			.parts
			.headers
			.get::<header::CacheControl>()
			.unwrap()
			.unwrap()
			.xpect_contains("immutable");
		response.unwrap_str().await.xpect_eq(IslandScript::FIXI);
		ServerIsland::assert_name(IslandScript::FILE)
			.unwrap_err()
			.to_string()
			.xpect_contains("the island script's own address");
	}

	/// An island's browser options reach its placeholder alone: an inline
	/// render builds its content as ever.
	#[beet_core::test]
	async fn browser_options_stay_in_the_browser() {
		let (mut world, router) = serving(|| {
			rsx! {
				<ServerIsland
					name="visits"
					content={|| rsx! { <span>"live"</span> }}
					fallback={|| rsx! { <em>"later"</em> }}
					target="beet-island[name=other]"
					swap=IslandSwap::BeforeEnd
					ignore=true
				/>
			}
		});
		html(&mut world, router, "/")
			.await
			.xpect_contains("fx-target=\"beet-island[name=other]\"")
			.xpect_contains("fx-swap=\"beforeend\" fx-ignore>")
			.xnot()
			.xpect_contains("live");
		for accept in [MediaType::Text, MediaType::AnsiTerm] {
			get(&mut world, router, "/", accept)
				.await
				.unwrap_str()
				.await
				.xpect_contains("live")
				.xnot()
				.xpect_contains("later");
		}
	}

	/// The island route answers the island alone, led by the rules its own
	/// subtree selects and named in its header, for a nested page and the
	/// root page, in a world that never built the island before.
	#[beet_core::test]
	async fn route_renders_the_island_alone() {
		let builds = Arc::new(AtomicUsize::new(0));
		let (mut world, router) = site(&builds);
		for (path, text) in [
			("/_server-islands/blog/post/visits", "post visits"),
			("/_server-islands/visits", "home visits"),
		] {
			let response = get(&mut world, router, path, MediaType::Html).await;
			response
				.parts
				.headers
				.get_raw(ServerIsland::HEADER)
				.unwrap()
				.xpect_eq(vec!["visits".to_string()]);
			response
				.unwrap_str()
				.await
				.xpect_starts_with("<style>")
				.xpect_contains("max-width: 42px")
				.xpect_contains(text)
				.xnot()
				.xpect_contains("counting")
				.xnot()
				.xpect_contains("<article>")
				.xnot()
				.xpect_contains("<script>");
		}
		builds.load(Ordering::SeqCst).xpect_eq(2);
	}

	/// The prefix, not the shape of the rest, marks an island: a page living
	/// at a path ending in another page's island name keeps its own apart.
	#[beet_core::test]
	async fn nested_page_keeps_its_islands_apart() {
		let (mut world, router) = site(&default());
		html(&mut world, router, "/_server-islands/blog/post/visits")
			.await
			.xpect_contains("post visits");
		html(
			&mut world,
			router,
			"/_server-islands/blog/post/visits/visits",
		)
		.await
		.xpect_contains("nested visits");
	}

	/// An island in a layout builds in its page's request context.
	#[beet_core::test]
	async fn layout_island_reads_its_page() {
		let (mut world, router) = site(&default());
		html(&mut world, router, "/_server-islands/docs/intro/where")
			.await
			.xpect_contains("island on /docs/intro");
		html(&mut world, router, "/docs/intro")
			.await
			.xpect_contains("<beet-island name=\"where\" data-beet-fx")
			.xnot()
			.xpect_contains("island on");
	}

	/// A text render is never edge cached as html, so it carries the island
	/// inline, as does charcell.
	#[beet_core::test]
	async fn text_renders_inline() {
		let (mut world, router) = site(&default());
		for accept in [MediaType::Text, MediaType::AnsiTerm] {
			get(&mut world, router, "/blog/post", accept)
				.await
				.unwrap_str()
				.await
				.xpect_contains("post visits")
				.xnot()
				.xpect_contains("counting");
		}
	}

	/// An island answers its own policy, never the page's seven days, and
	/// `no-store` when it declares none.
	#[beet_core::test]
	async fn island_answers_its_own_policy() {
		let (mut world, router) = site(&default());
		let cache_control = async |world: &mut World, path: &str| {
			get(world, router, path, MediaType::Html)
				.await
				.parts
				.headers
				.get::<header::CacheControl>()
				.unwrap()
				.unwrap()
		};
		cache_control(&mut world, "/blog/post")
			.await
			.xpect_eq("public, max-age=0, must-revalidate, s-maxage=604800");
		cache_control(&mut world, "/_server-islands/blog/post/visits")
			.await
			.xpect_eq("public, max-age=0, must-revalidate, s-maxage=60");
		cache_control(&mut world, "/_server-islands/docs/intro/where")
			.await
			.xpect_eq("no-cache, no-store, must-revalidate");
	}

	/// An island is answered to whoever its page is: what wraps the page alone
	/// runs for its island too, and what wraps both runs once.
	#[beet_core::test]
	async fn whoever_is_refused_a_page_is_refused_its_island() {
		let asked = Arc::new(AtomicUsize::new(0));
		let count = {
			let asked = asked.clone();
			let mut list = MiddlewareList::<Request, Response>::new();
			list.add(Action::<
				(Request, Next<Request, Response>),
				Response,
			>::new_async(async move |cx: ActionContext<(
				Request,
				Next<Request, Response>,
			)>| {
				asked.fetch_add(1, Ordering::SeqCst);
				let (request, next) = cx.take();
				next.call(request).await
			}));
			list
		};
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let router = world
			.spawn((Router, count, children![
				(
					page_with("plans", || island(
						"tally",
						"nine plans",
						&default()
					)),
					UserAlone,
				),
				rsx! { <ServerIslands/> },
			]))
			.flush();
		for path in ["plans", "_server-islands/plans/tally"] {
			for (by_agent, status) in
				[(false, StatusCode::OK), (true, StatusCode::FORBIDDEN)]
			{
				let mut request =
					Request::get(path).with_accept(MediaType::Html);
				if by_agent {
					request.extensions.insert(MadeByAgent);
				}
				asked.store(0, Ordering::SeqCst);
				world
					.entity_mut(router)
					.exchange(request)
					.await
					.status()
					.xpect_eq(status);
				asked.load(Ordering::SeqCst).xpect_eq(1);
			}
		}
	}

	/// An unknown island or page is a `404`.
	#[beet_core::test]
	async fn unknown_island_or_page_is_not_found() {
		let (mut world, router) = site(&default());
		for path in [
			"/_server-islands/blog/post/comments",
			"/_server-islands/nope/visits",
		] {
			get(&mut world, router, path, MediaType::Html)
				.await
				.status()
				.xpect_eq(StatusCode::NOT_FOUND);
		}
	}

	/// A router serving `body` at `/` beside the island route.
	fn serving(
		body: impl 'static + Send + Sync + Clone + Fn() -> Snippet,
	) -> (World, Entity) {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let router = world
			.spawn((Router, children![
				page_with("", body),
				rsx! { <ServerIslands/> }
			]))
			.flush();
		(world, router)
	}

	/// Two islands sharing a name, island content carrying a script and a
	/// placeholder under a router answering no islands are errors.
	#[beet_core::test]
	async fn malformed_islands_fail() {
		let builds = Arc::new(AtomicUsize::new(0));
		let twice = builds.clone();
		let (mut world, router) = serving(move || {
			let (first, second) =
				(island("visits", "a", &twice), island("visits", "b", &twice));
			rsx! { {first}{second} }
		});
		error(&mut world, router, "/", MediaType::Html)
			.await
			.xpect_contains(
				"two server islands on one page are named `visits`",
			);

		let (mut world, router) = serving(|| {
			rsx! {
				<ServerIsland name="tracker" content={|| rsx! { <script>"track()"</script> }}/>
			}
		});
		error(
			&mut world,
			router,
			"/_server-islands/tracker",
			MediaType::Html,
		)
		.await
		.xpect_contains("server island `tracker` contains a `<script>`");
		error(&mut world, router, "/", MediaType::Text)
			.await
			.xpect_contains("contains a `<script>`");

		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let lone = builds.clone();
		let router = world
			.spawn((Router, children![page_with("", move || island(
				"visits", "a", &lone
			))]))
			.flush();
		error(&mut world, router, "/", MediaType::Html)
			.await
			.xpect_contains("declares no `<ServerIslands/>`");
	}

	/// Content arriving asynchronously, ie a store read, lands before the
	/// island renders.
	#[beet_core::test]
	async fn awaits_async_content() {
		let (mut world, router) = serving(|| {
			rsx! {
				<ServerIsland name="late" content={|| Snippet::from_bundle(OnSpawn::new(
					|entity: &mut EntityWorldMut| {
						TemplatePending::park_task(
							entity,
							PendingKind::Passive,
							"late content",
							|entity, guard| async move {
								async_ext::yield_now().await;
								let parent = entity.id();
								entity
									.world()
									.with(move |world: &mut World| {
										world.spawn((ChildOf(parent), rsx! {
											<span>"arrived"</span>
										}));
										guard.resolve(world);
									})
									.await;
							},
						)
						.unwrap();
					},
				))}/>
			}
		});
		html(&mut world, router, "/_server-islands/late")
			.await
			.xpect_contains("<span>arrived</span>");
	}

	/// In markup the tag's children are its content and a `slot="fallback"`
	/// child its fallback, held unbuilt, its options attributes and its
	/// spreads applied like any tag's.
	#[cfg(feature = "scene")]
	#[beet_core::test]
	async fn markup_holds_its_children() {
		const MARKUP: &str = r#"<article><ServerIsland name="visits" ignore {CacheHeaders{edge_max_age: "60s"}}>
			<span>live</span>
			<em slot="fallback">later</em>
		</ServerIsland></article>"#;
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let router = world
			.spawn((Router, children![
				render_action::fixed_func_route("", || {
					OnSpawn::new(|entity: &mut EntityWorldMut| {
						entity
							.insert_template(
								BsxParser::body(entity.world(), MARKUP)
									.unwrap(),
							)
							.unwrap();
					})
				}),
				rsx! { <ServerIslands/> },
			]))
			.flush();
		html(&mut world, router, "/")
			.await
			.xpect_contains(
				"fx-swap=\"innerHTML\" fx-ignore><em>later</em></beet-island>",
			)
			.xnot()
			.xpect_contains("live");
		let response = get(
			&mut world,
			router,
			"/_server-islands/visits",
			MediaType::Html,
		)
		.await;
		response
			.parts
			.headers
			.get::<header::CacheControl>()
			.unwrap()
			.unwrap()
			.xpect_contains("s-maxage=60");
		response
			.unwrap_str()
			.await
			.xpect_contains("<span>live</span>")
			.xnot()
			.xpect_contains("later");
	}
}
