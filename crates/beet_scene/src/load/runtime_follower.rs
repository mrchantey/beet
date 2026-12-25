//! [`RuntimeFollower`]: a user's records brought together with their
//! package's runtime while a page is open, [`KeptRecords`], where they are kept
//! as the user is told it, and [`LateRecords`], what a runtime they left
//! changed since.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;

/// Brings the records kept in a [`UserTableStore`] together with those the
/// package's runtime keeps for the account signed in
/// ([`Records::sync_runtime`]), for a package declaring a collection
/// `kept="runtime"`: as the tables land, so a page opens with what other
/// devices changed, as soon as each write here ([`RuntimeNudge`]), and every
/// [`EVERY`](Self::EVERY) besides, for what changed elsewhere and for a runtime
/// that was out of reach. A page reads and writes the device's own copy
/// whichever it is.
///
/// Where another of the account's devices moved them the runtime they went to
/// is followed, and what changed is copied to the account's own server within
/// an hour, so the one keeping them may vanish ([`RuntimeSync::copy_due`]). What
/// the user ought to know of either is on the tables' entity
/// ([`KeptRecords`], [`LateRecords`]).
///
/// The tables landing anew, ie another account's, follow anew, and whatever
/// followed the ones before stops.
pub(crate) struct RuntimeFollower;

impl RuntimeFollower {
	/// How long between asking the runtime what changed.
	const EVERY: Duration = Duration::from_secs(60);
	/// How long after a copy that failed another is tried.
	const COPY_AGAIN: Duration = Duration::from_secs(5 * 60);

	/// Observer: follow the runtime over the tables landed.
	pub(crate) fn landed(
		ev: On<Insert<(TableStore, UserTableStore)>>,
		stores: Query<(), (With<TableStore>, With<UserTableStore>)>,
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
		// tables of no linked package, ie a test's, belong to no runtime's
		let Ok(package) = PackageCollections::of(&entity).await else {
			return OK;
		};
		if package.collections.runtime_kept().0.is_empty() {
			return OK;
		}
		let mut seen = None;
		// another device may have moved them since this one last looked
		if package.records.is_runtime_synced() {
			Self::settle(&entity, &package.records).await;
		}
		let copying = CopyTurn::default();
		loop {
			let synced = Self::sync(&entity, &mut seen).await;
			match &synced {
				Ok((true, _)) => {
					RecordsChannel::announce().await;
					entity.world().with(SpaceVerbs::read_again).await;
				}
				Ok(_) => {}
				// every change is kept here, and sent once it is reached
				Err(err) => debug!(
					"the package's runtime has yet to be brought together with \
					 this device's records: {err}"
				),
			}
			let is_synced = synced.is_ok();
			KeptRecords::tell(&entity, synced.map(|(_, refused)| refused))
				.await
				.ok();
			if is_synced {
				copying.begin(&entity).await;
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

	/// Find the runtime keeping `records`, and ask about what the one before
	/// it changed late.
	async fn settle(entity: &AsyncEntity, records: &Records) {
		let settled: Result = async {
			let sync = records.runtime_sync()?;
			sync.settle().await?;
			LateRecords::raise(entity, &sync).await
		}
		.await;
		if let Err(err) = settled {
			debug!("which runtime keeps the user's records is unknown: {err}");
		}
	}

	/// Sync once, answering whether what is shown changed and why any record
	/// is kept on this device alone, `seen` the place the device's copy had
	/// come to when it was last shown.
	async fn sync(
		entity: &AsyncEntity,
		seen: &mut Option<u64>,
	) -> Result<(bool, Vec<SmolStr>)> {
		let records = PackageCollections::of(entity).await?.records;
		if !records.is_runtime_synced() {
			return (false, Vec::new()).xok();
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
		(
			is_moved || !report.is_unchanged_here(),
			KeptRecords::reasons(&report),
		)
			.xok()
	}
}

/// Whose turn it is to copy the records to the account's own server: one copy
/// at once, begun beside the sync, which never waits for it.
#[derive(Debug, Default, Clone)]
struct CopyTurn {
	/// Whether one is under way, and when another may begin.
	next: Arc<Mutex<(bool, Option<Timestamp>)>>,
}

impl CopyTurn {
	fn next(&self) -> MutexGuard<'_, (bool, Option<Timestamp>)> {
		self.next.lock().unwrap_or_else(|err| err.into_inner())
	}

	/// Copy them where it is due and nothing is copying them.
	async fn begin(&self, entity: &AsyncEntity) {
		{
			let mut next = self.next();
			let is_waiting =
				next.1.is_some_and(|again| Timestamp::now() < again);
			if next.0 || is_waiting {
				return;
			}
			next.0 = true;
		}
		let turn = self.clone();
		let begun = entity
			.run_async_local(async move |entity: AsyncEntity| -> Result {
				let copied: Result = async {
					let records =
						PackageCollections::of(&entity).await?.records;
					records.runtime_sync()?.copy_due().await?;
					KeptRecords::tell_copied(&entity, &records).await
				}
				.await;
				let again = match &copied {
					Err(err) => {
						debug!("the user's records were not copied: {err}");
						Some(Timestamp::now() + RuntimeFollower::COPY_AGAIN)
					}
					Ok(()) => None,
				};
				*turn.next() = (false, again);
				OK
			})
			.await;
		if begun.is_err() {
			self.next().0 = false;
		}
	}
}

/// On the [`UserTableStore`] of a package whose runtime keeps records for its
/// users (`<Collection kept="runtime">`), while one is signed in: where theirs
/// are, and what is amiss with that, for a page to say
/// (`beet_ui`'s `UserRecordsControl`) or a binding to read.
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct KeptRecords {
	/// The host of the runtime keeping them, ie `todos.example`.
	pub keeper: Option<SmolStr>,
	/// When this device last had all it knows and it all this device does.
	pub synced: Option<Timestamp>,
	/// When they were last copied to the user's own server, from which another
	/// runtime goes on where this one vanishes.
	pub copied: Option<Timestamp>,
	/// Why the runtime is out of reach, what changes here kept until it is.
	pub unreached: Option<SmolStr>,
	/// Why any of them are kept on this device alone.
	pub refused: Vec<SmolStr>,
	/// Why they can neither move nor be copied, ie an account whose host keeps
	/// no private space, and what still works.
	pub stays: Option<SmolStr>,
}

impl KeptRecords {
	/// Why any record of `report` is on this device alone, each reason once.
	pub(crate) fn reasons(report: &RuntimeSyncReport) -> Vec<SmolStr> {
		let mut reasons = report
			.refused
			.iter()
			.map(|(_, _, reason)| reason.clone())
			.collect::<Vec<_>>();
		reasons.sort();
		reasons.dedup();
		reasons
	}

	/// Say how the last sync went, `synced` why any record was refused.
	pub(crate) async fn tell(
		entity: &AsyncEntity,
		synced: Result<Vec<SmolStr>>,
	) -> Result {
		let records = PackageCollections::of(entity).await?.records;
		if !records.is_runtime_synced() {
			return OK;
		}
		Self::change(entity, &records, move |kept| match synced {
			Ok(refused) => {
				kept.synced = Some(Timestamp::now());
				kept.unreached = None;
				kept.refused = refused;
			}
			Err(err) => kept.unreached = Some(err.to_string().into()),
		})
		.await
	}

	/// Say when `records` were last copied.
	async fn tell_copied(entity: &AsyncEntity, records: &Records) -> Result {
		Self::change(entity, records, |_| {}).await
	}

	/// Keep what `change` makes of what is told on `entity`, with what this
	/// device knows of where `records` are.
	async fn change(
		entity: &AsyncEntity,
		records: &Records,
		change: impl 'static + Send + FnOnce(&mut Self),
	) -> Result {
		let kept = records.runtime_sync()?.kept().await?;
		entity
			.with(move |mut entity: EntityWorldMut| {
				let mut told = entity.take::<Self>().unwrap_or_default();
				told.keeper = RecordsClient::host_of(&kept.active.service);
				told.copied = kept.copied;
				told.stays = kept.stays;
				change(&mut told);
				entity.insert(told);
			})
			.await
	}
}

/// On a [`UserTableStore`]: the runtime the user's records were moved from
/// without being reached changed some past the copy the next began from
/// ([`AccountRuntime::late`]), so the user is asked whether to take them.
#[derive(Debug, Clone, PartialEq, Component)]
pub struct LateRecords(
	/// Each as that runtime last had it.
	pub Vec<RuntimeRecord>,
);

impl LateRecords {
	/// How many are named in asking.
	const NAMED: usize = 3;

	/// Ask on `entity`, where there is anything to ask about.
	pub(crate) async fn raise(
		entity: &AsyncEntity,
		sync: &RuntimeSync,
	) -> Result {
		let late = sync.late().await?;
		if !late.is_empty() {
			entity.insert(Self(late)).await?;
		}
		OK
	}

	/// What a user would know `record` by: its first words, else its key.
	fn name(record: &RuntimeRecord) -> String {
		let row = record.stored().ok().flatten();
		let words = row.as_ref().and_then(|row| {
			row.row()
				.clone()
				.into_map()
				.iter()
				.find_map(|(name, field)| {
					field
						.as_str()
						.ok()
						.filter(|words| {
							// `$type` and its like are the protocol's words
							!name.starts_with('$') && !words.trim().is_empty()
						})
						.map(|words| words.chars().take(40).collect::<String>())
				})
		});
		match (words, row) {
			(Some(words), _) => format!("\"{words}\""),
			(None, Some(_)) => record.key.to_string(),
			(None, None) => format!("{} removed", record.key),
		}
	}

	/// Take them in where they are `is_taken`, else forget them. A runtime out
	/// of reach is asked again as a page next opens.
	fn answer(entity: &mut EntityCommands, is_taken: bool) {
		entity.remove::<Self>().queue_async_local(
			async move |entity: AsyncEntity| -> Result {
				let records = PackageCollections::of(&entity).await?.records;
				records.runtime_sync()?.answer_late(is_taken).await?;
				if is_taken {
					RecordsChannel::announce().await;
					entity.world().with(SpaceVerbs::read_again).await;
				}
				OK
			},
		);
	}
}

impl UserRequest for LateRecords {
	const CLASS: &'static str = "late-records-prompt";
	const AGREE: &'static str = "Take them";
	const DECLINE: &'static str = "Leave them out";
	fn summary(&self) -> String {
		let mut named = self
			.0
			.iter()
			.take(Self::NAMED)
			.map(Self::name)
			.collect::<Vec<_>>();
		if let Some(more) = self
			.0
			.len()
			.checked_sub(Self::NAMED)
			.filter(|more| *more > 0)
		{
			named.push(format!("{more} more"));
		}
		format!(
			"The server that kept your records before had changes the last copy \
			 of them did not: {}. Take them in with the rest?",
			named.join(", ")
		)
	}
	fn agree(entity: &mut EntityCommands) { Self::answer(entity, true); }
	fn decline(entity: &mut EntityCommands) { Self::answer(entity, false); }
}
