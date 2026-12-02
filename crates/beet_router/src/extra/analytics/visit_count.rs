//! The visit count a page shows, read live from its package's analytics
//! tables.
use beet_core::prelude::*;
use beet_net::prelude::*;

/// The site's visit count, ie `1234 visits`, read from its package's
/// analytics tables ([`PackageTableStore`]).
///
/// Counts visits (distinct sessions) and says so, never visitors: a session
/// is never linked across visits ([`AnalyticsSummary::visits`]). The count is
/// `beet analytics`' own, read from the site-wide aggregate of each day and
/// the raw events after them ([`AnalyticsStore::visits`]), a read per day
/// kept, so place it in a [`ServerIsland`](crate::prelude::ServerIsland) behind a short edge cache, never
/// in a page cached whole.
///
/// ```html
/// <ServerIsland name="visits" {CacheHeaders{edge_max_age: "60s"}}>
/// 	<p><VisitCount/> and counting</p>
/// </ServerIsland>
/// ```
///
/// The read is async content: it parks a [`TemplatePending`] dependency on
/// its build root, which the island step awaits before the island renders. A
/// failed read, a package declaring no tables among them, rides
/// [`TemplateError`] like any build failure, so the island route answers an
/// error and the placeholder keeps its fallback.
#[template]
pub fn VisitCount() -> impl Bundle {
	OnSpawn::new(move |entity| {
		TemplatePending::park_task(
			entity,
			PendingKind::Structural,
			"<VisitCount/>",
			VisitCount::read,
		)
	})
}

impl VisitCount {
	/// Read the visits from the package tables of `entity`, then spawn the
	/// count under it and resolve the dependency.
	async fn read(entity: AsyncEntity, guard: PendingGuard) {
		let visits = async {
			AnalyticsStore::new(PackageTableStore::resolve(&entity).await?)
				.visits()
				.await
		}
		.await;
		let parent = entity.id();
		entity
			.world()
			.with(move |world: &mut World| {
				// a failure rides `TemplateError` like any build failure
				match (visits, world.get_entity_mut(parent)) {
					(Ok(visits), Ok(mut entity)) => {
						let text = Self::text(visits);
						entity.with_child(rsx! { <span>{text}</span> });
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

	/// `visits` worded as visits, singular for one.
	fn text(visits: usize) -> String {
		match visits {
			1 => "1 visit".into(),
			visits => format!("{visits} visits"),
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::prelude::*;

	/// A page event in session `session`, `days_ago` days back.
	fn view(session: Uuid, days_ago: u64) -> AnalyticsEvent {
		AnalyticsEvent::new("/", AnalyticsEventData::PageView {
			duration_ms: 1_000,
			referrer: None,
			title: None,
			client: default(),
		})
		.with_session(Some(session))
		.with_timestamp(
			Timestamp::now() - Duration::from_secs(days_ago * 86_400),
		)
	}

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

	/// The count composes the aggregates of compacted days with the raw tail
	/// of the rest, and is worded as visits.
	#[beet_core::test]
	async fn counts_rollups_and_raw_events() {
		let store = TableStore::new(InMemoryTableStore::new());
		let analytics = AnalyticsStore::new(store.clone());
		// two visits today, one of them reading two pages
		let (left, right) = (uuid_ext::now_v7(), uuid_ext::now_v7());
		for event in [view(left, 0), view(left, 0), view(right, 0)] {
			analytics.record(event).await.unwrap();
		}
		// three visits on a rolled up day, its raw events gone
		let old = (0..3)
			.map(|_| view(uuid_ext::now_v7(), 2))
			.collect::<Vec<_>>();
		for row in AnalyticsRollup::from_events(&old) {
			analytics.rollups().put(row).await.unwrap();
		}

		let (mut world, router) = site(store);
		world
			.entity_mut(router)
			.exchange(
				Request::get("/_server-islands/visits")
					.with_accept(MediaType::Html),
			)
			.await
			.unwrap_str()
			.await
			.xpect_contains("<p><span>5 visits</span> and counting</p>");
	}

	/// A page of a package designating no tables fails its island, naming
	/// the declaration it needs.
	#[beet_core::test]
	async fn needs_package_tables() {
		let (mut world, router) =
			site(TableStore::new(InMemoryTableStore::new()));
		let designation = world
			.query_filtered::<Entity, With<PackageTableStore>>()
			.single(&world)
			.unwrap();
		world.entity_mut(designation).remove::<PackageTableStore>();
		world
			.entity_mut(router)
			.exchange(
				Request::get("/_server-islands/visits")
					.with_accept(MediaType::Html),
			)
			.await
			.into_result()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("declares none");
	}

	#[beet_core::test]
	fn words_visits() {
		VisitCount::text(1).xpect_eq("1 visit");
		VisitCount::text(0).xpect_eq("0 visits");
	}
}
