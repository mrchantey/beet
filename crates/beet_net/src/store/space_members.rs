//! [`SpaceMembers`]: who is in a package's space, as the runtime writing its
//! working tables knows it.
use crate::prelude::*;
use beet_core::prelude::*;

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
/// Where it cannot be read the answer is [`MemberStanding::Unread`], which
/// refuses what members and roles hold and nothing else.
#[derive(Debug, Clone)]
pub struct SpaceMembers {
	/// The package's space, as the account the server reads it by.
	space: Pds,
	/// The package's tables, `None` where it designates none and every call
	/// asks.
	tables: Option<TableStore>,
	/// When the runtime was last told of a change.
	changed: Option<Timestamp>,
	/// The time a reading is dated and judged by.
	clock: fn() -> Timestamp,
}

impl SpaceMembers {
	/// How long a reading answers without its host confirming it.
	pub const BOUND: Duration = Duration::from_secs(5 * 60);

	/// Who is in the space `space` is scoped within, readings kept in
	/// `tables`.
	pub fn new(space: Pds, tables: Option<TableStore>) -> Self {
		Self {
			space,
			tables,
			changed: None,
			clock: Timestamp::now,
		}
	}

	/// These members, last told of a change at `changed`, a reading no
	/// newer read again.
	pub fn with_changed(mut self, changed: Option<Timestamp>) -> Self {
		self.changed = changed;
		self
	}

	/// What `did` is in the space.
	///
	/// ## Errors
	/// Errors where the package's tables fail; the space's host failing is
	/// [`MemberStanding::Unread`].
	pub async fn standing(&self, did: &Did) -> Result<MemberStanding> {
		// dated before it is read, so a change meanwhile is after it
		let confirmed = (self.clock)();
		let readings = self
			.tables
			.as_ref()
			.map(|tables| tables.table::<MemberReading>());
		if let Some(readings) = &readings
			&& let Some(reading) =
				readings.get(MemberReading::key_of(did)).await?
			&& self.is_current(&reading, confirmed)
		{
			return MemberStanding::Known(reading.access).xok();
		}
		let authority =
			self.space.scope().space_ref().map(|space| &space.authority);
		let (is_group, access) = match self.read(did).await {
			Ok(read) => read,
			// an account is its own authority, whether or not it is asked
			Err(_) if authority == Some(did) => {
				return MemberStanding::Known(MemberAccess::authority(
					did.clone(),
				))
				.xok();
			}
			Err(err) => {
				return MemberStanding::Unread {
					why: err.to_string().trim().into(),
				}
				.xok();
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
		MemberStanding::Known(access).xok()
	}

	/// What the space's host answers of `did`, and whether for a group.
	async fn read(&self, did: &Did) -> Result<(bool, MemberAccess)> {
		let Some(policy) = self.space.space_policy().await? else {
			// no space, so nobody is in it but its authority
			return match self.space.scope().space_ref() {
				Some(space) if &space.authority == did => {
					MemberAccess::authority(did.clone())
				}
				_ => MemberAccess::none(did.clone()),
			}
			.xmap(|access| (false, access))
			.xok();
		};
		let access = self.space.member_access_under(&policy, did).await?;
		(policy.group()?.is_some(), access).xok()
	}

	/// Whether `reading` still answers at `now`.
	fn is_current(&self, reading: &MemberReading, now: Timestamp) -> bool {
		let age = now.millis().saturating_sub(reading.confirmed.millis());
		(0..Self::BOUND.as_millis() as i64).contains(&age)
			&& self
				.changed
				.is_none_or(|changed| changed < reading.confirmed)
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

#[cfg(test)]
mod test {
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
		members
			.standing(&ada())
			.await
			.unwrap()
			.access()
			.unwrap()
			.read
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
		NOW.store(bound, Ordering::SeqCst);
		reads(&members).await.xpect_false();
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
		let MemberStanding::Unread { why } =
			members.standing(&ada()).await.unwrap()
		else {
			panic!("another account's unpublished policy was read");
		};
		why.is_empty().xpect_false();
		members
			.standing(&Did::parse("did:web:group.example").unwrap())
			.await
			.unwrap()
			.access()
			.unwrap()
			.write
			.xpect_true();
	}
}
