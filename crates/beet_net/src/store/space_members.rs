//! [`SpaceMembers`]: who is in a package's space, as the runtime writing its
//! working tables knows it.
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::platform::sync::Arc;
use bevy::platform::sync::Mutex;
use bevy::platform::sync::MutexGuard;

/// What each account is in a package's space, read by the runtime writing
/// the package's working tables so a grant to `members` or a role is
/// checked without asking the space's host at every call.
///
/// A person's own package asks at every call, its host keeping the list. A
/// group's answer for an account is kept in the package's tables, so every
/// process writing them shares it, a Worker's isolates among them, and is
/// read again once it is [`BOUND`](Self::BOUND) old or the host says the
/// group's members or the space's policy changed
/// ([`with_changed`](Self::with_changed)).
///
/// A package keeping the list itself ([`PackageMember`]) is asked of its own
/// tables and never of the space's host.
///
/// Where it cannot be read and no reading still stands the answer is
/// [`CallerAccess::Unread`], which refuses what members and roles hold and
/// nothing else.
#[derive(Debug, Clone)]
pub struct SpaceMembers {
	/// The package's space, as the account the server reads it by.
	space: Pds,
	/// The package's tables, `None` where it designates none and every call
	/// asks.
	tables: Option<TableStore>,
	/// Whether the package keeps the list of its members itself.
	is_listed: bool,
	/// When the runtime was last told of a change.
	changed: Option<Timestamp>,
	/// The time a reading is dated and judged by.
	clock: fn() -> Timestamp,
	/// Which spaces the log already says do not read.
	unread: UnreadSpaces,
}

impl SpaceMembers {
	/// How long a reading answers without its host confirming it.
	pub const BOUND: Duration = RosterChange::REMOVED_WITHIN;

	/// Who is in the space `space` is scoped within, readings kept in
	/// `tables`.
	pub fn new(space: Pds, tables: Option<TableStore>) -> Self {
		Self {
			space,
			tables,
			is_listed: false,
			changed: None,
			clock: Timestamp::now,
			unread: default(),
		}
	}

	/// These members, saying in the log what `unread` has not said already:
	/// one made for a single request otherwise says it at every one.
	pub fn with_unread(mut self, unread: UnreadSpaces) -> Self {
		self.unread = unread;
		self
	}

	/// These members, last told of a change at `changed`, a reading no
	/// newer read again.
	pub fn with_changed(mut self, changed: Option<Timestamp>) -> Self {
		self.changed = changed;
		self
	}

	/// These members, taken from the package's own list where `collections`
	/// declares one ([`PackageMember`]).
	pub fn with_collections(mut self, collections: &Collections) -> Self {
		self.is_listed = collections.list_members();
		self
	}

	/// Whether the package keeps the list of its members itself, so nobody
	/// else is asked and nothing of a group's is watched.
	pub fn is_listed(&self) -> bool { self.is_listed }

	/// What `did` is in the package's own list, its account an admin whether
	/// or not it is listed.
	async fn listed(&self, did: &Did) -> Result<CallerAccess> {
		let authority =
			self.space.scope().space_ref().map(|space| &space.authority);
		if authority == Some(did) {
			return CallerAccess::Known(MemberAccess::authority(did.clone()))
				.xok();
		}
		let Some(tables) = &self.tables else {
			return CallerAccess::Unread {
				why: "the package designates no tables to keep the list of \
				      its members in"
					.into(),
			}
			.xok();
		};
		let is_in = tables
			.get(
				PackageMember::COLLECTION.as_str(),
				&PackageMember::key_of(did)?,
			)
			.await?
			.is_some();
		match is_in {
			true => MemberAccess::listed(did.clone(), true, true),
			false => MemberAccess::none(did.clone()),
		}
		.xmap(CallerAccess::Known)
		.xok()
	}

	/// What `did` is in the space.
	///
	/// ## Errors
	/// Errors where the package's tables fail; the space's host failing is
	/// [`CallerAccess::Unread`].
	pub async fn access(&self, did: &Did) -> Result<CallerAccess> {
		self.confirmed_access(did, Self::BOUND)
			.await
			.map(|(access, _)| access)
	}

	/// [`access`](Self::access), by a reading no older than `within`, or the last
	/// where the space's host is out of reach, with when it was confirmed, for
	/// what holds on to the answer: it stands until [`BOUND`](Self::BOUND)
	/// after that.
	///
	/// ## Errors
	/// Errors as [`access`](Self::access).
	pub async fn confirmed_access(
		&self,
		did: &Did,
		within: Duration,
	) -> Result<(CallerAccess, Timestamp)> {
		// dated before it is read, so a change meanwhile is after it
		let confirmed = (self.clock)();
		if self.is_listed {
			return (self.listed(did).await?, confirmed).xok();
		}
		let readings = self
			.tables
			.as_ref()
			.map(|tables| tables.table::<MemberReading>());
		let held = match &readings {
			Some(readings) => readings
				.get(MemberReading::key_of(did))
				.await?
				.filter(|held| {
					self.is_within(Self::BOUND, held.confirmed, confirmed)
				}),
			None => None,
		};
		let answer = |held: MemberReading| {
			(CallerAccess::Known(held.access), held.confirmed)
		};
		if let Some(held) = held
			.clone()
			.filter(|held| self.is_within(within, held.confirmed, confirmed))
		{
			return answer(held).xok();
		}
		let authority =
			self.space.scope().space_ref().map(|space| &space.authority);
		let (is_group, access) = match self.read(did).await {
			Ok(read) => {
				// its authority is answered whether or not anybody else is
				if authority != Some(did) {
					self.unread.forget(&self.space);
				}
				read
			}
			// an account is its own authority, whether or not it is asked
			Err(_) if authority == Some(did) => {
				return (
					CallerAccess::Known(MemberAccess::authority(did.clone())),
					confirmed,
				)
					.xok();
			}
			// one that still stands answers, and is asked again next time
			Err(err) if let Some(held) = held => {
				self.unread.say_once(&self.space, || {
					warn!(
						"who is in the package's space did not read again: \
						 {err}"
					)
				});
				return answer(held).xok();
			}
			Err(err) => {
				// every member is refused by it, and none of them can mend it
				self.unread.say_once(&self.space, || {
					warn!(
						"who is in the package's space did not read, so what \
						 its members and roles hold is refused: {err}"
					)
				});
				let unread = CallerAccess::Unread {
					// told to whoever called, so never where in the code
					why: BevyhowError::unlocated(&err.to_string())
						.trim()
						.into(),
				};
				return (unread, confirmed).xok();
			}
		};
		if let Some(readings) = &readings
			&& is_group
		{
			readings
				.put(MemberReading {
					access: access.clone(),
					confirmed,
				})
				.await?;
		}
		(CallerAccess::Known(access), confirmed).xok()
	}

	/// The accounts taken down in the space, whose rows of the package's own
	/// are hidden as their records there are: read again as a member's
	/// access is, the last answered holding while the host is out of
	/// reach.
	///
	/// ## Errors
	/// Errors where the package's tables fail. A host never reached hides
	/// nothing, saying so.
	pub async fn takedowns(&self) -> Result<Takedowns> {
		// a group's to say, and this package's people are in none
		if self.is_listed {
			return Takedowns::default().xok();
		}
		let Some(tables) = &self.tables else {
			return self.space.takedowns().await.or_else(Self::unread);
		};
		let asked = (self.clock)();
		let readings = tables.table::<TakedownReading>();
		let held = readings.get(TakedownReading::KEY).await?;
		if let Some(held) = &held
			&& self.is_within(held.bound(), held.asked, asked)
		{
			return held.takedowns.clone().unwrap_or_default().xok();
		}
		let answered = held.and_then(|held| held.takedowns);
		let takedowns = match (self.space.read_takedowns().await, answered) {
			(Ok(takedowns), _) => Some(takedowns),
			(Err(err), Some(answered)) => {
				warn!("what is taken down did not read again: {err}");
				Some(answered)
			}
			(Err(err), None) => {
				Self::unread(err)?;
				None
			}
		};
		// dated where it failed too, so a host that is down is not waited on
		// at every call
		readings
			.put(TakedownReading {
				takedowns: takedowns.clone(),
				asked,
			})
			.await?;
		takedowns.unwrap_or_default().xok()
	}

	fn unread(err: BevyError) -> Result<Takedowns> {
		warn!(
			"what the package's account takes down did not read, so nothing \
			 is hidden by it: {err}"
		);
		Takedowns::default().xok()
	}

	/// What the space's host answers of `did`, and whether for a group.
	///
	/// ## Errors
	/// Errors where the host fails, and where nobody could be in the space:
	/// one never made, or the placeholder's
	/// ([`LOCAL_DID`](LinkedRepo::LOCAL_DID)) nobody was let in to.
	async fn read(&self, did: &Did) -> Result<(bool, MemberAccess)> {
		let space = self.space.scope().space_ref();
		let is_authority = space.is_some_and(|space| &space.authority == did);
		let is_placeholder = space.is_some_and(|space| {
			space.authority.as_str() == LinkedRepo::LOCAL_DID
		});
		let policy = self.space.space_policy().await?;
		// a group's too, whose members are its own to let in
		let is_shared = match &policy {
			Some(policy) => {
				policy.group()?.is_some()
					|| policy.r#type()? == SpacePolicy::MEMBER
			}
			None => false,
		};
		match policy {
			_ if is_placeholder && !is_shared && !is_authority => bevybail!(
				"this server is given no account to have members of: declare \
				 an `<AtprotoAccount/>` above what it serves, or name one \
				 there by `{{AccountRef($entity:account)}}`"
			),
			Some(policy) => {
				let access =
					self.space.member_access_under(&policy, did).await?;
				(policy.group()?.is_some(), access).xok()
			}
			// nobody is in a space never made but its authority
			None if is_authority => {
				(false, MemberAccess::authority(did.clone())).xok()
			}
			None => bevybail!(
				"the package's space is not made yet, so nobody was let in to \
				 it"
			),
		}
	}

	fn is_within(
		&self,
		bound: Duration,
		asked: Timestamp,
		now: Timestamp,
	) -> bool {
		let age = now.millis().saturating_sub(asked.millis());
		(0..bound.as_millis() as i64).contains(&age)
			&& self.changed.is_none_or(|changed| changed < asked)
	}
}

/// The package spaces whose members did not read, each said in the log once
/// until it reads again, so whoever is refused by it cannot fill the log by
/// asking over and over. One a runtime, shared by its every [`SpaceMembers`].
#[derive(Debug, Default, Clone, Resource)]
pub struct UnreadSpaces(Arc<Mutex<HashSet<SpaceRef>>>);

impl UnreadSpaces {
	/// Run `say` where `space` is not already said to be unread.
	fn say_once(&self, space: &Pds, say: impl FnOnce()) {
		let is_new = space
			.scope()
			.space_ref()
			.is_none_or(|space| self.spaces().insert(space.clone()));
		if is_new {
			say();
		}
	}

	/// `space` reads, so a later failure is said again.
	fn forget(&self, space: &Pds) {
		if let Some(space) = space.scope().space_ref() {
			self.spaces().remove(space);
		}
	}

	fn spaces(&self) -> MutexGuard<'_, HashSet<SpaceRef>> {
		self.0.lock().unwrap_or_else(|err| err.into_inner())
	}
}

/// What one account was in the package's space as its host last answered.
///
/// Kept apart from the package's collections, its
/// [`collection`](TableStoreRow::collection) `None`: the server's own
/// bookkeeping beneath the records it checks, read by nothing else.
#[derive(Debug, Clone, Serialize, Deserialize, TypePath)]
struct MemberReading {
	/// What it was.
	access: MemberAccess,
	/// When its host was asked.
	#[serde(with = "timestamp_iso8601")]
	confirmed: Timestamp,
}

impl MemberReading {
	fn key_of(did: &Did) -> TableKey { did.as_str().into() }
}

impl TableStoreRow for MemberReading {
	fn table_name() -> SmolStr { "org.beet.net.memberReading".into() }
	fn key(&self) -> TableKey { Self::key_of(&self.access.did) }
}

/// Who was taken down in the package's space as its host last answered, kept
/// apart as a [`MemberReading`] is.
#[derive(Debug, Clone, Serialize, Deserialize, TypePath)]
struct TakedownReading {
	/// Who was, `None` where it never answered.
	takedowns: Option<Takedowns>,
	/// When its host was asked, whether or not it answered.
	#[serde(with = "timestamp_iso8601")]
	asked: Timestamp,
}

impl TakedownReading {
	/// The one row, a package having one space.
	const KEY: &'static str = "self";
	/// How long a host that never answered is left before it is asked again,
	/// nothing hidden meanwhile.
	const UNANSWERED: Duration = Duration::from_secs(15);

	/// How long this holds.
	fn bound(&self) -> Duration {
		match &self.takedowns {
			Some(_) => SpaceMembers::BOUND,
			None => Self::UNANSWERED,
		}
	}
}

impl TableStoreRow for TakedownReading {
	fn table_name() -> SmolStr { "org.beet.net.takedownReading".into() }
	fn key(&self) -> TableKey { Self::KEY.into() }
}

#[cfg(test)]
mod test {
	use super::TakedownReading;
	use crate::prelude::*;
	use beet_core::prelude::*;
	use core::sync::atomic::AtomicI64;
	use core::sync::atomic::Ordering;

	fn ada() -> Did { Did::parse("did:web:ada.example").unwrap() }

	/// A package's space `todos` on an account, its members beside it.
	async fn space(policy: SpacePolicy) -> Pds {
		let space = Pds::temp().package_space("todos").unwrap();
		space.create_space().await.unwrap();
		space.update_space(policy).await.unwrap();
		space
	}

	/// `space`'s account a group ada holds `roles` in.
	async fn hold(space: &Pds, roles: Vec<RoleId>) {
		let members = space.group_members(space.did()).unwrap();
		members.create_space().await.unwrap();
		members
			.put(&Rkeyed::new(
				MembershipRecord::rkey_of(&ada()).unwrap(),
				MembershipRecord::new(roles),
			))
			.await
			.unwrap();
	}

	fn tables() -> Option<TableStore> {
		Some(TableStore::new(InMemoryTableStore::new()))
	}

	async fn reads(members: &SpaceMembers) -> bool {
		members.access(&ada()).await.unwrap().known().unwrap().read
	}

	/// A list a person keeps answers at once, never from a reading.
	#[beet_core::test]
	async fn asks_a_plain_list_at_every_call() {
		let space = space(SpacePolicy::member(false)).await;
		let members = SpaceMembers::new(space.clone(), tables());
		reads(&members).await.xpect_false();
		space
			.put_members(vec![SpaceMember::writer(ada())])
			.await
			.unwrap();
		reads(&members).await.xpect_true();
		space.remove_members(vec![ada()]).await.unwrap();
		reads(&members).await.xpect_false();
	}

	/// A role taken away is held no longer than the bound where nothing
	/// tells of it.
	#[beet_core::test]
	async fn reads_a_group_again_within_the_bound() {
		static NOW: AtomicI64 = AtomicI64::new(0);
		let space = space(SpacePolicy::of_group(&GroupPolicy::package())).await;
		hold(&space, vec![RoleId::MEMBER]).await;
		let members = SpaceMembers {
			clock: || Timestamp::from_millis(NOW.load(Ordering::SeqCst)),
			..SpaceMembers::new(space.clone(), tables())
		};
		let bound = SpaceMembers::BOUND.as_millis() as i64;
		reads(&members).await.xpect_true();
		hold(&space, vec![]).await;
		NOW.store(bound - 1, Ordering::SeqCst);
		reads(&members).await.xpect_true();
		// what holds on to the answer is told when it was so, and may ask for
		// a newer one
		let confirmed = async |within: i64| {
			let within = Duration::from_millis(within as u64);
			let (access, confirmed) =
				members.confirmed_access(&ada(), within).await.unwrap();
			(access.known().unwrap().read, confirmed.millis())
		};
		confirmed(bound).await.xpect_eq((true, 0));
		confirmed(bound - 1).await.xpect_eq((false, bound - 1));
		hold(&space, vec![RoleId::MEMBER]).await;
		NOW.store(2 * bound - 2, Ordering::SeqCst);
		reads(&members).await.xpect_false();
		NOW.store(2 * bound - 1, Ordering::SeqCst);
		reads(&members).await.xpect_true();
	}

	/// A space out of reach leaves what it last said standing until the bound,
	/// however new a reading is asked for.
	#[beet_core::test]
	async fn a_reading_stands_while_its_host_is_out_of_reach() {
		static NOW: AtomicI64 = AtomicI64::new(0);
		let space = space(SpacePolicy::of_group(&GroupPolicy::package())).await;
		hold(&space, vec![RoleId::MEMBER]).await;
		let tables = tables();
		let over = |space: Pds| SpaceMembers {
			clock: || Timestamp::from_millis(NOW.load(Ordering::SeqCst)),
			..SpaceMembers::new(space, tables.clone())
		};
		reads(&over(space)).await.xpect_true();
		// a public repo is no space to ask
		let away = over(Pds::temp());
		let bound = SpaceMembers::BOUND.as_millis() as i64;
		NOW.store(bound - 1, Ordering::SeqCst);
		let (access, confirmed) =
			away.confirmed_access(&ada(), Duration::ZERO).await.unwrap();
		access.known().unwrap().read.xpect_true();
		confirmed.millis().xpect_eq(0);
		NOW.store(bound, Ordering::SeqCst);
		away.access(&ada()).await.unwrap().known().xpect_none();
	}

	/// A role taken away is refused at the next call once the runtime is
	/// told.
	#[beet_core::test]
	async fn reads_a_group_again_once_told() {
		let space = space(SpacePolicy::of_group(&GroupPolicy::package())).await;
		hold(&space, vec![RoleId::MEMBER]).await;
		let members = SpaceMembers::new(space.clone(), tables());
		reads(&members).await.xpect_true();
		hold(&space, vec![]).await;
		reads(&members).await.xpect_true();
		reads(&members.with_changed(Some(Timestamp::now())))
			.await
			.xpect_false();
	}

	/// A package keeping its own list asks nobody else: its account is an
	/// admin, whoever is listed a member from that call to the one after they
	/// are taken out, and anyone else nobody.
	#[beet_core::test]
	async fn a_package_lists_its_own_members() {
		let owner = Did::parse("did:web:owner.example").unwrap();
		let host = Pds::new(EmulatorPds::new(owner.clone(), BlobStore::temp()));
		let tables = tables().unwrap();
		let decl = CollectionDecl::table(
			PackageMember::COLLECTION,
			RecordKeyKind::Any,
			ValueSchema::of::<PackageMember>(),
		);
		let members = SpaceMembers::new(
			// a space never made, which nothing asks
			host.package_space("list").unwrap(),
			Some(tables.clone()),
		)
		.with_collections(&Collections(vec![decl.clone()]));
		let roles = async |did: &Did| {
			members
				.access(did)
				.await
				.unwrap()
				.known()
				.unwrap()
				.roles
				.clone()
		};
		roles(&owner)
			.await
			.xpect_eq(vec![RoleId::ADMIN, RoleId::MEMBER]);
		roles(&ada()).await.xpect_eq(vec![]);
		let writer = RecordWriter::new(tables, decl, Caller::Package);
		let key = PackageMember::key_of(&ada()).unwrap();
		writer
			.apply(
				&key,
				vec![RecordOp::Create {
					value: value!({ "name": "ada.example" }),
				}],
				None,
			)
			.await
			.unwrap();
		roles(&ada()).await.xpect_eq(vec![RoleId::MEMBER]);
		writer
			.apply(&key, vec![RecordOp::Delete], None)
			.await
			.unwrap();
		roles(&ada()).await.xpect_eq(vec![]);
	}

	/// Who is taken down is asked again within the bound, and stays so while
	/// the host is out of reach.
	#[beet_core::test]
	async fn holds_who_is_taken_down() {
		static NOW: AtomicI64 = AtomicI64::new(0);
		let space = space(SpacePolicy::of_group(&GroupPolicy::package())).await;
		let tables = tables();
		let over = |space: Pds| SpaceMembers {
			clock: || Timestamp::from_millis(NOW.load(Ordering::SeqCst)),
			..SpaceMembers::new(space, tables.clone())
		};
		let is_down = async |members: &SpaceMembers| {
			members
				.takedowns()
				.await
				.unwrap()
				.hides_account(&ada(), Timestamp::now())
		};
		let members = over(space.clone());
		// a host that never answered is asked again soon after, a public
		// repo being no space to ask
		is_down(&over(Pds::temp())).await.xpect_false();
		NOW.store(
			TakedownReading::UNANSWERED.as_millis() as i64,
			Ordering::SeqCst,
		);
		is_down(&members).await.xpect_false();
		space
			.put(&Rkeyed::new(
				Rkey::from(Tid::now()),
				LabelRecord::new(
					LabelSubject::Account(ada()),
					LabelValue::TAKEDOWN,
				),
			))
			.await
			.unwrap();
		is_down(&members).await.xpect_false();
		let bound = SpaceMembers::BOUND.as_millis() as i64;
		NOW.store(2 * bound, Ordering::SeqCst);
		is_down(&members).await.xpect_true();
		NOW.store(4 * bound, Ordering::SeqCst);
		is_down(&over(Pds::temp())).await.xpect_true();
	}

	/// A package with no space has no members to ask, which it says rather
	/// than calling each of them a stranger.
	#[beet_core::test]
	async fn says_a_space_was_never_made() {
		let why = async |did: &str| {
			let host = Pds::new(EmulatorPds::new(
				Did::parse(did).unwrap(),
				BlobStore::temp(),
			));
			let members = SpaceMembers::new(
				host.package_space("todos").unwrap(),
				tables(),
			);
			match members.access(&ada()).await.unwrap() {
				CallerAccess::Unread { why } => why,
				access => panic!("somebody was let in to it: {access:?}"),
			}
		};
		why(LinkedRepo::LOCAL_DID)
			.await
			.xpect_contains("AccountRef");
		why("did:web:group.example")
			.await
			.xpect_contains("not made yet");
	}

	/// However often a refused account asks, the log says why once, until
	/// the space reads and fails again.
	#[beet_core::test]
	async fn says_an_unread_space_once() {
		let host = Pds::new(EmulatorPds::new(
			Did::parse(LinkedRepo::LOCAL_DID).unwrap(),
			BlobStore::temp(),
		));
		let space = host.package_space("said-once").unwrap();
		let unread = UnreadSpaces::default();
		let logged = LoggedLines::record();
		let ask = async |did: &Did| {
			SpaceMembers::new(space.clone(), tables())
				.with_unread(unread.clone())
				.access(did)
				.await
				.unwrap()
		};
		let said = || logged.containing("AccountRef").len();
		for _ in 0..2 {
			matches!(ask(&ada()).await, CallerAccess::Unread { .. })
				.xpect_true();
			// its own account reads it, which mends nothing for anybody else
			ask(host.did()).await.known().is_some().xpect_true();
		}
		said().xpect_eq(1);
		space.create_space().await.unwrap();
		space
			.update_space(SpacePolicy::member(false))
			.await
			.unwrap();
		ask(&ada()).await.known().is_some().xpect_true();
		space.update_space(SpacePolicy::personal()).await.unwrap();
		ask(&ada()).await.known().is_none().xpect_true();
		said().xpect_eq(2);
	}

	/// A space whose policy its reader may not read is unread, saying why,
	/// for everyone but its authority.
	#[beet_core::test]
	async fn says_why_it_is_unread() {
		let host = Pds::temp();
		let space = host
			.space(
				SpaceRef::package(
					Did::parse("did:web:group.example").unwrap(),
					"todos",
				)
				.unwrap(),
			)
			.unwrap();
		let members = SpaceMembers::new(space, tables());
		let CallerAccess::Unread { why } =
			members.access(&ada()).await.unwrap()
		else {
			panic!("another account's unpublished policy was read");
		};
		// told to whoever called, so never where in the code
		why.is_empty().xpect_false();
		why.xpect_contains("group.example")
			.xnot()
			.xpect_contains(".rs:");
		members
			.access(&Did::parse("did:web:group.example").unwrap())
			.await
			.unwrap()
			.known()
			.unwrap()
			.write
			.xpect_true();
	}

	/// A group's cached reading answers a member's read and its roles' write
	/// alike, both until [`SpaceMembers::BOUND`] exactly and neither after,
	/// where nothing tells the runtime its roles were taken.
	#[beet_core::test]
	async fn a_group_holds_read_and_write_until_the_bound() {
		async fn read_write(members: &SpaceMembers) -> (bool, bool) {
			let access = members.access(&ada()).await.unwrap();
			let access = access.known().unwrap();
			(access.read, access.write)
		}
		static NOW: AtomicI64 = AtomicI64::new(0);
		let group_space =
			space(SpacePolicy::of_group(&GroupPolicy::package())).await;
		hold(&group_space, vec![RoleId::MEMBER]).await;
		let members = SpaceMembers {
			clock: || Timestamp::from_millis(NOW.load(Ordering::SeqCst)),
			..SpaceMembers::new(group_space.clone(), tables())
		};
		let bound = SpaceMembers::BOUND.as_millis() as i64;
		// in now, the reading cached; a bare member reads, not its own write
		let granted = read_write(&members).await;
		granted.xpect_eq((true, false));
		// every role taken, with nothing to tell the runtime
		hold(&group_space, vec![]).await;
		// one before the bound: still answered, unchanged, from the reading
		NOW.store(bound - 1, Ordering::SeqCst);
		read_write(&members).await.xpect_eq(granted);
		// at the bound: the reading is stale, re-read, both refused
		NOW.store(bound, Ordering::SeqCst);
		read_write(&members).await.xpect_eq((false, false));
	}

	/// A space with no policy published lets in only its authority: a non
	/// authority reads and writes nothing, where the authority holds both.
	#[beet_core::test]
	async fn a_space_with_no_policy_lets_in_only_its_authority() {
		let space = Pds::temp().package_space("todos").unwrap();
		// never created, so the space has no policy record to read
		let members = SpaceMembers::new(space.clone(), tables());
		// a non authority is in nothing, and is told why
		members.access(&ada()).await.unwrap().known().xpect_none();
		// its authority holds everything
		let authority = space.did().clone();
		let owner = members.access(&authority).await.unwrap();
		let owner = owner.known().unwrap();
		owner.read.xpect_true();
		owner.write.xpect_true();
	}
}
