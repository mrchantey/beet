//! What a [`HostedPds`] keeps true of an atmosphere group, inside the write
//! that would change it: nobody gives more than they hold, its index and
//! writer sets follow its records, and it is never left without an admin.
use super::hosted_batch::*;
use crate::prelude::*;
use alloc::collections::BTreeMap;
use beet_core::prelude::*;

/// A group as its records have it: its roles, who holds them and what each
/// of its spaces grants them.
///
/// An account is a group where it has a [members space](SpaceRef::members)
/// under a [`GroupPolicy`]. The group itself holds everything, so a write is
/// asked of it only where a member approved it
/// ([`HostedPds::with_approver`]).
#[derive(Debug, Clone)]
pub(super) struct GroupBook {
	group: Did,
	roles: BTreeMap<RoleId, RoleRecord>,
	/// Every member, or where [`of_member`](Self::of_member) read it the one.
	members: BTreeMap<Did, Vec<RoleId>>,
	/// Each space under a group's policy, by path.
	spaces: BTreeMap<SmolStr, (SpaceRef, GroupPolicy)>,
}

/// What a member may do acting as their group: the union of their roles.
#[derive(Debug, Clone)]
pub(super) struct MemberGrants {
	/// What they hold, in every space and in each.
	pub scopes: ScopeGrants,
	/// The roles they may give and take.
	assigns: HashSet<SmolStr>,
}

impl MemberGrants {
	fn assigns(&self, role: &str) -> bool {
		self.assigns.contains(RoleRecord::ANY) || self.assigns.contains(role)
	}

	/// Refuse a change to what `role` is granted or who holds it, one they
	/// may not give.
	fn check_assigns(&self, role: &RoleId) -> Result {
		match self.assigns(role.as_str()) {
			true => OK,
			false => {
				Self::refuse(format!("the role `{role}` is not yours to give"))
			}
		}
	}

	/// Refuse giving `permissions` beyond what they hold, `reach` what each
	/// would grant where it is given.
	fn check_gives<'a>(
		&self,
		permissions: impl IntoIterator<Item = &'a SmolStr>,
		group: &Did,
		reach: impl Fn(ScopeGrants) -> ScopeGrants,
	) -> Result {
		for permission in permissions {
			let held = ScopeGrants::permission(permission, group)
				.is_ok_and(|asked| self.scopes.covers(&reach(asked)));
			if !held {
				return Self::refuse(format!(
					"your roles do not hold `{permission}`, to give it"
				));
			}
		}
		OK
	}

	fn refuse(message: String) -> Result {
		Err(PdsRefusal::forbidden("NotAuthorized", message).into())
	}
}

impl GroupBook {
	/// The group `pds` is, `None` for an account that is none.
	pub async fn read(pds: &HostedPds) -> Result<Option<Self>> {
		let Some(mut book) = Self::without_members(pds).await? else {
			return Ok(None);
		};
		let repo = Self::members_repo(pds);
		for row in pds.collection::<MembershipRecord>(&repo).await? {
			if let (Ok(did), Ok(membership)) = (
				Did::parse(row.rkey.as_str()),
				row.value.into_serde::<MembershipRecord>(),
			) {
				book.members.insert(did, membership.roles);
			}
		}
		Some(book).xok()
	}

	/// The group `pds` is as far as `member` is concerned: every role, and
	/// theirs alone.
	pub async fn of_member(
		pds: &HostedPds,
		member: &Did,
	) -> Result<Option<Self>> {
		let Some(mut book) = Self::without_members(pds).await? else {
			return Ok(None);
		};
		if let Ok(rkey) = MembershipRecord::rkey_of(member)
			&& let Some(value) = Self::members_repo(pds)
				.value(&MembershipRecord::COLLECTION, &rkey)
				.await? && let Ok(membership) =
			value.into_serde::<MembershipRecord>()
		{
			book.members.insert(member.clone(), membership.roles);
		}
		Some(book).xok()
	}

	async fn without_members(pds: &HostedPds) -> Result<Option<Self>> {
		let group = pds.did.clone();
		let members = SpaceRef::members(group.clone());
		// asked first, so an account that is no group costs one read
		match pds.space_row(&members).await? {
			Some(row) if row.policy.group()?.is_some() => {}
			_ => return Ok(None),
		}
		let mut book = Self {
			group,
			roles: default(),
			members: default(),
			spaces: default(),
		};
		for row in pds.rows.table::<HostedSpace>().get_all().await? {
			if !row.deleted {
				book.keep_space(&row.space, Some(&row.policy))?;
			}
		}
		let repo = Self::members_repo(pds);
		for row in pds.collection::<RoleRecord>(&repo).await? {
			// one that does not read grants nothing
			if let (Ok(role), Ok(record)) = (
				RoleId::parse(row.rkey.as_str()),
				row.value.into_serde::<RoleRecord>(),
			) {
				book.roles.insert(role, record);
			}
		}
		Some(book).xok()
	}

	/// The group's own repo of its members space.
	fn members_repo(pds: &HostedPds) -> HostedPds {
		pds.with_scope(RepoScope::space(
			SpaceRef::members(pds.did.clone()),
			pds.did.clone(),
		))
	}

	/// Take `space` as under `policy` from here on, `None` for it gone.
	fn keep_space(
		&mut self,
		space: &SpaceRef,
		policy: Option<&SpacePolicy>,
	) -> Result {
		let path = HostedSpace::path_of(space);
		match policy.map(SpacePolicy::group).transpose()?.flatten() {
			Some(policy) => {
				self.spaces.insert(path, (space.clone(), policy));
			}
			None => {
				self.spaces.remove(&path);
			}
		}
		OK
	}

	/// Take the records of the members space as `deltas` leave them.
	///
	/// ## Errors
	/// Errors on a role or a membership that is none, which nobody could
	/// read back.
	fn keep_records(&mut self, deltas: &[RecordDelta]) -> Result {
		let malformed = |err: BevyError, delta: &RecordDelta| -> BevyError {
			PdsRefusal::invalid(format!(
				"`{}/{}` is malformed: {err}",
				delta.collection, delta.rkey
			))
			.into()
		};
		for delta in deltas {
			if delta.collection == RoleRecord::COLLECTION {
				let role = RoleId::parse(delta.rkey.as_str())
					.map_err(|err| malformed(err, delta))?;
				match &delta.value {
					Some(value) => {
						let record = value
							.clone()
							.into_serde()
							.map_err(|err| malformed(err.into(), delta))?;
						self.roles.insert(role, record);
					}
					None => {
						self.roles.remove(&role);
					}
				}
			} else if delta.collection == MembershipRecord::COLLECTION {
				let member = Did::parse(delta.rkey.as_str())
					.map_err(|err| malformed(err, delta))?;
				match &delta.value {
					Some(value) => {
						let record = value
							.clone()
							.into_serde::<MembershipRecord>()
							.map_err(|err| malformed(err.into(), delta))?;
						self.members.insert(member, record.roles);
					}
					None => {
						self.members.remove(&member);
					}
				}
			}
		}
		OK
	}

	/// Whether `did` is a member.
	pub fn holds(&self, did: &Did) -> bool { self.members.contains_key(did) }

	/// The roles of `did`, none for one who is no member.
	fn roles_of(&self, did: &Did) -> &[RoleId] {
		self.members.get(did).map(Vec::as_slice).unwrap_or_default()
	}

	/// The roles a member let in by asking is given.
	pub fn default_roles(&self) -> Vec<RoleId> {
		self.roles
			.iter()
			.filter(|(_, record)| record.default)
			.map(|(role, _)| role.clone())
			.collect()
	}

	/// What `member` may do acting as the group: what their roles hold
	/// throughout it, and in each space what its policy grants them there,
	/// reading it among that.
	pub fn grants(&self, member: &Did) -> MemberGrants {
		let roles = self.roles_of(member);
		let records = || roles.iter().filter_map(|role| self.roles.get(role));
		let mut scopes = ScopeGrants::union(
			records().flat_map(|record| &record.permissions),
			&self.group,
		);
		for (space, policy) in self.spaces.values() {
			let granted = policy
				.grants
				.iter()
				.filter(|grant| roles.contains(&grant.role));
			scopes = scopes.and(
				ScopeGrants::union(
					granted.flat_map(|grant| &grant.permissions),
					&self.group,
				)
				.within(space),
			);
			if policy.access(roles).0 {
				scopes = scopes.and(ScopeGrants::reading(space));
			}
		}
		MemberGrants {
			scopes,
			assigns: records()
				.flat_map(|record| record.can_assign.iter().cloned())
				.collect(),
		}
	}

	/// Whether someone can still run the group.
	fn has_admin(&self) -> bool {
		self.members.keys().any(|member| self.is_admin(member))
	}

	/// Whether `member` runs the group: they hold
	/// [`PermissionSet::ManageAdmin`] and may give every role.
	pub fn is_admin(&self, member: &Did) -> bool {
		let grants = self.grants(member);
		grants.assigns(RoleRecord::ANY)
			&& grants.scopes.covers(&ScopeGrants::union(
				&[PermissionSet::ManageAdmin.scope().into()],
				&self.group,
			))
	}

	/// Refuse a change that leaves the group as `after`, with nobody to run
	/// it where someone did.
	fn check_admin(&self, after: &Self) -> Result {
		match self.has_admin() && !after.has_admin() {
			true => Err(PdsRefusal::new(
				"LastConfigurer",
				"that leaves the group with no admin: make someone else one \
				 first",
			)
			.into()),
			false => OK,
		}
	}

	/// The spaces its index lists: each under its own policy that is not
	/// unlisted, but for the two every group has.
	fn listed(&self) -> impl Iterator<Item = &SpaceRef> {
		self.spaces
			.values()
			.filter(|(space, policy)| {
				!policy.unlisted && !self.is_configuration(space)
			})
			.map(|(space, _)| space)
	}

	/// Whether `space` is the group's meta or members space.
	fn is_configuration(&self, space: &SpaceRef) -> bool {
		[
			SpaceRef::meta(self.group.clone()),
			SpaceRef::members(self.group.clone()),
		]
		.contains(space)
	}

	/// Whether `did` reads and writes `space`.
	fn access(&self, space: &SpaceRef, did: &Did) -> (bool, bool) {
		if did == &self.group {
			return (true, true);
		}
		self.spaces.get(&HostedSpace::path_of(space)).map_or(
			(false, false),
			|(_, policy)| {
				let (read, write) = policy.access(self.roles_of(did));
				(read || policy.public_read, write)
			},
		)
	}

	/// Refuse a write that leaves the group as `after` where `approver`, who
	/// held what they did here, may not have made it so.
	fn check_records(&self, after: &Self, approver: &Did) -> Result {
		let grants = self.grants(approver);
		let none = RoleRecord::default();
		let changed = |role: &RoleId| {
			let [before, after] =
				[&self.roles, &after.roles].map(|roles| roles.get(role));
			(before.unwrap_or(&none), after.unwrap_or(&none))
		};
		for role in self
			.roles
			.keys()
			.chain(after.roles.keys())
			.collect::<HashSet<_>>()
		{
			let (before, after) = changed(role);
			if before.permissions == after.permissions
				&& before.can_assign == after.can_assign
				// a default role is given to whoever joins
				&& before.default == after.default
			{
				continue;
			}
			grants.check_assigns(role)?;
			grants.check_gives(
				after
					.permissions
					.iter()
					.filter(|given| !before.permissions.contains(given)),
				&self.group,
				|asked| asked,
			)?;
			for given in after
				.can_assign
				.iter()
				.filter(|given| !before.can_assign.contains(given))
			{
				// `*` is given by one who may give every role alone
				if !grants.assigns(given) {
					return MemberGrants::refuse(format!(
						"the role `{given}` is not yours to let `{role}` give"
					));
				}
			}
		}
		for member in self
			.members
			.keys()
			.chain(after.members.keys())
			.collect::<HashSet<_>>()
		{
			let (before, after) =
				(self.roles_of(member), after.roles_of(member));
			for role in before
				.iter()
				.filter(|role| !after.contains(role))
				.chain(after.iter().filter(|role| !before.contains(role)))
			{
				grants.check_assigns(role)?;
			}
		}
		OK
	}

	/// Refuse a change to the policy of `space` that gives what `approver`
	/// lacks. A new space holds nothing to read yet, so whoever creates it
	/// may grant that to any role that is theirs to give.
	fn check_policy(
		&self,
		space: &SpaceRef,
		after: &GroupPolicy,
		approver: &Did,
	) -> Result {
		let grants = self.grants(approver);
		let before = self
			.spaces
			.get(&HostedSpace::path_of(space))
			.map(|(_, policy)| policy);
		let (reads, writes) = match before {
			Some(_) => self.access(space, approver),
			None => (true, true),
		};
		let gives = |what: &str| {
			MemberGrants::refuse(format!(
				"you do not {what} `{space}`, to let anyone else"
			))
		};
		if after.public_read
			&& !before.is_some_and(|before| before.public_read)
			&& !reads
		{
			return gives("read");
		}
		let roles = before
			.into_iter()
			.chain([after])
			.flat_map(|policy| policy.grants.iter().map(|grant| &grant.role))
			.collect::<HashSet<_>>();
		for role in roles {
			let none = RoleGrant::new(role.clone());
			let before = before.and_then(|policy| policy.grant(role));
			let (before, after) =
				(before.unwrap_or(&none), after.grant(role).unwrap_or(&none));
			if before == after {
				continue;
			}
			grants.check_assigns(role)?;
			if after.read && !before.read && !reads {
				return gives("read");
			}
			if after.write && !before.write && !writes {
				return gives("write in");
			}
			grants.check_gives(
				after
					.permissions
					.iter()
					.filter(|given| !before.permissions.contains(given)),
				&self.group,
				|asked| asked.within(space),
			)?;
		}
		OK
	}
}

impl HostedPds {
	/// Every record of `T` in `scope`'s repo.
	pub(super) async fn collection<T: AtprotoRecord>(
		&self,
		scope: &HostedPds,
	) -> Result<Vec<ArchiveRecord>> {
		let repo = HostedRepo::path_of(&scope.scope);
		self.rows
			.table::<HostedRecord>()
			.scan_all(Self::beneath(&format!("{repo}/{}", T::COLLECTION)))
			.await?
			.into_iter()
			.map(|row| {
				let (collection, rkey) =
					Self::split_path(&row.path[repo.len() + 1..])?;
				ArchiveRecord::new(collection, rkey, row.value).xok()
			})
			.collect()
	}

	/// Whether this scope is the group's own repo of its members space,
	/// whose records say who may do what.
	pub(super) fn is_group_book(&self) -> bool {
		self.scope.space_ref().is_some_and(|space| {
			space == &SpaceRef::members(self.did.clone())
				&& self.scope.repo(&self.did) == &self.did
		})
	}

	/// The member who approved a sign in to the group the account is and what
	/// their roles hold now, `None` where the account itself `approver`d it,
	/// and for an account that is no group.
	///
	/// A group nobody runs yet, its members space made and nobody in it, is
	/// still being founded by whoever signs in to its account.
	pub(super) async fn approving_member(
		&self,
		approver: &str,
	) -> Result<Option<(Did, ScopeGrants)>> {
		let Ok(approver) = Did::parse(approver) else {
			return Ok(None);
		};
		if approver == self.did {
			return Ok(None);
		}
		let Some(book) = GroupBook::of_member(self, &approver).await? else {
			return Ok(None);
		};
		let founded = book.holds(&approver)
			|| GroupBook::read(self)
				.await?
				.is_some_and(|book| book.has_admin());
		founded
			.then(|| {
				let held = book.grants(&approver).scopes;
				(approver, held)
			})
			.xok()
	}

	/// Whether `reader` reads `space`, `approver` the member who asks where
	/// the reader is the group itself.
	pub(super) async fn may_read(
		&self,
		space: &SpaceRef,
		reader: Option<&Did>,
		approver: Option<&Did>,
	) -> Result<bool> {
		if let Some(approver) = approver
			&& let Some(book) = GroupBook::of_member(self, approver).await?
		{
			return book
				.grants(approver)
				.scopes
				.space(space, &SpaceAct::Read)
				.xok();
		}
		self.rights(space, reader).await?.read.xok()
	}

	/// The most people who wait to join one group at once, so a stranger with
	/// many accounts never fills its room.
	pub(super) const MAX_WAITING: usize = 1000;

	/// Let `person` into the group the account is, by an open policy or by
	/// an invitation of the group's waiting in their inbox, `invite` where
	/// they name one, or keep them waiting where it asks for approval.
	/// Someone in already, or waiting, is told so again.
	pub(super) async fn request_join(
		&self,
		person: &Did,
		invite: Option<&AtUri>,
		message: Option<&str>,
	) -> Result<JoinAnswer> {
		Self::check_words(message)?;
		let refuse = |name: &str, message: &str| -> BevyError {
			PdsRefusal::new(name, message).into()
		};
		ConflictRetry::default()
			.run(|| async {
				let mut batch = self.open_active().await?;
				let Some(book) = GroupBook::of_member(self, person).await?
				else {
					return Err(refuse("GroupNotFound", "no such group"));
				};
				let members = GroupBook::members_repo(self);
				let rkey = MembershipRecord::rkey_of(person)?;
				let collection = MembershipRecord::COLLECTION;
				let admitted = |value: &AtprotoValue| JoinAnswer::Admitted {
					membership: StrongRef::new(
						members.uri(&collection, &rkey),
						value.cid(),
					),
				};
				if let Some(value) = members.value(&collection, &rkey).await? {
					return admitted(&value).xok();
				}
				let inbox = self.with_scope(RepoScope::space(
					SpaceRef::inbox(person.clone()),
					self.did.clone(),
				));
				let mut invites = Vec::new();
				let mut is_invited = false;
				for row in self.collection::<InviteRecord>(&inbox).await? {
					let uri = inbox.uri(&row.collection, &row.rkey);
					is_invited |= invite.is_none_or(|invite| invite == &uri)
						&& row
							.value
							.clone()
							.into_serde::<InviteRecord>()
							.is_ok_and(|record| {
								!record.is_expired(Timestamp::now())
							});
					invites.push(RecordDelta {
						collection: row.collection,
						rkey: row.rkey,
						previous: Some(row.value),
						value: None,
					});
				}
				if invite.is_some() && !is_invited {
					return Err(refuse(
						"InvalidInvite",
						"the invitation is gone or has expired",
					));
				}
				let policy = self
					.with_scope(RepoScope::space(
						SpaceRef::meta(self.did.clone()),
						self.did.clone(),
					))
					.value(&GroupConfigRecord::COLLECTION, &Rkey::SELF)
					.await?
					.and_then(|value| {
						value.into_serde::<GroupConfigRecord>().ok()
					})
					.map(|config| config.join_policy);
				if !is_invited && policy != Some(JoinPolicy::Open) {
					let table = self.rows.table::<HostedJoinRequest>();
					if let Some(waiting) = table.get(person.as_str()).await? {
						return JoinAnswer::Pending {
							request: waiting.request,
						}
						.xok();
					}
					if policy != Some(JoinPolicy::Approval) {
						return Err(refuse(
							"JoinClosed",
							"the group lets in only who it invites",
						));
					}
					if table.get_all().await?.len() >= Self::MAX_WAITING {
						return Err(refuse(
							"RateLimitExceeded",
							"too many wait to join it already: ask again later",
						));
					}
					let request = JoinRequest {
						member: person.clone(),
						created_at: Timestamp::now(),
						message: message.map(SmolStr::new),
					};
					batch.put(HostedJoinRequest {
						request: request.clone(),
					})?;
					batch.land().await?;
					return JoinAnswer::Pending { request }.xok();
				}
				let value = AtprotoValue::from_serde(&MembershipRecord::new(
					book.default_roles(),
				))?
				.into_record(&collection)?;
				let answer = admitted(&value);
				let delta = [RecordDelta {
					collection: collection.clone(),
					rkey: rkey.clone(),
					previous: None,
					value: Some(value),
				}];
				batch.settle_group_records(&members, &delta).await?;
				batch.change_space(&members, delta);
				// each lets them in once
				batch.change_space(&inbox, invites);
				batch.land().await?;
				answer.xok()
			})
			.await
	}

	/// Who waits to join the group the account is, `limit` of them after
	/// `cursor`, and where the next begin.
	pub(super) async fn join_requests(
		&self,
		limit: usize,
		cursor: Option<&str>,
	) -> Result<(Vec<JoinRequest>, Option<SmolStr>)> {
		let mut waiting =
			self.rows.table::<HostedJoinRequest>().get_all().await?;
		waiting.sort_by_key(|row| row.key());
		let mut requests = waiting
			.into_iter()
			.map(|row| row.request)
			.filter(|request| {
				cursor.is_none_or(|cursor| request.member.as_str() > cursor)
			})
			.collect::<Vec<_>>();
		let more = requests.len() > limit;
		requests.truncate(limit);
		let next = requests
			.last()
			.filter(|_| more)
			.map(|request| SmolStr::new(request.member.as_str()));
		(requests, next).xok()
	}

	/// Keep `requests` as waiting to join the group the account is, which
	/// arrives with them.
	pub(super) async fn import_join_requests(
		&self,
		requests: Vec<JoinRequest>,
	) -> Result {
		let table = self.rows.table::<HostedJoinRequest>();
		for request in requests.into_iter().take(Self::MAX_WAITING) {
			table.put(HostedJoinRequest { request }).await?;
		}
		OK
	}

	/// Whether `person` runs the group the account is, by its own records.
	pub(super) async fn is_run_by(&self, person: &Did) -> Result<bool> {
		GroupBook::of_member(self, person)
			.await?
			.is_some_and(|book| book.is_admin(person))
			.xok()
	}

	/// Drop what `person` asked of the group the account is, they or it
	/// having thought better of it.
	pub(super) async fn end_join_request(&self, person: &Did) -> Result {
		let table = self.rows.table::<HostedJoinRequest>();
		if table.get(person.as_str()).await?.is_none() {
			return Err(PdsRefusal::new(
				"JoinRequestNotFound",
				format!("{person} is not waiting to join"),
			)
			.into());
		}
		table.remove(person.as_str()).await
	}

	/// Take `person` out of the group the account is, as they ask, which is
	/// no history of theirs as being put out is. One already out has left.
	pub(super) async fn leave_group(&self, person: &Did) -> Result {
		let members = GroupBook::members_repo(self);
		let rkey = MembershipRecord::rkey_of(person)?;
		let collection = MembershipRecord::COLLECTION;
		ConflictRetry::default()
			.run(|| async {
				let mut batch = members.open_active().await?;
				let Some(held) = members.value(&collection, &rkey).await?
				else {
					return OK;
				};
				let delta = [RecordDelta {
					collection: collection.clone(),
					rkey: rkey.clone(),
					previous: Some(held),
					value: None,
				}];
				members.check_group_records(&delta).await?;
				batch.settle_group_records(&members, &delta).await?;
				batch.change_space(&members, delta);
				batch.land().await
			})
			.await
	}

	/// Whether any of `deltas` says who may do what in a group, or which
	/// spaces it has.
	fn changes_book(&self, deltas: &[RecordDelta]) -> bool {
		self.is_group_book()
			&& deltas.iter().any(|delta| {
				[
					RoleRecord::COLLECTION,
					MembershipRecord::COLLECTION,
					GroupSpaceRecord::COLLECTION,
				]
				.contains(&delta.collection)
			})
	}

	/// End every credential given to read `space`, one the account created,
	/// `reader`'s alone where one is named, answering how many: here at once,
	/// and at the host of each repo in the space as soon as it is told.
	pub async fn end_credentials(
		&self,
		space: &SpaceRef,
		reader: Option<&Did>,
	) -> Result<usize> {
		ConflictRetry::default()
			.run(|| async {
				let now = Timestamp::now();
				let mut credentials =
					self.rows.table::<HostedCredential>().get_all().await?;
				credentials.retain(|row| {
					&row.space == space
						&& !row.revoked && row.expiry > now
						&& reader.is_none_or(|reader| {
							row.reader.as_ref() == Some(reader)
						})
				});
				let ended = credentials.len();
				if ended > 0 {
					let mut batch = self.open().await?;
					batch.end_credentials(self, credentials).await?;
					batch.land().await?;
				}
				ended.xok()
			})
			.await
	}

	/// Refuse `deltas` to the records a group is made of where they give
	/// more than whoever approved them holds, or leave it without an admin.
	pub(super) async fn check_group_records(
		&self,
		deltas: &[RecordDelta],
	) -> Result {
		if !self.changes_book(deltas) {
			return OK;
		}
		let Some(before) = GroupBook::read(self).await? else {
			return OK;
		};
		if deltas
			.iter()
			.any(|delta| delta.collection == GroupSpaceRecord::COLLECTION)
		{
			return Err(RepoDuties::written_by_host());
		}
		let mut after = before.clone();
		after.keep_records(deltas)?;
		if let Some(approver) = &self.approver {
			before.check_records(&after, approver)?;
		}
		before.check_admin(&after)
	}

	/// Refuse a change to `space` itself, from being under `from` to `to`,
	/// each `None` where it does not exist, that its group does not allow:
	/// its meta and members spaces stay, and a member gives nobody an access
	/// or a permission they lack.
	pub(super) async fn check_group_space(
		&self,
		space: &SpaceRef,
		from: Option<&SpacePolicy>,
		to: Option<&SpacePolicy>,
	) -> Result {
		if space.authority != self.did {
			return OK;
		}
		let Some(book) = GroupBook::read(self).await? else {
			return match &self.approver {
				None => OK,
				Some(approver) => MemberGrants::refuse(format!(
					"{} is no group {approver} acts for",
					self.did
				)),
			};
		};
		let policy = to.map(SpacePolicy::group).transpose()?.flatten();
		if from.is_some() && policy.is_none() && book.is_configuration(space) {
			return Err(PdsRefusal::forbidden(
				"NotAuthorized",
				format!("`{space}` is what makes {} a group", self.did),
			)
			.into());
		}
		match (&self.approver, to, &policy) {
			(Some(approver), Some(_), Some(policy)) => {
				book.check_policy(space, policy, approver)?;
			}
			(Some(_), Some(_), None) => MemberGrants::refuse(format!(
				"a member keeps a group's space under `{}` alone",
				GroupPolicy::NSID
			))?,
			_ => {}
		}
		let mut after = book.clone();
		after.keep_space(space, to)?;
		book.check_admin(&after)
	}
}

impl HostedBatch<'_> {
	/// Follow `deltas` to the records a group is made of, `scope`'s repo.
	pub async fn settle_group_records(
		&mut self,
		scope: &HostedPds,
		deltas: &[RecordDelta],
	) -> Result {
		if !scope.changes_book(deltas) {
			return OK;
		}
		let Some(mut book) = GroupBook::read(scope).await? else {
			return OK;
		};
		book.keep_records(deltas)?;
		self.settle_group(scope, &book).await
	}

	/// Follow a change to `space` itself, under `policy` from now, `None` for
	/// it gone.
	pub async fn settle_group_space(
		&mut self,
		scope: &HostedPds,
		space: &SpaceRef,
		policy: Option<&SpacePolicy>,
	) -> Result {
		let book = match GroupBook::read(scope).await? {
			Some(book) => Some(book),
			// the account becomes a group with this space
			None if space == &SpaceRef::members(scope.did.clone())
				&& policy
					.map(SpacePolicy::group)
					.transpose()?
					.flatten()
					.is_some() =>
			{
				let mut book = GroupBook {
					group: scope.did.clone(),
					roles: default(),
					members: default(),
					spaces: default(),
				};
				for (created, _) in scope.spaces().await?.into_values() {
					if let Some(row) = created {
						book.keep_space(&row.space, Some(&row.policy))?;
					}
				}
				Some(book)
			}
			None => None,
		};
		let Some(mut book) = book else {
			return OK;
		};
		book.keep_space(space, policy)?;
		self.settle_group(scope, &book).await
	}

	/// Bring all a group's host keeps beside its records in line with
	/// `book`: the index of its spaces, each writer set, and what people hold
	/// that their roles gave them.
	async fn settle_group(
		&mut self,
		pds: &HostedPds,
		book: &GroupBook,
	) -> Result {
		// the index
		let members = GroupBook::members_repo(pds);
		let mut listed = book.listed().collect::<Vec<_>>();
		let mut deltas = Vec::new();
		for row in pds.collection::<GroupSpaceRecord>(&members).await? {
			let found = row
				.value
				.clone()
				.into_serde::<GroupSpaceRecord>()
				.ok()
				.and_then(|entry| {
					listed.iter().position(|space| *space == &entry.space)
				});
			match found {
				Some(index) => {
					listed.swap_remove(index);
				}
				None => deltas.push(RecordDelta {
					collection: row.collection,
					rkey: row.rkey,
					previous: Some(row.value),
					value: None,
				}),
			}
		}
		let mut tid = Tid::now();
		for space in listed {
			let entry = GroupSpaceRecord {
				space: space.clone(),
				created_at: Timestamp::now(),
			};
			deltas.push(RecordDelta {
				collection: GroupSpaceRecord::COLLECTION,
				rkey: Rkey::parse(&tid.to_string())?,
				previous: None,
				value: Some(
					AtprotoValue::from_serde(&entry)?
						.into_record(&GroupSpaceRecord::COLLECTION)?,
				),
			});
			tid = Tid::after(tid);
		}
		self.change_space(&members, deltas);
		// each writer no longer let write
		for (space, _) in book.spaces.values() {
			let repo = pds
				.with_scope(RepoScope::space(space.clone(), pds.did.clone()));
			for writer in repo.writers().await? {
				if !book.access(space, &writer.repo).1 {
					self.drop_writer(space, &writer.repo).await?;
				}
			}
		}
		self.settle_group_readers(pds, book).await?;
		// a sign in ends with the membership that let it in
		for sign_in in pds.rows.table::<HostedSignIn>().get_all().await? {
			let ended = Did::parse(&sign_in.approver).is_ok_and(|approver| {
				approver != book.group && !book.holds(&approver)
			});
			if ended {
				self.remove::<HostedSignIn>(sign_in.key());
			}
		}
		// whoever is in no longer waits to be
		for waiting in pds.rows.table::<HostedJoinRequest>().get_all().await? {
			if book.holds(&waiting.request.member) {
				self.remove::<HostedJoinRequest>(waiting.key());
			}
		}
		OK
	}

	/// End each credential whose holder no longer reads its space.
	async fn settle_group_readers(
		&mut self,
		pds: &HostedPds,
		book: &GroupBook,
	) -> Result {
		let now = Timestamp::now();
		let mut ended = BTreeMap::<SmolStr, Vec<HostedCredential>>::new();
		for row in pds.rows.table::<HostedCredential>().get_all().await? {
			let path = HostedSpace::path_of(&row.space);
			let Some((_, policy)) = book.spaces.get(&path) else {
				continue;
			};
			let reads = match (&row.approver, &row.reader) {
				(Some(member), _) => {
					policy.public_read
						|| book
							.grants(member)
							.scopes
							.space(&row.space, &SpaceAct::Read)
				}
				(None, Some(reader)) => book.access(&row.space, reader).0,
				(None, None) => policy.public_read,
			};
			if !reads && !row.revoked && row.expiry > now {
				ended.entry(path).or_default().push(row);
			}
		}
		for rows in ended.into_values() {
			self.end_credentials(pds, rows).await?;
		}
		OK
	}

	/// End `credentials`, all of one space: here as the batch lands, and at
	/// the host of each repo in the space as soon as it is told.
	pub async fn end_credentials(
		&mut self,
		pds: &HostedPds,
		credentials: Vec<HostedCredential>,
	) -> Result {
		let Some(space) = credentials.first().map(|row| row.space.clone())
		else {
			return OK;
		};
		let ids = credentials
			.iter()
			.map(|row| row.id.clone())
			.collect::<Vec<_>>();
		for row in credentials {
			self.put(HostedCredential {
				revoked: true,
				..row
			})?;
		}
		let repo =
			pds.with_scope(RepoScope::space(space.clone(), pds.did.clone()));
		for writer in repo.writers().await? {
			if writer.repo == pds.did {
				continue;
			}
			let id = self.account_mut()?.next_owed();
			self.put(OwedRevocation {
				space: space.clone(),
				repo: writer.repo,
				id,
				credentials: ids.clone(),
				delivery: Delivery::new(Duration::from_secs(
					SpaceToken::MAX_AGE,
				)),
			})?;
		}
		OK
	}
}

#[cfg(test)]
mod test {
	use super::*;

	fn ada() -> Did { Did::parse("did:web:ada.example").unwrap() }
	fn bob() -> Did { Did::parse("did:web:bob.example").unwrap() }
	fn cat() -> Did { Did::parse("did:web:cat.example").unwrap() }

	fn role(id: &str) -> RoleId { RoleId::parse(id).unwrap() }

	fn helper() -> RoleId { role("helper") }

	/// A group ada founded, where bob holds `keeper`: they manage its members,
	/// write as it in every space, and give `helper`, `keeper` and `member`.
	/// Its one space beside its own two lets a `keeper` read.
	async fn group() -> HostedPds {
		let hosted = HostedPds::temp().await.unwrap();
		let pds = Pds::new(hosted.clone());
		let policy = |read| {
			SpacePolicy::of_group(&GroupPolicy {
				grants: vec![
					RoleGrant::new(RoleId::ADMIN)
						.with_read(true)
						.with_write(true),
					RoleGrant::new(read).with_read(true),
				],
				..default()
			})
		};
		let members = pds.group_members(pds.did()).unwrap();
		members
			.create_space_under(policy(RoleId::MEMBER))
			.await
			.unwrap();
		for (id, record) in [
			(RoleId::ADMIN, RoleRecord::admin()),
			(RoleId::MEMBER, RoleRecord::member()),
			(role("keeper"), RoleRecord {
				permissions: vec![
					PermissionSet::ManageMembers.scope().into(),
					"space:org.atgrp.members?collection=org.atgrp.role".into(),
					"space:*?collection=com.example.note&manage=update".into(),
				],
				can_assign: vec![
					"helper".into(),
					"keeper".into(),
					"member".into(),
				],
				..default()
			}),
			(helper(), RoleRecord::default()),
		] {
			members.put(&Rkeyed::new(id.rkey(), record)).await.unwrap();
		}
		for (member, roles) in [
			(ada(), vec![RoleId::ADMIN, RoleId::MEMBER]),
			(bob(), vec![role("keeper"), RoleId::MEMBER]),
		] {
			members.put(&membership(&member, roles)).await.unwrap();
		}
		club(&hosted)
			.create_space_under(policy(role("keeper")))
			.await
			.unwrap();
		hosted
	}

	fn membership(
		member: &Did,
		roles: impl IntoIterator<Item = RoleId>,
	) -> Rkeyed<MembershipRecord> {
		Rkeyed::new(
			MembershipRecord::rkey_of(member).unwrap(),
			MembershipRecord::new(roles),
		)
	}

	/// The group's repo of its one other space.
	fn club(hosted: &HostedPds) -> Pds {
		Pds::new(hosted.clone()).package_space("club").unwrap()
	}

	fn members(hosted: &HostedPds) -> Pds {
		Pds::new(hosted.clone()).group_members(&hosted.did).unwrap()
	}

	/// The group as `approver` acts for it.
	fn by(hosted: &HostedPds, approver: Did) -> HostedPds {
		hosted.clone().with_approver(Some(approver))
	}

	fn refused<T>(name: &str, result: Result<T>) {
		result
			.err()
			.map(|err| match PdsRefusal::is(&err, name) {
				true => name.to_string(),
				false => err.to_string(),
			})
			.unwrap_or_else(|| "nothing refused".into())
			.xpect_eq(name.to_string());
	}

	/// Each way a member may give a role or a permission beyond their own,
	/// and what they may.
	#[beet_core::test]
	async fn nobody_gives_more_than_they_hold() {
		let hosted = group().await;
		let as_bob = members(&by(&hosted, bob()));
		let given = |permissions: &[&str], can_assign: &[&str]| RoleRecord {
			permissions: permissions.iter().map(SmolStr::new).collect(),
			can_assign: can_assign.iter().map(SmolStr::new).collect(),
			..default()
		};
		for (id, record) in [
			// a permission they lack, or a part of one
			(helper(), given(&["repo:*"], &[])),
			(helper(), given(&["space:*?collection=*"], &[])),
			(helper(), given(&[PermissionSet::ManageAdmin.scope()], &[])),
			// one no host knows
			(helper(), given(&["telepathy:*"], &[])),
			// a role they may not give, or every one
			(helper(), given(&[], &["admin"])),
			(helper(), given(&[], &["*"])),
			// a role given to whoever joins from here on
			(RoleId::ADMIN, RoleRecord {
				default: true,
				..RoleRecord::admin()
			}),
			// a role that is not theirs to change, one made now among them
			(RoleId::ADMIN, RoleRecord::member()),
			(role("another"), given(&["repo:com.example.note"], &[])),
		] {
			refused(
				"NotAuthorized",
				as_bob.put(&Rkeyed::new(id.rkey(), record)).await,
			);
		}
		for (member, roles) in [
			(bob(), vec![RoleId::ADMIN, role("keeper")]),
			(cat(), vec![RoleId::MEMBER, RoleId::ADMIN]),
			// taking one away is as giving it
			(ada(), vec![RoleId::MEMBER]),
		] {
			refused(
				"NotAuthorized",
				as_bob.put(&membership(&member, roles)).await,
			);
		}
		refused(
			"NotAuthorized",
			as_bob
				.delete_record(
					&MembershipRecord::COLLECTION,
					&MembershipRecord::rkey_of(&ada()).unwrap(),
				)
				.await,
		);
		// what one write gives them is not theirs within it
		let write = |record: Rkeyed<AtprotoValue>, collection: Nsid| {
			RecordWrite::Update { collection, record }
		};
		refused(
			"NotAuthorized",
			as_bob
				.apply_writes(vec![
					write(
						Rkeyed::new(
							role("keeper").rkey(),
							AtprotoValue::from_serde(&given(&[], &["*"]))
								.unwrap(),
						),
						RoleRecord::COLLECTION,
					),
					write(
						Rkeyed::new(
							MembershipRecord::rkey_of(&bob()).unwrap(),
							AtprotoValue::from_serde(&MembershipRecord::new([
								RoleId::ADMIN,
							]))
							.unwrap(),
						),
						MembershipRecord::COLLECTION,
					),
				])
				.await,
		);
		// and all that is
		as_bob
			.put(&Rkeyed::new(
				helper().rkey(),
				given(
					&[
						"space:*?collection=com.example.note&action=create",
						"rpc:org.atgrp.listJoinRequests?aud=*",
					],
					&["member"],
				),
			))
			.await
			.unwrap();
		as_bob
			.put(&membership(&cat(), [RoleId::MEMBER, helper()]))
			.await
			.unwrap();
		// one who is no member holds nothing
		refused(
			"NotAuthorized",
			members(&by(&hosted, Did::parse("did:web:eve.example").unwrap()))
				.put(&membership(&cat(), [RoleId::MEMBER]))
				.await,
		);
	}

	/// A space's policy gives no more than its writer has of it.
	#[beet_core::test]
	async fn a_policy_gives_no_more_than_is_held() {
		let hosted = group().await;
		let as_bob = by(&hosted, bob());
		let policy = |change: &dyn Fn(&mut GroupPolicy)| {
			let mut policy = GroupPolicy {
				grants: vec![
					RoleGrant::new(RoleId::ADMIN)
						.with_read(true)
						.with_write(true),
					RoleGrant::new(role("keeper")).with_read(true),
				],
				..default()
			};
			change(&mut policy);
			SpacePolicy::of_group(&policy)
		};
		let grant = |grant: RoleGrant| {
			policy(&|policy| policy.set_grant(grant.clone()))
		};
		for refusing in [
			// they read it and write nothing of their own there
			grant(RoleGrant::new(helper()).with_write(true)),
			grant(
				RoleGrant::new(helper())
					.with_permissions(vec!["space:*?collection=*".into()]),
			),
			grant(RoleGrant::new(RoleId::ADMIN).with_read(true)),
			SpacePolicy::member(true),
		] {
			refused(
				"NotAuthorized",
				club(&as_bob).update_space(refusing).await,
			);
		}
		for allowed in [
			grant(RoleGrant::new(helper()).with_read(true).with_permissions(
				vec!["space:*?collection=com.example.note".into()],
			)),
			policy(&|policy| policy.public_read = true),
		] {
			club(&as_bob).update_space(allowed).await.unwrap();
		}
		// two grants of one role say two things of it, whoever asks
		let twice = policy(&|policy| {
			policy
				.grants
				.push(RoleGrant::new(role("keeper")).with_write(true));
		});
		for hosted in [&as_bob, &hosted] {
			club(hosted)
				.update_space(twice.clone())
				.await
				.unwrap_err()
				.to_string()
				.xpect_contains("grants");
		}
		// its own two spaces stay, whoever asks
		for space in [SpaceRef::members(hosted.did.clone())] {
			let space = Pds::new(hosted.clone()).space(space).unwrap();
			refused("NotAuthorized", space.delete_space().await);
			refused(
				"NotAuthorized",
				space.update_space(SpacePolicy::personal()).await,
			);
		}
	}

	/// Nobody replaces what a group holds with an archive while acting as
	/// it, an admin among them: it would pass every check of what they give.
	#[beet_core::test]
	async fn nobody_brings_an_archive_as_a_group() {
		let hosted = group().await;
		let public = hosted.export().await.unwrap();
		let space = SpaceRef::members(hosted.did.clone());
		let scoped = |hosted: &HostedPds| {
			hosted
				.with_scope(RepoScope::space(space.clone(), hosted.did.clone()))
		};
		let archive = scoped(&hosted).export_space().await.unwrap();
		for member in [ada(), bob()] {
			let acting = by(&hosted, member);
			refused("NotAuthorized", acting.import(&public).await);
			refused(
				"NotAuthorized",
				scoped(&acting).import_space(&archive).await,
			);
		}
		// whoever runs the host may
		hosted.import(&public).await.unwrap();
		scoped(&hosted).import_space(&archive).await.unwrap();
	}

	#[beet_core::test]
	async fn the_last_admin_stays() {
		let hosted = group().await;
		let members = members(&hosted);
		let ada_key = MembershipRecord::rkey_of(&ada()).unwrap();
		let leave = async || {
			members
				.delete_record(&MembershipRecord::COLLECTION, &ada_key)
				.await
		};
		refused("LastConfigurer", leave().await);
		refused(
			"LastConfigurer",
			members.put(&membership(&ada(), [RoleId::MEMBER])).await,
		);
		refused(
			"LastConfigurer",
			members
				.delete_record(&RoleRecord::COLLECTION, &RoleId::ADMIN.rkey())
				.await,
		);
		members
			.put(&membership(&bob(), [RoleId::ADMIN]))
			.await
			.unwrap();
		leave().await.unwrap();
	}

	/// Who runs the group only by what a space's policy grants stays too, a
	/// change of that policy refused as one of their roles is.
	#[beet_core::test]
	async fn the_last_admin_by_a_policy_stays() {
		let hosted = group().await;
		let members = members(&hosted);
		let steward = role("steward");
		let (there, elsewhere): (Vec<_>, Vec<_>) = PermissionSet::ManageAdmin
			.permissions()
			.iter()
			.map(|permission| SmolStr::new(permission))
			.partition(|permission| {
				permission.starts_with("space:org.atgrp.members")
			});
		let policy = |permissions: Vec<SmolStr>| {
			SpacePolicy::of_group(&GroupPolicy {
				grants: vec![
					RoleGrant::new(RoleId::MEMBER).with_read(true),
					RoleGrant::new(steward.clone())
						.with_read(true)
						.with_permissions(permissions),
				],
				..default()
			})
		};
		members
			.put(&Rkeyed::new(steward.rkey(), RoleRecord {
				permissions: elsewhere,
				can_assign: vec![RoleRecord::ANY.into()],
				..default()
			}))
			.await
			.unwrap();
		members.update_space(policy(there.clone())).await.unwrap();
		members
			.put(&membership(&ada(), [steward.clone(), RoleId::MEMBER]))
			.await
			.unwrap();
		for hosted in [hosted.clone(), by(&hosted, ada())] {
			refused(
				"LastConfigurer",
				self::members(&hosted)
					.update_space(policy(Vec::new()))
					.await,
			);
		}
		// one that leaves them it goes through
		members.update_space(policy(there)).await.unwrap();
	}

	/// The index lists each space that is not unlisted, and is its host's to
	/// write.
	#[beet_core::test]
	async fn the_index_follows_its_spaces() {
		let hosted = group().await;
		let members = members(&hosted);
		let listed = async || {
			members
				.list::<GroupSpaceRecord>()
				.await
				.unwrap()
				.into_iter()
				.map(|entry| entry.value.space.key.to_string())
				.collect::<Vec<_>>()
		};
		listed().await.xpect_eq(vec!["club".to_string()]);
		let unlisted = |unlisted| {
			SpacePolicy::of_group(&GroupPolicy {
				unlisted,
				..GroupPolicy::package()
			})
		};
		let club = club(&hosted);
		club.update_space(unlisted(true)).await.unwrap();
		listed().await.xpect_empty();
		club.update_space(unlisted(false)).await.unwrap();
		listed().await.len().xpect_eq(1);
		refused(
			"NotAuthorized",
			members
				.put(&Rkeyed::new(
					Rkey::parse(&Tid::now().to_string()).unwrap(),
					GroupSpaceRecord {
						space: SpaceRef::meta(ada()),
						created_at: Timestamp::now(),
					},
				))
				.await,
		);
		club.delete_space().await.unwrap();
		listed().await.xpect_empty();
	}

	/// All a role let someone do ends with the write that takes it away.
	#[beet_core::test]
	async fn a_role_taken_away_takes_its_access() {
		let hosted = group().await;
		let space = club(&hosted).scope().space_ref().unwrap().clone();
		club(&hosted)
			.update_space(SpacePolicy::of_group(&GroupPolicy {
				grants: vec![
					RoleGrant::new(role("keeper"))
						.with_read(true)
						.with_write(true),
				],
				..default()
			}))
			.await
			.unwrap();
		let writer = |repo: Did| WriterState {
			repo,
			repo_rev: Tid::now(),
			data: [0; 32],
			space_rev: None,
		};
		hosted.record_writer(&space, writer(bob())).await.unwrap();
		let credential = |id: &str, reader, approver| HostedCredential {
			id: id.into(),
			space: space.clone(),
			reader: Some(reader),
			approver,
			expiry: Timestamp::now() + Duration::from_hours(1),
			revoked: false,
		};
		let rows = hosted.rows().table();
		for row in [
			credential("bobs", bob(), None),
			credential("through-bob", hosted.did.clone(), Some(bob())),
			credential("the-groups", hosted.did.clone(), None),
		] {
			rows.put(row).await.unwrap();
		}
		let sign_in = |approver: &Did| {
			HostedSignIn::new(
				SignInMeans::Person,
				&ProvenSignIn::new(
					hosted.did.clone(),
					approver.clone(),
					SignInProof::Operator,
				),
				Timestamp::now(),
			)
			.unwrap()
		};
		for approver in [ada(), bob()] {
			hosted.rows().table().put(sign_in(&approver)).await.unwrap();
		}
		let live = async || {
			let mut live = rows
				.get_all()
				.await
				.unwrap()
				.into_iter()
				.filter(|row| !row.revoked)
				.map(|row| row.id.to_string())
				.collect::<Vec<_>>();
			live.sort();
			live
		};
		let writers = async || {
			hosted
				.with_scope(RepoScope::space(space.clone(), hosted.did.clone()))
				.writers()
				.await
				.unwrap()
				.into_iter()
				.filter(|writer| writer.repo != hosted.did)
				.count()
		};
		let sign_ins =
			async || hosted.rows().table::<HostedSignIn>().list().await;
		writers().await.xpect_eq(1);
		// a member still, signed in as before
		members(&hosted)
			.put(&membership(&bob(), [RoleId::MEMBER]))
			.await
			.unwrap();
		writers().await.xpect_eq(0);
		live().await.xpect_eq(vec!["the-groups".to_string()]);
		sign_ins().await.unwrap().len().xpect_eq(2);
		members(&hosted)
			.delete_record(
				&MembershipRecord::COLLECTION,
				&MembershipRecord::rkey_of(&bob()).unwrap(),
			)
			.await
			.unwrap();
		sign_ins().await.unwrap().len().xpect_eq(1);
	}

	/// Whoever signs in to an account founds its group, and is bound by
	/// their roles once someone runs it.
	#[beet_core::test]
	async fn a_group_is_founded_before_it_binds() {
		let hosted = HostedPds::temp().await.unwrap();
		let member = async |hosted: &HostedPds| {
			hosted.approving_member(ada().as_str()).await.unwrap()
		};
		member(&hosted).await.xpect_none();
		Pds::new(hosted.clone())
			.group_members(&hosted.did)
			.unwrap()
			.create_space_under(SpacePolicy::of_group(&GroupPolicy::package()))
			.await
			.unwrap();
		member(&hosted).await.xpect_none();
		member(&group().await).await.xpect_some();
		let (_, held) = group()
			.await
			.approving_member("did:web:eve.example")
			.await
			.unwrap()
			.unwrap();
		held.xpect_eq(ScopeGrants::default());
	}

	/// Whoever runs a group changes its packages' own records as it, at
	/// whichever site serves them.
	#[beet_core::test]
	fn an_admin_changes_a_packages_records() {
		let grants =
			ScopeGrants::union(&RoleRecord::admin().permissions, &ada());
		for method in [
			RecordsClient::GET_RECORD,
			RecordsClient::LIST_RECORDS,
			RecordsClient::CHANGE_RECORD,
		] {
			grants
				.rpc(method.as_str(), "did:web:garden.example#beet_records")
				.xpect_true();
		}
	}
}
