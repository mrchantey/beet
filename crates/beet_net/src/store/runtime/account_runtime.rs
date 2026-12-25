//! [`AccountRuntime`]: whichever runtime keeps an account's records of a
//! package, and their move to another.
use crate::prelude::*;
use alloc::sync::Arc;
#[cfg(feature = "atproto")]
use core::sync::atomic::AtomicBool;
#[cfg(feature = "atproto")]
use core::sync::atomic::Ordering;
use beet_core::prelude::*;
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
			space: Err(Self::STAY.into()),
		}
	}
}

impl AccountRuntime {
	/// Why the records of a package no account published stay where they are.
	#[cfg(feature = "atproto")]
	const STAY: &'static str = "these records stay with the package's own \
	                            runtime: only a package an account published \
	                            can have another";

	/// Why the records of an account whose host grants no private space stay
	/// where they are.
	#[cfg(feature = "atproto")]
	const NO_SPACE: &'static str = "your account's host gives this package no \
	                                private space, so these records are not \
	                                copied there and cannot move to another \
	                                runtime. The runtime and your devices keep \
	                                them as before";

	/// The package's own runtime, the first.
	pub fn own(&self) -> ActiveRuntime {
		ActiveRuntime {
			service: self.own.clone(),
			term: ActiveRuntimeRecord::FIRST,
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
	pub async fn settle(&self) -> Result<ActiveRuntime> {
		cfg_if! {
			if #[cfg(feature = "atproto")] {
				match &self.space {
					Ok(space) if !space.is_lacking() => {
						match self.settle_at(space).await {
							// none ever moved, as nothing could say so
							Err(_) if space.is_lacking() => self.own().xok(),
							settled => settled,
						}
					}
					_ => self.own().xok(),
				}
			} else {
				self.own().xok()
			}
		}
	}
}

#[cfg(feature = "atproto")]
impl AccountRuntime {
	/// How many steps a move takes at most, past which two runtimes are naming
	/// each other.
	const MOST_STEPS: usize = 16;

	/// The runtime of `package` the account `pds` reaches, the package's own
	/// at the records service `own`. The records of a package no did names, ie
	/// one never published, stay with that one, and those of an account whose
	/// PDS keeps no private spaces.
	pub fn new(
		pds: Pds,
		package: &PackageAddress,
		own: impl Into<SmolStr>,
	) -> Self {
		let space = match pds.keeps_spaces() {
			false => Err(Self::NO_SPACE.into()),
			true => UpstreamRecord::new(package.unpinned())
				.space_of(pds.did().clone())
				.and_then(|space| pds.space(space))
				.map(RuntimeSpace::new)
				.map_err(|_| Self::STAY.into()),
		};
		Self {
			own: own.into(),
			reach: Arc::new(move |service| {
				RecordsClient::through(pds.clone(), service)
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
		match (&self.space, self.stays()) {
			(Ok(space), None) => space.xok(),
			(_, stays) => bevybail!("{}", stays.unwrap_or_default()),
		}
	}

	/// Why the records can neither move nor be copied, `None` where they can
	/// as far as anything asked of the account's host has shown.
	pub fn stays(&self) -> Option<SmolStr> {
		match &self.space {
			Ok(space) => {
				space.is_lacking().then(|| Self::NO_SPACE.into())
			}
			Err(stays) => stays.clone().xsome(),
		}
	}

	/// Which runtime the account says keeps them, the package's own where it
	/// says nothing.
	pub async fn active(&self) -> Result<ActiveRuntimeRecord> {
		self.read(self.space()?).await.map(|(record, _)| record)
	}

	/// Copy what the runtime at `active` keeps and is not yet at the account's
	/// PDS, so another may go on from there ([`RuntimeCopy`]), answering the
	/// place the copy has come to, `None` where another of their devices is
	/// copying it.
	///
	/// ## Errors
	/// Errors where either cannot be reached, what was copied kept.
	pub async fn copy(&self, active: &ActiveRuntime) -> Result<Option<u64>> {
		let space = self.space()?;
		let written = space
			.copy
			.write(active.term, async |place| {
				let reply = self
					.manage(&active.service, RuntimeVerb::Read(place))
					.await?;
				match reply.part {
					Some(part) => (part, reply.bytes).xok(),
					None => bevybail!("`{}` answered no records", active.service),
				}
			})
			.await;
		let place = match written {
			Err(err) if RecordConflict::of(&err).is_some() => return None.xok(),
			written => written?,
		};
		// an earlier runtime's, unless what it changed late is undecided
		if active.term > ActiveRuntimeRecord::FIRST
			&& self.read(space).await?.0.copied.is_none()
		{
			space.copy.remove(|part| part.term < active.term).await?;
		}
		Some(place).xok()
	}

	/// Move the records to the runtime at `service`: the one keeping them takes
	/// no more changes, the next is named, and it takes them.
	///
	/// ## Errors
	/// Errors where either cannot be reached, for
	/// [`settle`](Self::settle) to go on with once it can, and where the
	/// records are already moving to another.
	pub async fn move_to(&self, service: &str) -> Result<ActiveRuntime> {
		let space = self.space()?;
		let active = self.settle_at(space).await?;
		if active.service == service {
			return active.xok();
		}
		self.free(service, &active).await?;
		let standing = self
			.manage(&active.service, RuntimeVerb::Close {
				term: active.term,
				next: service.into(),
			})
			.await?
			.standing;
		if let RuntimeState::Closed { next: Some(next) } = &standing.state
			&& next != service
		{
			bevybail!("these records are already moving to `{next}`");
		}
		self.settle_at(space).await
	}

	/// Move the records to the runtime at `service` from the copy the one
	/// keeping them last made at the account's PDS, for one that cannot be
	/// reached. What only the devices know is told to the next as they sync,
	/// and what the former changed since is kept apart
	/// ([`late`](Self::late)).
	///
	/// ## Errors
	/// Errors where the next or the account's space cannot be reached, and
	/// where what an earlier such move kept apart is still to be decided.
	pub async fn move_from_copy(&self, service: &str) -> Result<ActiveRuntime> {
		let space = self.space()?;
		let (record, precondition) = self.read(space).await?;
		if record.copied.is_some() && !self.late().await?.is_empty() {
			bevybail!(
				"an earlier move kept changes apart, to be taken or left first"
			);
		}
		let active = ActiveRuntime {
			service: record.service.clone(),
			term: record.term,
		};
		let standing =
			self.manage(service, RuntimeVerb::Standing).await?.standing;
		if service == record.service && standing.state == RuntimeState::Open {
			return self.settle_at(space).await;
		}
		self.free(service, &active).await?;
		let place = space
			.copy
			.latest(record.term)
			.await?
			.map_or(0, |chain| chain.place());
		self.write(space, record.next(service).copied(place), precondition)
			.await?;
		self.settle_at(space).await
	}

	/// What the runtime before this one changed past the copy this one began
	/// from ([`move_from_copy`](Self::move_from_copy)): as that runtime says
	/// where it can be reached, else as it last copied it.
	///
	/// ## Errors
	/// Errors where the account's space cannot be reached.
	pub async fn late(&self) -> Result<Vec<RuntimeRecord>> {
		let space = self.space()?;
		let (record, _) = self.read(space).await?;
		let (Some(copied), Some(former)) = (record.copied, &record.former)
		else {
			return Vec::new().xok();
		};
		let late = match former == &record.service {
			true => None,
			false => self.late_there(&record, former).await.ok(),
		};
		let mut late = match late {
			Some(late) => late,
			None => {
				let mut late = Vec::new();
				let chain = space.copy.latest(record.term - 1).await?;
				for part in chain.iter().flat_map(CopyChain::parts) {
					if part.place > copied {
						let part = space.copy.read(part).await?;
						late.extend(part.records().cloned());
					}
				}
				late
			}
		};
		late.retain(|record| record.place > copied);
		// each as it was last
		let mut last = HashMap::<(Nsid, Rkey), RuntimeRecord>::default();
		for record in late {
			last.insert(
				(record.collection.clone(), record.key.clone()),
				record,
			);
		}
		let mut late = last.into_values().collect::<Vec<_>>();
		late.sort_by_key(|record| record.place);
		late.xok()
	}

	/// The changes of the runtime at `former` past the place `record` names,
	/// that one closed first where it never heard of the move.
	async fn late_there(
		&self,
		record: &ActiveRuntimeRecord,
		former: &str,
	) -> Result<Vec<RuntimeRecord>> {
		let standing =
			self.manage(former, RuntimeVerb::Standing).await?.standing;
		if standing.state == RuntimeState::Open && standing.term < record.term {
			self.manage(former, RuntimeVerb::Close {
				term: standing.term,
				next: record.service.clone(),
			})
			.await?;
		}
		let mut late = Vec::new();
		let mut place = record.copied.unwrap_or_default();
		loop {
			let part = self.part(former, place).await?;
			place = part.place();
			late.extend(part.records().cloned());
			if part.is_whole() {
				return late.xok();
			}
		}
	}

	/// Merge what was kept apart ([`late`](Self::late)) into what the runtime
	/// keeps now, each change once however a device told of it already,
	/// answering what became of each.
	///
	/// ## Errors
	/// Errors where a runtime or the account's space cannot be reached, none of
	/// it forgotten.
	pub async fn take_late(
		&self,
	) -> Result<Vec<(RuntimeRecord, ChangeOutcome)>> {
		let active = self.settle().await?;
		let mut taken = Vec::new();
		for records in RuntimeRecord::batches(self.late().await?)? {
			let outcomes = self
				.manage(&active.service, RuntimeVerb::Take {
					term: active.term,
					records: records.clone(),
				})
				.await?
				.outcomes;
			if outcomes.len() != records.len() {
				bevybail!("the runtime answered for only some of the changes");
			}
			taken.extend(records.into_iter().zip(outcomes));
		}
		self.leave_late().await?;
		taken.xok()
	}

	/// Forget what was kept apart ([`late`](Self::late)).
	pub async fn leave_late(&self) -> Result {
		let space = self.space()?;
		let (mut record, precondition) = self.read(space).await?;
		if record.copied.take().is_none() {
			return OK;
		}
		// the copy it was in goes once this runtime's own replaces it
		self.write(space, record, precondition).await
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

	async fn write(
		&self,
		space: &RuntimeSpace,
		record: ActiveRuntimeRecord,
		precondition: Precondition,
	) -> Result {
		if precondition == Precondition::Absent {
			space.repo.create_space().await?;
		}
		space
			.repo
			.put_if(
				&Rkeyed::new(ActiveRuntimeRecord::rkey(), record),
				precondition,
			)
			.await?;
		OK
	}

	async fn manage(
		&self,
		service: &str,
		verb: RuntimeVerb,
	) -> Result<RuntimeVerbReply> {
		(self.reach)(service).manage_runtime(&verb).await
	}

	/// What the runtime at `service` keeps after `place`.
	async fn part(&self, service: &str, place: u64) -> Result<RuntimePart> {
		self.manage(service, RuntimeVerb::Read(place))
			.await?
			.part
			.ok_or_else(|| bevyhow!("`{service}` answered no records"))
	}

	/// Make the runtime at `service` ready to take the records from `active`:
	/// one keeping them still under an earlier term, never having heard of the
	/// move from it, tells `active` what it changed since and closes.
	async fn free(&self, service: &str, active: &ActiveRuntime) -> Result {
		let standing =
			self.manage(service, RuntimeVerb::Standing).await?.standing;
		if standing.state != RuntimeState::Open {
			return OK;
		}
		if !self.late().await?.is_empty() {
			bevybail!(
				"`{service}` has changes made there since the records moved \
				 from it, to be taken or left first"
			);
		}
		self.manage(service, RuntimeVerb::Close {
			term: standing.term,
			next: active.service.clone(),
		})
		.await?;
		OK
	}

	/// See [`settle`](Self::settle).
	async fn settle_at(&self, space: &RuntimeSpace) -> Result<ActiveRuntime> {
		for _ in 0..Self::MOST_STEPS {
			let (record, precondition) = self.read(space).await?;
			let RuntimeStanding { term, state } = self
				.manage(&record.service, RuntimeVerb::Standing)
				.await?
				.standing;
			match state {
				RuntimeState::Open if term == record.term => {
					return ActiveRuntime {
						service: record.service,
						term,
					}
					.xok();
				}
				RuntimeState::Empty
					if record.term == ActiveRuntimeRecord::FIRST =>
				{
					return ActiveRuntime {
						service: record.service,
						term: record.term,
					}
					.xok();
				}
				RuntimeState::Closed { next: Some(next) }
					if term == record.term =>
				{
					let written = self
						.write(space, record.next(next), precondition)
						.await;
					// another device wrote as much
					if let Err(err) = written
						&& RecordConflict::of(&err).is_none()
					{
						return Err(err);
					}
				}
				RuntimeState::Open | RuntimeState::Closed { .. }
					if term >= record.term =>
				{
					bevybail!(
						"`{}` kept these records as runtime {term}, and the \
						 account says it is runtime {}",
						record.service,
						record.term
					)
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
		let (mut place, mut is_whole) = match state {
			RuntimeState::Loading { place, is_whole } => (place, is_whole),
			_ => (0, false),
		};
		let load = async |part: RuntimePart| {
			let standing = self
				.manage(service, RuntimeVerb::Load {
					term: record.term,
					part,
				})
				.await?
				.standing;
			match standing.state {
				RuntimeState::Loading { place, is_whole } => (place, is_whole),
				// another device was faster
				_ => (u64::MAX, true),
			}
			.xok::<BevyError>()
		};
		match (record.copied, &record.former) {
			(Some(_), _) => {
				let chain = space.copy.latest(record.term - 1).await?;
				let end = chain.as_ref().map_or(0, CopyChain::place);
				if record.copied != Some(end) {
					// it was copied once more before this was read
					self.write(
						space,
						record.clone().copied(end),
						precondition,
					)
					.await?;
					return OK;
				}
				let parts = chain.iter().flat_map(CopyChain::parts);
				let is_begun = parts.clone().any(|part| part.place == place);
				for part in parts {
					if !is_begun || part.place > place {
						let part = space.copy.read(part).await?;
						load(part).await?;
					}
				}
			}
			(None, Some(former)) => {
				while !is_whole {
					(place, is_whole) =
						load(self.part(former, place).await?).await?;
				}
			}
			(None, None) => bevybail!(
				"the account's space names `{service}` and nothing to take its \
				 records from"
			),
		}
		self.manage(service, RuntimeVerb::Open {
			term: record.term,
			is_copy: record.copied.is_some(),
		})
		.await?;
		OK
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
	pub fn stays(&self) -> Option<SmolStr> { Some(Self::STAY.into()) }

	/// Nothing, no PDS being reached.
	pub async fn copy(&self, _active: &ActiveRuntime) -> Result<Option<u64>> {
		None.xok()
	}

	/// ## Errors
	/// Errors always, no PDS being reached to say where they went.
	pub async fn move_to(&self, _service: &str) -> Result<ActiveRuntime> {
		bevybail!("{}", Self::STAY)
	}

	/// ## Errors
	/// Errors always, no PDS being reached to hold a copy.
	pub async fn move_from_copy(&self, _service: &str) -> Result<ActiveRuntime> {
		bevybail!("{}", Self::STAY)
	}

	/// None, nothing having moved.
	pub async fn late(&self) -> Result<Vec<RuntimeRecord>> { default().xok() }

	/// None, nothing having moved.
	pub async fn take_late(
		&self,
	) -> Result<Vec<(RuntimeRecord, ChangeOutcome)>> {
		default().xok()
	}

	/// Nothing, nothing having moved.
	pub async fn leave_late(&self) -> Result { OK }
}

#[cfg(all(test, feature = "atproto"))]
mod test {
	use super::*;
	use core::sync::atomic::AtomicU32;
	use core::sync::atomic::Ordering;
	use std::sync::Mutex;

	const NOTE: Nsid = nsid!("org.beet.beetmania.note");
	const FIRST: &str = "did:web:todos.example#beet_records";
	const SECOND: &str = "did:web:shed.example#beet_records";

	/// Two providers' runtimes of one package, for one account.
	#[derive(Clone)]
	struct Providers {
		runtimes: Arc<Vec<(SmolStr, RuntimeRecords)>>,
		pds: Pds,
		/// The services no longer reached.
		gone: Arc<Mutex<Vec<SmolStr>>>,
		/// How many calls of the moving are left until one is lost, and
		/// whether that one was made.
		until_lost: Arc<AtomicU32>,
		is_made: bool,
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
				runtimes: Arc::new(
					[FIRST, SECOND]
						.map(|service| {
							(
								service.into(),
								RuntimeRecords::new(tables(), &collections()),
							)
						})
						.to_vec(),
				),
				pds: Pds::temp(),
				gone: default(),
				until_lost: Arc::new(AtomicU32::new(u32::MAX)),
				is_made: false,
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
				.iter()
				.find(|(name, _)| name == service)
				.unwrap()
				.1
				.clone()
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
			let reply = records
				.manage(MediaType::Json.deserialize(&bytes)?)
				.await?;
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
		laptop.held("plant").await.unwrap().xpect_eq(note("plant", 2));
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
			for calls in 0..12 {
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
					phone.runtime().settle().await.unwrap().service;
				providers.held(&active).await.xpect_eq(vec![
					("plant".into(), note("plant", 2)),
					("water".into(), note("water", 0)),
				]);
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
		phone
			.runtime()
			.move_from_copy(SECOND)
			.await
			.unwrap()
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
		phone
			.runtime()
			.late()
			.await
			.unwrap()
			.xpect_empty();
	}

	/// What a runtime left by force changes meanwhile is kept apart, and
	/// taken or left as the user says.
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
			late.iter()
				.map(|record| record.key.to_string())
				.collect::<Vec<_>>()
				.xpect_eq(vec!["plant", "weed"]);
			// it keeps no more, and another forced move waits on these
			laptop.visit("water").await;
			runtime.move_from_copy(FIRST).await.unwrap_err();
			match is_taken {
				true => {
					runtime.take_late().await.unwrap().len().xpect_eq(2);
				}
				false => runtime.leave_late().await.unwrap(),
			}
			runtime.late().await.unwrap().xpect_empty();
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
		let copy =
			providers.runtime().space().unwrap().copy.clone();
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
}
