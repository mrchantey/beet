use crate::commands::AccountParams;
use crate::commands::CompileRun;
use crate::commands::PackagePath;
use beet::prelude::*;

/// Lists the members of a package's space: on a person's account each it
/// shares the package with and what they may do ([`Pds::list_members`]), on
/// a group's each member of the group, the roles they hold and whether they
/// confirmed they are in it ([`GroupRoster::list`]).
///
/// ```sh
/// beet members/list site
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn MembersList(
	package: Params<PackagePath>,
	/// Whose package it is.
	account: Params<AccountParams>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let space = MemberSpace::of(&cx, &package, &account).await?;
	match &space.group {
		Some(_) => space
			.roster()
			.list()
			.await?
			.iter()
			.map(|member| {
				let unconfirmed = match member.is_confirmed {
					true => "",
					false => ", unconfirmed",
				};
				format!(
					"{} {}{unconfirmed}\n",
					member.did,
					list_roles(&member.roles)
				)
			})
			.collect::<String>(),
		None => space
			.shared()
			.await?
			.iter()
			.map(|member| {
				let access = match (member.read, member.write) {
					(_, true) => "writes",
					(true, false) => "reads",
					(false, false) => "listed",
				};
				format!("{} {access}\n", member.did)
			})
			.collect::<String>(),
	}
	.xok()
}

/// Lets an account into a package's space at once. On a group's package it
/// is made a member of the group holding exactly the roles given, `member`
/// where none are, so adding a member again changes their roles, and adding
/// someone waiting to join lets them in. A group whose host lets in only who
/// asked invites them instead (`beet members/invite`). On a
/// person's own the package is shared with it: the space becomes a
/// memberspace, each member's branches their own repo's within it, so two
/// members' `main` are two branches, merged by `beet merge`.
///
/// ```sh
/// beet members/add site --did=did:plc:bbbbbbbbbbbbbbbbbbbbbbbb
/// beet members/add site --did=did:plc:bbbbbbbbbbbbbbbbbbbbbbbb --role=member --role=moderator
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn MembersAdd(
	package: Params<PackagePath>,
	/// The account let in.
	#[param]
	did: Did,
	/// A role it holds, repeated for several, `member` when absent.
	#[param]
	role: Vec<RoleId>,
	/// Whose package it is.
	account: Params<AccountParams>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let space = MemberSpace::of(&cx, &package, &account).await?;
	let roles = match role.is_empty() {
		true => vec![RoleId::MEMBER],
		false => role,
	};
	if space.group.is_none() {
		if let Some(role) = roles.iter().find(|role| **role != RoleId::MEMBER) {
			bevybail!(
				"`{role}` takes a group: {} is a person's account, which \
				 shares a package with its members and gives them no other \
				 role",
				space.package.did()
			);
		}
		if !space.is_shared {
			space
				.package
				.update_space(SpacePolicy::member(false))
				.await?;
		}
		space
			.package
			.put_members(vec![SpaceMember::writer(did.clone())])
			.await?;
		return format!("added {did}\n").xok();
	}
	for role in &roles {
		space.assert_role(role).await?;
	}
	space.roster().admit(&did, roles.clone()).await?;
	format!("added {did} as {}\n", list_roles(&roles)).xok()
}

/// Takes an account out of a package's space ([`Pds::remove_members`]), or
/// on a group's package out of the group, wherever its roles reached; its
/// branches stay where they are.
///
/// ```sh
/// beet members/remove site --did=did:plc:bbbbbbbbbbbbbbbbbbbbbbbb
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn MembersRemove(
	package: Params<PackagePath>,
	/// The account removed.
	#[param]
	did: Did,
	/// Whose package it is.
	account: Params<AccountParams>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let space = MemberSpace::of(&cx, &package, &account).await?;
	match &space.group {
		Some(_) => space.roster().remove(&did).await?,
		None => space.package.remove_members(vec![did.clone()]).await?,
	}
	format!("removed {did}\n").xok()
}

/// Invites an account to the group whose package is named, the invitation
/// waiting in their inbox until they join, turn it down or it lapses
/// ([`GroupRoster::invite`]). They make the inbox by looking at their
/// invitations once (`beet groups/invites`).
///
/// ```sh
/// beet members/invite site --account=garden.example.com --did=did:plc:bbbbbbbbbbbbbbbbbbbbbbbb --days=14
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn MembersInvite(
	package: Params<PackagePath>,
	/// The account invited.
	#[param]
	did: Did,
	/// What the invitation says.
	#[param]
	message: Option<SmolStr>,
	/// How many days it lets them in, until taken back when absent.
	#[param]
	days: Option<u32>,
	/// Whose package it is.
	account: Params<AccountParams>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let space = MemberSpace::of(&cx, &package, &account).await?;
	space.assert_group("who joins is invited")?;
	let mut invite = InviteRecord::new();
	if let Some(message) = message {
		invite = invite.with_message(message);
	}
	if let Some(days) = days {
		invite = invite.with_expires_at(
			Timestamp::now()
				+ Duration::from_secs(u64::from(days) * 24 * 60 * 60),
		);
	}
	space.roster().invite(&did, invite).await?;
	format!("invited {did}\n").xok()
}

/// Lists who waits to be let into the group whose package is named, oldest
/// first: `members/add` lets one in and `members/deny` turns them down.
///
/// ```sh
/// beet members/requests site --account=garden.example.com
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn MembersRequests(
	package: Params<PackagePath>,
	/// Whose package it is.
	account: Params<AccountParams>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let space = MemberSpace::of(&cx, &package, &account).await?;
	space.assert_group("who joins asks")?;
	let requests = space.roster().requests().await?;
	if requests.is_empty() {
		return "nobody waits to join\n".to_string().xok();
	}
	requests
		.iter()
		.map(|request| {
			let message = request
				.message
				.as_ref()
				.map(|message| format!(": {message}"))
				.unwrap_or_default();
			format!(
				"{} {}{message}\n",
				request.member,
				request.created_at.format_iso8601_secs()
			)
		})
		.collect::<String>()
		.xok()
}

/// Turns down an account waiting to join the group whose package is named,
/// and takes back any invitation left for them. They may ask again.
///
/// ```sh
/// beet members/deny site --account=garden.example.com --did=did:plc:bbbbbbbbbbbbbbbbbbbbbbbb
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn MembersDeny(
	package: Params<PackagePath>,
	/// The account turned down.
	#[param]
	did: Did,
	/// Whose package it is.
	account: Params<AccountParams>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let space = MemberSpace::of(&cx, &package, &account).await?;
	space.assert_group("who joins is turned down")?;
	space.roster().deny(&did).await?;
	format!("denied {did}\n").xok()
}

/// Lists the roles a package's members may hold and what each may do in its
/// space: a group's own ([`RoleRecord`]), and on a person's account `admin`,
/// the account itself, and `member`.
///
/// ```sh
/// beet roles/list site
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn RolesList(
	package: Params<PackagePath>,
	/// Whose package it is.
	account: Params<AccountParams>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let space = MemberSpace::of(&cx, &package, &account).await?;
	let Some(policy) = &space.group else {
		return "admin reads and writes\nmember reads and writes\n"
			.to_string()
			.xok();
	};
	space
		.members()?
		.list::<RoleRecord>()
		.await?
		.iter()
		.map(|role| {
			let access = RoleId::parse(role.rkey().as_str())
				.map(|id| policy.access(&[id]))
				.map(|access| match access {
					(true, true) => "reads and writes",
					(true, false) => "reads",
					(false, true) => "writes",
					(false, false) => "holds no part of the space",
				})?;
			let description = role
				.value
				.description
				.as_ref()
				.map(|description| format!(": {description}"))
				.unwrap_or_default();
			format!("{} {access}{description}\n", role.rkey()).xok()
		})
		.collect::<Result<String>>()
}

/// Makes a role of the group whose package is named, or changes the one of
/// that id, what is not given left as it is. What it may do in a package's
/// space is `roles/grant`'s, and in a collection its `role:` grants.
///
/// ```sh
/// beet roles/set site --role=moderator --description="Keeps the chat kind"
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn RolesSet(
	package: Params<PackagePath>,
	/// The role's id, ie `moderator`.
	#[param]
	role: RoleId,
	/// The name a person reads.
	#[param]
	name: Option<SmolStr>,
	/// What the role is for.
	#[param]
	description: Option<SmolStr>,
	/// A role its holders may give and take, repeated for several, `*` for
	/// every one.
	#[param]
	assigns: Vec<SmolStr>,
	/// What its holders may do acting as the group, an atproto permission,
	/// repeated for several.
	#[param]
	permission: Vec<SmolStr>,
	/// Whose package it is.
	account: Params<AccountParams>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let space = MemberSpace::of(&cx, &package, &account).await?;
	space.assert_group("a role is made")?;
	let members = space.members()?;
	let mut record = members
		.get::<RoleRecord>(&role.rkey())
		.await?
		.map(|held| held.value)
		.unwrap_or_default();
	record.display_name = name.or(record.display_name);
	record.description = description.or(record.description);
	if !assigns.is_empty() {
		record.can_assign = assigns;
	}
	if !permission.is_empty() {
		record.permissions = permission;
	}
	members.put(&Rkeyed::new(role.rkey(), record)).await?;
	format!("set {role}\n").xok()
}

/// Removes a role of the group whose package is named, taking it from each
/// member holding it and from the package's space, so one made later under
/// its id is held by nobody. `admin` and `member` stay.
///
/// ```sh
/// beet roles/remove site --role=moderator
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn RolesRemove(
	package: Params<PackagePath>,
	/// The role removed.
	#[param]
	role: RoleId,
	/// Whose package it is.
	account: Params<AccountParams>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let space = MemberSpace::of(&cx, &package, &account).await?;
	space.assert_group("a role is removed")?;
	if [RoleId::ADMIN, RoleId::MEMBER].contains(&role) {
		bevybail!("`{role}` is a role every group has");
	}
	space.assert_role(&role).await?;
	let members = space.members()?;
	// from its holders first, so none is left holding a role that is gone
	let mut taken = 0;
	for held in members.list::<MembershipRecord>().await? {
		if !held.value.roles.contains(&role) {
			continue;
		}
		let rkey = held.rkey().clone();
		let mut membership = held.value;
		membership.roles.retain(|held| *held != role);
		members.put(&Rkeyed::new(rkey, membership)).await?;
		taken += 1;
	}
	if let Some(mut policy) = space.group.clone()
		&& policy.grant(&role).is_some()
	{
		policy.grants.retain(|grant| grant.role != role);
		space
			.package
			.update_space(SpacePolicy::of_group(&policy))
			.await?;
	}
	members
		.delete_record(&RoleRecord::COLLECTION, &role.rkey())
		.await?;
	format!("removed {role}, held by {taken}\n").xok()
}

/// Gives a role of a group its part in one package's space: whether its
/// holders read it, so run the package as its members, and whether they
/// write their own branches of it, neither where neither is given.
///
/// ```sh
/// beet roles/grant site --role=moderator --read --write
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn RolesGrant(
	package: Params<PackagePath>,
	/// The role given it.
	#[param]
	role: RoleId,
	/// Read every branch of the package.
	#[param]
	read: bool,
	/// Write branches of the package.
	#[param]
	write: bool,
	/// What its holders may do in the space acting as the group, an atproto
	/// permission, repeated for several, ie to release:
	/// `space:org.beet.space.package?collection=*`.
	#[param]
	permission: Vec<SmolStr>,
	/// Whose package it is.
	account: Params<AccountParams>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let space = MemberSpace::of(&cx, &package, &account).await?;
	let mut policy = space.assert_group("a role is granted")?.clone();
	space.assert_role(&role).await?;
	let grant = policy
		.grant(&role)
		.cloned()
		.unwrap_or_else(|| RoleGrant::new(role.clone()));
	let grant = match permission.is_empty() {
		true => grant,
		false => grant.with_permissions(permission),
	};
	policy.set_grant(grant.with_read(read).with_write(write));
	space
		.package
		.update_space(SpacePolicy::of_group(&policy))
		.await?;
	format!("granted {role} read={read} write={write}\n").xok()
}

/// `roles` as a list a person reads.
fn list_roles(roles: &[RoleId]) -> String {
	match roles.is_empty() {
		true => "no role".into(),
		false => roles
			.iter()
			.map(RoleId::as_str)
			.collect::<Vec<_>>()
			.join(", "),
	}
}

/// Lists the rules of the group whose package is named, in its order, each
/// by the key it is removed by. A report cites the one it breaks.
///
/// ```sh
/// beet rules/list site --account=garden.example.com
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn RulesList(
	package: Params<PackagePath>,
	/// Whose package it is.
	account: Params<AccountParams>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let space = MemberSpace::of(&cx, &package, &account).await?;
	space.assert_group("a rule is read")?;
	space
		.moderation()
		.rules()
		.await?
		.iter()
		.map(|rule| {
			let RuleRecord { title, text, .. } = &rule.rule;
			format!("{} {title}: {text}\n", rule.uri.rkey())
		})
		.collect::<String>()
		.xok()
}

/// Adds a rule to the group whose package is named, for its members to read
/// and a report to cite.
///
/// ```sh
/// beet rules/add site --account=garden.example.com --title="Be kind" --text="To everyone, the slugs too"
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn RulesAdd(
	package: Params<PackagePath>,
	/// What the rule is called.
	#[param]
	title: SmolStr,
	/// What it asks.
	#[param]
	text: SmolStr,
	/// Where it stands among the others, the least first, last when absent.
	#[param]
	order: Option<u32>,
	/// Whose package it is.
	account: Params<AccountParams>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let space = MemberSpace::of(&cx, &package, &account).await?;
	space.assert_group("a rule is made")?;
	let mut rule = RuleRecord::new(title, text);
	rule.order = order.map(u64::from);
	let uri = space.moderation().add_rule(rule).await?;
	format!("added {}\n", uri.rkey()).xok()
}

/// Removes a rule of the group whose package is named, by its key
/// (`beet rules/list`). A report that cited it stays.
///
/// ```sh
/// beet rules/remove site --account=garden.example.com --rule=3lf2a7kq3xc2a
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn RulesRemove(
	package: Params<PackagePath>,
	/// The rule's key.
	#[param]
	rule: Rkey,
	/// Whose package it is.
	account: Params<AccountParams>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let space = MemberSpace::of(&cx, &package, &account).await?;
	space.assert_group("a rule is removed")?;
	let moderation = space.moderation();
	let rules = moderation.rules().await?;
	if !rules.iter().any(|held| held.uri.rkey() == &rule) {
		bevybail!("the group has no rule `{rule}` (`beet rules/list`)");
	}
	moderation.remove_rule(&rule).await?;
	format!("removed {rule}\n").xok()
}

/// The space of the package a members or roles verb names.
struct MemberSpace {
	/// This account's own repo within it.
	package: Pds,
	/// Its policy where its account is a group, `None` for a person's.
	group: Option<GroupPolicy>,
	/// Whether a person's account shares it, so it keeps a list of members.
	is_shared: bool,
}

impl MemberSpace {
	/// ## Errors
	/// Errors where the package has no space yet.
	async fn of(
		cx: &ActionContext<RequestParts>,
		package: &FwdPath,
		account: &AccountParams,
	) -> Result<Self> {
		let package = CompileRun::of_account(cx, package, account, None, false)
			.await?
			.package_space()
			.await?;
		let Some(policy) = package.space_policy().await? else {
			bevybail!(
				"{} has no space yet: compile the package first",
				package.describe()
			);
		};
		Self {
			group: policy.group()?,
			is_shared: policy.r#type()? == SpacePolicy::MEMBER,
			package,
		}
		.xok()
	}

	/// The repo the group keeps its members and roles in.
	fn members(&self) -> Result<Pds> {
		self.package.group_members(self.package.did())
	}

	/// Who is in the group.
	fn roster(&self) -> GroupRoster { GroupRoster::new(self.package.clone()) }

	/// How the group is moderated.
	fn moderation(&self) -> GroupModeration {
		GroupModeration::new(self.package.clone())
	}

	/// Who a person's account shares the package with.
	async fn shared(&self) -> Result<Vec<SpaceMember>> {
		match self.is_shared {
			true => self.package.list_members().await,
			false => Vec::new().xok(),
		}
	}

	/// Refuse a verb a person's account has no part in.
	fn assert_group(&self, done: &str) -> Result<&GroupPolicy> {
		self.group.as_ref().ok_or_else(|| {
			bevyhow!(
				"{done} in a group, and {} is a person's account, its roles \
				 `admin` and `member`",
				self.package.did()
			)
		})
	}

	/// Refuse a role the group has none of, listing those it has.
	async fn assert_role(&self, role: &RoleId) -> Result {
		let roles = self.package.space_roles().await?.unwrap_or_default();
		match roles.contains(role) {
			true => OK,
			false => bevybail!(
				"the group has no role `{role}`, only {} (`beet roles/set`)",
				list_roles(&roles)
			),
		}
	}
}

#[cfg(test)]
mod test {
	use crate::commands::compile::test::*;
	use beet::prelude::*;

	/// A person's account shares a package with who it adds and stops with
	/// who it removes, gives no role but `member`, and the branch listing
	/// names the owner's `main`.
	#[beet::test]
	async fn adds_and_removes_a_member() {
		let (mut world, host, _site) = site_world();
		run(&mut world, host, "compile .").await;
		run(&mut world, host, "members/list .").await.xpect_eq("");
		run(&mut world, host, &format!("members/add . --did={BOB}"))
			.await
			.xpect_contains("added");
		run(&mut world, host, "members/list .")
			.await
			.xpect_eq(format!("{BOB} writes\n"));
		for (args, refused) in [
			(
				format!("members/add . --did={BOB} --role=moderator"),
				"`moderator` takes a group",
			),
			("roles/set . --role=moderator".into(), "in a group"),
			("roles/remove . --role=moderator".into(), "in a group"),
			("roles/grant . --role=member --read".into(), "in a group"),
		] {
			refusal(&mut world, host, &args)
				.await
				.xpect_contains(refused);
		}
		run(&mut world, host, "roles/list .")
			.await
			.xpect_eq("admin reads and writes\nmember reads and writes\n");
		run(&mut world, host, &format!("members/remove . --did={BOB}"))
			.await
			.xpect_contains("removed");
		run(&mut world, host, "members/list .").await.xpect_eq("");
		run(&mut world, host, "branches .")
			.await
			.xpect_contains(" main");
	}

	const BOB: &str = "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb";

	/// What `args` was refused with.
	async fn refusal(world: &mut World, host: Entity, args: &str) -> String {
		let response = call(world, host, args).await;
		response.status().is_success().xpect_false();
		response.text().await.unwrap()
	}

	/// A group's package gives its members the group's own roles, each made,
	/// granted its part of the space, held and removed from whoever holds
	/// it.
	#[beet::test]
	async fn a_group_gives_its_roles() {
		let (mut world, host, site) = site_world();
		run(&mut world, host, "compile .").await;
		// the account made a group
		let account = PackageLoader::local_pds(&BlobStore::new(FsStore::new(
			site.path().clone(),
		)));
		let name = account.packages().await.unwrap()[0].clone();
		let space = account.package_space(name.as_str()).unwrap();
		space
			.update_space(SpacePolicy::of_group(&GroupPolicy::package()))
			.await
			.unwrap();
		let members = account.group_members(account.did()).unwrap();
		members.create_space().await.unwrap();
		for (role, record) in [
			(RoleId::ADMIN, RoleRecord::admin()),
			(RoleId::MEMBER, RoleRecord::member()),
		] {
			members
				.put(&Rkeyed::new(role.rkey(), record))
				.await
				.unwrap();
		}

		let adding =
			format!("members/add . --did={BOB} --role=member --role=moderator");
		refusal(&mut world, host, &adding)
			.await
			.xpect_contains("no role `moderator`")
			.xpect_contains("admin, member");
		for misspelled in ["ab", "Mod"] {
			refusal(
				&mut world,
				host,
				&format!("roles/set . --role={misspelled}"),
			)
			.await
			.xpect_contains(format!("`{misspelled}` is no role"));
		}
		run(
			&mut world,
			host,
			"roles/set . --role=moderator --description=kind",
		)
		.await
		.xpect_eq("set moderator\n");
		run(&mut world, host, &adding).await;
		run(&mut world, host, "members/list .")
			.await
			.xpect_eq(format!("{BOB} member, moderator, unconfirmed\n"));
		run(
			&mut world,
			host,
			"roles/grant . --role=moderator --read --write",
		)
		.await;
		run(&mut world, host, "roles/list .").await.xpect_eq(
			"admin reads and writes\nmember reads\nmoderator reads and writes: kind\n",
		);
		let did = Did::parse(BOB).unwrap();
		space.member_access(&did).await.unwrap().write.xpect_true();

		run(&mut world, host, "roles/remove . --role=moderator")
			.await
			.xpect_eq("removed moderator, held by 1\n");
		run(&mut world, host, "members/list .")
			.await
			.xpect_eq(format!("{BOB} member, unconfirmed\n"));
		space.member_access(&did).await.unwrap().write.xpect_false();
		run(&mut world, host, &format!("members/remove . --did={BOB}")).await;
		space.member_access(&did).await.unwrap().read.xpect_false();
	}
}
