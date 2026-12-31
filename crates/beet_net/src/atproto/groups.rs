//! Being in an atmosphere group, from both its sides: [`PersonGroups`], what
//! a person does as themselves, and [`GroupRoster`], what a group does as
//! itself. The records are `beet_core::atproto`'s.
//!
//! ```mermaid
//! flowchart TD
//! 	open["PersonGroups::inbox: the person's inbox made"] --> invite["GroupRoster::invite: an InviteRecord written there"]
//! 	invite --> read["PersonGroups::invitations"]
//! 	read -->|join| admitted
//! 	read -->|decline| dropped["the group dropped from the inbox's writers"]
//! 	ask["PersonGroups::join, uninvited"] -->|open| admitted
//! 	ask -->|approval| waiting["GroupRoster::requests"]
//! 	waiting -->|a membership written, then join again| admitted
//! 	waiting -->|deny| gone
//! 	admitted["a MembershipRecord, and the person's own ConfirmationRecord"] -->|leave| gone["neither"]
//! ```
use crate::prelude::*;
use beet_core::prelude::*;

/// An xrpc call's answer, a refusal its [`XrpcError`].
pub(super) async fn answered(
	method: &Nsid,
	response: Response,
) -> Result<Response> {
	match response.status().is_ok() {
		true => response.xok(),
		false => Err(XrpcError::read(method.as_str(), response).await.into()),
	}
}

/// Every item of the list `name` that `method` answers, asked with `params`
/// a page at a time through `send`.
pub(super) async fn listed<T: DeserializeOwned, Fut>(
	method: &Nsid,
	name: &str,
	params: &[(&str, String)],
	send: impl Fn(Request) -> Fut,
) -> Result<Vec<T>>
where
	Fut: Future<Output = Result<Response>>,
{
	XrpcPds::every_page(|cursor| {
		let request = params
			.iter()
			.map(|(param, value)| (*param, value.clone()))
			.chain(cursor.map(|cursor| ("cursor", cursor.to_string())))
			.fold(
				Request::get(Nsid::xrpc_path(method)),
				|request, (param, value)| request.with_param(param, &value),
			);
		let sent = send(request);
		async move {
			let answer =
				answered(method, sent.await?).await?.json::<Value>().await?;
			(
				answer[name].clone().into_serde::<Vec<T>>()?,
				answer["cursor"].as_str().ok().map(SmolStr::new),
			)
				.xok()
		}
	})
	.await
}

impl Pds {
	/// A token this account's PDS signs for one call of `method` at the
	/// service `aud` names, made without passing through it.
	///
	/// ## Errors
	/// Errors where it signs none, ie to a session not granted the method
	/// ([`AtprotoOAuth::rpc_scope`]).
	pub async fn service_token(
		&self,
		aud: &str,
		method: &Nsid,
	) -> Result<String> {
		#[derive(Deserialize)]
		struct Signed {
			token: String,
		}
		let sign = nsid!("com.atproto.server.getServiceAuth");
		let request = Request::get(Nsid::xrpc_path(&sign))
			.with_param("aud", aud)
			.with_param("lxm", method.as_str());
		answered(&sign, self.xrpc(request).await?)
			.await?
			.json::<Signed>()
			.await?
			.token
			.xok()
	}
}

/// A person's own side of the groups they are in, asked to or would join,
/// through their account: their inbox, their confirmations and the calls
/// their PDS signs to a group's host.
#[derive(Clone)]
pub struct PersonGroups {
	pub(super) account: Pds,
	pub(super) resolver: DidResolver,
}

/// An invitation in a person's inbox.
#[derive(Debug, Clone, PartialEq)]
pub struct GroupInvitation {
	/// The group inviting them.
	pub group: Did,
	/// What it is called, see [`PersonGroups::name`].
	pub name: SmolStr,
	/// Where the invitation is.
	pub uri: AtUri,
	/// What it says.
	pub invite: InviteRecord,
}

impl GroupInvitation {
	/// Whether it lets nobody in any longer.
	pub fn is_expired(&self) -> bool {
		self.invite.is_expired(Timestamp::now())
	}
}

/// A group a person confirmed they are in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinedGroup {
	/// The group.
	pub group: Did,
	/// What it is called, see [`PersonGroups::name`].
	pub name: SmolStr,
	/// The roles they hold, none where the group has since let them go.
	pub roles: Vec<RoleId>,
}

/// How a person's asking to join a group was answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JoinOutcome {
	/// They are in, their confirmation written.
	Joined,
	/// They wait for a member who may let them in, and ask again to learn
	/// whether one did.
	Waiting,
}

impl PersonGroups {
	/// The groups of the person `account` is signed in as.
	pub fn new(account: Pds) -> Self {
		Self {
			account,
			resolver: default(),
		}
	}

	/// Resolve dids through `resolver` rather than the public directory.
	pub fn with_resolver(mut self, resolver: DidResolver) -> Self {
		self.resolver = resolver;
		self
	}

	/// The inbox groups write the person's invitations in, made here the
	/// first time: until it is, no group can reach them.
	pub async fn inbox(&self) -> Result<Pds> {
		let inbox = self
			.account
			.space(SpaceRef::inbox(self.account.did().clone()))?;
		inbox.create_space_under(SpacePolicy::inbox()).await?;
		inbox.xok()
	}

	/// Every invitation in the person's inbox, the lapsed ones among them,
	/// in the order they were written.
	pub async fn invitations(&self) -> Result<Vec<GroupInvitation>> {
		let inbox = self.inbox().await?;
		let mut invitations = Vec::new();
		for writer in inbox.list_writers().await? {
			if &writer.repo == self.account.did() {
				continue;
			}
			// one group's host out of reach hides no other's invitation
			match self.invitations_of(&inbox, &writer.repo).await {
				Ok(of_group) => invitations.extend(of_group),
				Err(err) => {
					warn!("{}'s invitations did not read: {err}", writer.repo)
				}
			}
		}
		invitations.sort_by_key(|invitation| invitation.invite.created_at);
		invitations.xok()
	}

	/// The invitations `group` wrote in `inbox`: read from the group's own
	/// repo there, so none is another's in its name.
	async fn invitations_of(
		&self,
		inbox: &Pds,
		group: &Did,
	) -> Result<Vec<GroupInvitation>> {
		let written = inbox
			.scoped(RepoScope::space(
				SpaceRef::inbox(self.account.did().clone()),
				group.clone(),
			))?
			.list::<InviteRecord>()
			.await?;
		if written.is_empty() {
			return Vec::new().xok();
		}
		let name = self.name(group).await;
		written
			.into_iter()
			.map(|entry| GroupInvitation {
				group: group.clone(),
				name: name.clone(),
				uri: entry.uri,
				invite: entry.value,
			})
			.collect::<Vec<_>>()
			.xok()
	}

	/// What `group` is called: the name it gives itself where this person
	/// may read it, else its handle, else its did.
	pub async fn name(&self, group: &Did) -> SmolStr {
		let about = async {
			self.account
				.scoped(RepoScope::space(
					SpaceRef::meta(group.clone()),
					group.clone(),
				))?
				.get::<GroupAboutRecord>(&Rkey::SELF)
				.await
		};
		if let Ok(Some(about)) = about.await {
			return about.value.display_name;
		}
		self.handle(group).await
	}

	/// The handle `account` goes by, else its did.
	pub(super) async fn handle(&self, account: &Did) -> SmolStr {
		self.resolver
			.resolve(account)
			.await
			.ok()
			.and_then(|document| document.handle().map(SmolStr::new))
			.unwrap_or_else(|| account.as_str().into())
	}

	/// The roles the person holds in `group`, `None` where it has not let
	/// them in, or has since let them go.
	pub(super) async fn roles(
		&self,
		group: &Did,
	) -> Result<Option<Vec<RoleId>>> {
		match self
			.account
			.group_members(group)?
			.get::<MembershipRecord>(&MembershipRecord::rkey_of(
				self.account.did(),
			)?)
			.await
		{
			Ok(membership) => {
				membership.map(|membership| membership.value.roles).xok()
			}
			// only who is in it may read who is
			Err(err) if Pds::is_unreadable(&err) => None.xok(),
			Err(err) => Err(err),
		}
	}

	/// How the person stands in `group`, never [`GroupStanding::Waiting`],
	/// which its host tells only by being asked again
	/// ([`join`](Self::join)).
	pub async fn standing(&self, group: &Did) -> Result<GroupStanding> {
		if let Some(roles) = self.roles(group).await? {
			return match self.is_confirmed(group).await? {
				true => GroupStanding::Member { roles },
				false => GroupStanding::Admitted,
			}
			.xok();
		}
		let inbox = self.inbox().await?;
		let is_invited = self
			.invitations_of(&inbox, group)
			.await
			.unwrap_or_default()
			.iter()
			.any(|invitation| !invitation.is_expired());
		match is_invited {
			true => GroupStanding::Invited,
			false => GroupStanding::Outside,
		}
		.xok()
	}

	/// `group` as the person may see it: what it is called, how they stand
	/// in it and, where they are in it, each other member who said they are.
	pub async fn read(&self, group: &Did) -> Result<UserGroup> {
		let standing = self.standing(group).await?;
		let mut members = Vec::new();
		if matches!(
			standing,
			GroupStanding::Member { .. } | GroupStanding::Admitted
		) {
			let roster =
				GroupRoster::read_by(self.account.clone(), group.clone());
			for member in roster.list().await? {
				if member.is_confirmed {
					members.push(UserGroupMember {
						name: self.handle(&member.did).await,
						did: member.did,
						roles: member.roles,
					});
				}
			}
		}
		UserGroup {
			group: group.clone(),
			name: self.name(group).await,
			standing,
			members,
		}
		.xok()
	}

	/// Ask to join `group`, taking up its invitation where one waits in the
	/// person's inbox, `message` said to whoever decides. Asking again says
	/// whether someone has.
	///
	/// ## Errors
	/// Errors where the group lets in only who it invites, naming an
	/// invitation that lapsed.
	pub async fn join(
		&self,
		group: &Did,
		message: Option<&str>,
	) -> Result<JoinOutcome> {
		let inbox = self.inbox().await?;
		let (lapsed, live) = self
			.invitations_of(&inbox, group)
			.await
			.unwrap_or_default()
			.into_iter()
			.partition::<Vec<_>, _>(GroupInvitation::is_expired);
		let mut body = value!({ "group": (group.as_str()) });
		if let Some(invitation) = live.first() {
			body.insert("invite", invitation.uri.to_string())?;
		}
		if let Some(message) = message {
			body.insert("message", message)?;
		}
		let answer = self
			.call(group, GroupMethod::REQUEST_JOIN, body)
			.await
			.map_err(|err| {
				match XrpcError::is(&err, "JoinClosed") && !lapsed.is_empty() {
					true => bevyhow!(
						"the invitation from {group} has expired, and it lets \
						 in only who it invites: ask it for another"
					),
					false => err,
				}
			})?
			.json::<JoinAnswer>()
			.await?;
		match answer {
			JoinAnswer::Pending { .. } => JoinOutcome::Waiting,
			JoinAnswer::Admitted { .. } => {
				self.confirm(group).await?;
				JoinOutcome::Joined
			}
		}
		.xok()
	}

	/// Write the person's own word that they are in `group`, kept where it
	/// was given before.
	async fn confirm(&self, group: &Did) -> Result {
		if !self.is_confirmed(group).await? {
			self.members(group)?
				.put(&Rkeyed::new(Rkey::SELF, ConfirmationRecord {
					created_at: Timestamp::now(),
				}))
				.await?;
		}
		OK
	}

	/// Whether the person has said they are in `group`.
	async fn is_confirmed(&self, group: &Did) -> Result<bool> {
		self.members(group)?
			.get::<ConfirmationRecord>(&Rkey::SELF)
			.await?
			.is_some()
			.xok()
	}

	/// The person's own repo in `group`'s members space.
	fn members(&self, group: &Did) -> Result<Pds> {
		self.account.space(SpaceRef::members(group.clone()))
	}

	/// Stop waiting to be let in to `group`.
	pub async fn cancel(&self, group: &Did) -> Result {
		self.call(
			group,
			GroupMethod::CANCEL_JOIN_REQUEST,
			value!({ "group": (group.as_str()) }),
		)
		.await?;
		OK
	}

	/// Turn `group`'s invitations down: it is dropped from the inbox's
	/// writers, the person's own space to say who writes, so the group is
	/// told nothing and may invite them again.
	///
	/// ## Errors
	/// Errors where no invitation of the group's waits.
	pub async fn decline(&self, group: &Did) -> Result {
		let inbox = self.inbox().await?;
		if self.invitations_of(&inbox, group).await?.is_empty() {
			bevybail!("no invitation from {group} waits in the inbox");
		}
		inbox.remove_writer(group).await
	}

	/// Leave `group`, the person's confirmation deleted with their
	/// membership.
	///
	/// ## Errors
	/// Errors where the group's host refuses, ie its only admin.
	pub async fn leave(&self, group: &Did) -> Result {
		let left = self
			.call(
				group,
				GroupMethod::LEAVE_GROUP,
				value!({ "group": (group.as_str()) }),
			)
			.await;
		match left {
			// one put out has nothing to leave but what they said of it
			Err(err) if !XrpcError::is(&err, "NotAMember") => return Err(err),
			_ => {}
		}
		self.members(group)?
			.delete_record(&ConfirmationRecord::COLLECTION, &Rkey::SELF)
			.await
	}

	/// Each group the person has confirmed they are in.
	pub async fn list(&self) -> Result<Vec<JoinedGroup>> {
		let mut groups = Vec::new();
		for space in self.account.written_spaces(&SpaceRef::MEMBERS).await? {
			let group = space.authority;
			if !self.is_confirmed(&group).await? {
				continue;
			}
			let roles = self.roles(&group).await?.unwrap_or_default();
			groups.push(JoinedGroup {
				name: self.name(&group).await,
				group,
				roles,
			});
		}
		groups.xok()
	}

	/// The service `group`'s host takes a person's calls at.
	pub(super) async fn host(&self, group: &Did) -> Result<SmolStr> {
		let pds = self.resolver.resolve(group).await?.pds_endpoint()?;
		GroupMethod::service(&XrpcPds::host_did(&pds).await?).xok()
	}

	/// Call `method` at `group`'s host as this person, through their PDS.
	pub(super) async fn call(
		&self,
		group: &Did,
		method: Nsid,
		body: Value,
	) -> Result<Response> {
		let host = self.host(group).await?;
		let request =
			Request::post(Nsid::xrpc_path(&method)).with_json_body(&body)?;
		answered(&method, self.account.proxy(&host, request).await?).await
	}
}

/// A group's own side of who is in it, through a session signed in as the
/// group: its members, who it invites and who waits to be let in. A member
/// reads the same roster as themselves ([`read_by`](Self::read_by)).
#[derive(Clone)]
pub struct GroupRoster {
	account: Pds,
	group: Did,
}

/// One member of a group as its roster has them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupMember {
	/// The member.
	pub did: Did,
	/// The roles they hold.
	pub roles: Vec<RoleId>,
	/// Whether they confirmed, so whether the roster shows them to others.
	/// It decides nothing they may do.
	pub is_confirmed: bool,
}

impl GroupRoster {
	/// Who is in the group `group` is signed in as.
	pub fn new(group: Pds) -> Self {
		Self {
			group: group.did().clone(),
			account: group,
		}
	}

	/// Who is in `group`, as its member `account` reads it, who changes
	/// nothing there.
	pub fn read_by(account: Pds, group: Did) -> Self { Self { account, group } }

	/// How the group lets people in, `None` where it never said.
	pub async fn join_policy(&self) -> Result<Option<JoinPolicy>> {
		self.config()?
			.get::<GroupConfigRecord>(&Rkey::SELF)
			.await?
			.map(|config| config.value.join_policy)
			.xok()
	}

	/// Let people in by `join_policy` from here on. Who was invited or waits
	/// is let in as before.
	pub async fn set_join_policy(&self, join_policy: JoinPolicy) -> Result {
		self.config()?
			.put(&Rkeyed::new(Rkey::SELF, GroupConfigRecord { join_policy }))
			.await?;
		OK
	}

	/// The group's repo of its meta space.
	fn config(&self) -> Result<Pds> {
		self.account.scoped(RepoScope::space(
			SpaceRef::meta(self.group.clone()),
			self.group.clone(),
		))
	}

	/// The group's repo of its members space.
	pub fn repo(&self) -> Result<Pds> {
		self.account.group_members(&self.group)
	}

	/// Each member, by did.
	pub async fn list(&self) -> Result<Vec<GroupMember>> {
		let members = self.repo()?;
		let writers = members
			.list_writers()
			.await?
			.into_iter()
			.map(|writer| writer.repo)
			.collect::<HashSet<_>>();
		let mut listed = Vec::new();
		for membership in members.list::<MembershipRecord>().await? {
			let did = Did::parse(membership.rkey().as_str())?;
			let is_confirmed = writers.contains(&did)
				&& members
					.scoped(RepoScope::space(
						SpaceRef::members(self.group.clone()),
						did.clone(),
					))?
					.get::<ConfirmationRecord>(&Rkey::SELF)
					.await?
					.is_some();
			listed.push(GroupMember {
				did,
				roles: membership.value.roles,
				is_confirmed,
			});
		}
		listed.xok()
	}

	/// Let `did` in at once holding exactly `roles`, answering a request of
	/// theirs where one waits; a member's roles are changed.
	///
	/// ## Errors
	/// Errors where the group's host lets in only who asked or was invited.
	pub async fn admit(&self, did: &Did, roles: Vec<RoleId>) -> Result {
		let members = self.repo()?;
		let rkey = MembershipRecord::rkey_of(did)?;
		let membership = match members.get::<MembershipRecord>(&rkey).await? {
			Some(held) => MembershipRecord {
				roles,
				..held.value
			},
			None => MembershipRecord::new(roles),
		};
		match members.put(&Rkeyed::new(rkey, membership)).await {
			Ok(_) => OK,
			Err(err) if XrpcError::is(&err, "JoinRequestNotFound") => {
				bevybail!(
					"the group's host lets in only who asked to join, and \
					 {did} has not: invite them (`beet members/invite`)"
				)
			}
			Err(err) => Err(err),
		}
	}

	/// Put `did` out of the group, wherever their roles reached.
	pub async fn remove(&self, did: &Did) -> Result {
		self.repo()?
			.delete_record(
				&MembershipRecord::COLLECTION,
				&MembershipRecord::rkey_of(did)?,
			)
			.await
	}

	/// Invite `did`, the invitation written in their inbox in place of any
	/// this group left there before.
	///
	/// ## Errors
	/// Errors where they are a member already, and where they have no inbox:
	/// they make one by looking at their invitations.
	pub async fn invite(&self, did: &Did, invite: InviteRecord) -> Result {
		if self
			.repo()?
			.get::<MembershipRecord>(&MembershipRecord::rkey_of(did)?)
			.await?
			.is_some()
		{
			bevybail!("{did} is in the group already");
		}
		self.withdraw(did).await?;
		self.account
			.space(SpaceRef::inbox(did.clone()))?
			.put(&Rkeyed::new(Rkey::from(Tid::now()), invite))
			.await?;
		OK
	}

	/// Take back every invitation this group left in `did`'s inbox,
	/// answering how many.
	pub async fn withdraw(&self, did: &Did) -> Result<usize> {
		let inbox = self.account.space(SpaceRef::inbox(did.clone()))?;
		let written = inbox.list::<InviteRecord>().await?;
		for invite in &written {
			inbox
				.delete_record(&InviteRecord::COLLECTION, invite.rkey())
				.await?;
		}
		written.len().xok()
	}

	/// Who waits to be let in, oldest first.
	pub async fn requests(&self) -> Result<Vec<JoinRequest>> {
		let mut requests = listed::<JoinRequest, _>(
			&GroupMethod::LIST_JOIN_REQUESTS,
			"requests",
			&[],
			|request| self.account.xrpc(request),
		)
		.await?;
		requests.sort_by_key(|request| request.created_at);
		requests.xok()
	}

	/// Turn `did` down: their request denied, and any invitation this group
	/// left them taken back.
	///
	/// ## Errors
	/// Errors where neither waits.
	pub async fn deny(&self, did: &Did) -> Result {
		let withdrawn = self.withdraw(did).await?;
		let method = GroupMethod::DENY_JOIN_REQUEST;
		let request = Request::post(Nsid::xrpc_path(&method))
			.with_json_body(&value!({ "member": (did.as_str()) }))?;
		match answered(&method, self.account.xrpc(request).await?).await {
			Ok(_) => OK,
			Err(err)
				if withdrawn > 0
					&& XrpcError::is(&err, "JoinRequestNotFound") =>
			{
				OK
			}
			Err(err) => Err(err),
		}
	}
}
