//! [`VisitRecorder`]: the control recording each page load of a site, and a
//! live terminal's in-world record of its own.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

/// The hidden control recording each page load, mounted once in a site's
/// layout so it is on every content page: a `<beet-visit>` that sends one
/// increment of the visit count ([`VisitCount`]) to the package's records
/// route ([`ServeRecords`]) on [`IslandControl::PAGE_LOAD`], dispatched once
/// as a served document loads and once per navigation a booted tab commits,
/// never for an adoption, a repaint or a move through history. Each load's
/// token names its change, so a load retried counts once.
///
/// Its answer lands in the page's `visits` island ([`Self::ISLAND`]) where
/// the page holds one, rendered with the count its own load committed, and
/// where it holds none the request asks for no island and swaps nothing.
/// One request per load either way.
///
/// ```html
/// <PageShell flow=ShellFlow::Document>
/// 	<main><slot/></main>
/// 	<VisitRecorder/>
/// </PageShell>
/// ```
///
/// Browser only, the element rendering nothing elsewhere: a live terminal
/// surface exchanges the same change in world for each page it opens or
/// navigates to, never for a move through history or a reload, where its
/// router serves its records and its package declares the visit count. A
/// render that is not a page load (an export, `beet check`, a scoped render,
/// a preview) records nothing, nor does reading the count.
///
/// This counts loads, deliberately replayable by loading again: it is a
/// public hit counter, not a count of people, and fingerprints nobody.
#[template]
pub fn VisitRecorder() -> impl Bundle {
	rsx! {
		<beet-visit hidden {OnSpawn::new(|entity: &mut EntityWorldMut| {
			VisitRecorder::control().insert(entity, None);
		})}/>
	}
}

impl VisitRecorder {
	/// The name of the island a page shows its committed count in.
	pub const ISLAND: &'static str = "visits";

	/// The records' change method, called on the record a load increments.
	pub fn action() -> SmolStr {
		format!(
			"{}/{}?collection={}&rkey={}",
			RecordsClient::PATH,
			RecordsClient::CHANGE_RECORD,
			VisitCount::COLLECTION,
			Rkey::SELF
		)
		.into()
	}

	/// The change one load sends.
	pub fn ops() -> Vec<RecordOp> {
		vec![RecordOp::increment(VisitCount::FIELD)]
	}

	/// The recorder's fixi options.
	pub fn control() -> IslandControl {
		IslandControl {
			action: Some(Self::action()),
			method: IslandMethod::Post,
			ops: Some(
				json_ext::to_string(&Self::ops())
					.expect("an increment serializes")
					.into(),
			),
			trigger: Some(IslandControl::PAGE_LOAD.into()),
			target: Some(format!("beet-island[name={}]", Self::ISLAND).into()),
			optional_target: true,
			swap: IslandSwap::InnerHtml,
			..default()
		}
	}

	/// Record the page load of `url` on a live terminal surface, by
	/// exchanging in world the change a browser sends, where `router`
	/// serves its records and its package keeps a visit count among them.
	async fn record_in_world(router: AsyncEntity, url: Url) -> Result {
		let Some(node) = LivePage::find_route(
			&router,
			Url::coerce(Self::action().as_str()).path().clone(),
		)
		.await?
		else {
			return Ok(());
		};
		let serves = router
			.world()
			.with(move |world: &mut World| {
				world
					.get_entity(node.entity)
					.is_ok_and(|entity| entity.contains::<RecordsRoute>())
			})
			.await;
		if !serves {
			return Ok(());
		}
		let route = router.world().entity(node.entity);
		let keeps = PackageCollections::of(&route)
			.await?
			.collections
			.get(&VisitCount::COLLECTION)
			.is_some_and(CollectionDecl::is_package_kept);
		if !keeps {
			return Ok(());
		}
		let change = RecordChange {
			ops: Self::ops(),
			page: Some(format!("/{}", url.path().join("/")).into()),
			island: None,
			token: Some(uuid_ext::now_v7()),
		};
		router
			.exchange(
				Request::post(Self::action().as_str())
					.with_body(MediaType::Json.serialize(&change)?)
					.with_content_type(MediaType::Json),
			)
			.await
			.into_result()
			.await?;
		Ok(())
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
		VisitRecorder::record_in_world(router, url).await
	});
}

#[cfg(all(test, feature = "compile"))]
mod test {
	use super::super::visit_count::test::*;
	use crate::launch::test_package;
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_ui::prelude::DoubleBuffer;

	/// A site over fresh memory tables, and those tables.
	async fn site_tables() -> (World, Entity, TableStore) {
		let store = TableStore::new(InMemoryTableStore::new());
		let (world, router) = site(Some(store.clone())).await;
		(world, router, store)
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

	/// Each new load answers its page's island showing the count it
	/// committed, the same load sent again answers its first count, and
	/// every answer is `no-store`.
	#[beet_core::test]
	async fn answers_the_count_it_committed() {
		let (mut world, router, store) = site_tables().await;
		for expected in ["1 visit", "2 visits", "3 visits"] {
			let response = send(
				&mut world,
				router,
				load(uuid_ext::now_v7(), "/", Some("visits")),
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
		let token = uuid_ext::now_v7();
		for _ in 0..2 {
			send(&mut world, router, load(token, "/", Some("visits")))
				.await
				.unwrap_str()
				.await
				.xpect_contains("<span>4 visits</span>");
		}
		count(&store).await.xpect_eq(4);
	}

	/// Three visitors loading at the same instant count three, each
	/// increment made on the record its single writer holds.
	#[beet_core::test]
	async fn three_visitors_at_once_count_three() {
		let (mut world, router, store) = site_tables().await;
		world
			.run_async_local_then(async move |world| {
				async_ext::try_join_all((0..3).map(|_| {
					let router = world.entity(router);
					async move {
						router
							.exchange(load(uuid_ext::now_v7(), "/blog", None))
							.await
							.into_result()
							.await
					}
				}))
				.await
			})
			.await
			.unwrap();
		count(&store).await.xpect_eq(3);
	}

	/// The page around the count stays edge cached, its fallback the whole
	/// story without scripts, while recording is never stored.
	#[beet_core::test]
	async fn the_page_stays_cacheable() {
		let (mut world, router, _) = site_tables().await;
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
				load(uuid_ext::now_v7(), "/", Some("visits")),
			)
			.await,
		)
		.xpect_eq("no-cache, no-store, must-revalidate");
	}

	/// A load naming no island counts and answers the record it made.
	#[beet_core::test]
	async fn a_page_without_the_island_counts_silently() {
		let (mut world, router, store) = site_tables().await;
		let response =
			send(&mut world, router, load(uuid_ext::now_v7(), "/blog", None))
				.await;
		cache_control(&response).xpect_contains("no-store");
		response
			.json::<RecordReply>()
			.await
			.unwrap()
			.record
			.unwrap()
			.value
			.xpect_eq(value!({ "count": 1 }));
		count(&store).await.xpect_eq(1);
	}

	/// A malformed or oversized body, another site's page, a forged count
	/// and a leap of more than one are refused, nothing recorded.
	#[beet_core::test]
	async fn refuses_what_is_no_page_load() {
		let (mut world, router, store) = site_tables().await;
		let change = |body: &str| {
			Request::post(VisitRecorder::action().as_str())
				.with_body(body.as_bytes())
				.with_content_type(MediaType::Json)
		};
		for (request, status) in [
			(change("not json"), StatusCode::BAD_REQUEST),
			(change(r#"{"ops":[],"extra":1}"#), StatusCode::BAD_REQUEST),
			(
				change(
					r#"{"ops":[{"verb":"increment","field":"count"}],"island":"visits"}"#,
				),
				StatusCode::BAD_REQUEST,
			),
			(
				change(&format!(
					r#"{{"ops":[],"page":"/{}"}}"#,
					"a".repeat(ServeRecords::MAX_BODY)
				)),
				StatusCode::CONTENT_TOO_LARGE,
			),
			(
				change(r#"{"ops":[{"verb":"set","value":{"count":1000000}}]}"#),
				StatusCode::FORBIDDEN,
			),
			(
				change(
					r#"{"ops":[{"verb":"increment","field":"count","by":1000000}]}"#,
				),
				StatusCode::FORBIDDEN,
			),
			(
				change(r#"{"ops":[{"verb":"delete"}]}"#),
				StatusCode::FORBIDDEN,
			),
			(
				load(uuid_ext::now_v7(), "/", None)
					.with_header_raw("sec-fetch-site", "cross-site"),
				StatusCode::FORBIDDEN,
			),
		] {
			send(&mut world, router, request)
				.await
				.status()
				.xpect_eq(status);
		}
		// a refusal names who holds the verb refused
		let refused = send(
			&mut world,
			router,
			change(r#"{"ops":[{"verb":"set","value":{"count":1000000}}]}"#),
		)
		.await
		.text()
		.await
		.unwrap();
		RecordsClient::refusal_of(&refused)
			.unwrap()
			.kind
			.xpect_eq(GrantRefusalKind::Counter);
		count(&store).await.xpect_eq(0);
	}

	/// Tables that cannot be reached fail the load with an error, never a
	/// count of zero.
	#[beet_core::test]
	async fn an_unavailable_store_fails_the_load() {
		let faulty = FaultyTableStore::new(InMemoryTableStore::new())
			.with_fault(TableOp::Get, TableFault::Unavailable);
		let (mut world, router) =
			site(Some(TableStore::new(faulty.clone()))).await;
		send(
			&mut world,
			router,
			load(uuid_ext::now_v7(), "/", Some("visits")),
		)
		.await
		.status()
		.xpect_eq(StatusCode::INTERNAL_SERVER_ERROR);
		faulty.set_fault(TableOp::Get, None);
		send(
			&mut world,
			router,
			load(uuid_ext::now_v7(), "/", Some("visits")),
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
		let (mut world, router, store) = site_tables().await;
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
		let (mut world, router, _) = site_tables().await;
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
				"<beet-visit hidden data-beet-fx \
				 fx-action=\"/xrpc/org.beet.records.changeRecord?collection=org.beet.visits&amp;rkey=self\" \
				 fx-method=\"POST\" \
				 data-beet-ops=\"[{&quot;verb&quot;:&quot;increment&quot;,&quot;field&quot;:&quot;count&quot;,&quot;by&quot;:1}]\" \
				 fx-trigger=\"beet:page-load\" \
				 fx-target=\"beet-island[name=visits]\" \
				 data-beet-target=\"optional\" fx-swap=\"innerHTML\">",
			)
			.matches("defer data-beet-fixi")
			.count()
			.xpect_eq(1);
		}
	}

	/// A page opened on a live terminal records nothing, and fails nothing,
	/// where its package serves its records and declares no visit count.
	#[beet_core::test]
	async fn a_terminal_without_a_visit_count_records_nothing() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let router = test_package::load_own_files(&mut world, &[
			("index.md", "hello\n"),
			(
				"main.bsx",
				r#"<Router>
					<Collection name="com.example.presses" owner="package" key="literal:self" read="anyone">
						<CounterField name="count" increment="anyone"/>
					</Collection>
					<ServeRecords/>
					<Route path="/" {ScenePage{document:"index.md"}}/>
				</Router>"#,
			),
		])
		.await;
		let store = TableStore::new(InMemoryTableStore::new());
		world.spawn((ChildOf(router), store.clone(), PackageTableStore));
		world
			.run_async_local_then(async move |world| {
				VisitRecorder::record_in_world(
					world.entity(router),
					Url::coerce("/"),
				)
				.await
			})
			.await
			.unwrap();
		count(&store).await.xpect_eq(0);
	}

	/// A live terminal records the page it opens and each it navigates to,
	/// never a move through history or a reload.
	#[beet_core::test]
	async fn a_terminal_records_its_navigations() {
		let (mut world, router, store) = site_tables().await;
		let host = world
			.spawn(PageHost::open(
				router,
				"/",
				DoubleBuffer::new(UVec2::new(60, 12)),
			))
			.id();
		// drive the world until the page is bound and the loads recorded
		// reach `expected`, answering how many there are
		let recorded = async |world: &mut World, expected: i64| {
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
