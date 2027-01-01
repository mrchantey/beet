//! [`VisitCount`]: the page loads a site has recorded, as a page shows them.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_scene::prelude::*;

/// The page loads a site has recorded, ie `1234 visits`: every accepted
/// page load, a refresh among them, never a count of people or sessions,
/// and anyone can move it by loading a page again.
///
/// The count is the `count` of the package's record
/// [`VisitCount::COLLECTION`]`/self`, a counter its declaration lets anyone
/// increment and nobody set, which the [`VisitRecorder`] increments once per
/// page load through the package's records route ([`ServeRecords`]):
///
/// ```html
/// <Collection name="org.beet.visits" owner="package" key="literal:self" read="anyone">
/// 	<CounterField name="count" increment="anyone"/>
/// </Collection>
/// ```
///
/// Read-only: it never records. Rendered in answer to the load that just
/// recorded it shows exactly the count that load committed
/// ([`CommittedRecord`]); anywhere else it reads the count live, so a page
/// cached whole must hold it in a [`ServerIsland`]:
///
/// ```html
/// <ServerIsland name="visits" ignore>
/// 	<p><VisitCount/> and counting</p>
/// 	<p slot="fallback">Every visit counts.</p>
/// </ServerIsland>
/// ```
///
/// The live read is async content: it parks a [`TemplatePending`]
/// dependency on its build root, which the island step awaits before the
/// island renders. A count never recorded reads zero; a failed read, a
/// package declaring no visits collection or no tables among them, rides
/// [`TemplateError`] like any build failure, so it never shows as zero and
/// the placeholder keeps its fallback.
#[template(system)]
pub fn VisitCount(stack: Res<RequestContextStack>) -> impl Bundle {
	let committed = CommittedRecord::of(&stack, &VisitCount::id())
		.map(|value| VisitCount::count_of(value.as_ref()));
	OnSpawn::new(move |entity: &mut EntityWorldMut| -> Result {
		match committed {
			Some(count) => {
				entity.with_child(VisitCount::text(count?));
				Ok(())
			}
			None => TemplatePending::park_task(
				entity,
				PendingKind::Structural,
				"<VisitCount/>",
				VisitCount::read,
			),
		}
	})
}

impl VisitCount {
	/// The collection whose `self` record holds the count.
	pub const COLLECTION: Nsid = nsid!("org.beet.visits");
	/// The counter field holding it.
	pub const FIELD: &'static str = "count";

	/// The record holding the count.
	pub fn id() -> RecordId { RecordId::named(Self::COLLECTION, Rkey::SELF) }

	/// The count `record` holds, zero where nothing is held.
	fn count_of(record: Option<&Value>) -> Result<u64> {
		match record.and_then(|record| record.get(Self::FIELD)) {
			None | Some(Value::Null) => 0.xok(),
			Some(count) => u64::try_from(count.as_i64()?).map_err(|_| {
				bevyhow!("the visit count is negative, which no load leaves")
			}),
		}
	}

	/// Read the count of the package of `entity`, its record completed
	/// from its declaration's default.
	async fn count(entity: &AsyncEntity) -> Result<u64> {
		let package = PackageCollections::of(entity).await?;
		let default = package
			.collections
			.get(&Self::COLLECTION)
			.and_then(CollectionDecl::default_value)
			.ok_or_else(|| {
				bevyhow!(
					"`<VisitCount/>` reads `{}`, which the package declares \
					 none of: declare `<Collection name=\"{}\" \
					 owner=\"package\" key=\"literal:self\" \
					 read=\"anyone\">` holding `<CounterField \
					 name=\"count\" increment=\"anyone\"/>`",
					Self::COLLECTION,
					Self::COLLECTION,
				)
			})?;
		let record = package.records.get(&Self::id(), default).await?;
		Self::count_of(Some(&record))
	}

	/// Read the count from the package of `entity`, then spawn it under it
	/// and resolve the dependency.
	async fn read(entity: AsyncEntity, guard: PendingGuard) {
		let count = Self::count(&entity).await;
		let parent = entity.id();
		entity
			.world()
			.with(move |world: &mut World| {
				// a failure rides `TemplateError` like any build failure
				match (count, world.get_entity_mut(parent)) {
					(Ok(count), Ok(mut entity)) => {
						entity.with_child(Self::text(count));
					}
					(Err(err), Ok(mut entity)) => {
						entity.insert(TemplateError::new(err));
					}
					// the page was released before the read landed
					(_, Err(_)) => {}
				}
				guard.resolve(world);
			})
			.await;
	}

	/// `count` worded as visits, singular for one.
	fn text(count: u64) -> impl Bundle {
		let text = match count {
			1 => "1 visit".to_string(),
			count => format!("{count} visits"),
		};
		rsx! { <span>{text}</span> }
	}
}

#[cfg(all(test, feature = "compile"))]
pub(super) mod test {
	use crate::launch::test_package;
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// The home page, the count in an island under the recorder.
	const HOME: &str = "<VisitRecorder/>\n\n<ServerIsland name=\"visits\" ignore>\n\t<p><VisitCount/> and counting</p>\n\t<p slot=\"fallback\">Every visit counts.</p>\n</ServerIsland>\n";

	/// The blog, the recorder alone.
	const BLOG: &str = "<VisitRecorder/>\n\nposts\n";

	/// A site declaring the visits collection, serving its records and
	/// islands, its home page showing the count and its blog not, its
	/// package tables `tables` where given, and the router at its root.
	pub(in crate::router::site::visits) async fn site(
		tables: Option<TableStore>,
	) -> (World, Entity) {
		site_read(r#"read="anyone""#, tables).await
	}

	/// [`site`], its count read by whom `read` grants it.
	async fn site_read(
		read: &str,
		tables: Option<TableStore>,
	) -> (World, Entity) {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let main = format!(
			r#"<Router {{(CacheHeaders, CacheHeadersMiddleware)}}>
				<Collection name="org.beet.visits" owner="package" key="literal:self" {read}>
					<CounterField name="count" increment="anyone"/>
				</Collection>
				<ServerIslands/>
				<ServeRecords/>
				<Route path="/" {{ScenePage{{document:"index.md"}}}}/>
				<Route path="blog" {{ScenePage{{document:"blog.md"}}}}/>
			</Router>"#
		);
		let router = test_package::load_own_files(&mut world, &[
			("index.md", HOME),
			("blog.md", BLOG),
			("main.bsx", &main),
		])
		.await;
		if let Some(tables) = tables {
			world.spawn((ChildOf(router), tables, PackageTableStore));
		}
		(world, router)
	}

	/// The count `store` holds, zero before the first.
	pub(in crate::router::site::visits) async fn count(
		store: &TableStore,
	) -> i64 {
		store
			.get(VisitCount::COLLECTION.as_str(), Rkey::SELF)
			.await
			.unwrap()
			.and_then(|row| row.into_row().field("count").cloned())
			.map_or(0, |count| count.as_i64().unwrap())
	}

	/// The change one load of `page` sends, answering `island` where named.
	pub(in crate::router::site::visits) fn load(
		token: Uuid,
		page: &str,
		island: Option<&str>,
	) -> Request {
		Request::post(VisitRecorder::action().as_str())
			.with_body(
				MediaType::Json
					.serialize(&RecordChange {
						ops: VisitRecorder::ops(),
						page: Some(page.into()),
						island: island.map(Into::into),
						token: Some(token),
					})
					.unwrap(),
			)
			.with_content_type(MediaType::Json)
	}

	pub(in crate::router::site::visits) async fn island(
		world: &mut World,
		router: Entity,
	) -> Response {
		world
			.entity_mut(router)
			.exchange(
				Request::get("/_server-islands/visits")
					.with_accept(MediaType::Html),
			)
			.await
	}

	/// The count reads what was recorded, zero before the first load,
	/// worded as visits in place inside its document, and reading it
	/// records nothing.
	#[beet_core::test]
	async fn reads_the_recorded_count() {
		let store = TableStore::new(InMemoryTableStore::new());
		let (mut world, router) = site(Some(store.clone())).await;
		island(&mut world, router)
			.await
			.unwrap_str()
			.await
			.xpect_contains("<p><span>0 visits</span> and counting</p>");
		for expected in ["1 visit", "2 visits"] {
			world
				.entity_mut(router)
				.exchange(load(uuid_ext::now_v7(), "/", None))
				.await
				.into_result()
				.await
				.unwrap();
			island(&mut world, router)
				.await
				.unwrap_str()
				.await
				.xpect_contains(&format!("<span>{expected}</span>"));
		}
		count(&store).await.xpect_eq(2);
	}

	/// A count moved by who may not read it is counted, and the island
	/// answering them never shows it.
	#[beet_core::test]
	async fn a_count_unread_is_never_answered() {
		let store = TableStore::new(InMemoryTableStore::new());
		let (mut world, router) = site_read("", Some(store.clone())).await;
		world
			.entity_mut(router)
			.exchange(load(uuid_ext::now_v7(), "/", Some("visits")))
			.await
			.text()
			.await
			.unwrap()
			.xnot()
			.xpect_contains("1 visit");
		count(&store).await.xpect_eq(1);
	}

	/// A page of a package designating no tables, or tables that fail,
	/// fails its island rather than showing zero.
	#[beet_core::test]
	async fn a_failed_read_is_never_zero() {
		let (mut world, router) = site(None).await;
		island(&mut world, router)
			.await
			.into_result()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("PackageTableStore");

		let faulty = FaultyTableStore::new(InMemoryTableStore::new())
			.with_fault(TableOp::Get, TableFault::Unavailable);
		let (mut world, router) = site(Some(TableStore::new(faulty))).await;
		island(&mut world, router)
			.await
			.into_result()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("unavailable")
			.xnot()
			.xpect_contains("0 visits");
	}
}
