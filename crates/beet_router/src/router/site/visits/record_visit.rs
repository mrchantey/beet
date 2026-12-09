//! [`RecordVisit`]: the route recording a page load, at `POST /_visit`.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// The route recording a page load, `POST /_visit`, the one write behind a
/// site's visit count ([`VisitCounter`]), declared once at a router's root
/// beside [`ServerIslands`]:
///
/// ```bsx
/// <RecordVisit/>
/// ```
///
/// Its body is json, `{ "token": "<uuid>", "page": "/blog", "island":
/// "visits" }`: the load's own token, the page loaded and, optionally, the
/// island of that page to answer with. It records the load under its token
/// in the asking route's package, so the same load sent again answers its
/// first count, then answers the island rendered by the island route's own
/// renderer with exactly the count it committed ([`CommittedVisits`]), or
/// `204` when no island is named. Every answer is `no-store`.
///
/// The key it advances is fixed here: nothing reaches the package's
/// key-value store through it but that count. A body longer than
/// [`Self::MAX_BODY`] or malformed is a `400` (`413` for the length), and a
/// browser request from another site's page a `403` ([`SameOrigin`]).
///
/// A page load announces itself in a browser through the
/// [`VisitRecorder`] the layout mounts, and on a live terminal surface its
/// navigator exchanges the same request in world for each page it opens or
/// navigates to, never for a move through history or a reload, when its
/// router declares this route. A render that is not a page load (an export,
/// `beet check`, a scoped render, a preview) records nothing, nor does
/// reading the count.
///
/// This counts loads, deliberately replayable by loading again: it is a
/// public hit counter, not a count of people, and fingerprints nobody.
#[action(route = "_visit")]
#[derive(Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(HttpMethod = HttpMethod::Post)]
pub async fn RecordVisit(cx: ActionContext<Request>) -> Result<Response> {
	let route = cx.caller.clone();
	RecordVisit::respond(&route, cx.take()).await
}

/// A page load as [`RecordVisit`] reads it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VisitRequest {
	/// The load's own token, made as its page loaded.
	token: Uuid,
	/// The path of the page loaded, ie `/blog/ecs-router`.
	page: SmolStr,
	/// The island of the page to answer with, absent to answer none.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	island: Option<SmolStr>,
}

impl RecordVisit {
	/// The route's path.
	pub const PATH: &'static str = "/_visit";
	/// The longest body read.
	pub const MAX_BODY: usize = 1024;

	/// Record the load `request` names in the package of `route`, answering
	/// its island or nothing.
	async fn respond(
		route: &AsyncEntity,
		request: Request,
	) -> Result<Response> {
		SameOrigin::check(request.parts())?;
		let (parts, body) = request.into_parts();
		let visit = VisitRequest::parse(
			&body.into_bytes_within(Self::MAX_BODY).await?,
		)?;
		let count = VisitCounter::resolve(route)
			.await?
			.record(visit.token)
			.await?;
		let mut response = match visit.island {
			Some(island) => {
				// the page's own read, carrying the count it committed
				let path = Url::coerce(visit.page.as_str()).path().clone();
				let mut page = parts
					.with_method(HttpMethod::Get)
					.with_accept(MediaType::Html);
				*page.params_mut() = default();
				page.set_captures(default());
				page.headers_mut().remove::<header::ContentType>();
				page.headers_mut().remove::<header::ContentLength>();
				let mut page = Request::from_parts(page, default());
				page.extensions.insert(CommittedVisits(count));
				ServerIsland::respond(route, path, island, page).await?
			}
			None => Response::from_status(StatusCode::NO_CONTENT),
		};
		response
			.parts
			.headers
			.set::<header::CacheControl>(CacheHeaders::no_store().value(None));
		response.xok()
	}

	/// Record each page a live terminal surface opens or navigates to, by
	/// exchanging the request a browser sends in world, where its router
	/// declares this route.
	async fn record_in_world(router: AsyncEntity, url: Url) -> Result {
		let declared = match LivePage::find_route(&router, vec![
			Self::PATH.trim_start_matches('/').into(),
		])
		.await?
		{
			Some(node) => {
				router
					.world()
					.with(move |world: &mut World| {
						world
							.get_entity(node.entity)
							.is_ok_and(|entity| entity.contains::<Self>())
					})
					.await
			}
			None => false,
		};
		if !declared {
			return Ok(());
		}
		let visit = VisitRequest {
			token: Uuid::new_v4(),
			page: format!("/{}", url.path().join("/")).into(),
			island: None,
		};
		router
			.exchange(
				Request::post(Self::PATH)
					.with_body(MediaType::Json.serialize(&visit)?)
					.with_content_type(MediaType::Json),
			)
			.await
			.into_result()
			.await?;
		Ok(())
	}
}

impl VisitRequest {
	/// The load `bytes` name, refused with a `400` when they do not.
	fn parse(bytes: &[u8]) -> Result<Self> {
		let bad =
			|why: String| HttpError::bad_request(format!("visit body: {why}"));
		let visit: Self = MediaType::Json
			.deserialize(bytes)
			.map_err(|err| bad(err.to_string()))?;
		if visit.token.is_nil() {
			return Err(bad("the token must not be nil".into()).into());
		}
		if !visit.page.starts_with('/') {
			return Err(bad(format!("`{}` is no page path", visit.page)).into());
		}
		Ok(visit)
	}
}

/// Observer: a live terminal surface records each page it opens or follows
/// a link to as a page load. A browser tab records through its
/// [`VisitRecorder`] instead, and a move through history or a reload shows a
/// page already counted.
pub(crate) fn record_terminal_load(
	ev: On<PageLoaded>,
	navigators: Query<&Navigator, (With<PageHost>, Without<DomHost>)>,
	mut commands: Commands,
) {
	if !matches!(ev.cause, LoadCause::Open | LoadCause::Navigate) {
		return;
	}
	let Ok(navigator) = navigators.get(ev.navigator) else {
		return;
	};
	let &NavigatorTransport::InWorld { router } = navigator.transport() else {
		return;
	};
	let url = ev.url.clone();
	commands.entity(router).queue_async(async move |router| {
		RecordVisit::record_in_world(router, url).await
	});
}

#[cfg(test)]
mod test {
	use super::*;

	/// The fixture: a package designating memory tables, its router edge
	/// caching html and holding a home page with the `visits` island and a
	/// blog page without, each under the recorder, the island route and the
	/// visit route.
	fn site() -> (World, Entity, TableStore) {
		let store = TableStore::new(InMemoryTableStore::new());
		let (world, router) = site_over(store.clone());
		(world, router, store)
	}

	fn site_over(store: TableStore) -> (World, Entity) {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = world.spawn(PackageStore::root(BlobStore::temp())).id();
		world.spawn((ChildOf(root), store, PackageTableStore));
		let router = world
			.spawn((
				ChildOf(root),
				Router,
				CacheHeaders::default(),
				CacheHeadersMiddleware,
				children![
					render_action::fixed_func_route("", || rsx! {
						<VisitRecorder/>
						<ServerIsland
							name="visits"
							ignore=true
							content={|| rsx! { <p><VisitCount/>" and counting"</p> }}
							fallback={|| rsx! { <p>"Every visit counts."</p> }}
						/>
					}),
					render_action::fixed_func_route("blog", || rsx! {
						<VisitRecorder/>
						<p>"posts"</p>
					}),
					rsx! { <ServerIslands/> },
					RecordVisit,
				],
			))
			.flush();
		(world, router)
	}

	fn visit(body: &str) -> Request {
		Request::post(RecordVisit::PATH)
			.with_body(body.as_bytes())
			.with_content_type(MediaType::Json)
	}

	fn load(token: Uuid, page: &str, island: Option<&str>) -> Request {
		visit(
			&MediaType::Json
				.serialize(&VisitRequest {
					token,
					page: page.into(),
					island: island.map(Into::into),
				})
				.unwrap()
				.xmap(|bytes| String::from_utf8(bytes).unwrap()),
		)
	}

	async fn send(
		world: &mut World,
		router: Entity,
		request: Request,
	) -> Response {
		world.entity_mut(router).exchange(request).await
	}

	fn cache_control(response: &Response) -> String {
		response
			.parts
			.headers
			.get::<header::CacheControl>()
			.unwrap()
			.unwrap()
	}

	fn count(store: &TableStore) -> impl Future<Output = u64> {
		let counter = VisitCounter::new(PackageKvStore::new(store.clone()));
		async move { counter.count().await.unwrap() }
	}

	/// Each new load answers its page's island showing the count it
	/// committed, the same load sent again answers its first count, and
	/// every answer is `no-store`.
	#[beet_core::test]
	async fn answers_the_count_it_committed() {
		let (mut world, router, store) = site();
		for expected in ["1 visit", "2 visits", "3 visits"] {
			let response = send(
				&mut world,
				router,
				load(Uuid::new_v4(), "/", Some("visits")),
			)
			.await;
			cache_control(&response).xpect_contains("no-store");
			response
				.parts
				.headers
				.get_raw(ServerIsland::HEADER)
				.unwrap()
				.xpect_eq(vec!["visits".to_string()]);
			response
				.unwrap_str()
				.await
				.xpect_contains(&format!(
					"<span>{expected}</span> and counting"
				))
				.xnot()
				.xpect_contains("Every visit counts.");
		}
		let token = Uuid::new_v4();
		for _ in 0..2 {
			send(&mut world, router, load(token, "/", Some("visits")))
				.await
				.unwrap_str()
				.await
				.xpect_contains("<span>4 visits</span>");
		}
		count(&store).await.xpect_eq(4);
	}

	/// The page around the count stays edge cached, its fallback the whole
	/// story without scripts, while recording is never stored.
	#[beet_core::test]
	async fn the_page_stays_cacheable() {
		let (mut world, router, _) = site();
		let page = send(
			&mut world,
			router,
			Request::get("/").with_accept(MediaType::Html),
		)
		.await;
		cache_control(&page).xpect_contains("s-maxage=604800");
		page.unwrap_str()
			.await
			.xpect_contains("<p>Every visit counts.</p>")
			.xnot()
			.xpect_contains("and counting");
		cache_control(
			&send(
				&mut world,
				router,
				load(Uuid::new_v4(), "/", Some("visits")),
			)
			.await,
		)
		.xpect_eq("no-cache, no-store, must-revalidate");
	}

	/// The count lives in the package tables, so a process started again over
	/// the same storage counts on from it.
	#[beet_core::test]
	async fn the_count_survives_a_restart() {
		let blobs = BlobStore::temp();
		let tables = || JsonTableStore::over(blobs.clone()).unwrap();
		for expected in ["1 visit", "2 visits"] {
			let (mut world, router) = site_over(tables());
			send(
				&mut world,
				router,
				load(Uuid::new_v4(), "/", Some("visits")),
			)
			.await
			.unwrap_str()
			.await
			.xpect_contains(&format!("<span>{expected}</span>"));
		}
	}

	/// A load naming no island counts and answers `204`, `no-store`.
	#[beet_core::test]
	async fn a_page_without_the_island_counts_silently() {
		let (mut world, router, store) = site();
		let response =
			send(&mut world, router, load(Uuid::new_v4(), "/blog", None)).await;
		response.status().xpect_eq(StatusCode::NO_CONTENT);
		cache_control(&response).xpect_contains("no-store");
		count(&store).await.xpect_eq(1);
	}

	/// A malformed, oversized or tokenless body, another site's page and a
	/// read are refused, nothing recorded.
	#[beet_core::test]
	async fn refuses_what_is_no_page_load() {
		let (mut world, router, store) = site();
		let token = Uuid::new_v4();
		for (request, status) in [
			(visit("not json"), StatusCode::BAD_REQUEST),
			(visit(r#"{"page":"/"}"#), StatusCode::BAD_REQUEST),
			(
				visit(&format!(r#"{{"token":"{}","page":"/"}}"#, Uuid::nil())),
				StatusCode::BAD_REQUEST,
			),
			(
				visit(&format!(r#"{{"token":"{token}","page":"blog"}}"#)),
				StatusCode::BAD_REQUEST,
			),
			(
				visit(&format!(
					r#"{{"token":"{token}","page":"/","extra":1}}"#
				)),
				StatusCode::BAD_REQUEST,
			),
			(
				visit(&format!(
					r#"{{"token":"{token}","page":"/{}"}}"#,
					"a".repeat(RecordVisit::MAX_BODY)
				)),
				StatusCode::CONTENT_TOO_LARGE,
			),
			(
				load(token, "/", None)
					.with_header_raw("sec-fetch-site", "cross-site"),
				StatusCode::FORBIDDEN,
			),
			(
				load(token, "/", None)
					.with_header_raw("host", "beetmania.beet.org")
					.with_header_raw("origin", "https://elsewhere.example"),
				StatusCode::FORBIDDEN,
			),
		] {
			send(&mut world, router, request)
				.await
				.status()
				.xpect_eq(status);
		}
		send(&mut world, router, Request::get(RecordVisit::PATH))
			.await
			.status()
			.is_success()
			.xpect_false();
		count(&store).await.xpect_eq(0);
	}

	/// Tables that cannot be reached fail the load with an error, never a
	/// count of zero.
	#[beet_core::test]
	async fn an_unavailable_store_fails_the_load() {
		let faulty = FaultyTableStore::new(InMemoryTableStore::new())
			.with_fault(TableOp::Get, TableFault::Unavailable);
		let (mut world, router) = site_over(TableStore::new(faulty.clone()));
		send(
			&mut world,
			router,
			load(Uuid::new_v4(), "/", Some("visits")),
		)
		.await
		.status()
		.xpect_eq(StatusCode::INTERNAL_SERVER_ERROR);
		faulty.set_fault(TableOp::Get, None);
		send(
			&mut world,
			router,
			load(Uuid::new_v4(), "/", Some("visits")),
		)
		.await
		.unwrap_str()
		.await
		.xpect_contains("<span>1 visit</span>");
	}

	/// Every render that is not a page load records nothing: the page, its
	/// island, a terminal render and a scoped render.
	#[beet_core::test]
	async fn rendering_records_nothing() {
		let (mut world, router, store) = site();
		for (path, accept) in [
			("/", MediaType::Html),
			("/", MediaType::Text),
			("/", MediaType::AnsiTerm),
			("/blog", MediaType::Html),
			("/_server-islands/visits", MediaType::Html),
		] {
			send(&mut world, router, Request::get(path).with_accept(accept))
				.await
				.into_result()
				.await
				.unwrap();
		}
		let scoped = world
			.run_async_then(async move |world| {
				LivePage::scoped(
					&world.entity(router),
					Request::get("/"),
					async |live| live.render(&MediaType::Html).await,
				)
				.await
			})
			.await
			.unwrap();
		String::from_utf8(scoped.bytes().to_vec())
			.unwrap()
			.xpect_contains("<beet-visit hidden data-beet-fx");
		count(&store).await.xpect_eq(0);
	}

	/// The recorder renders its control on every page, aimed at the
	/// `visits` island it may lack, with the island script once.
	#[beet_core::test]
	async fn the_recorder_marks_every_page() {
		let (mut world, router, _) = site();
		for path in ["/", "/blog"] {
			send(
				&mut world,
				router,
				Request::get(path).with_accept(MediaType::Html),
			)
			.await
			.unwrap_str()
			.await
			.xpect_contains(
				"<beet-visit hidden data-beet-fx fx-action=\"/_visit\" \
					 fx-method=\"POST\" fx-trigger=\"beet:page-load\" \
					 fx-target=\"beet-island[name=visits]\" \
					 data-beet-target=\"optional\" fx-swap=\"innerHTML\">",
			)
			.matches("defer data-beet-fixi")
			.count()
			.xpect_eq(1);
		}
	}

	/// A live terminal records the page it opens and each it navigates to,
	/// never a move through history or a reload.
	#[beet_core::test]
	async fn a_terminal_records_its_navigations() {
		let (mut world, router, store) = site();
		let host = world
			.spawn(PageHost::open(router, "/", UVec2::new(60, 12)))
			.id();
		// drive the world until the page is bound and the loads recorded
		// reach `expected`, answering how many there are
		let recorded = async |world: &mut World, expected: u64| {
			let store = store.clone();
			world
				.run_async_local_then(async move |world| {
					PageHost::bound_page(&world.entity(host)).await?;
					poll_ext::poll_async(async || {
						Ok(match count(&store).await {
							total if total >= expected => {
								ControlFlow::Break(total)
							}
							_ => ControlFlow::Continue(()),
						})
					})
					.await
				})
				.await
				.unwrap()
		};
		// load a page for `cause`: back, a reload, else a link to `/blog`
		let load = async |world: &mut World, cause: LoadCause| {
			world
				.run_async_local_then(async move |world| {
					let entity = world.entity(host);
					match cause {
						LoadCause::History => Navigator::back(entity).await,
						LoadCause::Reload => Navigator::reload(entity).await,
						_ => Navigator::navigate_to(entity, "/blog").await,
					}
				})
				.await
				.unwrap();
		};
		recorded(&mut world, 1).await.xpect_eq(1);
		load(&mut world, LoadCause::Navigate).await;
		recorded(&mut world, 2).await.xpect_eq(2);
		// back and a reload record nothing: one more navigation, queued
		// after them, lands the next count and no more
		load(&mut world, LoadCause::History).await;
		load(&mut world, LoadCause::Reload).await;
		load(&mut world, LoadCause::Navigate).await;
		recorded(&mut world, 3).await.xpect_eq(3);
	}
}
