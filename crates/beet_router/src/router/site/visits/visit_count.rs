//! [`VisitCount`]: the page loads a site has recorded, as a page shows them.
use crate::prelude::*;
use beet_core::prelude::*;

/// The page loads a site has recorded ([`VisitCounter`]), ie `1234 visits`:
/// every accepted page load, a refresh among them, never a count of people
/// or sessions.
///
/// Read-only: it never records. Rendered in answer to a load that just
/// recorded ([`RecordVisit`]) it shows exactly the count that load
/// committed, carried on its request ([`CommittedVisits`]); anywhere else it
/// reads the count live from its package's tables, so a page cached whole
/// must hold it in a [`ServerIsland`]:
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
/// package declaring no tables among them, rides [`TemplateError`] like any
/// build failure, so it never shows as zero and the placeholder keeps its
/// fallback.
#[template(system)]
pub fn VisitCount(stack: Res<RequestContextStack>) -> impl Bundle {
	let committed = stack
		.try_current()
		.and_then(|cx| cx.extensions().get::<CommittedVisits>())
		.map(|committed| committed.0);
	OnSpawn::new(move |entity: &mut EntityWorldMut| -> Result {
		match committed {
			Some(count) => {
				entity.with_child(VisitCount::text(count));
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

/// The count a request's own page load committed, carried in its
/// [`Extensions`] by [`RecordVisit`] so the island it renders shows that
/// count, never a later read. An extension, so no client can claim one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommittedVisits(pub u64);

impl VisitCount {
	/// Read the count from the package tables of `entity`, then spawn it
	/// under it and resolve the dependency.
	async fn read(entity: AsyncEntity, guard: PendingGuard) {
		let count =
			async { VisitCounter::resolve(&entity).await?.count().await }.await;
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

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// A router in a package designating `store` its tables, its home page
	/// holding the count in an island, and the island route.
	fn site(store: TableStore) -> (World, Entity) {
		let mut world = App::new()
			.with_plugins((AsyncPlugin, RouterPlugin))
			.world_mut()
			.xmap(core::mem::take);
		let root = world.spawn(PackageStore::root(BlobStore::temp())).id();
		world.spawn((ChildOf(root), store, PackageTableStore));
		let router = world
			.spawn((ChildOf(root), Router, children![
				render_action::fixed_func_route("", || rsx! {
					<ServerIsland
						name="visits"
						content={|| rsx! { <p><VisitCount/>" and counting"</p> }}
					/>
				}),
				rsx! { <ServerIslands/> },
			]))
			.flush();
		(world, router)
	}

	async fn island(world: &mut World, router: Entity) -> Response {
		world
			.entity_mut(router)
			.exchange(
				Request::get("/_server-islands/visits")
					.with_accept(MediaType::Html),
			)
			.await
	}

	/// The count reads what the counter recorded, zero before the first
	/// load, worded as visits, and reading it records nothing.
	#[beet_core::test]
	async fn reads_the_recorded_count() {
		let store = TableStore::new(InMemoryTableStore::new());
		let (mut world, router) = site(store.clone());
		island(&mut world, router)
			.await
			.unwrap_str()
			.await
			.xpect_contains("<p><span>0 visits</span> and counting</p>");
		let counter = VisitCounter::new(PackageKvStore::new(store));
		counter.record(Uuid::new_v4()).await.unwrap();
		island(&mut world, router)
			.await
			.unwrap_str()
			.await
			.xpect_contains("<span>1 visit</span>");
		counter.record(Uuid::new_v4()).await.unwrap();
		island(&mut world, router)
			.await
			.unwrap_str()
			.await
			.xpect_contains("<span>2 visits</span>");
		counter.count().await.unwrap().xpect_eq(2);
	}

	/// REGRESSION: beet.org's markdown home page rendered its count after
	/// the words around it, `and counting<span>0 visits</span>`: an island's
	/// content is a body held in a component value, whose entities, its child
	/// order, a value's serde form once wrote sorted by key.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn a_document_keeps_the_count_in_place() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = test_package::load_own_files(&mut world, &[
			(
				"index.md",
				"<ServerIsland name=\"visits\">\n\t<p><VisitCount/> and counting</p>\n</ServerIsland>\n",
			),
			(
				"main.bsx",
				r#"<Router>
					<InMemoryTableStore {PackageTableStore}/>
					<ServerIslands/>
					<Route path="/" {ScenePage{document:"index.md"}}/>
				</Router>"#,
			),
		])
		.await;
		island(&mut world, root)
			.await
			.unwrap_str()
			.await
			.xpect_contains("<p><span>0 visits</span> and counting</p>");
	}

	/// A page of a package designating no tables, or tables that fail,
	/// fails its island rather than showing zero.
	#[beet_core::test]
	async fn a_failed_read_is_never_zero() {
		let (mut world, router) =
			site(TableStore::new(InMemoryTableStore::new()));
		let designation = world
			.query_filtered::<Entity, With<PackageTableStore>>()
			.single(&world)
			.unwrap();
		world.entity_mut(designation).remove::<PackageTableStore>();
		island(&mut world, router)
			.await
			.into_result()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("declares none");

		let faulty = FaultyTableStore::new(InMemoryTableStore::new())
			.with_fault(TableOp::Get, TableFault::Unavailable);
		let (mut world, router) = site(TableStore::new(faulty));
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
