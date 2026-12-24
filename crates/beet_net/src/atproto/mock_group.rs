//! The [`MockPds`] as an atmosphere group's host: the methods a person joins
//! by, a group's sessions held to the roles of the member who approved each,
//! and what a member loses the moment their roles do.
use super::mock_pds::*;
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use std::sync::Mutex;

/// What the host keeps of a group beside its records.
pub(super) struct MockGroup {
	/// Who waits to be let in, private to the group.
	requests: Vec<JoinRequest>,
	/// Which member approves the next sign in as the group.
	approver: Did,
}

impl MockPds {
	/// The service a person's calls to join and leave are proxied to, the
	/// mock's own did and the specification's fragment.
	pub const GROUP_SERVICE: &'static str = "did:web:localhost#atgrp";

	/// Host the group `did`, founded by `founder`: its meta and members spaces, its `admin` and `member` roles and `founder`
	/// holding both. It lets in whoever it invites.
	pub async fn add_group(&self, did: &Did, founder: &Did) -> Result {
		self.add_account(did);
		let group = self.repo(did);
		let policy = |member: RoleGrant| {
			SpacePolicy::of_group(&GroupPolicy {
				grants: vec![
					RoleGrant::new(RoleId::ADMIN)
						.with_read(true)
						.with_write(true),
					member,
				],
				..default()
			})
		};
		let member = RoleGrant::new(RoleId::MEMBER).with_read(true);
		let meta = group.space(SpaceRef::meta(did.clone()))?;
		meta.create_space_under(policy(member.clone())).await?;
		meta.put(&Rkeyed::new(
			Rkey::SELF,
			GroupAboutRecord::new("Garden club"),
		))
		.await?;
		let members = group.group_members(did)?;
		members
			.create_space_under(policy(member.with_write(true)))
			.await?;
		for (role, record) in [
			(RoleId::ADMIN, RoleRecord::admin()),
			(RoleId::MEMBER, RoleRecord::member()),
		] {
			members.put(&Rkeyed::new(role.rkey(), record)).await?;
		}
		members
			.put(&Rkeyed::new(
				MembershipRecord::rkey_of(founder)?,
				MembershipRecord::new([RoleId::ADMIN, RoleId::MEMBER]),
			))
			.await?;
		self.set_join_policy(did, JoinPolicy::Invite).await?;
		self.state
			.lock()
			.unwrap()
			.groups
			.insert(did.clone(), MockGroup {
				requests: Vec::new(),
				approver: founder.clone(),
			});
		OK
	}

	/// Have `group` let people in by `join_policy`.
	pub async fn set_join_policy(
		&self,
		group: &Did,
		join_policy: JoinPolicy,
	) -> Result {
		self.repo(group)
			.space(SpaceRef::meta(group.clone()))?
			.put(&Rkeyed::new(Rkey::SELF, GroupConfigRecord { join_policy }))
			.await?;
		OK
	}

	/// Have `member` approve each sign in as `group` from here on.
	pub fn approve_as(&self, group: &Did, member: &Did) {
		if let Some(group) = self.state.lock().unwrap().groups.get_mut(group) {
			group.approver = member.clone();
		}
	}

	/// Make the group `did`, founded by `founder`, at the next sign in that
	/// asks for a new account, which the server says it takes.
	pub async fn make_next(&self, did: &Did, founder: &Did) -> Result {
		self.add_group(did, founder).await?;
		self.state.lock().unwrap().makes = Some(did.clone());
		OK
	}
}

impl MockState {
	/// Who approves a sign in as `account`, `None` where it is a person's.
	pub(super) fn approver(&self, account: &Did) -> Option<Did> {
		self.groups.get(account).map(|group| group.approver.clone())
	}

	/// The roles `member` holds in `group`.
	async fn roles(
		state: &Arc<Mutex<Self>>,
		group: &Did,
		member: &Did,
	) -> Result<Vec<RoleId>> {
		Self::group_repo(state, group)?
			.get::<MembershipRecord>(&MembershipRecord::rkey_of(member)?)
			.await?
			.map(|membership| membership.value.roles)
			.unwrap_or_default()
			.xok()
	}

	/// `group`'s own repo of its members space.
	fn group_repo(state: &Arc<Mutex<Self>>, group: &Did) -> Result<Pds> {
		Self::hosted(state, group)
			.ok_or_else(|| bevyhow!("GroupNotFound: {group} is not hosted"))?
			.group_members(group)
	}

	/// What `member`'s roles let them do acting as `group`, in `space` where
	/// a call names one: a scope, each set written out.
	async fn permissions(
		state: &Arc<Mutex<Self>>,
		group: &Did,
		member: &Did,
		space: Option<&SpaceRef>,
	) -> Result<String> {
		let roles = Self::roles(state, group, member).await?;
		let members = Self::group_repo(state, group)?;
		let mut held = Vec::<SmolStr>::new();
		for role in &roles {
			if let Some(role) = members.get::<RoleRecord>(&role.rkey()).await? {
				held.extend(role.value.permissions);
			}
		}
		if let Some(space) = space.filter(|space| &space.authority == group)
			&& let Some(policy) =
				members.space(space.clone())?.get_space().await?
			&& let Some(policy) = policy.group()?
		{
			held.extend(
				policy
					.grants
					.into_iter()
					.filter(|grant| roles.contains(&grant.role))
					.flat_map(|grant| grant.permissions),
			);
		}
		PermissionSet::expand(&held.join(" ")).xok()
	}

	/// Refuse `call` by a session signed in as a group unless the roles of
	/// the member who approved it still allow it.
	pub(super) async fn check_roles(
		state: &Arc<Mutex<Self>>,
		grant: &Grant,
		space: Option<&SpaceRef>,
		call: &Call,
	) -> Result<Option<Response>> {
		let Some(member) = &grant.member else {
			return Ok(None);
		};
		// a member reads as the group what they read themselves, and holds
		// permissions for the rest
		if call.is_space_read() {
			let Some(space) =
				space.filter(|space| space.authority == grant.account)
			else {
				return Ok(None);
			};
			let hosted = Self::group_repo(state, &grant.account)?
				.space(space.clone())?;
			if hosted.get_space().await?.is_none()
				|| hosted.member_access(member).await?.read
			{
				return Ok(None);
			}
		}
		let held =
			Self::permissions(state, &grant.account, member, space).await?;
		let forbidden = |error: &str| {
			refuse(
				StatusCode::FORBIDDEN,
				error,
				"your roles in the group don't allow this",
			)
		};
		if call.is_space() {
			let error = match call.is_managing() {
				true => "NotAuthorized",
				false => "Forbidden",
			};
			return SpaceScope::check(&held, &grant.account, space, call)
				.err()
				.map(|_| forbidden(error))
				.xok();
		}
		call.public_collections()
			.iter()
			.any(|collection| !Grant::scope_writes(&held, collection))
			.then(|| forbidden("Forbidden"))
			.xok()
	}

	/// A call of the group host's own methods, `caller` the account making
	/// it and `member` the member a group's session acts by.
	pub(super) async fn group_call(
		state: &Arc<Mutex<Self>>,
		caller: &Did,
		member: Option<&Did>,
		method: &str,
		body: &Value,
	) -> Response {
		match Self::group_method(state, caller, member, method, body).await {
			Ok(response) => response,
			Err(err) => emulator_error(err),
		}
	}

	async fn group_method(
		state: &Arc<Mutex<Self>>,
		caller: &Did,
		member: Option<&Did>,
		method: &str,
		body: &Value,
	) -> Result<Response> {
		let is = |nsid: Nsid| nsid.as_str() == method;
		// the group's own side, by its session
		if is(GroupMethod::LIST_JOIN_REQUESTS)
			|| is(GroupMethod::DENY_JOIN_REQUEST)
		{
			let Some(member) = member else {
				return Ok(refuse(
					StatusCode::FORBIDDEN,
					"NotAuthorized",
					"only a group's session asks who waits to join it",
				));
			};
			let held = Self::permissions(state, caller, member, None).await?;
			if !Self::grants_method(&held, method, MockPds::GROUP_SERVICE) {
				return Ok(refuse(
					StatusCode::FORBIDDEN,
					"Forbidden",
					"your roles in the group don't allow this",
				));
			}
			let mut state = state.lock().unwrap();
			let Some(group) = state.groups.get_mut(caller) else {
				return Ok(bad_request("GroupNotFound", "no such group"));
			};
			if is(GroupMethod::LIST_JOIN_REQUESTS) {
				return json(value!({
					"requests": (Value::from_serde(&group.requests)?),
				}))
				.xok();
			}
			let denied = Did::parse(body["member"].as_str()?)?;
			let waiting = group.requests.len();
			group.requests.retain(|request| request.member != denied);
			return match group.requests.len() < waiting {
				true => json(value!({})),
				false => {
					bad_request("JoinRequestNotFound", "they asked for nothing")
				}
			}
			.xok();
		}
		// a person's side, by their own account
		let group = Did::parse(body["group"].as_str()?)?;
		if !state.lock().unwrap().groups.contains_key(&group) {
			return Ok(bad_request("GroupNotFound", "no such group"));
		}
		if is(GroupMethod::REQUEST_JOIN) {
			return Self::request_join(state, &group, caller, body).await;
		}
		if is(GroupMethod::CANCEL_JOIN_REQUEST) {
			if let Some(group) = state.lock().unwrap().groups.get_mut(&group) {
				group.requests.retain(|request| &request.member != caller);
			}
			return json(value!({})).xok();
		}
		if is(GroupMethod::LEAVE_GROUP) {
			let members = Self::group_repo(state, &group)?;
			let admins = members
				.list::<MembershipRecord>()
				.await?
				.into_iter()
				.filter(|held| held.value.roles.contains(&RoleId::ADMIN))
				.map(|held| held.rkey().clone())
				.collect::<Vec<_>>();
			let rkey = MembershipRecord::rkey_of(caller)?;
			if admins == [rkey.clone()] {
				return Ok(bad_request(
					"LastConfigurer",
					"the group's only admin cannot leave it",
				));
			}
			members
				.delete_record(&MembershipRecord::COLLECTION, &rkey)
				.await?;
			Self::settle(state, &group).await?;
			return json(value!({})).xok();
		}
		bad_request("MethodNotImplemented", method).xok()
	}

	/// Let `person` in by an open policy or an invitation waiting in their
	/// inbox, or keep them waiting where the policy asks for approval.
	async fn request_join(
		state: &Arc<Mutex<Self>>,
		group: &Did,
		person: &Did,
		body: &Value,
	) -> Result<Response> {
		let members = Self::group_repo(state, group)?;
		let rkey = MembershipRecord::rkey_of(person)?;
		let admitted = |membership: StrongRef| -> Result<Response> {
			json(Value::from_serde(&JoinAnswer::Admitted { membership })?).xok()
		};
		if let Some(held) = members.get::<MembershipRecord>(&rkey).await? {
			return admitted(held.strong_ref());
		}
		let inbox = members.space(SpaceRef::inbox(person.clone()))?;
		let named = body["invite"].as_str().ok();
		let invite = inbox
			.list::<InviteRecord>()
			.await?
			.into_iter()
			.filter(|invite| !invite.value.is_expired(Timestamp::now()))
			.find(|invite| {
				named.is_none_or(|named| named == invite.uri.to_string())
			});
		if named.is_some() && invite.is_none() {
			return Ok(bad_request(
				"InvalidInvite",
				"the invitation is gone or has expired",
			));
		}
		let policy = members
			.space(SpaceRef::meta(group.clone()))?
			.get::<GroupConfigRecord>(&Rkey::SELF)
			.await?
			.map(|config| config.value.join_policy);
		if let Some(invite) = &invite {
			inbox
				.delete_record(&InviteRecord::COLLECTION, invite.rkey())
				.await?;
		}
		if invite.is_some() || policy == Some(JoinPolicy::Open) {
			let membership = members
				.put(&Rkeyed::new(
					rkey,
					MembershipRecord::new([RoleId::MEMBER]),
				))
				.await?;
			Self::settle(state, group).await?;
			return admitted(membership);
		}
		if policy != Some(JoinPolicy::Approval) {
			return Ok(bad_request(
				"JoinClosed",
				"the group lets in only who it invites",
			));
		}
		let mut state = state.lock().unwrap();
		let requests = &mut state.groups.get_mut(group).unwrap().requests;
		let waiting = requests
			.iter()
			.find(|request| &request.member == person)
			.cloned();
		let request = waiting.unwrap_or_else(|| {
			let request = JoinRequest {
				member: person.clone(),
				created_at: Timestamp::now(),
				message: body["message"].as_str().ok().map(SmolStr::new),
			};
			requests.push(request.clone());
			request
		});
		json(Value::from_serde(&JoinAnswer::Pending { request })?).xok()
	}

	/// Bring what the host holds of `group` in line with its records once
	/// its members, roles or a policy change: a request answered is gone,
	/// the sessions a former member approved end, and an account that lost
	/// a space's read loses its credentials there, and with its write its
	/// place among the writers.
	pub(super) async fn settle(
		state: &Arc<Mutex<Self>>,
		group: &Did,
	) -> Result {
		if !state.lock().unwrap().groups.contains_key(group) {
			return OK;
		}
		let members = Self::group_repo(state, group)?;
		let current = members
			.list::<MembershipRecord>()
			.await?
			.into_iter()
			.map(|held| Did::parse(held.rkey().as_str()))
			.collect::<Result<HashSet<_>>>()?;
		let (credentials, writers) = {
			let mut state = state.lock().unwrap();
			if let Some(group) = state.groups.get_mut(group) {
				group
					.requests
					.retain(|request| !current.contains(&request.member));
			}
			let holds = |grant: &Grant| {
				&grant.account != group
					|| grant
						.member
						.as_ref()
						.is_none_or(|member| current.contains(member))
			};
			state.access.retain(|_, grant| holds(grant));
			state.refresh.retain(|_, grant| holds(grant));
			state.host.issued_by(group)
		};
		for (credential, space, reader) in credentials {
			let hosted = members.space(space)?;
			if !hosted.member_access(&reader).await?.read
				&& !hosted
					.get_space()
					.await?
					.is_some_and(|policy| policy.public_read())
			{
				state.lock().unwrap().host.revoke(credential);
			}
		}
		for (space, writer) in writers {
			if !members
				.space(space.clone())?
				.member_access(&writer)
				.await?
				.write
			{
				state.lock().unwrap().host.drop_writer(&space, &writer);
			}
		}
		OK
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	fn group() -> Did {
		Did::parse("did:plc:gardengardengardengarden").unwrap()
	}
	fn ada() -> Did { Did::parse("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb").unwrap() }
	fn bob() -> Did { Did::parse("did:plc:cccccccccccccccccccccccc").unwrap() }

	/// The garden club, founded by Ada, whose first account is Bob's.
	async fn garden() -> MockPds {
		let mock = MockPds::spawn(bob()).await;
		mock.add_account(&ada());
		mock.add_group(&group(), &ada()).await.unwrap();
		mock
	}

	/// The repo of a login as `did`.
	async fn account(mock: &MockPds, did: &Did) -> Pds {
		mock.pds(&mock.login_as(did).await).0
	}

	async fn person(mock: &MockPds, did: &Did) -> PersonGroups {
		PersonGroups::new(account(mock, did).await)
			.with_resolver(mock.resolver())
	}

	/// The group's package `todos`, every member reading it.
	async fn package(group: &Pds) -> SpaceRef {
		let package = group.package_space("todos").unwrap();
		package
			.create_space_under(SpacePolicy::of_group(&GroupPolicy::package()))
			.await
			.unwrap();
		package.scope().space_ref().unwrap().clone()
	}

	/// Invited, a person sees it, takes it up, reads what a member reads and
	/// is on the roster, and once they leave reads it no more.
	#[beet_core::test]
	async fn an_invited_person_joins_and_leaves() {
		let mock = garden().await;
		let garden = account(&mock, &group()).await;
		let members = GroupRoster::new(garden.clone());
		let package = package(&garden).await;
		// who never looked has no inbox to reach
		members
			.invite(&bob(), InviteRecord::new())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("has no inbox");

		let account = account(&mock, &bob()).await;
		let groups =
			PersonGroups::new(account.clone()).with_resolver(mock.resolver());
		groups.invitations().await.unwrap().xpect_empty();
		// inviting again leaves one invitation
		for message in ["Come and dig", "Do come and dig"] {
			members
				.invite(&bob(), InviteRecord::new().with_message(message))
				.await
				.unwrap();
		}
		let invitations = groups.invitations().await.unwrap();
		invitations.len().xpect_eq(1);
		invitations[0].group.clone().xpect_eq(group());
		invitations[0]
			.invite
			.message
			.as_deref()
			.xpect_eq(Some("Do come and dig"));

		groups
			.join(&group(), None)
			.await
			.unwrap()
			.xpect_eq(JoinOutcome::Joined);
		groups.invitations().await.unwrap().xpect_empty();
		groups.list().await.unwrap().xpect_eq(vec![JoinedGroup {
			group: group(),
			name: "Garden club".into(),
			roles: vec![RoleId::MEMBER],
		}]);
		members
			.list()
			.await
			.unwrap()
			.into_iter()
			.map(|member| (member.did, member.is_confirmed))
			.collect::<Vec<_>>()
			.xpect_eq(vec![(ada(), false), (bob(), true)]);
		let read = account.scoped(RepoScope::space(package, group())).unwrap();
		read.get::<SpacePolicyRecord>(&Rkey::SELF)
			.await
			.unwrap()
			.xpect_some();

		groups.leave(&group()).await.unwrap();
		groups.list().await.unwrap().xpect_empty();
		read.get::<SpacePolicyRecord>(&Rkey::SELF)
			.await
			.unwrap_err();
		members.list().await.unwrap().len().xpect_eq(1);
	}

	/// An open group lets anyone in, one approving keeps them waiting until
	/// a member who may lets them in or turns them down, and one inviting
	/// lets in nobody else.
	#[beet_core::test]
	async fn each_policy_lets_in_who_it_should() {
		let mock = garden().await;
		let members = GroupRoster::new(account(&mock, &group()).await);
		let groups = person(&mock, &bob()).await;
		groups
			.join(&group(), None)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("JoinClosed");

		mock.set_join_policy(&group(), JoinPolicy::Approval)
			.await
			.unwrap();
		let ask = async || groups.join(&group(), Some("I dig")).await.unwrap();
		ask().await.xpect_eq(JoinOutcome::Waiting);
		// asking again is the same request
		ask().await.xpect_eq(JoinOutcome::Waiting);
		let requests = members.requests().await.unwrap();
		requests.len().xpect_eq(1);
		requests[0].message.as_deref().xpect_eq(Some("I dig"));
		members.deny(&bob()).await.unwrap();
		members.requests().await.unwrap().xpect_empty();
		members.deny(&bob()).await.unwrap_err();
		ask().await;
		groups.cancel(&group()).await.unwrap();
		members.requests().await.unwrap().xpect_empty();
		ask().await;
		members.admit(&bob(), vec![RoleId::MEMBER]).await.unwrap();
		members.requests().await.unwrap().xpect_empty();
		// in already, so asking again confirms
		ask().await.xpect_eq(JoinOutcome::Joined);
		groups.leave(&group()).await.unwrap();

		mock.set_join_policy(&group(), JoinPolicy::Open)
			.await
			.unwrap();
		ask().await.xpect_eq(JoinOutcome::Joined);
	}

	/// An invitation declined is gone from the inbox until the group invites
	/// them again, and one that lapsed lets nobody in.
	#[beet_core::test]
	async fn an_invitation_is_declined_or_lapses() {
		let mock = garden().await;
		let members = GroupRoster::new(account(&mock, &group()).await);
		let groups = person(&mock, &bob()).await;
		groups.decline(&group()).await.unwrap_err();
		groups.inbox().await.unwrap();
		members.invite(&bob(), InviteRecord::new()).await.unwrap();
		groups.decline(&group()).await.unwrap();
		groups.invitations().await.unwrap().xpect_empty();

		let lapsed = InviteRecord::new()
			.with_expires_at(Timestamp::now() - Duration::from_secs(1));
		members.invite(&bob(), lapsed).await.unwrap();
		groups.invitations().await.unwrap()[0]
			.is_expired()
			.xpect_true();
		groups
			.join(&group(), None)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("has expired");
		// taken back
		members.deny(&bob()).await.unwrap();
		groups.invitations().await.unwrap().xpect_empty();
	}

	/// A session signed in as the group acts by the roles its member holds
	/// as each call is made: it narrows the moment a role goes, naming what
	/// it lacks, and ends with the membership.
	#[beet_core::test]
	async fn a_session_narrows_with_its_member() {
		let mock = garden().await;
		let admin = account(&mock, &group()).await;
		let package = package(&admin).await;
		let members = GroupRoster::new(admin);
		members
			.admit(&bob(), vec![RoleId::ADMIN, RoleId::MEMBER])
			.await
			.unwrap();
		mock.approve_as(&group(), &bob());
		let garden = account(&mock, &group()).await;
		let space = garden.space(package).unwrap();
		let note = || {
			Rkeyed::new(
				Rkey::parse("main").unwrap(),
				value!({ "k": "v" }).try_into().unwrap(),
			)
		};
		let collection = nsid!("com.example.note");
		let release = nsid!("org.beet.release");
		space.put_record(&collection, note()).await.unwrap();
		garden.put_record(&release, note()).await.unwrap();

		members.admit(&bob(), vec![RoleId::MEMBER]).await.unwrap();
		space
			.put_record(&collection, note())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains(
				"space:org.beet.space.package?collection=com.example.note&action=create",
			)
			.xpect_contains("beet roles/set");
		garden
			.put_record(&release, note())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("repo:org.beet.release?action=create");

		members.remove(&bob()).await.unwrap();
		garden.put_record(&release, note()).await.unwrap_err();
	}

	/// A session granted less than a beet login asks works for what it was
	/// given, and a write beyond it names the permission and the way to it.
	#[beet_core::test]
	async fn a_session_given_less_names_what_it_lacks() {
		let mock = garden().await;
		let session = AtprotoSignIn::public(group().as_str())
			.with_pds(mock.url.as_str())
			.with_scope("atproto include:org.atgrp.authManageMembers")
			.with_presenter(|url| Box::pin(MockPds::approve(url)))
			.login(&crate::oauth::threaded_world())
			.await
			.unwrap();
		let garden = mock.pds(&session).0;
		let members = GroupRoster::new(garden.clone());
		members.admit(&bob(), vec![RoleId::MEMBER]).await.unwrap();
		members
			.repo()
			.unwrap()
			.put(&Rkeyed::new(RoleId::MEMBER.rkey(), RoleRecord::member()))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains(
				"space:org.atgrp.members?collection=org.atgrp.role&action=create",
			)
			.xpect_contains("beet atproto/login");
	}

	/// A sign in for a new account signs its founder in as the group made,
	/// and a host making none that way says so.
	#[beet_core::test]
	async fn a_sign_in_makes_a_group() {
		let mock = MockPds::spawn(ada()).await;
		let sign_in = AtprotoSignIn::create(mock.url.as_str())
			.with_resolver(mock.resolver())
			.with_presenter(|url| Box::pin(MockPds::approve(url)));
		let world = crate::oauth::threaded_world();
		sign_in
			.login(&world)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("makes no account");
		mock.make_next(&group(), &ada()).await.unwrap();
		mock.set_handle(&group(), "garden.example");
		let session = sign_in.login(&world).await.unwrap();
		session.did.clone().xpect_eq(group());
		session.handle.as_deref().xpect_eq(Some("garden.example"));
		GroupRoster::new(mock.pds(&session).0)
			.list()
			.await
			.unwrap()[0]
			.did
			.clone()
			.xpect_eq(ada());
	}
}
