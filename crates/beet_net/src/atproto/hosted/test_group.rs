//! The [`TestPds`] as an atmosphere group's host: the methods a person joins
//! by, a group's sessions held to the roles of the member who approved each,
//! and what a member loses the moment their roles do.
use super::host_repo::*;
use super::pds_call::*;
use super::pds_host::*;
use super::test_pds::*;
use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;
use std::sync::Mutex;

/// The groups a [`TestPds`] hosts, each an account of its [`PdsHost`]'s, and
/// what their own specification asks of a host beside one's: asked of every
/// request before the host answers it.
#[derive(Default)]
pub(super) struct TestGroups {
	hosted: Mutex<HashMap<Did, TestGroup>>,
	/// The group the next sign in for a new account makes, `None` where the
	/// server makes none.
	makes: Mutex<Option<Did>>,
}

/// What the host keeps of a group beside its records.
struct TestGroup {
	/// Who waits to be let in, private to the group.
	requests: Vec<JoinRequest>,
	/// Which member approves the next sign in as the group.
	approver: Did,
}

impl TestPds {
	/// The service a person's calls to join and leave are proxied to: the
	/// host's own did and the specification's fragment.
	fn group_service(host: &PdsHost) -> Result<SmolStr> {
		format!("{}#atgrp", host.did()?).xmap(SmolStr::from).xok()
	}

	/// Host the group `did`, founded by `founder`: its meta and members
	/// spaces, its `admin` and `member` roles and `founder` holding both. It
	/// lets in whoever it invites.
	pub async fn add_group(&self, did: &Did, founder: &Did) -> Result {
		self.add_account(did).await;
		self.add_service(&Self::group_service(&self.host)?, &self.url);
		let group = self.repo(did).await;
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
		lock(&self.groups().hosted).insert(did.clone(), TestGroup {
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
			.await
			.space(SpaceRef::meta(group.clone()))?
			.put(&Rkeyed::new(Rkey::SELF, GroupConfigRecord { join_policy }))
			.await?;
		OK
	}

	/// Have `member` approve each sign in as `group` from here on.
	pub fn approve_as(&self, group: &Did, member: &Did) {
		if let Some(group) = lock(&self.groups().hosted).get_mut(group) {
			group.approver = member.clone();
		}
	}

	/// Make the group `did`, founded by `founder`, at the next sign in that
	/// asks for a new account, which the server says it takes.
	pub async fn make_next(&self, did: &Did, founder: &Did) -> Result {
		self.add_group(did, founder).await?;
		self.begin_accounts(true);
		*lock(&self.groups().makes) = Some(did.clone());
		OK
	}
}

impl TestGroups {
	/// Who approves a sign in as `account`: the account itself, or the member
	/// of a group.
	pub fn approver(&self, account: &Did) -> Did {
		lock(&self.hosted)
			.get(account)
			.map_or_else(|| account.clone(), |group| group.approver.clone())
	}

	/// The group a sign in for a new account makes, `None` where the server
	/// makes none.
	pub fn makes(&self) -> Option<Did> { lock(&self.makes).clone() }

	/// Say `did` is made, so no other sign in makes it.
	pub fn made(&self, did: &Did) {
		lock(&self.makes).take_if(|makes| makes == did);
	}

	/// The answer to a request the specification answers in place of a PDS,
	/// one of its own methods or one the caller's roles do not allow, `None`
	/// where it is the host's to answer.
	pub async fn answer(
		&self,
		host: &PdsHost,
		parts: &RequestParts,
		body: &Bytes,
	) -> Option<Response> {
		let path = parts.path_string();
		let method = path.strip_prefix("/xrpc/")?;
		// a host passes a proxied call on itself
		if parts.method() == &HttpMethod::Options
			|| parts.headers().first_raw(XrpcPds::PROXY_HEADER).is_some()
			|| lock(&self.hosted).is_empty()
		{
			return None;
		}
		let answered = async {
			let call = PdsCall::read(
				Request::from_parts(parts.clone(), body.clone().into()),
				usize::MAX,
			)
			.await?;
			match method.starts_with("org.atgrp.") {
				true => self
					.group_call(host, &Nsid::parse(method)?, &call)
					.await?
					.xsome(),
				false => {
					Self::check_roles(host, method, &call).await?;
					None
				}
			}
			.xok()
		}
		.await;
		match answered {
			Ok(response) => response,
			Err(err) => PdsAnswer::refusal(err).xsome(),
		}
		.map(|response| response.with_header(DpopNonce::HEADER, &host.nonce()))
	}

	/// The group `call` is signed in as and the member who approved it,
	/// `None` for a person's.
	async fn session(
		host: &PdsHost,
		call: &PdsCall,
	) -> Result<Option<(Did, Did)>> {
		let Some(token) = call
			.header("authorization")
			.and_then(|header| header.split_once(' '))
			.and_then(|(_, token)| {
				SessionToken::read(token, &host.options().secret)
			})
		else {
			return Ok(None);
		};
		host.account(&token.did)
			.await?
			.rows()
			.table::<HostedSignIn>()
			.get(token.sign_in.as_str())
			.await?
			.filter(|sign_in| sign_in.approver != token.did.as_str())
			.map(|sign_in| (token.did, Did::parse(&sign_in.approver)))
			.map(|(group, member)| member.map(|member| (group, member)))
			.transpose()
	}

	/// `group`'s own repo of its members space.
	async fn members(host: &PdsHost, group: &Did) -> Result<Pds> {
		Pds::new(host.account(group).await?).group_members(group)
	}

	/// What `member`'s roles let them do acting as `group`, in `space` where
	/// a call names one.
	async fn permissions(
		host: &PdsHost,
		group: &Did,
		member: &Did,
		space: Option<&SpaceRef>,
	) -> Result<ScopeGrants> {
		let members = Self::members(host, group).await?;
		let roles = members
			.get::<MembershipRecord>(&MembershipRecord::rkey_of(member)?)
			.await?
			.map(|membership| membership.value.roles)
			.unwrap_or_default();
		let mut held = vec![SmolStr::from(AtprotoOAuth::ATPROTO)];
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
		ScopeGrants::parse(&held.join(" "), group)
	}

	/// Refuse a call by a session signed in as a group unless the roles of
	/// the member who approved it still allow it.
	async fn check_roles(
		host: &PdsHost,
		method: &str,
		call: &PdsCall,
	) -> Result {
		let Some((group, member)) = Self::session(host, call).await? else {
			return OK;
		};
		let Some((namespace, verb)) = method.rsplit_once('.') else {
			return OK;
		};
		let forbidden = |error: &str| -> Result {
			Err(PdsRefusal::forbidden(
				error,
				"your roles in the group don't allow this",
			)
			.into())
		};
		let input = match call.parts.method() == &HttpMethod::Post
			&& !verb.starts_with("import")
			&& verb != "uploadBlob"
		{
			true => call.input()?,
			false => PdsInput(value!({})),
		};
		let writes = match verb {
			"createRecord" | "putRecord" | "deleteRecord" | "applyWrites" => {
				AskedWrites::read(verb, &input)?.writes
			}
			_ => Vec::new(),
		};
		match namespace {
			"com.atproto.repo" => {
				let held =
					Self::permissions(host, &group, &member, None).await?;
				match writes.iter().all(|(write, _)| {
					held.repo(AskedWrites::action(write), write.collection())
				}) {
					true => OK,
					false => forbidden("Forbidden"),
				}
			}
			"com.atproto.space" | "com.atproto.memberspace" => {
				let space = match (verb, input.text("space")) {
					("createSpace", _) => SpaceRef::keyed(
						group.clone(),
						input.need("spaceType", Nsid::parse)?,
						input.required("skey")?,
					)?
					.xsome(),
					(_, Some(space)) => Some(SpaceRef::parse(space)?),
					_ => call.parsed("space", SpaceRef::parse)?,
				};
				let Some(space) = space else {
					return OK;
				};
				let held =
					Self::permissions(host, &group, &member, Some(&space))
						.await?;
				let manages = match verb {
					"createSpace" => Some("create"),
					"deleteSpace" => Some("delete"),
					"updateSpace" | "putMembers" | "removeMembers"
					| "removeWriter" => Some("update"),
					_ => None,
				};
				if let Some(act) = manages {
					return match held.space(&space, &SpaceAct::Manage(act)) {
						true => OK,
						false => forbidden("NotAuthorized"),
					};
				}
				let allowed = match verb {
					"clearRecords" => {
						held.space(&space, &SpaceAct::Write("delete", "*"))
					}
					_ if !writes.is_empty() => {
						writes.iter().all(|(write, _)| {
							held.space(
								&space,
								&SpaceAct::Write(
									AskedWrites::action(write),
									write.collection().as_str(),
								),
							)
						})
					}
					// a member reads as the group what they read themselves,
					// and holds permissions for the rest
					_ => {
						space.authority != group || {
							let hosted = Self::members(host, &group)
								.await?
								.space(space.clone())?;
							hosted.get_space().await?.is_none()
								|| hosted.member_access(&member).await?.read
								|| held.space(&space, &SpaceAct::Read)
						}
					}
				};
				match allowed {
					true => OK,
					false => forbidden("Forbidden"),
				}
			}
			_ => OK,
		}
	}

	/// Answer one of the specification's own methods: by the group's own
	/// session, or by a person's own PDS in their name.
	async fn group_call(
		&self,
		host: &PdsHost,
		method: &Nsid,
		call: &PdsCall,
	) -> Result<Response> {
		let input = call.input()?;
		let service = TestPds::group_service(host)?;
		if method == &GroupMethod::LIST_JOIN_REQUESTS
			|| method == &GroupMethod::DENY_JOIN_REQUEST
		{
			let caller = host.caller(call).await?;
			caller.rpc(method.as_str(), &service)?;
			let Some((group, member)) = Self::session(host, call).await? else {
				return Err(PdsRefusal::forbidden(
					"NotAuthorized",
					"only a group's session asks who waits to join it",
				)
				.into());
			};
			let held = Self::permissions(host, &group, &member, None).await?;
			if !held.rpc(method.as_str(), &service) {
				return Err(PdsRefusal::forbidden(
					"Forbidden",
					"your roles in the group don't allow this",
				)
				.into());
			}
			return self.answer_requests(&group, method, &input);
		}
		let (person, _) = host
			.service_caller(call, method.clone(), |aud| aud == service)
			.await?;
		self.person_call(host, &person, method, &input).await
	}

	/// Who waits to join `group`, or one of them turned down.
	fn answer_requests(
		&self,
		group: &Did,
		method: &Nsid,
		input: &PdsInput,
	) -> Result<Response> {
		let mut hosted = lock(&self.hosted);
		let requests =
			&mut hosted.get_mut(group).ok_or_else(Self::not_found)?.requests;
		if method == &GroupMethod::LIST_JOIN_REQUESTS {
			return PdsAnswer::json(value!({
				"requests": (Value::from_serde(&requests)?),
			}))
			.xok();
		}
		let denied = input.need("member", Did::parse)?;
		let waiting = requests.len();
		requests.retain(|request| request.member != denied);
		match requests.len() < waiting {
			true => PdsAnswer::done().xok(),
			false => Err(PdsRefusal::new(
				"JoinRequestNotFound",
				"they asked for nothing",
			)
			.into()),
		}
	}

	fn not_found() -> BevyError {
		PdsRefusal::new("GroupNotFound", "no such group").into()
	}

	/// What `person` asks of a group for themself.
	async fn person_call(
		&self,
		host: &PdsHost,
		person: &Did,
		method: &Nsid,
		input: &PdsInput,
	) -> Result<Response> {
		let group = input.need("group", Did::parse)?;
		if !lock(&self.hosted).contains_key(&group) {
			return Err(Self::not_found());
		}
		if method == &GroupMethod::REQUEST_JOIN {
			return self.request_join(host, &group, person, input).await;
		}
		if method == &GroupMethod::CANCEL_JOIN_REQUEST {
			if let Some(group) = lock(&self.hosted).get_mut(&group) {
				group.requests.retain(|request| &request.member != person);
			}
			return PdsAnswer::done().xok();
		}
		if method != &GroupMethod::LEAVE_GROUP {
			return Err(PdsRefusal::new(
				"MethodNotImplemented",
				method.to_string(),
			)
			.into());
		}
		let members = Self::members(host, &group).await?;
		let admins = members
			.list::<MembershipRecord>()
			.await?
			.into_iter()
			.filter(|held| held.value.roles.contains(&RoleId::ADMIN))
			.map(|held| held.rkey().clone())
			.collect::<Vec<_>>();
		let rkey = MembershipRecord::rkey_of(person)?;
		if admins == [rkey.clone()] {
			return Err(PdsRefusal::new(
				"LastConfigurer",
				"the group's only admin cannot leave it",
			)
			.into());
		}
		members
			.delete_record(&MembershipRecord::COLLECTION, &rkey)
			.await?;
		PdsAnswer::done().xok()
	}

	/// Let `person` in by an open policy or an invitation waiting in their
	/// inbox, or keep them waiting where the policy asks for approval.
	async fn request_join(
		&self,
		host: &PdsHost,
		group: &Did,
		person: &Did,
		input: &PdsInput,
	) -> Result<Response> {
		let members = Self::members(host, group).await?;
		let rkey = MembershipRecord::rkey_of(person)?;
		let admitted = |membership: StrongRef| -> Result<Response> {
			PdsAnswer::json(Value::from_serde(&JoinAnswer::Admitted {
				membership,
			})?)
			.xok()
		};
		if let Some(held) = members.get::<MembershipRecord>(&rkey).await? {
			return admitted(held.strong_ref());
		}
		let inbox = members.space(SpaceRef::inbox(person.clone()))?;
		let named = input.text("invite");
		let invite = inbox
			.list::<InviteRecord>()
			.await?
			.into_iter()
			.filter(|invite| !invite.value.is_expired(Timestamp::now()))
			.find(|invite| {
				named.is_none_or(|named| named == invite.uri.to_string())
			});
		if named.is_some() && invite.is_none() {
			return Err(PdsRefusal::new(
				"InvalidInvite",
				"the invitation is gone or has expired",
			)
			.into());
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
			return members
				.put(&Rkeyed::new(
					rkey,
					MembershipRecord::new([RoleId::MEMBER]),
				))
				.await?
				.xmap(admitted);
		}
		if policy != Some(JoinPolicy::Approval) {
			return Err(PdsRefusal::new(
				"JoinClosed",
				"the group lets in only who it invites",
			)
			.into());
		}
		let mut hosted = lock(&self.hosted);
		let requests =
			&mut hosted.get_mut(group).ok_or_else(Self::not_found)?.requests;
		let waiting = requests
			.iter()
			.find(|request| &request.member == person)
			.cloned();
		let request = waiting.unwrap_or_else(|| {
			let request = JoinRequest {
				member: person.clone(),
				created_at: Timestamp::now(),
				message: input.text("message").map(SmolStr::new),
			};
			requests.push(request.clone());
			request
		});
		PdsAnswer::json(Value::from_serde(&JoinAnswer::Pending { request })?)
			.xok()
	}

	/// Bring what the host holds of each group in line with its records, as
	/// one of them may have just changed: a request answered is gone, the
	/// sessions a former member approved end, and an account that lost a
	/// space's read loses its credentials there, and with its write its
	/// place among the writers.
	pub async fn settle(&self, host: &PdsHost) -> Result {
		let groups = lock(&self.hosted).keys().cloned().collect::<Vec<_>>();
		for group in groups {
			let account = host.account(&group).await?;
			let current = Self::members(host, &group)
				.await?
				.list::<MembershipRecord>()
				.await?
				.into_iter()
				.map(|held| Did::parse(held.rkey().as_str()))
				.collect::<Result<HashSet<_>>>()?;
			if let Some(group) = lock(&self.hosted).get_mut(&group) {
				group
					.requests
					.retain(|request| !current.contains(&request.member));
			}
			let sign_ins = account.rows().table::<HostedSignIn>();
			for sign_in in sign_ins.get_all().await? {
				let approver = Did::parse(&sign_in.approver)?;
				if approver != group && !current.contains(&approver) {
					sign_ins.remove(sign_in.key()).await?;
				}
			}
			let credentials = account.rows().table::<HostedCredential>();
			for mut credential in credentials.get_all().await? {
				if !credential.revoked
					&& account.space_row(&credential.space).await?.is_some()
					&& !account
						.rights(&credential.space, credential.reader.as_ref())
						.await?
						.read
				{
					credential.revoked = true;
					credentials.put(credential).await?;
				}
			}
			for (created, _) in account.spaces().await?.into_values() {
				let Some(HostedSpace { space, .. }) = created else {
					continue;
				};
				let repo = account
					.with_scope(RepoScope::space(space.clone(), group.clone()));
				for writer in repo.writers().await? {
					if !account.rights(&space, Some(&writer.repo)).await?.write
					{
						repo.remove_writer(&writer.repo).await?;
					}
				}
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
	async fn garden() -> TestPds {
		let host = TestPds::spawn(bob()).await;
		host.add_account(&ada()).await;
		host.add_group(&group(), &ada()).await.unwrap();
		host
	}

	/// The repo of a login as `did`.
	async fn account(host: &TestPds, did: &Did) -> Pds {
		host.pds(&host.login_as(did).await).0
	}

	async fn person(host: &TestPds, did: &Did) -> PersonGroups {
		PersonGroups::new(account(host, did).await)
			.with_resolver(host.resolver())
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
		let host = garden().await;
		let garden = account(&host, &group()).await;
		let members = GroupRoster::new(garden.clone());
		let package = package(&garden).await;
		// who never looked has no inbox to reach
		members
			.invite(&bob(), InviteRecord::new())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("has no inbox");

		let account = account(&host, &bob()).await;
		let groups =
			PersonGroups::new(account.clone()).with_resolver(host.resolver());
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
		let host = garden().await;
		let members = GroupRoster::new(account(&host, &group()).await);
		let groups = person(&host, &bob()).await;
		groups
			.join(&group(), None)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("JoinClosed");

		host.set_join_policy(&group(), JoinPolicy::Approval)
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

		host.set_join_policy(&group(), JoinPolicy::Open)
			.await
			.unwrap();
		ask().await.xpect_eq(JoinOutcome::Joined);
	}

	/// An invitation declined is gone from the inbox until the group invites
	/// them again, and one that lapsed lets nobody in.
	#[beet_core::test]
	async fn an_invitation_is_declined_or_lapses() {
		let host = garden().await;
		let members = GroupRoster::new(account(&host, &group()).await);
		let groups = person(&host, &bob()).await;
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
		let host = garden().await;
		let admin = account(&host, &group()).await;
		let package = package(&admin).await;
		let members = GroupRoster::new(admin);
		members
			.admit(&bob(), vec![RoleId::ADMIN, RoleId::MEMBER])
			.await
			.unwrap();
		host.approve_as(&group(), &bob());
		let garden = account(&host, &group()).await;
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
		let host = garden().await;
		let session = AtprotoSignIn::public(group().as_str())
			.with_pds(host.url.as_str())
			.with_scope("atproto include:org.atgrp.authManageMembers")
			.with_presenter(|url| Box::pin(TestPds::approve(url)))
			.login(&crate::oauth::threaded_world())
			.await
			.unwrap();
		let garden = host.pds(&session).0;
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
		let host = TestPds::spawn(ada()).await;
		host.begin_accounts(false);
		let sign_in = AtprotoSignIn::create(host.url.as_str())
			.with_resolver(host.resolver())
			.with_presenter(|url| Box::pin(TestPds::approve(url)));
		let world = crate::oauth::threaded_world();
		sign_in
			.login(&world)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("begins no account");
		host.make_next(&group(), &ada()).await.unwrap();
		host.set_handle(&group(), "garden.pds.example").await;
		let session = sign_in.login(&world).await.unwrap();
		session.did.clone().xpect_eq(group());
		session
			.handle
			.as_deref()
			.xpect_eq(Some("garden.pds.example"));
		GroupRoster::new(host.pds(&session).0).list().await.unwrap()[0]
			.did
			.clone()
			.xpect_eq(ada());
	}
}
