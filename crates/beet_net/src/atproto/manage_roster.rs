//! [`ManageRoster`]: who is in a group, read as the runtime's user and
//! changed as the group.
use crate::prelude::*;
use beet_core::prelude::*;

/// Who is in a group, as a page shows it to its user and changes it for them:
/// read as themselves, and changed over a session acting as the group, one
/// kept beside their own ([`UserSignIn::for_group`]) or theirs where they are
/// signed in as it.
pub(crate) struct ManageRoster<'a> {
	groups: &'a PersonGroups,
	sign_in: Option<UserSignIn>,
	group: Did,
}

impl<'a> ManageRoster<'a> {
	/// Who is in `group`, for the user of `groups` a page's `entity` is shown
	/// to.
	pub async fn of(
		entity: &AsyncEntity,
		groups: &'a PersonGroups,
		group: Did,
	) -> Result<Self> {
		let sign_in = entity
			.with_state::<AncestorQuery<&UserSignIn>, _>(|entity, sign_ins| {
				sign_ins.get(entity).ok().cloned()
			})
			.await?;
		Self {
			groups,
			sign_in,
			group,
		}
		.xok()
	}

	/// The user's own account.
	fn user(&self) -> &Pds { &self.groups.account }

	/// The group's session, `None` where the page holds none.
	async fn acting(&self) -> Result<Option<Pds>> {
		if self.user().did() == &self.group {
			return self.user().clone().xsome().xok();
		}
		match &self.sign_in {
			Some(sign_in) => {
				sign_in.for_group(self.group.clone()).group_account().await
			}
			None => None.xok(),
		}
	}

	/// The roles of the group, by id.
	async fn roles(&self) -> Result<Vec<(RoleId, RoleRecord)>> {
		self.user()
			.group_members(&self.group)?
			.list::<RoleRecord>()
			.await?
			.into_iter()
			.map(|role| {
				(RoleId::parse(role.rkey().as_str())?, role.value).xok()
			})
			.collect()
	}

	/// What the user may do about it.
	async fn access(&self, is_acting: bool) -> Result<RosterAccess> {
		if is_acting {
			return RosterAccess::Acting.xok();
		}
		let Some(held) = self.groups.roles(&self.group).await? else {
			return RosterAccess::Outside.xok();
		};
		match self.roles().await?.iter().any(|(role, record)| {
			held.contains(role) && record.manages_members()
		}) {
			true => RosterAccess::Manager,
			false => RosterAccess::Member,
		}
		.xok()
	}

	/// Who is in it, and what the user may do about that.
	pub async fn read(&self) -> Result<UserRoster> {
		let acting = self.acting().await?;
		let access = self.access(acting.is_some()).await?;
		let mut people = Vec::new();
		if access != RosterAccess::Outside {
			let roster =
				GroupRoster::read_by(self.user().clone(), self.group.clone());
			for member in roster.list().await? {
				if !member.is_confirmed && access == RosterAccess::Member {
					continue;
				}
				people.push(RosterPerson {
					name: self.groups.handle(&member.did).await,
					is_user: &member.did == self.user().did(),
					is_removable: access == RosterAccess::Acting
						&& &member.did != self.user().did(),
					did: member.did,
					roles: member.roles,
					is_confirmed: member.is_confirmed,
				});
			}
			people.sort_by(|first, second| first.name.cmp(&second.name));
		}
		let mut waiting = Vec::new();
		if let Some(acting) = acting {
			for request in GroupRoster::new(acting).requests().await? {
				waiting.push(RosterRequest {
					name: self.groups.handle(&request.member).await,
					did: request.member,
					message: request.message,
				});
			}
		}
		UserRoster {
			name: self.groups.name(&self.group).await,
			group: self.group.clone(),
			access,
			people,
			waiting,
			is_listed: false,
		}
		.xok()
	}

	/// Do `op` as the group.
	///
	/// ## Errors
	/// Errors where the page holds no session acting as it, where an account
	/// does not resolve, and where the group's host refuses.
	pub async fn change(&self, op: RosterOp) -> Result<RosterChange> {
		let Some(acting) = self.acting().await? else {
			bevybail!(
				"this page changes who is in {} once you let it act as the group",
				self.groups.name(&self.group).await
			);
		};
		let roster = GroupRoster::new(acting);
		match op {
			RosterOp::Invite { account } => {
				let did = self.account_of(&account).await?;
				self.invite(&roster, &did).await
			}
			RosterOp::Admit { did } => {
				roster.admit(&did, self.default_roles().await?).await?;
				RosterChange::Admitted(self.groups.handle(&did).await).xok()
			}
			RosterOp::Deny { did } => {
				roster.deny(&did).await?;
				RosterChange::Denied(self.groups.handle(&did).await).xok()
			}
			RosterOp::Remove { did } => {
				roster.remove(&did).await?;
				RosterChange::Removed(self.groups.handle(&did).await).xok()
			}
		}
	}

	/// Invite `did`, who is let in at once where no invitation reaches them
	/// and the group's host allows it.
	async fn invite(
		&self,
		roster: &GroupRoster,
		did: &Did,
	) -> Result<RosterChange> {
		let name = self.groups.handle(did).await;
		let is_in = roster
			.repo()?
			.get::<MembershipRecord>(&MembershipRecord::rkey_of(did)?)
			.await?
			.is_some();
		if is_in {
			bevybail!("{name} is in already");
		}
		let Err(uninvited) = roster.invite(did, InviteRecord::new()).await
		else {
			return RosterChange::Invited(name).xok();
		};
		match roster.admit(did, self.default_roles().await?).await {
			Ok(()) => RosterChange::Admitted(name).xok(),
			Err(err) => {
				debug!("{name} was not let in uninvited: {err}");
				Err(uninvited)
			}
		}
	}

	/// The roles somebody let in holds, as one who asks to join is given.
	async fn default_roles(&self) -> Result<Vec<RoleId>> {
		let roles = self
			.roles()
			.await?
			.into_iter()
			.filter(|(_, record)| record.default)
			.map(|(role, _)| role)
			.collect::<Vec<_>>();
		match roles.is_empty() {
			true => vec![RoleId::MEMBER],
			false => roles,
		}
		.xok()
	}

	/// The account `account` names, a handle or a did as a person types it.
	pub async fn find(&self, account: &str) -> Result<FoundAccount> {
		let did = self.account_of(account).await?;
		FoundAccount {
			name: self.groups.handle(&did).await,
			did,
		}
		.xok()
	}

	/// The did `account` is, a handle or a did as a person types it.
	async fn account_of(&self, account: &str) -> Result<Did> {
		match &self.sign_in {
			Some(sign_in) => sign_in.account_of(account).await,
			None => HandleResolver::default().account(account).await?.0.xok(),
		}
	}

	/// Let go of the session acting as the group, the user's own where they
	/// are signed in as it left as it is.
	pub async fn stop(&self) -> Result {
		match &self.sign_in {
			Some(sign_in) if self.user().did() != &self.group => {
				sign_in.for_group(self.group.clone()).sign_out().await
			}
			_ => OK,
		}
	}
}

#[cfg(all(
	test,
	feature = "pds_host",
	feature = "server",
	feature = "ureq",
	not(target_arch = "wasm32")
))]
mod test {
	use super::ManageRoster;
	use crate::prelude::*;
	use beet_core::prelude::*;

	const SITE: &str = "https://beetmania.beet.org";
	const SCOPE: &str = "atproto include:org.atgrp.authParticipate \
		space:org.atgrp.members?authority=*&action=read \
		space:org.atgrp.inbox?skey=self&manage=update";

	fn garden() -> Did {
		Did::parse("did:plc:gardengardengardengarden").unwrap()
	}
	fn ada() -> Did { Did::parse("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb").unwrap() }
	fn bob() -> Did { Did::parse("did:plc:cccccccccccccccccccccccc").unwrap() }
	fn eve() -> Did { Did::parse("did:plc:dddddddddddddddddddddddd").unwrap() }

	/// The garden club Ada runs, hosted with her account and two others'.
	async fn host() -> TestPds {
		let host = TestPds::spawn(ada()).await;
		for (did, handle) in [
			(ada(), "ada.pds.example"),
			(bob(), "bob.pds.example"),
			(eve(), "eve.pds.example"),
		] {
			if did != ada() {
				host.add_account(&did).await;
			}
			host.set_handle(&did, handle).await;
		}
		host.add_group(&garden(), &ada()).await.unwrap();
		host.approve_as(&garden(), &ada());
		host.publish_client(OAuthPublic::metadata(
			SITE,
			"Beetmania",
			&format!("{SCOPE} {}", AtprotoOAuth::MANAGE_MEMBERS),
			&[],
		));
		host
	}

	/// Sign in to `account` for `scope`, keeping what `sign_in` keeps.
	async fn approve(sign_in: &UserSignIn, account: &str, scope: &str) {
		let package = PackageAddress::parse("@did:plc:beet/todos").unwrap();
		let url = sign_in
			.begin(account, scope, package, "/todos")
			.await
			.unwrap();
		let landed = TestPds::approve(url).await.unwrap().unwrap();
		sign_in.finish(&landed).await.unwrap();
	}

	/// Whoever runs a group lets people in and takes them out as the group,
	/// signed in as themselves throughout, and what let them ends with their
	/// own sign in, or as another signs in after them.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn a_page_changes_who_is_in_as_the_group() {
		let host = host().await;
		let world = crate::oauth::threaded_world();
		let sign_in = UserSignIn::new(
			SecretStore::new(MemorySecretStore::default()),
			SITE,
		)
		.with_handles(host.handles())
		.with_resolver(host.resolver());
		let user = UserAccount::of_runtime(&world).await;
		let account = async || {
			sign_in.restore(&user).await.unwrap();
			user.get::<Pds, _>(Pds::clone).await.unwrap()
		};
		let as_group = sign_in.for_group(garden());
		let manage = format!("atproto {}", AtprotoOAuth::MANAGE_MEMBERS);
		approve(&sign_in, "ada.pds.example", SCOPE).await;
		user.insert(sign_in.clone()).await.unwrap();
		let groups =
			PersonGroups::new(account().await).with_resolver(host.resolver());
		let roster = ManageRoster::of(&user, &groups, garden()).await.unwrap();
		// founding it says nothing for her, and a list names who said so
		groups.join(&garden(), None).await.unwrap();
		let invite = |account: &str| RosterOp::Invite {
			account: account.into(),
		};

		// her role lets her, and the page is not let yet
		roster
			.read()
			.await
			.unwrap()
			.access
			.xpect_eq(RosterAccess::Manager);
		roster
			.change(invite("bob.pds.example"))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("once you let it act as the group");

		approve(&as_group, garden().as_str(), &manage).await;
		account().await.did().clone().xpect_eq(ada());
		// one who never looked for an invitation is let in, one who did is
		// asked
		roster
			.change(invite(" @bob.pds.example"))
			.await
			.unwrap()
			.xpect_eq(RosterChange::Admitted("bob.pds.example".into()));
		roster
			.change(invite("bob.pds.example"))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("bob.pds.example is in already");
		let eves = PersonGroups::new(host.pds(&host.login_as(&eve()).await).0)
			.with_resolver(host.resolver());
		eves.inbox().await.unwrap();
		roster
			.change(invite("eve.pds.example"))
			.await
			.unwrap()
			.xpect_eq(RosterChange::Invited("eve.pds.example".into()));
		eves.join(&garden(), None).await.unwrap();
		let read = roster.read().await.unwrap();
		read.access.xpect_eq(RosterAccess::Acting);
		read.people
			.iter()
			.map(|person| {
				(person.name.as_str(), person.is_confirmed, person.is_user)
			})
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				("ada.pds.example", true, true),
				("bob.pds.example", false, false),
				("eve.pds.example", true, false),
			]);
		// a member sees who said they are in, and changes nobody
		let seen = ManageRoster {
			groups: &eves,
			sign_in: None,
			group: garden(),
		};
		let read = seen.read().await.unwrap();
		read.access.xpect_eq(RosterAccess::Member);
		read.people.len().xpect_eq(2);
		roster
			.change(RosterOp::Remove { did: eve() })
			.await
			.unwrap()
			.xpect_eq(RosterChange::Removed("eve.pds.example".into()));
		seen.read()
			.await
			.unwrap()
			.access
			.xpect_eq(RosterAccess::Outside);

		// done with it, and signed in still
		roster.stop().await.unwrap();
		as_group.group_account().await.unwrap().xpect_none();
		account().await.did().clone().xpect_eq(ada());
		// another who signs in takes nothing of hers over
		approve(&as_group, garden().as_str(), &manage).await;
		approve(&sign_in, "bob.pds.example", SCOPE).await;
		as_group.group_account().await.unwrap().xpect_none();
		account().await.did().clone().xpect_eq(bob());
		approve(&as_group, garden().as_str(), &manage).await;
		sign_in.sign_out().await.unwrap();
		as_group.group_account().await.unwrap().xpect_none();
	}
}
