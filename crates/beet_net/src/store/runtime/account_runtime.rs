//! [`AccountRuntime`]: whichever runtime keeps an account's records of a
//! package, and their move to another.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
#[cfg(feature = "atproto")]
use core::sync::atomic::AtomicBool;
#[cfg(feature = "atproto")]
use core::sync::atomic::Ordering;
use serde::Deserialize;
use serde::Serialize;

/// Where an account's records of a package are kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveRuntime {
	/// The runtime's records service.
	pub service: SmolStr,
	/// Which of the runtimes there were it is
	/// ([`ActiveRuntimeRecord::term`]).
	pub term: u64,
}

/// Which runtime keeps an account's records of a package, as its space says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettledRuntime {
	/// The runtime.
	pub active: ActiveRuntime,
	/// The records service of each left without being asked, what that changed
	/// since yet to be taken or declined ([`AccountRuntime::late`]).
	pub left: Vec<SmolStr>,
	/// See [`ActiveRuntimeRecord::uncopied`].
	pub is_uncopied: bool,
}

/// A runtime left without being asked, with what it changed past the copy the
/// next began from ([`AccountRuntime::late`]).
#[derive(Debug, Clone, PartialEq)]
pub struct LateRuntime {
	/// The runtime, as the account's space names it.
	pub left: LeftRuntime,
	/// The place its changes come to.
	pub place: u64,
	/// Whether nothing more is to come of it: it told all it changed, or lost
	/// it. Else it did not answer, these being as its last copy has them, or
	/// has more than one asking takes.
	pub is_finished: bool,
	/// What it changed.
	pub changes: LateChanges,
}

/// What a runtime changed past some place.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct LateChanges {
	/// The lines they came through.
	pub lines: FeedLines,
	/// Each record as that runtime last had it.
	pub records: Vec<RuntimeRecord>,
}

/// The runtime keeping an account's records did not answer, so they can only be
/// moved from the last copy of them ([`AccountRuntime::move_from_copy`]).
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error(
	"`{host}`, which keeps these records, does not answer ({reason}), so they \
	 can only be moved from {}",
	Self::said_of(copied)
)]
pub struct RuntimeUnreached {
	/// The host of the runtime.
	pub host: SmolStr,
	/// Why it does not answer.
	pub reason: SmolStr,
	/// When the last copy was made, `None` where there is none and the next
	/// begins with what the devices hold.
	pub copied: Option<Timestamp>,
}

impl RuntimeUnreached {
	/// The refusal `err` is, `None` for any other error.
	pub fn of(err: &BevyError) -> Option<&Self> { err.downcast_ref() }

	fn said_of(copied: &Option<Timestamp>) -> String {
		match copied {
			Some(copied) => {
				format!("the copy made at {}", copied.format_iso8601_mins())
			}
			None => "what your devices hold, no copy having been made".into(),
		}
	}
}

impl From<ActiveRuntime> for SettledRuntime {
	fn from(active: ActiveRuntime) -> Self {
		Self {
			active,
			left: Vec::new(),
			is_uncopied: false,
		}
	}
}

impl From<ActiveRuntimeRecord> for SettledRuntime {
	fn from(record: ActiveRuntimeRecord) -> Self {
		Self {
			active: ActiveRuntime {
				service: record.service,
				term: record.term,
			},
			left: record.left.into_iter().map(|left| left.service).collect(),
			is_uncopied: record.uncopied,
		}
	}
}

/// The runtime keeping the records of one account's of a package, as the
/// account's devices reach it: the package's own, or the one the account moved
/// them to, which its space for the package names ([`ActiveRuntimeRecord`]).
///
/// A move is finished by whichever of the account's devices next asks
/// ([`settle`](Self::settle)), one stopped at any step going on from there, as
/// [`RuntimeStanding`] draws.
#[derive(Clone)]
pub struct AccountRuntime {
	/// The records service of the package's own.
	own: SmolStr,
	/// The runtime at a service, as the account.
	reach: Arc<dyn 'static + Send + Sync + Fn(&str) -> RecordsClient>,
	/// The account, `None` where the one runtime there is asks for none.
	#[cfg(feature = "atproto")]
	account: Option<Pds>,
	/// Where the account says which, or why they stay with that one.
	#[cfg(feature = "atproto")]
	space: Result<RuntimeSpace, SmolStr>,
}

impl core::fmt::Debug for AccountRuntime {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("AccountRuntime")
			.field("own", &self.own)
			.finish_non_exhaustive()
	}
}

/// An account's space for a package, where it says which runtime keeps its
/// records of it and where they are copied.
#[cfg(feature = "atproto")]
#[derive(Clone)]
struct RuntimeSpace {
	/// The account's repo there.
	repo: Pds,
	/// The copy.
	copy: RuntimeCopy,
	/// Whether the account's host answered that it has no such thing.
	is_lacking: Arc<AtomicBool>,
}

#[cfg(feature = "atproto")]
impl RuntimeSpace {
	/// The space `repo` is of.
	fn new(repo: Pds) -> Self {
		Self {
			copy: RuntimeCopy::new(repo.clone()),
			repo,
			is_lacking: default(),
		}
	}

	/// Whether the account's host is known to keep no spaces.
	fn is_lacking(&self) -> bool { self.is_lacking.load(Ordering::Relaxed) }
}

/// The one runtime `client` reaches, whose records never move.
impl From<RecordsClient> for AccountRuntime {
	fn from(client: RecordsClient) -> Self {
		Self {
			own: SmolStr::default(),
			reach: Arc::new(move |_| client.clone()),
			#[cfg(feature = "atproto")]
			account: None,
			#[cfg(feature = "atproto")]
			space: Err(Self::STAY.into()),
		}
	}
}

impl AccountRuntime {
	/// Why the records of a package no account published stay where they are.
	#[cfg(feature = "atproto")]
	const STAY: &'static str = "these records stay with the package's own \
	                            site: only a package an account published can \
	                            be served by another";

	/// Why the records of an account whose server gives the package no private
	/// space stay where they are.
	#[cfg(feature = "atproto")]
	const IMMOVABLE: &'static str = "your sign in gives this package no \
	                                 private space at your account's server, \
	                                 which may offer none, so these records \
	                                 are not copied there and cannot move to \
	                                 another site. This site and your devices \
	                                 keep them as before";

	/// `service` as a user knows it, the host it is at.
	#[cfg(feature = "atproto")]
	fn name_of(service: &str) -> SmolStr {
		RecordsClient::host_of(service).unwrap_or_else(|| service.into())
	}

	/// The package's own runtime, the first.
	pub fn own(&self) -> ActiveRuntime {
		ActiveRuntime {
			service: self.own.clone(),
			term: ActiveRuntimeRecord::FIRST,
		}
	}

	/// The account, `None` where nothing says whose the records are.
	pub(super) fn did(&self) -> Option<&Did> {
		cfg_if! {
			if #[cfg(feature = "atproto")] {
				self.account.as_ref().map(Pds::did)
			} else {
				None
			}
		}
	}

	/// The runtime the account says keeps the records, the package's own for one
	/// whose host has nowhere to say it.
	pub(super) async fn said(&self) -> Result<ActiveRuntime> {
		if self.immovable().is_some() {
			return self.own().xok();
		}
		match self.named().await {
			// that host answered so only now
			Err(_) if self.immovable().is_some() => self.own().xok(),
			named => named.map(|named| named.active),
		}
	}

	/// The runtime at `active`, as the account.
	pub fn client(&self, active: &ActiveRuntime) -> RecordsClient {
		(self.reach)(&active.service)
	}

	/// The runtime keeping the records now, a move another device began
	/// finished first.
	///
	/// ## Errors
	/// Errors where the account's PDS or a runtime the move is between cannot
	/// be reached, for the next to go on with.
	pub async fn settle(&self) -> Result<SettledRuntime> {
		self.settle_after(&self.own()).await
	}

	/// See [`settle`](Self::settle), by a device that last found `known`
	/// keeping them: one with a later term than the account's space says was
	/// moved to since that space was kept, its server having been brought back
	/// from before, so it is said there again.
	pub async fn settle_after(
		&self,
		known: &ActiveRuntime,
	) -> Result<SettledRuntime> {
		cfg_if! {
			if #[cfg(feature = "atproto")] {
				match &self.space {
					Ok(space) if !space.is_lacking() => {
						match self.settle_at(space, known).await {
							// none ever moved, as nothing could say so
							Err(_) if space.is_lacking() => SettledRuntime::from(self.own()).xok(),
							settled => settled,
						}
					}
					_ => SettledRuntime::from(self.own()).xok(),
				}
			} else {
				let _ = known;
				SettledRuntime::from(self.own()).xok()
			}
		}
	}
}

impl AccountRuntime {
	/// Ask `verb` of the runtime at `service`.
	pub(super) async fn manage(
		&self,
		service: &str,
		verb: RuntimeOp,
	) -> Result<RuntimeOpReply> {
		(self.reach)(service).manage_runtime(&verb).await
	}

	/// ## Errors
	/// Errors where there is no such `service`, whether or not this device may
	/// reach it.
	pub(super) async fn find(&self, service: &str) -> Result {
		cfg_if! {
			if #[cfg(feature = "atproto")] {
				self.space()?.repo.assert_service(service).await
			} else {
				let _ = service;
				OK
			}
		}
	}

	/// The runtime the account's space names, whatever has come of it.
	pub async fn named(&self) -> Result<SettledRuntime> {
		cfg_if! {
			if #[cfg(feature = "atproto")] {
				self.active().await.map(SettledRuntime::from)
			} else {
				SettledRuntime::from(self.own()).xok()
			}
		}
	}
}

#[cfg(feature = "atproto")]
impl AccountRuntime {
	/// How many steps a move takes at most, past which two runtimes are naming
	/// each other.
	const MOST_STEPS: usize = 16;
	/// The most parts of what a runtime changed late ([`late`](Self::late))
	/// read at once, the rest asked after once those are decided, so one
	/// answering without end holds no device up.
	#[cfg(feature = "atproto")]
	const MOST_LATE: usize = 32;
	/// The furthest past the term the account's space says a runtime's may be,
	/// the space having been brought back as it was before so many moves.
	#[cfg(feature = "atproto")]
	const MOST_TERMS: u64 = 1000;

	/// The runtime of `package` the account `pds` reaches, the package's own
	/// at the records service `own`. The records of a package no did names, ie
	/// one never published, stay with that one, and those of an account whose
	/// PDS keeps no private spaces.
	pub fn new(
		pds: Pds,
		package: &PackageAddress,
		own: impl Into<SmolStr>,
	) -> Self {
		let package = package.clone();
		let space = match pds.keeps_spaces() {
			false => Err(Self::IMMOVABLE.into()),
			true => UpstreamRecord::new(package.unpinned())
				.space_of(pds.did().clone())
				.and_then(|space| pds.space(space))
				.map(RuntimeSpace::new)
				.map_err(|_| Self::STAY.into()),
		};
		Self {
			own: own.into(),
			account: Some(pds.clone()),
			reach: Arc::new(move |service| {
				let client = RecordsClient::through(pds.clone(), service);
				// one no did names is kept by its own runtime alone
				client.clone().of_package(&package).unwrap_or(client)
			}),
			space,
		}
	}

	/// This, each runtime reached by `reach`.
	pub fn with_reach(
		mut self,
		reach: impl 'static + Send + Sync + Fn(&str) -> RecordsClient,
	) -> Self {
		self.reach = Arc::new(reach);
		self
	}

	fn space(&self) -> Result<&RuntimeSpace> {
		match (&self.space, self.immovable()) {
			(Ok(space), None) => space.xok(),
			(_, stays) => bevybail!("{}", stays.unwrap_or_default()),
		}
	}

	/// Why the records can neither move nor be copied, `None` where they can
	/// as far as anything asked of the account's host has shown.
	pub fn immovable(&self) -> Option<SmolStr> {
		match &self.space {
			Ok(space) => space.is_lacking().then(|| Self::IMMOVABLE.into()),
			Err(stays) => stays.clone().xsome(),
		}
	}

	/// Whether the account's sign in lets the runtime at `service` be asked
	/// where the records are kept.
	pub fn is_granted(&self, service: &str) -> bool {
		self.account.as_ref().is_some_and(|account| {
			account
				.proxies_call(service, RecordsClient::MANAGE_RUNTIME.as_str())
		})
	}

	/// Which runtime the account says keeps them, the package's own where it
	/// says nothing.
	pub async fn active(&self) -> Result<ActiveRuntimeRecord> {
		self.read(self.space()?).await.map(|(record, _)| record)
	}

	/// Copy what the runtime at `active` keeps and is not yet at the account's
	/// PDS, so another may go on from there ([`RuntimeCopy`]), answering the
	/// place the copy has come to, `None` where another of their devices is
	/// copying it, they have moved or the user wants none.
	///
	/// A runtime that came back with less than the copy holds takes that in
	/// first, so what is replaced is never the only one there is.
	///
	/// ## Errors
	/// Errors where either cannot be reached, what was copied kept, and where
	/// the runtime has no room for what the copy alone holds.
	pub async fn copy(&self, active: &ActiveRuntime) -> Result<Option<u64>> {
		let space = self.space()?;
		let (record, _) = self.read(space).await?;
		if record.uncopied {
			// whatever one that stopped halfway left
			space.copy.clear().await?;
			return None.xok();
		}
		if !active.is_kept_to(&record) {
			return None.xok();
		}
		let reply = self.manage(&active.service, RuntimeOp::Describe).await?;
		if !Self::is_kept(&reply.standing, active.term) {
			return None.xok();
		}
		let chain = self
			.recover(space, active, &reply)
			.await?
			.filter(|chain| !chain.is_worn(reply.bytes));
		let written = space
			.copy
			.write(active.term, chain, |place| {
				self.part(&active.service, place, |standing| {
					Self::is_kept(standing, active.term)
				})
			})
			.await;
		let place = match written {
			Err(err) if RecordConflict::of(&err).is_some() => {
				return None.xok();
			}
			written => written?,
		};
		// one they moved from since is what the next begins with
		let (record, _) = self.read(space).await?;
		if record.uncopied {
			space.copy.clear().await?;
			return None.xok();
		}
		if !active.is_kept_to(&record) {
			return None.xok();
		}
		space.copy.tidy(active.term, &record.left).await?;
		Some(place).xok()
	}

	/// Have the records copied to the account's PDS from here on, or no more
	/// and what was copied removed. The runtime keeping them has back whatever
	/// the copy alone holds first.
	///
	/// ## Errors
	/// Errors where the one keeping them or the account's space cannot be
	/// reached, and where one left without being asked may have changed some
	/// only the copy says.
	pub async fn set_copied(&self, is_copied: bool) -> Result {
		let space = self.space()?;
		for _ in 0..Self::MOST_STEPS {
			let active = self.settle().await?.active;
			let (record, precondition) = self.read(space).await?;
			if !active.is_kept_to(&record) {
				continue;
			}
			if !is_copied {
				if let Some(left) = record.left.first() {
					bevybail!(
						"`{}` has yet to say what it changed after these \
						 records left it, and the copy may be all that says: \
						 decide on that first",
						Self::name_of(&left.service)
					);
				}
				let reply =
					self.manage(&active.service, RuntimeOp::Describe).await?;
				if !Self::is_kept(&reply.standing, active.term) {
					continue;
				}
				self.recover(space, &active, &reply).await?;
			}
			let next = ActiveRuntimeRecord {
				uncopied: !is_copied,
				..record.clone()
			};
			if record != next && !self.write(space, next, precondition).await? {
				continue;
			}
			// one being made meanwhile removes itself
			return match is_copied {
				true => OK,
				false => space.copy.clear().await,
			};
		}
		bevybail!("these records are being moved by another device at once")
	}

	/// Whether a runtime of `standing` keeps the records under `term`, so what
	/// it answers is all there is of them.
	fn is_kept(standing: &RuntimeStanding, term: u64) -> bool {
		standing.is_keeping() && standing.holds(term)
	}

	/// Tell the runtime at `active`, which answered `reply`, what its copies
	/// hold and it no longer does, answering the last of them where it still
	/// had everything, for the next copy to go on from.
	///
	/// ## Errors
	/// Errors where it has no room for that.
	async fn recover(
		&self,
		space: &RuntimeSpace,
		active: &ActiveRuntime,
		reply: &RuntimeOpReply,
	) -> Result<Option<CopyChain>> {
		let mut chains = space.copy.last_of(active.term).await?;
		// one of records erased since is replaced
		chains.retain(|chain| !reply.erased.contains(&chain.line()));
		let mut is_told = true;
		for chain in &chains {
			let is_held = reply.lines.iter().any(|line| {
				line.id == chain.line()
					&& line.end.unwrap_or(reply.place) >= chain.place()
			});
			if !is_held {
				self.take_copy(space, active, chain).await?;
				is_told = false;
			}
		}
		chains.last().filter(|_| is_told).cloned().xok()
	}

	/// Tell the runtime at `active` what `chain`, a copy of it, holds and it
	/// no longer does.
	async fn take_copy(
		&self,
		space: &RuntimeSpace,
		active: &ActiveRuntime,
		chain: &CopyChain,
	) -> Result {
		let mut held = LateChanges::default();
		for part in chain.parts() {
			let part = space.copy.read(part).await?;
			held.add(&part);
		}
		for (record, outcome) in self.take(active, held).await? {
			match outcome {
				ChangeOutcome::Full(room) => bevybail!(
					"`{}` lost some of these records, and has room for {room} \
					 more bytes, too few to take `{}/{}` back from the copy",
					Self::name_of(&active.service),
					record.collection,
					record.key
				),
				ChangeOutcome::Held(reason) => bevybail!(
					"`{}` lost some of these records and takes none back from \
					 the copy for now: {reason}",
					Self::name_of(&active.service)
				),
				// the package no longer keeps such a record anywhere
				ChangeOutcome::Refused(reason) => warn!(
					"`{}/{}` of a copy is not taken back: {reason}",
					record.collection, record.key
				),
				ChangeOutcome::Made | ChangeOutcome::Overtaken => {}
			}
		}
		OK
	}

	/// Merge `held` into what the runtime at `active` keeps, answering what
	/// became of each.
	async fn take(
		&self,
		active: &ActiveRuntime,
		held: LateChanges,
	) -> Result<Vec<(RuntimeRecord, ChangeOutcome)>> {
		let LateChanges { lines, records } = held.last_of_each();
		let mut taken = Vec::with_capacity(records.len());
		for records in RuntimeRecord::batches(records)? {
			let outcomes = self
				.manage(&active.service, RuntimeOp::Take {
					term: active.term,
					lines: lines.clone(),
					records: records.clone(),
				})
				.await?
				.outcomes;
			if outcomes.len() != records.len() {
				bevybail!("the runtime answered for only some of the changes");
			}
			taken.extend(records.into_iter().zip(outcomes));
		}
		taken.xok()
	}

	/// Erase every record of the account's: at the runtime keeping them, at
	/// each known to have kept them before, and the copies at the account's
	/// PDS, where nothing else changes. Its devices remove theirs as they next
	/// ask ([`RuntimeRecords::erase`]). Answers the records service of each
	/// runtime that could not be told, asked again by the next call.
	///
	/// ## Errors
	/// Errors where the one keeping them or the account's space cannot be
	/// reached, some of them then being erased already.
	pub async fn erase(&self) -> Result<Vec<SmolStr>> {
		let active = self.settle().await?.active;
		let Ok(space) = self.space() else {
			// it has no other, and nothing is copied
			self.manage(&active.service, RuntimeOp::Erase).await?;
			return Vec::new().xok();
		};
		let (record, _) = self.read(space).await?;
		// what is copied first, so nothing takes it back from there
		space.copy.clear().await?;
		self.manage(&active.service, RuntimeOp::Erase).await?;
		let mut before = record
			.left
			.iter()
			.map(|left| left.service.clone())
			.chain(record.former.clone())
			.filter(|service| *service != active.service)
			.collect::<Vec<_>>();
		before.sort();
		before.dedup();
		let mut unreached = Vec::new();
		for service in before {
			match self.manage(&service, RuntimeOp::Erase).await {
				Err(err) if ServiceUngranted::of(&err).is_some() => {
					return Err(err);
				}
				Err(err) => {
					debug!("`{service}` was not told to erase: {err}");
					unreached.push(service);
				}
				Ok(_) => {}
			}
		}
		// what those changed late went with the rest
		self.late().await?;
		// so one begun from a copy knows they were erased
		self.copy(&active).await?;
		unreached.xok()
	}

	/// Move the records to the runtime at `service`: the account's space names
	/// it, the one keeping them takes no more changes, and it takes them. One
	/// that was to take them and never did is given up for it.
	///
	/// ## Errors
	/// Errors with a [`RuntimeUnreached`] where the one keeping them does not
	/// answer, where the next cannot be reached or has no room for them, and
	/// where what the next changed as it was left is still to be decided.
	pub async fn move_to(&self, service: &str) -> Result<SettledRuntime> {
		let space = self.space()?;
		space.repo.assert_service(service).await?;
		for _ in 0..Self::MOST_STEPS {
			let (record, precondition) = self.read(space).await?;
			if record.service == service && record.next.is_none() {
				return match self.settle_at(space, &self.own()).await {
					Err(err) if ServiceUngranted::of(&err).is_none() => {
						Err(self.source_unreached(space, &record, err).await?)
					}
					settled => settled,
				};
			}
			let left = self.left_but(space, &record, service).await?;
			let holder =
				match self.manage(&record.service, RuntimeOp::Describe).await {
					Ok(holder) => holder,
					Err(err) if ServiceUngranted::of(&err).is_some() => {
						return Err(err);
					}
					Err(err) => {
						return Err(self
							.unreached(space, &record, &record.service, err)
							.await?
							.into());
					}
				};
			let is_there = holder.standing.holds(record.term);
			let next = if is_there {
				self.free(service, &record, holder.bytes).await?;
				match record.service == service {
					// back to the one that has stopped, or a move given up
					true if holder.standing.is_keeping() => {
						ActiveRuntimeRecord {
							next: None,
							..record.clone()
						}
					}
					true => record.next(service),
					false => ActiveRuntimeRecord {
						next: Some(service.into()),
						..record.clone()
					},
				}
			} else {
				// one that kept them and lost them since left a copy
				let kept = self.kept(space, &record).await?;
				let bytes = match record.taken_from().filter(|_| kept.is_none())
				{
					Some(source) => {
						match self.manage(source, RuntimeOp::Describe).await {
							Ok(held) => held.bytes,
							Err(err) => {
								return Err(self
									.source_unreached(space, &record, err)
									.await?);
							}
						}
					}
					None => 0,
				};
				self.free(service, &record, bytes).await?;
				let given_up = self
					.manage(&record.service, RuntimeOp::Forgo(record.term))
					.await?
					.standing;
				if given_up.state == RuntimeState::Open {
					// another device was faster, so it is moved from
					continue;
				}
				match kept {
					Some(chain) => record
						.next(service)
						.begun_from(Some(chain.id()), chain.place()),
					None => record.instead(service),
				}
			};
			let next = ActiveRuntimeRecord { left, ..next };
			if self.write(space, next, precondition).await? {
				return self.settle_at(space, &self.own()).await;
			}
		}
		// it says it keeps them under no term it was asked to, so they are
		// moved without it
		let (record, _) = self.read(space).await?;
		Err(self
			.unreached(
				space,
				&record,
				&record.service,
				bevyhow!("it answers, and does not let them go"),
			)
			.await?
			.into())
	}

	/// `err`, or that the runtime `record` takes the records from does not
	/// answer, where that is why.
	async fn source_unreached(
		&self,
		space: &RuntimeSpace,
		record: &ActiveRuntimeRecord,
		err: BevyError,
	) -> Result<BevyError> {
		let Some(source) = record
			.taken_from()
			.filter(|source| **source != record.service)
		else {
			return err.xok();
		};
		// one that answers and cannot say what it keeps is as good as gone
		let asked = async {
			self.manage(source, RuntimeOp::Describe).await?;
			self.manage(source, RuntimeOp::Read(0)).await
		};
		match asked.await {
			Err(gone) if ServiceUngranted::of(&gone).is_some() => gone,
			Err(gone) => {
				self.unreached(space, record, source, gone).await?.into()
			}
			Ok(_) => err,
		}
		.xok()
	}

	/// What says that the runtime at `service`, which `record` names, does not
	/// answer, for `err`.
	async fn unreached(
		&self,
		space: &RuntimeSpace,
		record: &ActiveRuntimeRecord,
		service: &SmolStr,
		err: BevyError,
	) -> Result<RuntimeUnreached> {
		RuntimeUnreached {
			host: RecordsClient::host_of(service)
				.unwrap_or_else(|| service.clone()),
			reason: err.to_string().trim().into(),
			copied: space
				.copy
				.latest(record.term)
				.await?
				.and_then(|chain| chain.parts().last().cloned())
				.map(|part| part.created_at),
		}
		.xok()
	}

	/// Move the records to the runtime at `service` from the last copy of them
	/// at the account's PDS, for where [`move_to`](Self::move_to) says the one
	/// keeping them does not answer. What only the devices know is told to the
	/// next as they sync, and what the former changed since is kept apart
	/// ([`late`](Self::late)).
	///
	/// ## Errors
	/// Errors where the next or the account's space cannot be reached, and
	/// where what the next changed as it was left is still to be decided.
	pub async fn move_from_copy(
		&self,
		service: &str,
	) -> Result<SettledRuntime> {
		let space = self.space()?;
		space.repo.assert_service(service).await?;
		let (record, precondition) = self.read(space).await?;
		// one that answers and never took them is given up, and any other may
		// have changed some since
		let standing = self
			.manage(&record.service, RuntimeOp::Describe)
			.await
			.ok()
			.map(|reply| reply.standing);
		let is_given_up = standing
			.as_ref()
			.is_some_and(|standing| !standing.holds(record.term));
		if record.service == service && !is_given_up {
			return self.settle_at(space, &self.own()).await;
		}
		let mut left = self.left_but(space, &record, service).await?;
		self.free(service, &record, 0).await?;
		let after = match is_given_up {
			true => {
				self.manage(&record.service, RuntimeOp::Forgo(record.term))
					.await?;
				ActiveRuntimeRecord {
					source: None,
					..record.instead(service)
				}
			}
			false => record.next(service),
		};
		let chain = space.copy.latest(record.term).await?;
		// one that was to take them, and may have, was to take them from one
		// that has more than any copy made before it
		let is_copied = chain
			.as_ref()
			.is_some_and(|chain| chain.term() == record.term);
		let before = match record.taken_from().filter(|_| !is_copied) {
			Some(source) => self
				.manage(source, RuntimeOp::Describe)
				.await
				.ok()
				.filter(|held| {
					held.standing.state
						== RuntimeState::Closed { is_whole: true }
				})
				.map(|held| (source.clone(), held.place)),
			None => None,
		};
		let next = match (before, chain) {
			(Some((source, place)), _) => ActiveRuntimeRecord {
				source: Some(source),
				..after.begun_from(None, place)
			},
			(None, Some(chain)) => {
				after.begun_from(Some(chain.id()), chain.place())
			}
			(None, None) => after.begun_from(None, 0),
		};
		if !is_given_up {
			left.push(LeftRuntime {
				service: record.service.clone(),
				term: record.term,
				place: next.begun_from.unwrap_or_default(),
			});
		}
		let next = ActiveRuntimeRecord { left, ..next };
		if !self.write(space, next, precondition).await? {
			bevybail!(
				"these records are being moved by another device at once"
			);
		}
		self.settle_at(space, &self.own()).await
	}

	/// The last whole copy the runtime `record` names made as that.
	async fn kept(
		&self,
		space: &RuntimeSpace,
		record: &ActiveRuntimeRecord,
	) -> Result<Option<CopyChain>> {
		space
			.copy
			.latest(record.term)
			.await?
			.filter(|chain| chain.term() == record.term)
			.xok()
	}

	/// Each runtime `record` says was left but the one at `service`, which is
	/// to keep the records again.
	///
	/// ## Errors
	/// Errors where that one changed some after it was left that are still to
	/// be taken or declined.
	async fn left_but(
		&self,
		space: &RuntimeSpace,
		record: &ActiveRuntimeRecord,
		service: &str,
	) -> Result<Vec<LeftRuntime>> {
		let (asked, left) = record
			.left
			.iter()
			.cloned()
			.partition::<Vec<_>, _>(|left| left.service == service);
		for left in asked {
			let late = self.late_of(space, record, &left).await?;
			let host = Self::name_of(service);
			if !late.changes.records.is_empty() {
				bevybail!(
					"`{host}` changed some of these records after they left \
					 it, to be taken or declined first"
				);
			}
			if !late.is_finished {
				bevybail!(
					"`{host}` has yet to say what it changed after these \
					 records left it, so they cannot go back there until it \
					 answers"
				);
			}
		}
		left.xok()
	}

	/// What each runtime left without being asked changed past the copy the
	/// next began from ([`move_from_copy`](Self::move_from_copy)): as it says
	/// where it can be reached, else as it last copied it. One that says it
	/// changed nothing is asked no more.
	///
	/// ## Errors
	/// Errors where the account's space cannot be reached, and with a
	/// [`ServiceUngranted`] where the sign in lets such a runtime be asked by
	/// nobody.
	pub async fn late(&self) -> Result<Vec<LateRuntime>> {
		let space = self.space()?;
		let (record, _) = self.read(space).await?;
		let mut late = Vec::new();
		for left in &record.left {
			late.push(self.late_of(space, &record, left).await?);
		}
		let (late, quiet) = late
			.into_iter()
			.partition::<Vec<_>, _>(|late| !late.changes.records.is_empty());
		self.finish_late(&quiet).await?;
		late.xok()
	}

	/// See [`late`](Self::late), of `left` where the account's space says
	/// `record`.
	async fn late_of(
		&self,
		space: &RuntimeSpace,
		record: &ActiveRuntimeRecord,
		left: &LeftRuntime,
	) -> Result<LateRuntime> {
		let (there, is_finished) = match self.late_there(record, left).await {
			// one that has less than it was left with lost what it changed
			Ok(None) => (None, true),
			Ok(Some((changes, place, is_whole))) => {
				(Some((changes, place)), is_whole)
			}
			Err(err) if ServiceUngranted::of(&err).is_some() => {
				return Err(err);
			}
			Err(_) => (None, false),
		};
		let (mut changes, place) = match there {
			Some(there) => there,
			None => {
				let mut changes = LateChanges::default();
				let mut place = left.place;
				let chains = space.copy.last_of(left.term).await?;
				for part in chains.iter().flat_map(CopyChain::parts) {
					if part.place > left.place {
						changes.add(&space.copy.read(part).await?);
						place = place.max(part.place);
					}
				}
				(changes, place)
			}
		};
		changes
			.records
			.retain(|record| record.place.seq > left.place);
		LateRuntime {
			left: left.clone(),
			place,
			is_finished,
			changes: changes.last_of_each(),
		}
		.xok()
	}

	/// The changes of the runtime `left` past the place it was left at, the
	/// place they come to and whether those are all, that one closed first
	/// where it never heard of the move. `None` where it has come to no such
	/// place, having lost what it kept.
	async fn late_there(
		&self,
		record: &ActiveRuntimeRecord,
		left: &LeftRuntime,
	) -> Result<Option<(LateChanges, u64, bool)>> {
		let service = left.service.as_str();
		let RuntimeOpReply {
			standing, place, ..
		} = self.manage(service, RuntimeOp::Describe).await?;
		if standing.is_keeping() && standing.term < record.term {
			self.manage(service, RuntimeOp::Close(standing.term))
				.await?;
		}
		if place < left.place {
			return Ok(None);
		}
		let mut changes = LateChanges::default();
		let mut place = left.place;
		for _ in 0..Self::MOST_LATE {
			let part = self.part(service, place, |_| true).await?;
			place = part.place();
			changes.add(&part);
			if part.is_whole() {
				return Some((changes, place, true)).xok();
			}
		}
		Some((changes, place, false)).xok()
	}

	/// Merge what was kept apart ([`late`](Self::late)) into what the runtime
	/// keeps now, each change once however a device told of it already,
	/// answering what became of each. What a runtime changed is asked about
	/// again until all of it is there or the user leaves the rest
	/// ([`finish_late`](Self::finish_late)).
	///
	/// ## Errors
	/// Errors where the runtime keeping them or the account's space cannot be
	/// reached.
	pub async fn take_late(
		&self,
	) -> Result<Vec<(RuntimeRecord, ChangeOutcome)>> {
		let active = self.settle().await?.active;
		let mut outcomes = Vec::new();
		for late in self.late().await? {
			let taken = self.take(&active, late.changes.clone()).await?;
			if taken
				.iter()
				.all(|(_, outcome)| *outcome == ChangeOutcome::Made)
			{
				self.finish_late(&[late]).await?;
			}
			outcomes.extend(taken);
		}
		outcomes.xok()
	}

	/// Ask no more about `late` ([`late`](Self::late)), taken or declined: a
	/// runtime with nothing more to come is done with, and any other asked
	/// again for what comes after.
	pub async fn finish_late(&self, late: &[LateRuntime]) -> Result {
		if late.is_empty() {
			return OK;
		}
		let space = self.space()?;
		for _ in 0..Self::MOST_STEPS {
			let (record, precondition) = self.read(space).await?;
			let mut next = record.clone();
			next.left.retain_mut(|left| {
				let decided = late.iter().find(|late| {
					(&late.left.service, late.left.term)
						== (&left.service, left.term)
				});
				if let Some(late) = decided {
					left.place = left.place.max(late.place);
				}
				!decided.is_some_and(|late| late.is_finished)
			});
			if next == record || self.write(space, next, precondition).await? {
				return OK;
			}
		}
		bevybail!("these records are being moved by another device at once")
	}

	/// The record as it is, and what a write of it rests on.
	async fn read(
		&self,
		space: &RuntimeSpace,
	) -> Result<(ActiveRuntimeRecord, Precondition)> {
		let rkey = ActiveRuntimeRecord::rkey();
		let held = space.repo.get::<ActiveRuntimeRecord>(&rkey).await;
		if held.as_ref().is_err_and(Pds::is_spaceless) {
			space.is_lacking.store(true, Ordering::Relaxed);
		}
		match held? {
			Some(entry) => (entry.value, Precondition::Matches(entry.cid)),
			None => (
				ActiveRuntimeRecord::new(self.own.clone()),
				Precondition::Absent,
			),
		}
		.xok()
	}

	/// Keep `record`, `false` where another device wrote it since.
	async fn write(
		&self,
		space: &RuntimeSpace,
		record: ActiveRuntimeRecord,
		precondition: Precondition,
	) -> Result<bool> {
		if precondition == Precondition::Absent {
			space.repo.create_space().await?;
		}
		let written = space
			.repo
			.put_if(
				&Rkeyed::new(ActiveRuntimeRecord::rkey(), record),
				precondition,
			)
			.await;
		match written {
			Err(err) if RecordConflict::of(&err).is_some() => false,
			written => {
				written?;
				true
			}
		}
		.xok()
	}

	/// What the runtime at `service` keeps after `place`.
	///
	/// ## Errors
	/// Errors where it is none `is_asked` was to be of, ie one that lost them
	/// since, whose part would say there were no more.
	async fn part(
		&self,
		service: &str,
		place: u64,
		is_asked: impl Fn(&RuntimeStanding) -> bool,
	) -> Result<RuntimePart> {
		let reply = self.manage(service, RuntimeOp::Read(place)).await?;
		if !is_asked(&reply.standing) {
			return Err(RuntimeElsewhere {
				standing: reply.standing,
			}
			.into());
		}
		let part = reply
			.part
			.ok_or_else(|| bevyhow!("`{service}` answered no records"))?;
		let is_onward = match part.is_whole() {
			true => part.place() >= place,
			false => part.place() > place,
		};
		if part.after() != place || !is_onward {
			bevybail!(
				"`{service}` was asked for what followed {place}, and answered \
				 from {} to {}",
				part.after(),
				part.place()
			);
		}
		part.xok()
	}

	/// Make the runtime at `service` ready to take `bytes` of records from the
	/// one `record` names: where it kept them before that one, never having
	/// heard of the move, it closes.
	///
	/// ## Errors
	/// Errors where it has no room for them, where its terms have it take none
	/// now ([`HostStanding::takes`]), and where it keeps some for the account
	/// that nothing here knows of.
	async fn free(
		&self,
		service: &str,
		record: &ActiveRuntimeRecord,
		bytes: u64,
	) -> Result {
		if service == record.service {
			return OK;
		}
		let next = self.manage(service, RuntimeOp::Describe).await?;
		if let Some(host) = &next.host {
			host.takes(service)?;
		}
		if bytes > next.limit {
			bevybail!(
				"these records take {bytes} bytes, and `{}` keeps at most {} \
				 for an account",
				Self::name_of(service),
				next.limit
			);
		}
		if next.standing.state != RuntimeState::Open {
			return OK;
		}
		if record.former.as_deref() != Some(service)
			|| next.standing.term >= record.term
		{
			bevybail!(
				"`{}` already keeps records of yours for this package, which \
				 these would replace",
				Self::name_of(service)
			);
		}
		self.manage(service, RuntimeOp::Close(next.standing.term))
			.await?;
		OK
	}

	/// See [`settle`](Self::settle).
	async fn settle_at(
		&self,
		space: &RuntimeSpace,
		known: &ActiveRuntime,
	) -> Result<SettledRuntime> {
		for _ in 0..Self::MOST_STEPS {
			let (record, precondition) = self.read(space).await?;
			if record.term < known.term {
				let next = ActiveRuntimeRecord {
					term: known.term,
					former: Some(record.service)
						.filter(|former| *former != known.service),
					uncopied: record.uncopied,
					..ActiveRuntimeRecord::new(known.service.clone())
				};
				self.write(space, next, precondition).await?;
				continue;
			}
			let holder =
				self.manage(&record.service, RuntimeOp::Describe).await?;
			let RuntimeStanding { term, state } = holder.standing.clone();
			let is_there = holder.standing.holds(record.term);
			let active = ActiveRuntime {
				service: record.service.clone(),
				term: record.term,
			};
			if is_there && let Some(next) = &record.next {
				if holder.standing.is_keeping() {
					// what it lost goes along
					self.recover(space, &active, &holder).await?;
				}
				self.manage(&record.service, RuntimeOp::Close(record.term))
					.await?;
				// or another device wrote as much, or another next
				self.write(space, record.next(next.clone()), precondition)
					.await?;
				continue;
			}
			match state {
				RuntimeState::Open | RuntimeState::Empty if is_there => {
					return SettledRuntime::from(record).xok();
				}
				RuntimeState::Open if term < record.term => {
					self.manage(&record.service, RuntimeOp::Close(term))
						.await?;
				}
				RuntimeState::Open | RuntimeState::Closed { .. }
					if term > record.term.saturating_add(Self::MOST_TERMS) =>
				{
					return Err(self
						.unreached(
							space,
							&record,
							&record.service,
							bevyhow!("it numbers its term past any it had"),
						)
						.await?
						.into());
				}
				// the account's space was brought back as it was before
				RuntimeState::Open | RuntimeState::Closed { .. }
					if term > record.term =>
				{
					let next = ActiveRuntimeRecord {
						term,
						next: None,
						..record
					};
					self.write(space, next, precondition).await?;
				}
				// it stopped and nothing says for which, so it goes on
				RuntimeState::Closed { is_whole } if term == record.term => {
					let next = match is_whole {
						true => record.next(record.service.clone()),
						false => record.instead(record.service.clone()),
					};
					self.write(space, next, precondition).await?;
				}
				state => {
					self.carry(space, &record, precondition, state).await?
				}
			}
		}
		bevybail!("these records move without end")
	}

	/// Bring the records to the runtime `record` names, whose standing is
	/// `state`, and open it.
	async fn carry(
		&self,
		space: &RuntimeSpace,
		record: &ActiveRuntimeRecord,
		precondition: Precondition,
		state: RuntimeState,
	) -> Result {
		let service = record.service.as_str();
		// what the source sends from its start, or goes on with
		let begun = |source: &SmolStr| match &state {
			RuntimeState::Loading {
				source: held,
				parts,
				place,
				is_whole,
			} if held == source => (*parts, *place, *is_whole),
			_ => (0, 0, false),
		};
		let load = async |source: &SmolStr, index: u32, part: RuntimePart| {
			let standing = self
				.manage(service, RuntimeOp::Load {
					term: record.term,
					source: source.clone(),
					index,
					part,
				})
				.await?
				.standing;
			match standing.state {
				RuntimeState::Loading {
					parts,
					place,
					is_whole,
					..
				} => (parts, place, is_whole),
				// another device was faster
				_ => (u32::MAX, u64::MAX, true),
			}
			.xok::<BevyError>()
		};
		// one it made itself, having kept them and lost them since
		let kept = self.kept(space, record).await?;
		let chain = match (&kept, record.chain, record.begun_from) {
			(Some(_), ..) => kept.clone(),
			(None, Some(id), Some(copied)) => {
				let chains = space.copy.chains().await?;
				let named = chains
					.into_iter()
					.find(|chain| chain.id() == id)
					.and_then(|chain| chain.up_to(copied));
				if named.is_none() {
					// it was replaced as this was written
					return self.recopy(space, record, precondition).await;
				}
				named
			}
			_ => None,
		};
		if let Some(chain) = &chain {
			let source = SmolStr::from(chain.id().to_string());
			let (parts, ..) = begun(&source);
			for part in chain.parts().iter().skip(parts as usize) {
				let content = space.copy.read(part).await?;
				load(&source, part.part, content).await?;
			}
		} else if let Some(source) = record.taken_from() {
			let held = self.manage(source, RuntimeOp::Describe).await?;
			if held.standing.state != (RuntimeState::Closed { is_whole: true })
			{
				// it lost them, so the copy has more, and what a device has
				// told it since is asked for as of one left
				let left = LeftRuntime {
					service: source.clone(),
					term: held.standing.term,
					place: 0,
				};
				let mut record = record.clone();
				if held.standing.state == RuntimeState::Open {
					record.left.push(left);
				}
				return self.recopy(space, &record, precondition).await;
			}
		}
		if let Some(source) = record
			.taken_from()
			.filter(|source| chain.is_none() && *source != service)
		{
			let (mut parts, mut place, mut is_whole) = begun(source);
			while !is_whole {
				if parts as usize >= RuntimePart::MOST {
					bevybail!("`{source}` tells of its records without end");
				}
				let part = self
					.part(source, place, |standing| {
						standing.state
							== RuntimeState::Closed { is_whole: true }
					})
					.await?;
				(parts, place, is_whole) = load(source, parts, part).await?;
			}
		}
		// said before it is so, since one opened twice was wiped between, and
		// is asked for what it told a device of
		if !record.opened {
			let next = ActiveRuntimeRecord {
				opened: true,
				..record.clone()
			};
			if !self.write(space, next, precondition).await? {
				return OK;
			}
		}
		self.manage(service, RuntimeOp::Open {
			term: record.term,
			is_copy: kept.is_some()
				|| record.begun_from.is_some()
				|| record.opened,
			is_partial: chain.is_none() && record.taken_from().is_none(),
		})
		.await?;
		OK
	}
}

#[cfg(feature = "atproto")]
impl AccountRuntime {
	/// Say that what `record` names begins with the last copy there is, what
	/// it was to begin with being gone.
	async fn recopy(
		&self,
		space: &RuntimeSpace,
		record: &ActiveRuntimeRecord,
		precondition: Precondition,
	) -> Result {
		let chain = space.copy.latest(record.term - 1).await?;
		let next = ActiveRuntimeRecord {
			source: None,
			..record.clone().begun_from(
				chain.as_ref().map(CopyChain::id),
				chain.as_ref().map_or(0, CopyChain::place),
			)
		};
		self.write(space, next, precondition).await.map(|_| ())
	}
}

#[cfg(feature = "atproto")]
impl ActiveRuntime {
	/// Whether `record` says this one keeps the records, with no move away
	/// asked for.
	fn is_kept_to(&self, record: &ActiveRuntimeRecord) -> bool {
		self.service == record.service
			&& self.term == record.term
			&& record.next.is_none()
	}
}

impl LateChanges {
	/// Add what `part` holds, read after every part before it.
	#[cfg(feature = "atproto")]
	fn add(&mut self, part: &RuntimePart) {
		self.lines = part.lines().clone();
		self.records.extend(part.records().cloned());
	}

	/// These, each record as it was last.
	#[cfg(feature = "atproto")]
	fn last_of_each(self) -> Self {
		let mut last = HashMap::<(Nsid, Rkey), RuntimeRecord>::default();
		for record in self.records {
			last.insert(
				(record.collection.clone(), record.key.clone()),
				record,
			);
		}
		let mut records = last.into_values().collect::<Vec<_>>();
		records.sort_by_key(|record| record.place.seq);
		Self {
			lines: self.lines,
			records,
		}
	}
}

/// The runtime of an account no PDS of which this build reaches, whose records
/// stay where they are.
#[cfg(not(feature = "atproto"))]
impl AccountRuntime {
	/// Why.
	const STAY: &'static str = "these records stay where they are, since this \
	                            runtime was built without `atproto`, which \
	                            asks the account where that is";

	/// Why the records can neither move nor be copied.
	pub fn immovable(&self) -> Option<SmolStr> { Some(Self::STAY.into()) }

	/// Nothing, no PDS being reached.
	pub async fn copy(&self, _active: &ActiveRuntime) -> Result<Option<u64>> {
		None.xok()
	}

	/// ## Errors
	/// Errors always, no PDS being reached to hold a copy.
	pub async fn set_copied(&self, _is_copied: bool) -> Result {
		bevybail!("{}", Self::STAY)
	}

	/// Erase every record of the account's at the one runtime it has
	/// ([`RuntimeRecords::erase`]).
	pub async fn erase(&self) -> Result<Vec<SmolStr>> {
		self.client(&self.own())
			.manage_runtime(&RuntimeOp::Erase)
			.await?;
		Vec::new().xok()
	}

	/// ## Errors
	/// Errors always, no PDS being reached to say where they went.
	pub async fn move_to(&self, _service: &str) -> Result<SettledRuntime> {
		bevybail!("{}", Self::STAY)
	}

	/// ## Errors
	/// Errors always, no PDS being reached to hold a copy.
	pub async fn move_from_copy(
		&self,
		_service: &str,
	) -> Result<SettledRuntime> {
		bevybail!("{}", Self::STAY)
	}

	/// None, nothing having moved.
	pub async fn late(&self) -> Result<Vec<LateRuntime>> { Vec::new().xok() }

	/// None, nothing having moved.
	pub async fn take_late(
		&self,
	) -> Result<Vec<(RuntimeRecord, ChangeOutcome)>> {
		Vec::new().xok()
	}

	/// Nothing, nothing having moved.
	pub async fn finish_late(&self, _late: &[LateRuntime]) -> Result { OK }

	/// Nobody, no PDS being reached.
	pub fn is_granted(&self, _service: &str) -> bool { false }
}

#[cfg(all(test, feature = "atproto"))]
mod test {
	use super::*;
	use core::sync::atomic::AtomicBool;
	use core::sync::atomic::AtomicU32;
	use core::sync::atomic::Ordering;
	use std::sync::Mutex;

	const NOTE: Nsid = nsid!("org.beet.beetmania.note");
	const FIRST: &str = "did:web:todos.example#beet_records";
	const SECOND: &str = "did:web:shed.example#beet_records";
	const THIRD: &str = "did:web:barn.example#beet_records";

	/// Two providers' runtimes of one package, for one account.
	#[derive(Clone)]
	struct Providers {
		runtimes: Arc<Mutex<Vec<(SmolStr, RuntimeRecords)>>>,
		pds: Pds,
		/// The services no longer reached.
		gone: Arc<Mutex<Vec<SmolStr>>>,
		/// How many calls of the moving are left until one is lost, and
		/// whether that one was made.
		until_lost: Arc<AtomicU32>,
		is_made: bool,
		/// Whether the next sync is never heard.
		unsynced: Arc<AtomicBool>,
	}

	/// Notes, each counting its visits.
	fn collections() -> Collections {
		let field = |name: &str, schema: ValueSchema| {
			NamedFieldSchema::new(name, schema).with_on_missing(OnMissing::Zero)
		};
		let mut decl = CollectionDecl::table(
			NOTE,
			RecordKeyKind::Any,
			ValueSchema::Struct(StructSchema {
				fields: vec![
					field("title", ValueSchema::String(default())),
					field("visits", ValueSchema::I64(default())),
				],
				..default()
			}),
		);
		decl.owner = Owner::User;
		decl.kept = RecordsKept::Runtime;
		let nobody = || Some(vec![Grantee::Nobody]);
		decl.grants.fields.insert("visits".into(), FieldGrants {
			set: None,
			increment: nobody(),
			decrement: nobody(),
		});
		Collections(vec![decl])
	}

	fn tables() -> TableStore { TableStore::new(InMemoryTableStore::new()) }

	impl Providers {
		fn new() -> Self {
			Self {
				runtimes: Arc::new(Mutex::new(
					[FIRST, SECOND, THIRD]
						.map(|service| {
							(
								service.into(),
								RuntimeRecords::new(tables(), &collections()),
							)
						})
						.to_vec(),
				)),
				pds: Pds::temp(),
				gone: default(),
				until_lost: Arc::new(AtomicU32::new(u32::MAX)),
				is_made: false,
				unsynced: default(),
			}
		}

		/// These, the call after `calls` of the moving lost, once made where
		/// `is_made`.
		fn losing(mut self, calls: u32, is_made: bool) -> Self {
			self.until_lost = Arc::new(AtomicU32::new(calls));
			self.is_made = is_made;
			self
		}

		fn package() -> PackageAddress {
			PackageAddress::parse("@did:web:garden.example/todos").unwrap()
		}

		fn records(&self, service: &str) -> RuntimeRecords {
			self.runtimes
				.lock()
				.unwrap()
				.iter()
				.find(|(name, _)| name == service)
				.unwrap()
				.1
				.clone()
		}

		/// The runtime at `service` is made what `change` makes of it.
		fn change(
			&self,
			service: &str,
			change: impl Fn(RuntimeRecords) -> RuntimeRecords,
		) {
			for (name, records) in self.runtimes.lock().unwrap().iter_mut() {
				if name == service {
					*records = change(records.clone());
				}
			}
		}

		/// The runtime at `service` loses everything.
		fn wipe(&self, service: &str) {
			self.change(service, |_| {
				RuntimeRecords::new(tables(), &collections())
			});
		}

		fn vanish(&self, service: &str) {
			self.gone.lock().unwrap().push(service.into());
		}
		fn return_all(&self) { self.gone.lock().unwrap().clear(); }

		async fn answer(
			&self,
			service: &SmolStr,
			request: Request,
		) -> Result<Response> {
			if self.gone.lock().unwrap().contains(service) {
				bevybail!("`{service}` is not there");
			}
			let method = request.url().path().last().unwrap().to_string();
			let bytes = request.into_parts().1.into_bytes().await?;
			let records = self.records(service);
			if method == RecordsClient::SYNC_RECORDS.as_str() {
				if self.unsynced.swap(false, Ordering::SeqCst) {
					bevybail!("the sync was never heard");
				}
				return records
					.sync(MediaType::Json.deserialize(&bytes)?)
					.await?
					.xmap(|reply| Response::with_json(&reply));
			}
			let is_lost = self
				.until_lost
				.try_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
					left.checked_sub(1)
				})
				.is_err();
			if is_lost {
				self.until_lost.store(u32::MAX, Ordering::SeqCst);
			}
			if is_lost && !self.is_made {
				bevybail!("the call was never made");
			}
			let reply =
				records.manage(MediaType::Json.deserialize(&bytes)?).await?;
			if is_lost {
				bevybail!("the answer was lost");
			}
			Response::with_json(&reply)
		}

		fn runtime(&self) -> AccountRuntime {
			let providers = self.clone();
			AccountRuntime::new(self.pds.clone(), &Self::package(), FIRST)
				.with_reach(move |service| {
					let (providers, service) =
						(providers.clone(), SmolStr::from(service));
					RecordsClient::new(service.clone(), move |request| {
						let (providers, service) =
							(providers.clone(), service.clone());
						Box::pin(async move {
							providers.answer(&service, request).await
						})
					})
				})
		}

		fn device(&self) -> Device {
			Device(
				Records::user(tables())
					.with_collections(&collections())
					.with_runtime(self.runtime()),
				self.runtime(),
			)
		}

		async fn copy(&self, service: &str, term: u64) -> u64 {
			self.runtime()
				.copy(&ActiveRuntime {
					service: service.into(),
					term,
				})
				.await
				.unwrap()
				.unwrap()
		}

		/// Every note the runtime at `service` keeps, by key.
		async fn held(&self, service: &str) -> Vec<(String, Value)> {
			self.records(service)
				.store()
				.scan_all(NOTE.as_str(), default())
				.await
				.unwrap()
				.into_iter()
				.map(|row| {
					let key = Rkey::parse(row.key().as_str()).unwrap();
					let value = RuntimeRecords::value_of(&key, row).unwrap();
					(key.to_string(), value)
				})
				.collect()
		}
	}

	struct Device(Records, AccountRuntime);

	impl Device {
		fn runtime(&self) -> AccountRuntime { self.1.clone() }
		async fn set(&self, key: &str, title: &str) {
			self.change(key, RecordOp::Set {
				value: value!({ "title": title }),
			})
			.await;
		}
		async fn visit(&self, key: &str) {
			self.change(key, RecordOp::increment("visits")).await;
		}
		async fn change(&self, key: &str, op: RecordOp) {
			let id = RecordId::named(NOTE, Rkey::parse(key).unwrap());
			self.0.change(&id, vec![op]).await.unwrap();
		}
		async fn remove(&self, key: &str) {
			self.change(key, RecordOp::Delete).await;
		}
		async fn sync(&self) { self.0.sync_runtime().await.unwrap(); }
		async fn held(&self, key: &str) -> Option<Value> {
			let id = RecordId::named(NOTE, Rkey::parse(key).unwrap());
			self.0.stored(&id).await.unwrap()
		}
	}

	fn note(title: &str, visits: i64) -> Value {
		value!({ "title": title, "visits": visits })
	}

	/// Two devices of an account whose first runtime keeps two notes and
	/// removed another, everything synced.
	async fn begun(providers: &Providers) -> [Device; 2] {
		let devices = [providers.device(), providers.device()];
		let [laptop, phone] = &devices;
		laptop.set("plant", "plant").await;
		laptop.set("weed", "weed").await;
		laptop.sync().await;
		phone.sync().await;
		phone.visit("plant").await;
		phone.remove("weed").await;
		phone.set("water", "water").await;
		phone.sync().await;
		laptop.sync().await;
		devices
	}

	/// Everything goes to the next runtime, the one before takes no more, and
	/// a device which did not move them follows as it next syncs.
	#[beet_core::test]
	async fn a_move_takes_everything() {
		let providers = Providers::new();
		let [laptop, phone] = begun(&providers).await;
		// changed on a device that has yet to hear of the move
		phone.visit("plant").await;
		laptop
			.runtime()
			.move_to(SECOND)
			.await
			.unwrap()
			.active
			.xpect_eq(ActiveRuntime {
				service: SECOND.into(),
				term: 2,
			});
		phone.sync().await;
		laptop.sync().await;
		providers.held(SECOND).await.xpect_eq(vec![
			("plant".into(), note("plant", 2)),
			("water".into(), note("water", 0)),
		]);
		laptop
			.held("plant")
			.await
			.unwrap()
			.xpect_eq(note("plant", 2));
		providers.held(FIRST).await[0]
			.1
			.clone()
			.xpect_eq(note("plant", 1));
		// and back, the runtime they left taking them as they are now
		laptop
			.runtime()
			.move_to(FIRST)
			.await
			.unwrap()
			.active
			.term
			.xpect_eq(3);
		phone.sync().await;
		phone.visit("plant").await;
		phone.sync().await;
		providers.held(FIRST).await[0]
			.1
			.clone()
			.xpect_eq(note("plant", 3));
	}

	/// A move stopped at any call, before it was made or after, is finished by
	/// another device, with everything there once.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn a_move_stopped_anywhere_is_finished() {
		for is_made in [false, true] {
			for calls in 0..14 {
				let providers = Providers::new();
				let [_, phone] = begun(&providers).await;
				providers
					.clone()
					.losing(calls, is_made)
					.runtime()
					.move_to(SECOND)
					.await
					.ok();
				phone.visit("plant").await;
				phone.sync().await;
				let active =
					phone.runtime().settle().await.unwrap().active.service;
				providers.held(&active).await.xpect_eq(vec![
					("plant".into(), note("plant", 2)),
					("water".into(), note("water", 0)),
				]);
			}
		}
	}

	/// An account whose server was brought back from before a move goes on with
	/// the runtime they moved to, whichever device asks first, nothing changed
	/// there since lost.
	#[beet_core::test]
	async fn a_server_brought_back_loses_no_move() {
		for is_new_first in [false, true] {
			let providers = Providers::new();
			let [laptop, phone] = begun(&providers).await;
			let settle = async |device: &Device| {
				device.0.runtime_sync().unwrap().settle().await.unwrap()
			};
			laptop.runtime().move_to(SECOND).await.unwrap();
			laptop.sync().await;
			settle(&phone).await.service.xpect_eq(SECOND);
			phone.sync().await;
			laptop.visit("plant").await;
			laptop.sync().await;
			phone.sync().await;
			let space = providers.runtime().space().unwrap().repo.clone();
			space
				.delete_record(
					&ActiveRuntimeRecord::COLLECTION,
					&ActiveRuntimeRecord::rkey(),
				)
				.await
				.unwrap();

			let tablet = providers.device();
			let devices = match is_new_first {
				false => [&laptop, &phone, &tablet],
				true => [&tablet, &phone, &laptop],
			};
			let mut found = Vec::new();
			for device in devices.into_iter().chain(devices) {
				found.push(settle(device).await);
				device.visit("plant").await;
				device.sync().await;
			}
			found.dedup();
			found.len().xpect_eq(1);
			(found[0].service == SECOND).xpect_eq(!is_new_first);
			for device in devices {
				device.sync().await;
				device
					.held("plant")
					.await
					.unwrap()
					.xpect_eq(note("plant", 8));
			}
		}
	}

	/// A runtime that vanished is followed by another from the copy at the
	/// account's PDS, the devices telling it what came after, each change
	/// counted once.
	#[beet_core::test]
	async fn a_vanished_runtime_is_followed() {
		let providers = Providers::new();
		let [laptop, phone] = begun(&providers).await;
		providers.copy(FIRST, 1).await;
		laptop.visit("plant").await;
		laptop.set("weed", "weed again").await;
		laptop.sync().await;
		phone.visit("water").await;
		providers.vanish(FIRST);
		phone.0.sync_runtime().await.unwrap_err();
		// asked first, so none is left for a copy while it answers
		let refused = phone.runtime().move_to(SECOND).await.unwrap_err();
		RuntimeUnreached::of(&refused).unwrap().xtap(|unreached| {
			unreached.host.as_str().xpect_eq("todos.example");
			unreached.copied.xpect_some();
		});
		phone
			.runtime()
			.move_from_copy(SECOND)
			.await
			.unwrap()
			.active
			.term
			.xpect_eq(2);
		for device in [&phone, &laptop, &phone] {
			device.sync().await;
		}
		providers.held(SECOND).await.xpect_eq(vec![
			("plant".into(), note("plant", 2)),
			("water".into(), note("water", 1)),
			("weed".into(), note("weed again", 0)),
		]);
		phone
			.held("weed")
			.await
			.unwrap()
			.xpect_eq(note("weed again", 0));
		phone.runtime().late().await.unwrap().xpect_empty();
	}

	/// What a runtime left by force changes meanwhile is kept apart, and
	/// taken or declined as the user says.
	#[beet_core::test]
	async fn late_changes_are_taken_or_left() {
		for is_taken in [true, false] {
			let providers = Providers::new();
			let [laptop, phone] = begun(&providers).await;
			let runtime = phone.runtime();
			providers.copy(FIRST, 1).await;
			providers.vanish(FIRST);
			runtime.move_from_copy(SECOND).await.unwrap();
			phone.visit("plant").await;
			phone.sync().await;
			// reached still by a device that never heard
			providers.return_all();
			laptop.visit("plant").await;
			laptop.set("weed", "late").await;
			laptop.sync().await;
			let late = runtime.late().await.unwrap();
			late[0]
				.changes
				.records
				.iter()
				.map(|record| record.key.to_string())
				.collect::<Vec<_>>()
				.xpect_eq(vec!["plant", "weed"]);
			// it keeps no more, and takes them back only once these are decided
			laptop.visit("water").await;
			runtime.move_from_copy(FIRST).await.unwrap_err();
			runtime
				.move_to(FIRST)
				.await
				.unwrap_err()
				.to_string()
				.xpect_contains("to be taken or declined first");
			// one to another takes the question along, asked again once that
			// runtime answers
			providers.vanish(FIRST);
			runtime.move_to(THIRD).await.unwrap();
			runtime.late().await.unwrap().xpect_empty();
			runtime.take_late().await.unwrap().xpect_empty();
			providers.return_all();
			let late = runtime.late().await.unwrap();
			match is_taken {
				true => {
					runtime.take_late().await.unwrap().len().xpect_eq(2);
				}
				false => runtime.finish_late(&late).await.unwrap(),
			}
			runtime.late().await.unwrap().xpect_empty();
			runtime.active().await.unwrap().left.xpect_empty();
			laptop.sync().await;
			phone.sync().await;
			// the device that made them tells of them itself
			for (key, value) in [
				("plant", note("plant", 3)),
				("weed", note("late", 0)),
				("water", note("water", 1)),
			] {
				phone.held(key).await.unwrap().xpect_eq(value);
			}
		}
	}

	/// A runtime left by force that lost its records since is moved back to
	/// like any other.
	#[beet_core::test]
	async fn a_runtime_left_and_wiped_is_moved_back_to() {
		let providers = Providers::new();
		let [laptop, phone] = begun(&providers).await;
		let runtime = phone.runtime();
		providers.copy(FIRST, 1).await;
		providers.vanish(FIRST);
		runtime.move_from_copy(SECOND).await.unwrap();
		phone.sync().await;
		providers.wipe(FIRST);
		providers.return_all();
		runtime.move_to(FIRST).await.unwrap();
		phone.visit("plant").await;
		for device in [&phone, &laptop] {
			device.sync().await;
			device.held("plant").await.xpect_eq(Some(note("plant", 2)));
		}
		let active = runtime.active().await.unwrap();
		active.left.xpect_empty();
		active.service.as_str().xpect_eq(FIRST);
	}

	/// A runtime saying it keeps the records under a term nobody gave it holds
	/// nobody: they are moved without it, as from one that does not answer.
	#[beet_core::test]
	async fn a_runtime_letting_nobody_go_is_left() {
		let providers = Providers::new();
		let [_, phone] = begun(&providers).await;
		providers.copy(FIRST, 1).await;
		for term in [2, 1 << 50] {
			providers.wipe(FIRST);
			providers
				.records(FIRST)
				.manage(RuntimeOp::Open {
					term,
					is_copy: false,
					is_partial: true,
				})
				.await
				.unwrap();
		}
		let runtime = phone.runtime();
		runtime
			.move_to(SECOND)
			.await
			.unwrap_err()
			.xmap(|err| RuntimeUnreached::of(&err).is_some())
			.xpect_true();
		runtime.move_from_copy(SECOND).await.unwrap();
		phone.sync().await;
		providers.held(SECOND).await.len().xpect_eq(2);
	}

	/// A removal made late is asked about on a device that never held what was
	/// removed, before and after it hears of the records.
	#[beet_core::test]
	async fn a_late_removal_is_asked_about_on_a_new_device() {
		let providers = Providers::new();
		let [laptop, phone] = begun(&providers).await;
		providers.copy(FIRST, 1).await;
		providers.vanish(FIRST);
		phone.runtime().move_from_copy(SECOND).await.unwrap();
		providers.return_all();
		laptop.remove("water").await;
		laptop.sync().await;
		let tablet = providers.device();
		for _ in 0..2 {
			let late = tablet.0.runtime_sync().unwrap().late().await.unwrap();
			late.len().xpect_eq(1);
			late[0].key.as_str().xpect_eq("water");
			late[0].stored().unwrap().is_none().xpect_true();
			tablet.sync().await;
		}
	}

	/// More changed late than is read at once is asked about in turns, none of
	/// it holding a device up.
	#[beet_core::test(timeout_ms = 120_000)]
	async fn late_changes_are_read_in_turns() {
		let providers = Providers::new();
		let [laptop, phone] = begun(&providers).await;
		let runtime = phone.runtime();
		providers.copy(FIRST, 1).await;
		providers.vanish(FIRST);
		runtime.move_from_copy(SECOND).await.unwrap();
		providers.return_all();
		let long = "a".repeat(600 * 1024);
		let count = AccountRuntime::MOST_LATE + 3;
		for number in 0..count {
			laptop.set(&format!("late-{number}"), &long).await;
			laptop.sync().await;
		}
		let mut taken = 0;
		for is_last in [false, true] {
			let late = runtime.late().await.unwrap();
			late[0].is_finished.xpect_eq(is_last);
			taken += late[0].changes.records.len();
			runtime.finish_late(&late).await.unwrap();
		}
		taken.xpect_eq(count);
		runtime.late().await.unwrap().xpect_empty();
		runtime.active().await.unwrap().left.xpect_empty();
	}

	/// A copy goes on from its last part, costs nothing where nothing
	/// changed, and is begun again once too much of it is no longer so.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn a_copy_grows_and_is_begun_again() {
		let providers = Providers::new();
		let device = providers.device();
		let long = "a".repeat(100_000);
		for index in 0..8 {
			device.set(&format!("note{index}"), &long).await;
		}
		device.sync().await;
		let copy = providers.runtime().space().unwrap().copy.clone();
		let place = providers.copy(FIRST, 1).await;
		let first = copy.chains().await.unwrap();
		first.len().xpect_eq(1);
		first[0].parts().len().xpect_greater_than(1);
		providers.copy(FIRST, 1).await.xpect_eq(place);
		copy.chains().await.unwrap().xpect_eq(first.clone());
		device.set("note0", &long).await;
		device.visit("note1").await;
		device.sync().await;
		providers.copy(FIRST, 1).await.xpect_greater_than(place);
		let grown = copy.chains().await.unwrap();
		grown.len().xpect_eq(1);
		grown[0].parts().len().xpect_eq(first[0].parts().len() + 1);
		for index in 0..8 {
			device.visit(&format!("note{index}")).await;
		}
		device.sync().await;
		providers.copy(FIRST, 1).await;
		// too much of it is no longer so, which the next copy finds
		device.visit("note0").await;
		device.sync().await;
		providers.copy(FIRST, 1).await;
		let again = copy.chains().await.unwrap();
		again.len().xpect_eq(1);
		again[0]
			.parts()
			.first()
			.unwrap()
			.chain
			.xpect_not_eq(first[0].parts()[0].chain);
	}

	/// A user wanting no copy has none, whichever device or runtime would make
	/// one, through a move too, what the copy alone had going back first.
	#[beet_core::test]
	async fn a_user_wants_no_copy() {
		let providers = Providers::new();
		let [laptop, phone] = begun(&providers).await;
		let runtime = laptop.runtime();
		let copy = runtime.space().unwrap().copy.clone();
		providers.copy(FIRST, 1).await;
		copy.chains().await.unwrap().len().xpect_eq(1);
		runtime.set_copied(false).await.unwrap();
		copy.chains().await.unwrap().xpect_empty();
		runtime.named().await.unwrap().is_uncopied.xpect_true();
		let first = ActiveRuntime {
			service: FIRST.into(),
			term: 1,
		};
		phone.runtime().copy(&first).await.unwrap().xpect_none();

		let moved = runtime.move_to(SECOND).await.unwrap();
		moved.is_uncopied.xpect_true();
		phone.sync().await;
		runtime.copy(&moved.active).await.unwrap().xpect_none();
		copy.chains().await.unwrap().xpect_empty();
		providers.held(SECOND).await.len().xpect_eq(2);
		runtime.set_copied(true).await.unwrap();
		providers.copy(SECOND, 2).await;
		copy.chains().await.unwrap().len().xpect_eq(1);
	}

	/// The first runtime keeping one note of `size` characters and another.
	async fn with_long(providers: &Providers, size: usize) -> Device {
		let device = providers.device();
		device.set("plant", "plant").await;
		device.sync().await;
		device.set("long", &"a".repeat(size)).await;
		device.sync().await;
		device
	}

	/// A part ending exactly where the records do is followed by one of none,
	/// which ends the move and a copy alike.
	#[beet_core::test]
	async fn the_last_record_may_fill_a_part() {
		for is_copied in [false, true] {
			let providers = Providers::new();
			let device = with_long(&providers, 600_000).await;
			let runtime = device.runtime();
			match is_copied {
				false => runtime.move_to(SECOND).await.unwrap(),
				true => {
					providers.copy(FIRST, 1).await;
					providers.vanish(FIRST);
					runtime.move_from_copy(SECOND).await.unwrap()
				}
			}
			.active
			.term
			.xpect_eq(2);
			providers.held(SECOND).await.len().xpect_eq(2);
		}
	}

	/// One with no room for the records is refused before the one keeping
	/// them stops, and one keeping others of the account's is not cleared.
	#[beet_core::test]
	async fn moves_only_where_there_is_room() {
		let providers = Providers::new();
		let device = with_long(&providers, 5_000).await;
		let runtime = device.runtime();
		providers.change(SECOND, |records| records.with_limit(2_000));
		runtime
			.move_to(SECOND)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("keeps at most 2000");
		providers
			.records(FIRST)
			.standing()
			.await
			.unwrap()
			.state
			.xpect_eq(RuntimeState::Open);
		// another device keeps some there, this package's own runtime to it
		let other = Records::user(tables())
			.with_collections(&collections())
			.with_runtime(runtime.client(&ActiveRuntime {
				service: THIRD.into(),
				term: 1,
			}));
		let id = RecordId::named(NOTE, Rkey::parse("shed").unwrap());
		let ops = vec![RecordOp::Set {
			value: value!({ "title": "shed" }),
		}];
		other.change(&id, ops).await.unwrap();
		other.sync_runtime().await.unwrap();
		runtime
			.move_to(THIRD)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("already keeps records of yours");
		device.visit("plant").await;
		device.sync().await;
		providers.held(FIRST).await.len().xpect_eq(2);
	}

	/// A move that cannot finish is given up for another, or for the runtime
	/// that still holds everything, and nothing is lost by it.
	#[beet_core::test]
	async fn a_move_is_given_up_for_another() {
		for service in [FIRST, THIRD] {
			let providers = Providers::new();
			let [laptop, phone] = begun(&providers).await;
			let runtime = laptop.runtime();
			// stopped once the next is named and has begun to take them
			providers
				.clone()
				.losing(6, false)
				.runtime()
				.move_to(SECOND)
				.await
				.unwrap_err();
			runtime
				.active()
				.await
				.unwrap()
				.service
				.as_str()
				.xpect_eq(SECOND);
			phone.visit("plant").await;
			runtime.move_to(service).await.unwrap().active.xpect_eq(
				ActiveRuntime {
					service: service.into(),
					term: 3,
				},
			);
			phone.sync().await;
			providers.held(service).await.xpect_eq(vec![
				("plant".into(), note("plant", 2)),
				("water".into(), note("water", 0)),
			]);
		}
	}

	/// The runtime the records were to come from vanishing midway, they come
	/// from the copy, to the one they were to go to or another.
	#[beet_core::test]
	async fn a_source_may_vanish_midway() {
		for service in [SECOND, THIRD] {
			let providers = Providers::new();
			let [laptop, phone] = begun(&providers).await;
			let runtime = laptop.runtime();
			providers.copy(FIRST, 1).await;
			providers
				.clone()
				.losing(6, false)
				.runtime()
				.move_to(SECOND)
				.await
				.unwrap_err();
			providers.vanish(FIRST);
			phone.visit("plant").await;
			let refused = runtime.move_to(service).await.unwrap_err();
			RuntimeUnreached::of(&refused)
				.unwrap()
				.host
				.as_str()
				.xpect_eq("todos.example");
			runtime
				.move_from_copy(service)
				.await
				.unwrap()
				.active
				.service
				.as_str()
				.xpect_eq(service);
			phone.sync().await;
			laptop.sync().await;
			providers.held(service).await.xpect_eq(vec![
				("plant".into(), note("plant", 2)),
				("water".into(), note("water", 0)),
			]);
		}
	}

	/// A runtime that lost everything takes it back from the copy before that
	/// is replaced, whichever device copies next, and after a move it is
	/// loaded with it again.
	#[beet_core::test]
	async fn a_wiped_runtime_takes_the_copy_back() {
		let providers = Providers::new();
		begun(&providers).await;
		providers.copy(FIRST, 1).await;
		providers.wipe(FIRST);
		// a device that knows none of it
		let tablet = providers.device();
		tablet.set("tablet", "tablet").await;
		tablet.sync().await;
		providers.copy(FIRST, 1).await;
		let everything = vec![
			("plant".into(), note("plant", 1)),
			("tablet".into(), note("tablet", 0)),
			("water".into(), note("water", 0)),
		];
		providers.held(FIRST).await.xpect_eq(everything.clone());
		tablet.sync().await;
		tablet
			.held("plant")
			.await
			.unwrap()
			.xpect_eq(note("plant", 1));

		tablet.runtime().move_to(SECOND).await.unwrap();
		tablet.visit("tablet").await;
		tablet.sync().await;
		providers.copy(SECOND, 2).await;
		providers.wipe(SECOND);
		providers.device().sync().await;
		providers.held(SECOND).await.xpect_eq(vec![
			everything[0].clone(),
			("tablet".into(), note("tablet", 1)),
			everything[2].clone(),
		]);
	}

	/// Two devices copying at once leave a whole copy, however they meet.
	#[beet_core::test]
	async fn two_copies_at_once_leave_one() {
		let providers = Providers::new();
		with_long(&providers, 600_000).await;
		let runtimes = [providers.runtime(), providers.runtime()];
		let first = ActiveRuntime {
			service: FIRST.into(),
			term: 1,
		};
		async_ext::try_join_all(runtimes.iter().map(|runtime| {
			let first = &first;
			async move { runtime.copy(first).await }
		}))
		.await
		.unwrap();
		let copy = providers.runtime().space().unwrap().copy.clone();
		let place = providers.copy(FIRST, 1).await;
		let whole = copy.latest(1).await.unwrap().unwrap();
		whole.place().xpect_eq(place);
		copy.chains().await.unwrap().len().xpect_eq(1);
	}

	/// A runtime that lost everything takes it back from its copy before it is
	/// moved from, though the device moving it knows none of it, whether it
	/// was the first or one moved to.
	#[beet_core::test]
	async fn a_move_from_a_wiped_runtime_takes_the_copy() {
		for is_first in [true, false] {
			let providers = Providers::new();
			let [laptop, _] = begun(&providers).await;
			let (service, next, term) = match is_first {
				true => (FIRST, SECOND, 1),
				false => (SECOND, THIRD, 2),
			};
			if !is_first {
				laptop.runtime().move_to(SECOND).await.unwrap();
				laptop.visit("water").await;
				laptop.sync().await;
			}
			providers.copy(service, term).await;
			let held = providers.held(service).await;
			held.len().xpect_eq(2);
			providers.wipe(service);
			let tablet = providers.device();
			tablet
				.runtime()
				.move_to(next)
				.await
				.unwrap()
				.active
				.service
				.as_str()
				.xpect_eq(next);
			providers.held(next).await.xpect_eq(held.clone());
			tablet.sync().await;
			providers.copy(next, term + 1).await;
			laptop.sync().await;
			providers.held(next).await.xpect_eq(held);
		}
	}

	/// A runtime wiped before any copy was made of it goes on from what it
	/// first took, in a line of its own, so a device ahead of that tells it
	/// the rest though another changed something first.
	#[beet_core::test]
	async fn a_runtime_wiped_before_its_copy_is_told_the_rest() {
		let providers = Providers::new();
		let [laptop, phone] = begun(&providers).await;
		laptop.runtime().move_to(SECOND).await.unwrap();
		for device in [&phone, &laptop] {
			device.sync().await;
		}
		laptop.visit("plant").await;
		laptop.sync().await;
		providers.wipe(SECOND);
		for title in ["one", "two", "three"] {
			phone.set("water", title).await;
			phone.sync().await;
		}
		laptop.sync().await;
		phone.sync().await;
		for device in [&laptop, &phone] {
			device
				.held("plant")
				.await
				.unwrap()
				.xpect_eq(note("plant", 2));
			device
				.held("water")
				.await
				.unwrap()
				.xpect_eq(note("three", 0));
		}
	}

	/// A runtime stopped with nothing to say for which goes on, as do records
	/// it was to take and never did: a move given up midway leaves nothing for
	/// a person to mend.
	#[beet_core::test]
	async fn a_stopped_runtime_goes_on() {
		let providers = Providers::new();
		let [laptop, phone] = begun(&providers).await;
		providers.records(FIRST).close(1).await.unwrap();
		phone.visit("plant").await;
		phone.sync().await;
		let active = laptop.runtime().settle().await.unwrap().active;
		(active.service.as_str(), active.term).xpect_eq((FIRST, 2));

		// named, begun and then told to forgo them, the device doing so gone
		providers
			.clone()
			.losing(6, false)
			.runtime()
			.move_to(SECOND)
			.await
			.unwrap_err();
		let term = laptop.runtime().active().await.unwrap().term;
		providers.records(SECOND).forgo(term).await.unwrap();
		phone.visit("plant").await;
		phone.sync().await;
		laptop.sync().await;
		laptop
			.held("plant")
			.await
			.unwrap()
			.xpect_eq(note("plant", 3));
	}

	/// The runtime records are read from losing them midway, what came is kept
	/// and the devices tell the rest, no copy having been made.
	#[beet_core::test]
	async fn a_source_wiped_midway_is_no_end() {
		let providers = Providers::new();
		let device = with_long(&providers, 600_000).await;
		providers
			.clone()
			.losing(6, false)
			.runtime()
			.move_to(SECOND)
			.await
			.unwrap_err();
		providers.wipe(FIRST);
		device.sync().await;
		device
			.runtime()
			.settle()
			.await
			.unwrap()
			.active
			.service
			.as_str()
			.xpect_eq(SECOND);
		device.sync().await;
		providers.held(SECOND).await.len().xpect_eq(2);
	}

	/// What the account erases is gone from the runtime, the one before it, the
	/// copy and each device, one that was off when it was erased among them:
	/// what that never sent alone is kept.
	#[beet_core::test]
	async fn erased_records_are_gone_everywhere() {
		let providers = Providers::new();
		let [laptop, phone] = begun(&providers).await;
		laptop.runtime().move_to(SECOND).await.unwrap();
		laptop.sync().await;
		phone.sync().await;
		providers.copy(SECOND, 2).await;
		// off from here, with one changed and one it alone knows
		phone.visit("plant").await;
		phone.set("own", "own").await;

		laptop.0.runtime_sync().unwrap().erase().await.unwrap();
		laptop.held("plant").await.xpect_none();
		for service in [FIRST, SECOND] {
			providers.held(service).await.xpect_empty();
		}
		let runtime = providers.runtime();
		let copy = runtime.space().unwrap().copy.clone();
		let chains = copy.chains().await.unwrap();
		chains.len().xpect_eq(1);
		copy.read(&chains[0].parts()[0])
			.await
			.unwrap()
			.records()
			.count()
			.xpect_eq(0);

		// a runtime begun again from that copy knows as much
		providers.wipe(SECOND);
		phone.sync().await;
		for key in ["plant", "water"] {
			phone.held(key).await.xpect_none();
		}
		laptop.sync().await;
		laptop.held("own").await.unwrap().xpect_eq(note("own", 0));
		providers.held(SECOND).await.len().xpect_eq(1);

		// what comes after is kept as ever
		laptop.set("plant", "again").await;
		laptop.sync().await;
		phone.sync().await;
		phone
			.held("plant")
			.await
			.unwrap()
			.xpect_eq(note("again", 0));
	}

	/// Erasing stopped anywhere is asked for again and leaves nothing.
	#[beet_core::test]
	async fn erasing_stopped_anywhere_is_finished() {
		for is_made in [false, true] {
			for calls in 0..8 {
				let providers = Providers::new();
				let [laptop, phone] = begun(&providers).await;
				providers.copy(FIRST, 1).await;
				providers
					.clone()
					.losing(calls, is_made)
					.runtime()
					.erase()
					.await
					.ok();
				laptop.0.runtime_sync().unwrap().erase().await.unwrap();
				phone.sync().await;
				phone.held("plant").await.xpect_none();
				providers.held(FIRST).await.xpect_empty();
			}
		}
	}

	/// Records are not said to be erased where a runtime that lost them heard
	/// of none, since whichever device it next heard of them from would bring
	/// them back.
	#[beet_core::test]
	async fn erasing_what_a_runtime_lost_waits_for_it_to_know() {
		let providers = Providers::new();
		let [laptop, phone] = begun(&providers).await;
		providers.wipe(FIRST);
		providers.unsynced.store(true, Ordering::SeqCst);
		let laptop = laptop.0.runtime_sync().unwrap();
		laptop.erase().await.unwrap_err();
		laptop.erase().await.unwrap();
		phone.sync().await;
		phone.held("plant").await.xpect_none();
		providers.held(FIRST).await.xpect_empty();
	}

	/// A runtime that lost its records has back from the copy one its package
	/// would no longer take, as it was.
	#[beet_core::test]
	async fn a_copy_gives_back_what_its_fields_refuse_since() {
		let providers = Providers::new();
		begun(&providers).await;
		providers.copy(FIRST, 1).await;
		providers.change(FIRST, |_| {
			let mut collections = collections();
			let Some(ValueSchema::Struct(fields)) =
				&mut collections.0[0].fields
			else {
				panic!("the notes have fields");
			};
			fields.fields[0].schema = ValueSchema::I64(default());
			RuntimeRecords::new(tables(), &collections)
		});
		providers.copy(FIRST, 1).await;
		providers.held(FIRST).await.xpect_eq(vec![
			("plant".into(), note("plant", 1)),
			("water".into(), note("water", 0)),
		]);
	}

	/// A copy begun again and never finished is no reason to forget the whole
	/// one before it.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn an_unfinished_copy_replaces_none() {
		let providers = Providers::new();
		let device = with_long(&providers, 600_000).await;
		device.set("last", "last").await;
		device.sync().await;
		providers.copy(FIRST, 1).await;
		let runtime = providers.runtime();
		let copy = runtime.space().unwrap().copy.clone();
		let runtime = &runtime;
		copy.write(1, None, |place| async move {
			match place {
				0 => runtime.part(FIRST, place, |_| true).await,
				_ => bevybail!("the device was closed"),
			}
		})
		.await
		.unwrap_err();
		copy.chains().await.unwrap().len().xpect_eq(2);
		providers.wipe(FIRST);
		providers.copy(FIRST, 1).await;
		providers.held(FIRST).await.len().xpect_eq(3);
		copy.chains().await.unwrap().len().xpect_eq(1);
	}
}
