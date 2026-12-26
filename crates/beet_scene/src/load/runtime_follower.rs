//! [`RuntimeFollower`]: a user's records brought together with their
//! package's runtime while a page is open, [`KeptRecords`], where they are kept
//! as the user is told it, and [`LateRecords`], what a runtime they left
//! changed since.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use bevy::platform::sync::Arc;
use bevy::platform::sync::Mutex;
use bevy::platform::sync::MutexGuard;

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
	/// How long between asking the account's own server which runtime keeps
	/// them, and one left behind what it changed late.
	const SETTLE_EVERY: Duration = Duration::from_secs(60 * 60);
	/// How long after a copy that failed another is tried.
	const COPY_AGAIN: Duration = Duration::from_secs(5 * 60);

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
		let is_linked = subject
			.with_state::<LinkedPackageQuery, _>(|entity, linked| {
				linked.get(entity).is_ok()
			})
			.await?;
		if !is_linked {
			return OK;
		}
		let mut seen = None;
		let mut settled = None;
		let copying = CopyTurn::default();
		loop {
			// one read that fails is no word on what the package keeps
			let has_runtime = PackageCollections::of(&subject)
				.await
				.map(|package| package.records.has_runtime_records());
			if let Ok(false) = has_runtime {
				return OK;
			}
			// another device may have moved them since this one last looked
			let is_due = settled.is_none_or(|settled| {
				Timestamp::now() >= settled + Self::SETTLE_EVERY
			});
			if is_due && Self::settle(&entity, &subject, &nudge).await {
				settled = Some(Timestamp::now());
			}
			let synced = Self::sync(&subject, &mut seen).await;
			match &synced {
				Ok((true, _)) => {
					RecordsChannel::announce();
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
			if let Ok(package) = PackageCollections::of(&subject).await
				&& package.records.is_followed_by(&nudge)
			{
				KeptRecords::tell(
					&entity,
					&package.records,
					synced.map(|(_, refused)| refused),
				)
				.await
				.ok();
			}
			if is_synced {
				copying.begin(&entity, &subject).await;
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

	/// Find the runtime keeping the records of `subject`'s package, `entity`
	/// holding their tables, and ask about what the one
	/// before it changed late, answering whether both could be.
	async fn settle(
		entity: &AsyncEntity,
		subject: &AsyncEntity,
		nudge: &RuntimeNudge,
	) -> bool {
		let settled: Result<bool> = async {
			let records = PackageCollections::of(subject).await?.records;
			if !records.is_runtime_synced() || !records.is_followed_by(nudge) {
				return false.xok();
			}
			let settled = records.runtime_sync()?.settle().await;
			// the terms of one refusing them until it is asked are why
			if let Err(err) = KeptRecords::ask_host(entity, &records).await {
				debug!("on what terms they are kept is unknown: {err}");
			}
			settled?;
			if let Err(err) =
				KeptRecords::ask_background(entity, subject, &records).await
			{
				debug!(
					"what is done while the user's devices are off is unknown: \
					 {err}"
				);
			}
			LateRecords::raise(entity, &records).await?;
			true.xok()
		}
		.await;
		settled.unwrap_or_else(|err| {
			debug!("which runtime keeps the user's records is unknown: {err}");
			false
		})
	}

	/// Sync the records of `subject`'s package once, answering whether what is shown changed and why any record
	/// is kept on this device alone, `seen` the place the device's copy had
	/// come to when it was last shown.
	async fn sync(
		subject: &AsyncEntity,
		seen: &mut Option<u64>,
	) -> Result<(bool, Vec<SmolStr>)> {
		let records = PackageCollections::of(subject).await?.records;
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

	/// Copy the records of `subject`'s package, their tables on `entity`,
	/// where it is due and nothing is copying them.
	async fn begin(&self, entity: &AsyncEntity, subject: &AsyncEntity) {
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
		let subject = subject.clone();
		let begun = entity
			.run_async_local(async move |entity: AsyncEntity| -> Result {
				let copied: Result = async {
					let records =
						PackageCollections::of(&subject).await?.records;
					let copied = records.runtime_sync()?.copy_due().await;
					let failure = copied
						.as_ref()
						.err()
						// said of itself, since signing in again mends it
						.filter(|err| ServiceUngranted::of(err).is_none())
						.map(|err| err.to_string().into());
					KeptRecords::tell_copied(&entity, &records, failure)
						.await?;
					copied
				}
				.await;
				let again = match &copied {
					Err(err) => {
						warn!("the user's records were not copied: {err}");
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

/// On the tables ([`UserTablesQuery`]) of a package whose runtime keeps records for its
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
	/// Whether the user wants no such copy.
	pub is_uncopied: bool,
	/// Why the last copy failed, so the one there is grows older.
	pub uncopied: Option<SmolStr>,
	/// Why the runtime is out of reach, what changes here kept until it is.
	pub unreached: Option<SmolStr>,
	/// The host of a runtime the user's sign in lets this page reach only once
	/// they sign in again: the one keeping them, or one they are to move to.
	pub ungranted_host: Option<SmolStr>,
	/// Why any of them are kept on this device alone.
	pub refused: Vec<SmolStr>,
	/// Why they can neither move nor be copied, ie an account whose server
	/// keeps no private space, and what still works.
	pub immovable: Option<SmolStr>,
	/// What the package does while every device of the user's is off, `None`
	/// where it does nothing then or what it does is yet to be known.
	pub background: Option<KeptBackground>,
	/// On what terms the runtime keeps them, `None` where it does for anybody
	/// or it is yet to be known.
	pub host: Option<KeptHost>,
}

/// On what terms a runtime keeps its user's records, and how much of what it
/// does in a month it did (`beet_net`'s `HostTerms`), as it last said.
#[derive(Debug, Default, Clone, PartialEq, Reflect)]
pub struct KeptHost {
	/// The terms, as the user reads and agrees to them.
	pub says: SmolStr,
	/// When the user asked it to keep them, `None` where they have yet to.
	pub since: Option<Timestamp>,
	/// Whether it takes anybody new.
	pub is_open: bool,
	/// Why it makes no change of theirs for now, `None` where it does.
	pub refusal: Option<SmolStr>,
	/// The plan they are on, or would begin on.
	pub plan: SmolStr,
	/// Each thing the plan bounds: what it is, how much of it was done this
	/// month and the most that is.
	pub used: Vec<(SmolStr, u64, u64)>,
	/// The bytes of records it keeps, and the most that is.
	pub records_bytes: (u64, u64),
	/// For how many days what they remove is still in its backups.
	pub backup_days: u32,
}

impl KeptHost {
	fn of(standing: HostStanding) -> Self {
		let (plan, used) = (&standing.plan, &standing.used);
		Self {
			since: standing.account.map(|account| account.since),
			// said by itself where they have yet to ask
			refusal: standing.refusal,
			is_open: standing.terms.is_open,
			says: standing.terms.says,
			used: [
				("calls", used.calls, plan.calls),
				("timed runs", used.runs, plan.runs),
				("messages", used.messages, plan.messages),
				("bytes", used.transfer_bytes(), plan.transfer_bytes),
			]
			.into_iter()
			.filter(|(_, _, most)| *most != HostPlan::UNBOUNDED)
			.map(|(what, used, most)| (what.into(), used, most))
			.collect(),
			plan: plan.label.clone(),
			records_bytes: (standing.bytes, plan.records_bytes),
			backup_days: standing.terms.backup_days,
		}
	}
}

/// What a package does for its user while every device of theirs is off
/// ([`Background`]), as the runtime keeping their records last said.
#[derive(Debug, Default, Clone, PartialEq, Reflect)]
pub struct KeptBackground {
	/// What it does, or would, in the package's words.
	pub reason: SmolStr,
	/// When the user let it, `None` where they have not.
	pub since: Option<Timestamp>,
	/// Whether they are to agree again: their account has gone to another
	/// server, or the one it is at refused without saying why.
	pub is_unconfirmed: bool,
	/// The services it answers as them.
	pub vendors: Vec<SmolStr>,
}

impl KeptBackground {
	/// What `standing` tells, `None` where nothing is done then.
	fn of(standing: BackgroundStanding) -> Option<Self> {
		let agreed = standing.agreed;
		Self {
			// one its package says no more has its own words to stop it by
			reason: standing
				.reason
				.or(agreed.as_ref().map(|agreed| agreed.reason.clone()))?,
			since: agreed.as_ref().map(|agreed| agreed.since),
			is_unconfirmed: agreed.is_some_and(|agreed| agreed.is_unconfirmed),
			vendors: standing.vendors,
		}
		.xsome()
	}
}

impl KeptRecords {
	/// Say what is done while the user's devices are off, as `standing` has
	/// it.
	pub(crate) async fn tell_background(
		entity: &AsyncEntity,
		records: &Records,
		standing: BackgroundStanding,
	) -> Result {
		Self::change(entity, records, |kept| {
			kept.background = KeptBackground::of(standing);
		})
		.await
	}

	/// Ask the runtime what it does while the user's devices are off, where
	/// the package says it does anything.
	async fn ask_background(
		entity: &AsyncEntity,
		subject: &AsyncEntity,
		records: &Records,
	) -> Result {
		let declared = subject
			.with_state::<LinkedPackageQuery, _>(|entity, linked| {
				linked.get(entity)?.package().body().try_get::<Background>()
			})
			.await??;
		if declared.is_none() {
			return OK;
		}
		let standing = records
			.runtime_sync()?
			.background(BackgroundOp::Describe)
			.await?;
		Self::tell_background(entity, records, standing).await
	}

	/// Say on what terms the user's records are kept, as `standing` has it.
	pub(crate) async fn tell_host(
		entity: &AsyncEntity,
		records: &Records,
		standing: Option<HostStanding>,
	) -> Result {
		Self::change(entity, records, |kept| {
			kept.host = standing.map(KeptHost::of);
		})
		.await
	}

	/// Ask the runtime on what terms it keeps the user's records.
	pub(crate) async fn ask_host(
		entity: &AsyncEntity,
		records: &Records,
	) -> Result {
		let standing =
			records.runtime_sync()?.host(None, HostOp::Describe).await?;
		Self::tell_host(entity, records, standing).await
	}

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
		records: &Records,
		synced: Result<Vec<SmolStr>>,
	) -> Result {
		if !records.is_runtime_synced() {
			return OK;
		}
		Self::change(entity, records, move |kept| match synced {
			Ok(refused) => {
				kept.synced = Some(Timestamp::now());
				kept.unreached = None;
				kept.refused = refused;
			}
			// said of itself, since signing in again mends it
			Err(err) if ServiceUngranted::of(&err).is_some() => {
				kept.unreached = None;
			}
			Err(err) => kept.unreached = Some(err.to_string().into()),
		})
		.await
	}

	/// Say how the last copy went, `failure` why it was not made.
	async fn tell_copied(
		entity: &AsyncEntity,
		records: &Records,
		failure: Option<SmolStr>,
	) -> Result {
		if !records.is_runtime_synced() {
			return OK;
		}
		Self::change(entity, records, |kept| kept.uncopied = failure).await
	}

	/// Say what this device knows of where `records` are.
	pub(crate) async fn tell_kept(
		entity: &AsyncEntity,
		records: &Records,
	) -> Result {
		if !records.is_runtime_synced() {
			return OK;
		}
		Self::change(entity, records, |_| {}).await
	}

	/// Keep what `change` makes of what is told on `entity`, with what this
	/// device knows of where `records` are, unless the tables there are
	/// another account's by now.
	async fn change(
		entity: &AsyncEntity,
		records: &Records,
		change: impl 'static + Send + FnOnce(&mut Self),
	) -> Result {
		let kept = records.runtime_sync()?.kept().await?;
		let records = records.clone();
		entity
			.with(move |mut entity: EntityWorldMut| {
				if !entity
					.get::<RuntimeNudge>()
					.is_some_and(|nudge| records.is_followed_by(nudge))
				{
					return;
				}
				let mut told = entity.take::<Self>().unwrap_or_default();
				told.keeper = RecordsClient::host_of(&kept.active.service);
				told.copied = kept.copied;
				told.is_uncopied = kept.is_uncopied;
				told.immovable = kept.immovable;
				told.ungranted_host = kept
					.ungranted_host
					.and_then(|service| RecordsClient::host_of(&service));
				change(&mut told);
				entity.insert(told);
			})
			.await
	}
}

/// On a package's tables, as [`KeptRecords`] is: the runtime the user's records were moved from
/// without being reached changed some past the copy the next began from
/// ([`AccountRuntime::late`]), so the user is asked whether to take them.
#[derive(Debug, Clone, Component)]
pub struct LateRecords {
	/// Each as that runtime last had it.
	pub records: Vec<RuntimeRecord>,
	/// Why the last answer left these.
	pub failure: Option<SmolStr>,
	/// The account's records they are of, so an answer is never taken for
	/// another's.
	of: Records,
}

impl LateRecords {
	/// How many are named in asking.
	const NAMED: usize = 3;

	/// Ask on `entity` about what was changed late of `records`, where there is
	/// anything to ask about.
	///
	/// ## Errors
	/// Errors where the account's PDS cannot be reached.
	pub(crate) async fn raise(
		entity: &AsyncEntity,
		records: &Records,
	) -> Result {
		let late = records.runtime_sync()?.late().await?;
		Self {
			records: late,
			failure: None,
			of: records.clone(),
		}
		.ask(entity)
		.await
	}

	/// Ask on `entity`, unless the tables there are another account's by now,
	/// or ask no more where nothing is left to ask about.
	async fn ask(self, entity: &AsyncEntity) -> Result {
		entity
			.with(move |mut entity: EntityWorldMut| {
				let is_theirs = entity
					.get::<RuntimeNudge>()
					.is_some_and(|nudge| self.of.is_followed_by(nudge));
				match (is_theirs, self.records.is_empty()) {
					(false, _) => {}
					(true, true) => {
						entity.remove::<Self>();
					}
					(true, false) => {
						entity.insert(self);
					}
				}
			})
			.await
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

	/// Take them in where they are `is_taken`, else forget them, what could not
	/// be said why and asked about again.
	fn answer(entity: &mut EntityCommands, is_taken: bool) {
		entity.queue(move |mut entity: EntityWorldMut| {
			let Some(late) = entity.take::<Self>() else {
				return;
			};
			entity.run_async_local(
				async move |entity: AsyncEntity| -> Result {
					let answered = async {
						late.of
							.runtime_sync()?
							.answer_late(&late.records, is_taken)
							.await
					}
					.await;
					if is_taken {
						RecordsChannel::announce();
						entity.world().with(SpaceVerbs::read_again).await;
					}
					let failure = match answered {
						Ok(reasons) if reasons.is_empty() => return OK,
						Ok(reasons) => reasons.join("; "),
						Err(err) => err.to_string(),
					};
					// what was taken is no longer asked about
					let records = late
						.of
						.runtime_sync()?
						.late()
						.await
						.unwrap_or(late.records);
					Self {
						records,
						failure: Some(failure.into()),
						of: late.of,
					}
					.ask(&entity)
					.await
				},
			);
		});
	}
}

impl UserRequest for LateRecords {
	const CLASS: &'static str = "late-records-prompt";
	const AGREE: &'static str = "Take them";
	const DECLINE: &'static str = "Leave them out";
	fn summary(&self) -> String {
		let mut named = self
			.records
			.iter()
			.take(Self::NAMED)
			.map(Self::name)
			.collect::<Vec<_>>();
		if let Some(more) = self
			.records
			.len()
			.checked_sub(Self::NAMED)
			.filter(|more| *more > 0)
		{
			named.push(format!("{more} more"));
		}
		let failure = match &self.failure {
			Some(failure) => {
				format!(" The last try left these: {failure}.")
			}
			None => String::new(),
		};
		format!(
			"The site that kept your records before had changes the last copy \
			 of them did not: {}. Take them in with the rest?{failure}",
			named.join(", ")
		)
	}
	fn agree(entity: &mut EntityCommands) { Self::answer(entity, true); }
	fn decline(entity: &mut EntityCommands) { Self::answer(entity, false); }
}

#[cfg(test)]
mod test {
	use super::*;

	/// What was changed late of one account's records is asked about while the
	/// tables are its own, and of nobody signed in since.
	#[beet_core::test]
	async fn asks_no_other_account() {
		let mut world = (AsyncPlugin, ScenePlugin).into_world();
		let nudge = RuntimeNudge::default();
		let root = world.spawn(PackageStore::root(BlobStore::temp())).id();
		let tables = world
			.spawn((
				ChildOf(root),
				TableStore::new(InMemoryTableStore::new()),
				UserTableStore,
			))
			.insert(nudge.clone())
			.id();
		let records = world
			.with_state::<RecordsQuery, _>(|query| query.of(tables))
			.unwrap();
		records.is_followed_by(&nudge).xpect_true();
		let ask = async |world: &mut World| {
			let late = LateRecords {
				records: vec![RuntimeRecord {
					collection: nsid!("org.beet.beetmania.note"),
					key: Rkey::SELF,
					place: default(),
					written: Timestamp::from_secs(0),
					calls: default(),
					record: None,
				}],
				failure: None,
				of: records.clone(),
			};
			world
				.run_async_local_then(async move |world| {
					late.ask(&world.entity(tables)).await
				})
				.await
				.unwrap();
			world.entity(tables).contains::<LateRecords>()
		};
		ask(&mut world).await.xpect_true();
		world.entity_mut(tables).remove::<LateRecords>();
		// the tables landed anew for whoever signed in
		world.entity_mut(tables).insert(RuntimeNudge::default());
		ask(&mut world).await.xpect_false();
	}
}
