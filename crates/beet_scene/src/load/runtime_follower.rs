//! [`RuntimeFollower`]: a user's records brought together with their
//! package's runtime while a page is open.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Brings the records kept in a [`UserTableStore`], or in a package's
/// [`DeviceTables`] where it designates none, together with those the
/// package's runtime keeps for the account signed in
/// ([`Records::sync_runtime`]), for a package declaring a collection
/// `kept="runtime"`: as the tables land, so a page opens with what other
/// devices changed, as soon as each write here ([`RuntimeNudge`]), and every
/// [`EVERY`](Self::EVERY) besides, for what changed elsewhere and for a runtime
/// that was out of reach. A page reads and writes the device's own copy
/// whichever it is.
///
/// The tables landing anew, ie another account's, follow anew, and whatever
/// followed the ones before stops.
pub(crate) struct RuntimeFollower;

impl RuntimeFollower {
	/// How long between asking the runtime what changed.
	const EVERY: Duration = Duration::from_secs(60);

	/// Observer: follow the runtime over the tables marked by a `Designation`,
	/// a [`UserTableStore`] or a [`DeviceTablesOf`], as they land.
	pub(crate) fn landed<Designation: Component>(
		ev: On<Insert<(TableStore, Designation)>>,
		stores: Query<(), (With<TableStore>, With<Designation>)>,
		mut commands: Commands,
	) {
		if !stores.contains(ev.entity) {
			return;
		}
		let nudge = RuntimeNudge::default();
		commands
			.entity(ev.entity)
			.try_insert(nudge.clone())
			.queue_silenced(move |mut entity: EntityWorldMut| {
				entity.run_async_local(
					async move |entity: AsyncEntity| -> Result {
						Self::follow(entity, nudge).await
					},
				);
			});
	}

	/// Sync until the tables of `entity` are followed by another than `nudge`.
	async fn follow(entity: AsyncEntity, nudge: RuntimeNudge) -> Result {
		// a device's stand beside the package they are of, not beneath it
		let subject =
			match entity.get::<DeviceTablesOf, _>(|package| package.0).await {
				Ok(package) => entity.world().entity(package),
				Err(_) => entity.clone(),
			};
		// tables of no linked package, ie a test's, belong to no runtime's
		let Ok(package) = PackageCollections::of(&subject).await else {
			return OK;
		};
		if package.collections.runtime_kept().0.is_empty() {
			return OK;
		}
		let mut seen = None;
		loop {
			match Self::sync(&subject, &mut seen).await {
				Ok(true) => {
					RecordsChannel::announce();
					entity.world().with(SpaceVerbs::read_again).await;
				}
				Ok(false) => {}
				// every change is kept here, and sent once it is reached
				Err(err) => debug!(
					"the package's runtime has yet to be brought together with \
					 this device's records: {err}"
				),
			}
			AsyncSpawner::idle(async_ext::select(
				nudge.nudged(),
				Box::pin(time_ext::sleep(Self::EVERY)),
			))
			.await;
			let is_followed = entity
				.get_cloned::<RuntimeNudge>()
				.await
				.is_ok_and(|held| held.same(&nudge));
			if !is_followed {
				return OK;
			}
		}
	}

	/// Sync the records of `subject`'s package once, answering whether what is
	/// shown changed, `seen` the place the device's copy had come to when it
	/// was last shown.
	async fn sync(
		subject: &AsyncEntity,
		seen: &mut Option<u64>,
	) -> Result<bool> {
		let records = PackageCollections::of(subject).await?.records;
		if !records.is_runtime_synced() {
			return false.xok();
		}
		let report = match records.sync_runtime().await {
			Ok(report) => report,
			// one that failed may have moved some of it, so whatever place the
			// next comes to is not this one
			Err(err) => {
				*seen = Some(seen.unwrap_or_default());
				return Err(err);
			}
		};
		for (table, key, reason) in &report.refused {
			warn!(
				"`{table}/{key}` is kept on this device alone, since the \
				 package's runtime refuses it: {reason}"
			);
		}
		// one place for each record pushed, so any other came by another tab
		// of this browser, whose copy is this one
		let is_moved = seen.is_some_and(|seen| {
			seen + report.pushed.len() as u64 != report.seq
		});
		*seen = Some(report.seq);
		(is_moved || !report.is_unchanged_here()).xok()
	}
}
