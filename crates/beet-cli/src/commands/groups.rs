//! `groups/*`: a person's own side of the groups they are in, asked to or
//! make.
use crate::commands::declared_account;
use beet::prelude::*;

/// Whose groups a verb is about.
#[derive(Default, Reflect)]
struct PersonParams {
	/// The declared `<AtprotoAccount/>` of the person, by handle or did, the
	/// one that signs in when only one does.
	account: Option<SmolStr>,
}

impl PersonParams {
	/// The groups of the person named.
	async fn groups(
		&self,
		cx: &ActionContext<RequestParts>,
	) -> Result<PersonGroups> {
		let name = self.account.clone();
		cx.world()
			.with_state::<(
				AtprotoAccountQuery,
				Query<&Pds>,
				Option<Res<DidResolver>>,
			), _>(move |(accounts, repos, resolver)| {
				let (entity, ..) = match &name {
					Some(name) => accounts.by_handle(name)?,
					None => accounts.only_signed_in("whose groups they are")?,
				};
				PersonGroups::new(repos.get(entity)?.clone())
					.with_resolver(
						resolver.as_deref().cloned().unwrap_or_default(),
					)
					.xok()
			})
			.await
	}
}

/// The did of the group `name` names, by did or handle.
async fn group_did(
	cx: &ActionContext<RequestParts>,
	name: SmolStr,
) -> Result<Did> {
	let known = cx
		.world()
		.with_state::<AtprotoAccountQuery, _>({
			let name = name.clone();
			move |accounts| {
				accounts
					.by_handle(&name)
					.ok()
					.map(|(_, _, identity)| identity.did.clone())
			}
		})
		.await;
	match known {
		Some(did) => did.xok(),
		None => PdsDirectory::network_or_offline().did(&name).await,
	}
}

/// Makes a group: an account signed in to as it is made, at the PDS or
/// group host `--host` names, whose own pages ask what it is called and who
/// founds it ([`AtprotoSignIn::create`]). It lets in whoever it invites, and
/// its session is kept in this machine's per-user store under `--secret`.
/// Answers the tag declaring it:
///
/// ```sh
/// beet groups/create --host=https://groups.example.com
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn GroupsCreate(
	/// The host making it, its https address.
	#[param]
	host: SmolStr,
	/// The secret its session is kept in, named by its handle when absent,
	/// ie `GARDEN_EXAMPLE_COM_OAUTH`.
	#[param]
	secret: Option<SmolStr>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let store = cx
		.caller
		.with_state::<AtprotoAccountQuery, _>(|entity, accounts| {
			accounts.session_store(entity, &SessionStore::User)
		})
		.await?;
	make_group(&cx.world(), AtprotoSignIn::create(host), store, secret).await
}

/// Moves a group to another host, by its did or handle: everything it holds,
/// then its did, so it is whole at exactly one of them throughout
/// ([`PersonGroups::move_group`]). An admin of it signs in for the move
/// alone, a session kept nowhere. Run it again to finish one that stopped.
///
/// ```sh
/// beet groups/move/garden.example.com --host=https://groups.example.org --account=ada.example.com
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn GroupsMove(
	/// The group, by its did or handle.
	#[param(path)]
	group: SmolStr,
	/// The host it moves to, its https address.
	#[param]
	host: SmolStr,
	/// The admin moving it, by handle or did.
	#[param]
	account: SmolStr,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let group = group_did(&cx, group).await?;
	move_group(&cx.world(), AtprotoSignIn::public(account), &group, &host).await
}

/// Move `group` to `host` as the person `sign_in` signs in, saying what
/// stayed behind and which files were lost already.
async fn move_group(
	world: &AsyncWorld,
	sign_in: AtprotoSignIn,
	group: &Did,
	host: &str,
) -> Result<String> {
	let resolver = person_resolver(world).await;
	let session = sign_in
		.with_scope(GroupMoveMethod::SCOPE)
		.with_resolver(resolver.clone())
		.login(world)
		.await?;
	let reference = SecretRef::new_static("SESSION");
	let store = SecretStore::new(MemorySecretStore::default());
	store
		.overwrite(&reference, &session.to_secret()?, None, None)
		.await?;
	let person =
		session_account(session.did, resolver.clone(), store, reference);
	let moved = PersonGroups::new(person)
		.with_resolver(resolver)
		.move_group(group, host)
		.await?;

	let mut said = format!(
		"moved {group} to {}: its members sign in again\n",
		moved.host
	);
	match &moved.left {
		Some(left) if left.is_empty() => {}
		Some(left) => {
			said.push_str("left behind, an invitation to be made again:\n");
			for space in left {
				said.push_str(&format!("{space}\n"));
			}
		}
		None => said.push_str(
			"neither host said whether its unanswered invitations came along\n",
		),
	}
	match &moved.missing {
		Some(missing) if missing.is_empty() => {}
		Some(missing) => {
			said.push_str(
				"lost at the host it left, files its records name:\n",
			);
			for cid in missing {
				said.push_str(&format!("{cid}\n"));
			}
		}
		None => {
			said.push_str("neither host said whether it had lost any file\n")
		}
	}
	said.xok()
}

/// Where a person's own documents are resolved, the network unless this
/// world says otherwise.
async fn person_resolver(world: &AsyncWorld) -> DidResolver {
	world
		.with(|world: &mut World| world.get_resource::<DidResolver>().cloned())
		.await
		.unwrap_or_default()
}

/// The account `did`, its session the one `store` keeps as `reference`.
fn session_account(
	did: Did,
	resolver: DidResolver,
	store: SecretStore,
	reference: SecretRef,
) -> Pds {
	Pds::new(
		XrpcPds::new(did.clone())
			.with_resolver(resolver)
			.with_auth(Some(AtprotoOAuth::new(
				did,
				StoredSecret::new(store, reference),
			))),
	)
}

/// Sign in to the group `sign_in` makes, keep its session in `store` and let
/// in only who it invites, answering the tag declaring it.
async fn make_group(
	world: &AsyncWorld,
	sign_in: AtprotoSignIn,
	store: SecretStore,
	secret: Option<SmolStr>,
) -> Result<String> {
	let resolver = person_resolver(world).await;
	let session = sign_in.with_resolver(resolver.clone()).login(world).await?;
	let did = session.did.clone();
	let handle = session
		.handle
		.clone()
		.unwrap_or_else(|| did.as_str().into());
	let secret = secret.unwrap_or_else(|| {
		handle
			.chars()
			.map(|char| match char.is_ascii_alphanumeric() {
				true => char.to_ascii_uppercase(),
				false => '_',
			})
			.chain("_OAUTH".chars())
			.collect()
	});

	// kept before anything else is asked of it, so a failure below leaves a
	// group its founder can still sign in as
	let reference = SecretRef::new(secret.clone());
	let (store, unkept) = match session.keep(&store, &reference).await? {
		None => (store, default()),
		// held for what is left to do, and said
		Some(session) => {
			let held = SecretStore::new(MemorySecretStore::default());
			held.overwrite(&reference, &session, None, None).await?;
			(held, format!("its session, kept nowhere:\n{session}\n"))
		}
	};
	let group = session_account(did.clone(), resolver, store, reference);
	let declaration = format!(
		"<AtprotoAccount secret=\"{secret}\" session_store=\"User\" \
		 {{AtprotoIdentity{{handle:\"{handle}\", did:\"{did}\"}}}}/>\n{unkept}"
	);
	GroupRoster::new(group)
		.set_join_policy(JoinPolicy::Invite)
		.await
		.map_err(|err| {
			bevyhow!(
				"made {handle}, though how it lets people in is still its \
				 host's default ({err}). Declare it: {declaration}"
			)
		})?;
	format!(
		"made {handle}, which lets in who it invites until \
		 `beet groups/policy` says otherwise. Declare it:\n{declaration}"
	)
	.xok()
}

/// Says how a group lets people in, or changes it with `--join`: `open` to
/// anyone, by `approval` of whoever may admit a member, or `invite` alone
/// ([`GroupRoster::set_join_policy`]). The group is a declared
/// `<AtprotoAccount/>`, signed in to by a member whose roles hold it.
///
/// ```sh
/// beet groups/policy/garden.example.com --join=approval
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn GroupsPolicy(
	/// The group, by its did or handle.
	#[param(path)]
	group: SmolStr,
	/// How it lets people in from here on.
	#[param]
	join: Option<JoinPolicy>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let account = declared_account(&cx, group.clone()).await?;
	if !account.is_group().await? {
		bevybail!("{group} is no group");
	}
	let roster = GroupRoster::new(account);
	match join {
		Some(JoinPolicy::Other) => bevybail!(
			"a group lets people in by `open`, `approval` or `invite`"
		),
		Some(join) => roster.set_join_policy(join).await?,
		None => {}
	}
	match roster.join_policy().await? {
		Some(JoinPolicy::Open) => "lets in anyone who asks",
		Some(JoinPolicy::Approval) => "lets in who a member approves",
		Some(JoinPolicy::Invite) => "lets in only who it invites",
		Some(JoinPolicy::Other) => {
			"lets people in by a policy beet has no word for"
		}
		None => "says nothing of who it lets in, so its host decides",
	}
	.xmap(|words| format!("{group} {words}\n"))
	.xok()
}

/// Lists the groups a person confirmed they are in and the roles they hold
/// in each ([`PersonGroups::list`]).
///
/// ```sh
/// beet groups/list --account=ada.example.com
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn GroupsList(
	/// Whose groups.
	person: Params<PersonParams>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let groups = person.groups(&cx).await?.list().await?;
	if groups.is_empty() {
		return "in no group\n".to_string().xok();
	}
	groups
		.iter()
		.map(|group| {
			let roles = match group.roles.is_empty() {
				true => "no longer a member".to_string(),
				false => group
					.roles
					.iter()
					.map(RoleId::as_str)
					.collect::<Vec<_>>()
					.join(", "),
			};
			format!("{} {}: {roles}\n", group.group, group.name)
		})
		.collect::<String>()
		.xok()
}

/// Lists the invitations waiting for a person, making their inbox the first
/// time, which is what lets a group invite them
/// ([`PersonGroups::invitations`]). `groups/join` takes one up, and
/// `--decline` turns one down, its group told nothing.
///
/// ```sh
/// beet groups/invites --account=ada.example.com
/// beet groups/invites --decline=did:plc:gardengardengardengarden
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn GroupsInvites(
	/// The group whose invitation is turned down, by did.
	#[param]
	decline: Option<Did>,
	/// Whose invitations.
	person: Params<PersonParams>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let groups = person.groups(&cx).await?;
	if let Some(group) = decline {
		groups.decline(&group).await?;
		return format!("declined {group}\n").xok();
	}
	let invitations = groups.invitations().await?;
	if invitations.is_empty() {
		return "no invitation waits\n".to_string().xok();
	}
	invitations
		.iter()
		.map(|invitation| {
			let expiry =
				match (invitation.is_expired(), invitation.invite.expires_at) {
					(true, _) => ", expired".to_string(),
					(false, Some(expiry)) => {
						format!(", until {}", expiry.format_iso8601_secs())
					}
					(false, None) => default(),
				};
			let message = invitation
				.invite
				.message
				.as_ref()
				.map(|message| format!(": {message}"))
				.unwrap_or_default();
			format!(
				"{} {}{expiry}{message}\n",
				invitation.group, invitation.name
			)
		})
		.collect::<String>()
		.xok()
}

/// Joins a group, by its did or handle: in at once where it is open or its
/// invitation waits, and where it approves who joins asked, run again to
/// learn whether it did ([`PersonGroups::join`]).
///
/// ```sh
/// beet groups/join/garden.example.com --message="I dig"
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn GroupsJoin(
	/// The group, by its did or handle.
	#[param(path)]
	group: SmolStr,
	/// Said to whoever decides.
	#[param]
	message: Option<SmolStr>,
	/// Who joins.
	person: Params<PersonParams>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let group = group_did(&cx, group).await?;
	let groups = person.groups(&cx).await?;
	match groups.join(&group, message.as_deref()).await? {
		JoinOutcome::Joined => {
			format!("joined {}\n", groups.name(&group).await)
		}
		JoinOutcome::Waiting => format!(
			"asked to join {}, which decides who it lets in\n",
			groups.name(&group).await
		),
	}
	.xok()
}

/// Leaves a group, or stops waiting to be let into one with `--cancel`
/// ([`PersonGroups::leave`]). Every read and session a person had by it ends
/// with it.
///
/// ```sh
/// beet groups/leave/garden.example.com
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn GroupsLeave(
	/// The group, by its did or handle.
	#[param(path)]
	group: SmolStr,
	/// Take back an unanswered request to join instead.
	#[param]
	cancel: bool,
	/// Who leaves.
	person: Params<PersonParams>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let group = group_did(&cx, group).await?;
	let groups = person.groups(&cx).await?;
	match cancel {
		true => {
			groups.cancel(&group).await?;
			format!("no longer waiting for {group}\n")
		}
		false => {
			groups.leave(&group).await?;
			format!("left {group}\n")
		}
	}
	.xok()
}

#[cfg(all(test, feature = "pds_host"))]
mod test {
	use super::make_group;
	use super::move_group;
	use crate::commands::compile::test::*;
	use beet::prelude::*;

	const GARDEN: &str = "garden.example.com";
	const ADA: &str = "ada.example.com";
	const BOB: &str = "bob.example.com";

	fn did(handle: &str) -> Did {
		Did::parse(match handle {
			GARDEN => "did:plc:gardengardengardengarden",
			ADA => "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb",
			_ => "did:plc:cccccccccccccccccccccccc",
		})
		.unwrap()
	}

	/// The garden club Ada founded, and the verbs over a package `todos` on a
	/// machine holding the sessions of the group, Ada and Bob.
	struct Garden {
		provider: TestPds,
		world: World,
		host: Entity,
		dir: TempDir,
	}

	impl Garden {
		async fn new() -> Self {
			let provider = TestPds::spawn(did(BOB)).await;
			provider.add_account(&did(ADA)).await;
			provider.add_group(&did(GARDEN), &did(ADA)).await.unwrap();
			let dir = TempDir::new().unwrap();
			let (mut world, host) = package_world(dir.path());
			world.insert_resource(provider.resolver());
			let mut garden = Self {
				provider,
				world,
				host,
				dir,
			};
			garden.write("hello");
			for handle in [GARDEN, ADA, BOB] {
				garden.sign_in(handle).await;
			}
			garden
		}

		fn write(&self, text: &str) {
			fs_ext::write(
				self.dir.path().join("main.bsx"),
				format!(
					r#"<Package name="todos" version="0.1.0"/><p>{text}</p>"#
				),
			)
			.unwrap();
		}

		/// Declare `handle`, or sign it in again.
		async fn sign_in(&mut self, handle: &str) {
			let pds = self
				.provider
				.pds(&self.provider.login_as(&did(handle)).await)
				.0;
			let declared =
				self.world.with_state::<AtprotoAccountQuery, _>(|accounts| {
					accounts.by_handle(handle).ok().map(|(entity, ..)| entity)
				});
			let entity = declared.unwrap_or_else(|| {
				self.world
					.spawn((
						AtprotoAccount::default().with_secret("SESSION"),
						AtprotoIdentity::new(handle, did(handle)),
					))
					.id()
			});
			self.world.entity_mut(entity).insert(pds);
		}

		async fn run(&mut self, args: &str) -> String {
			run(&mut self.world, self.host, args).await
		}

		async fn refused(&mut self, args: &str) -> String {
			call(&mut self.world, self.host, args)
				.await
				.into_result()
				.await
				.unwrap_err()
				.reason()
		}
	}

	/// Invited, Bob joins, compiles his own branch and may not release it,
	/// Ada's release lands with it, and once he leaves he reads nothing.
	#[beet::test]
	async fn a_member_compiles_and_an_admin_releases() {
		let mut garden = Garden::new().await;
		let bob = did(BOB);
		// nothing to compile into until the group makes it
		garden
			.run(&format!("compile . --account={GARDEN} --member={ADA}"))
			.await
			.xpect_contains("compiled ");
		garden
			.refused(&format!(
				"members/invite . --account={GARDEN} --member={ADA} --did={bob}"
			))
			.await
			.xpect_contains("beet groups/invites");
		garden
			.run(&format!("groups/invites --account={BOB}"))
			.await
			.xpect_contains("no invitation waits");
		garden
			.run(&format!("members/invite . --account={GARDEN} --member={ADA} --did={bob} --message=dig --days=2"))
			.await;
		garden
			.run(&format!("groups/invites --account={BOB}"))
			.await
			.xpect_contains(did(GARDEN).as_str())
			.xpect_contains(", until ")
			.xpect_contains(": dig");
		// not a member yet, so no part of its package
		let compile = format!("compile . --account={GARDEN} --member={BOB}");
		garden.refused(&compile).await.xpect_contains("no role");
		garden
			.run(&format!("groups/join/{GARDEN} --account={BOB}"))
			.await
			.xpect_eq("joined Garden club\n");
		garden
			.run(&format!("groups/list --account={BOB}"))
			.await
			.xpect_contains("Garden club: member");
		garden
			.run(&format!("members/list . --account={GARDEN} --member={ADA}"))
			.await
			.xpect_contains(&format!(
				"{} admin, member, unconfirmed\n",
				did(ADA)
			))
			.xpect_contains(&format!("{bob} member\n"));

		// its rules are its admins' to make and every member's to read
		let as_ada = format!("--account={GARDEN} --member={ADA}");
		let added = garden
			.run(&format!(
				"rules/add . {as_ada} --title=Kindness --text=slugs"
			))
			.await;
		let rule = added.trim().strip_prefix("added ").unwrap();
		garden
			.run(&format!("rules/list . --account={GARDEN} --member={BOB}"))
			.await
			.xpect_eq(format!("{rule} Kindness: slugs\n"));
		// acting as the group is held to the roles of whoever approved it
		garden.provider.approve_as(&did(GARDEN), &bob);
		garden.sign_in(GARDEN).await;
		garden
			.refused(&format!("rules/remove . {as_ada} --rule={rule}"))
			.await
			.xpect_contains("collection=org.atgrp.rule&action=delete");
		garden.provider.approve_as(&did(GARDEN), &did(ADA));
		garden.sign_in(GARDEN).await;
		garden
			.run(&format!("rules/remove . {as_ada} --rule={rule}"))
			.await;
		garden
			.run(&format!("rules/list . {as_ada}"))
			.await
			.xpect_eq("");

		// a member reads the package, and writes no branch until a role may
		garden
			.refused(&compile)
			.await
			.xpect_contains("beet roles/grant");
		garden
			.run(&format!("roles/grant . --account={GARDEN} --member={ADA} --role=member --read --write"))
			.await;
		garden.write("from bob");
		garden.run(&compile).await.xpect_contains("compiled ");
		garden
			.run(&format!("branches . --account={GARDEN} --member={ADA}"))
			.await
			.xpect_contains(&format!("{} main\n", did(ADA)))
			.xpect_contains(&format!("{bob} main\n"));

		// Bob acting as the group may not release, and Ada may
		let release = format!("release . --account={GARDEN} --member={BOB}");
		garden.provider.approve_as(&did(GARDEN), &bob);
		garden.sign_in(GARDEN).await;
		garden
			.refused(&release)
			.await
			.xpect_contains("space:org.beet.space.package?");
		garden.provider.approve_as(&did(GARDEN), &did(ADA));
		garden.sign_in(GARDEN).await;
		garden
			.run(&release)
			.await
			.xpect_contains("created")
			.xpect_contains(&format!(
				"{}/org.beet.release/todos:0.1.0",
				did(GARDEN)
			));
		garden.run(&release).await.xnot().xpect_contains("created");
		garden
			.run(&format!("publish . --account={GARDEN} --member={BOB}"))
			.await
			.xpect_contains(&format!(
				"at://{}/org.beet.release/todos:0.1.0",
				did(GARDEN)
			));

		let space = SpaceRef::package(did(GARDEN), "todos").unwrap();
		let read = garden
			.provider
			.pds(&garden.provider.login_as(&bob).await)
			.0
			.scoped(RepoScope::space(space, did(GARDEN)))
			.unwrap();
		let loader = PackageLoader::new(read.clone());
		let name = PackageName::parse("todos").unwrap();
		loader.read(&name, &PackageVariant::Latest).await.unwrap();
		garden
			.run(&format!("groups/leave/{GARDEN} --account={BOB}"))
			.await
			.xpect_contains("left ");
		loader
			.read(&name, &PackageVariant::Latest)
			.await
			.unwrap_err();
	}

	/// Who asks to join waits until they are let in, and is told who decides.
	#[beet::test]
	async fn a_request_is_answered() {
		let mut garden = Garden::new().await;
		let policy = format!("groups/policy/{GARDEN}");
		garden
			.run(&policy)
			.await
			.xpect_contains("only who it invites");
		garden
			.run(&format!("{policy} --join=approval"))
			.await
			.xpect_contains("who a member approves");
		garden
			.refused(&format!("{policy} --join=anyone"))
			.await
			.xpect_contains("`anyone` names no variant");
		// a word of another host's, which beet reads and never writes
		garden
			.refused(&format!("{policy} --join=other"))
			.await
			.xpect_contains("`approval`");
		garden
			.refused(&format!("groups/policy/{BOB}"))
			.await
			.xpect_contains("is no group");
		garden
			.run(&format!("compile . --account={GARDEN} --member={ADA}"))
			.await;
		let account = format!("--account={GARDEN} --member={ADA}");
		let join = format!("groups/join/{GARDEN} --account={BOB} --message=hi");
		garden
			.run(&format!("members/requests . {account}"))
			.await
			.xpect_eq("nobody waits to join\n");
		garden.run(&join).await.xpect_contains("asked to join");
		garden
			.run(&format!("members/requests . {account}"))
			.await
			.xpect_starts_with(did(BOB).as_str())
			.xpect_contains(": hi");
		garden
			.run(&format!("members/deny . {account} --did={}", did(BOB)))
			.await;
		garden.run(&join).await.xpect_contains("asked to join");
		garden
			.run(&format!("members/add . {account} --did={}", did(BOB)))
			.await;
		garden.run(&join).await.xpect_contains("joined ");
		// which member acts is never guessed where several could
		garden
			.refused(&format!("compile . --account={GARDEN}"))
			.await
			.xpect_contains("`--member`")
			.xpect_contains(ADA)
			.xpect_contains(BOB);
	}

	/// A person's own package on their PDS, whose verbs for a group say so.
	#[beet::test]
	async fn a_person_compiles_to_their_own_account() {
		let mut garden = Garden::new().await;
		garden
			.run(&format!("compile . --account={ADA}"))
			.await
			.xpect_contains("compiled ");
		garden
			.run(&format!("release . --account={ADA}"))
			.await
			.xpect_contains(did(ADA).as_str());
		garden
			.refused(&format!("members/requests . --account={ADA}"))
			.await
			.xpect_contains("person's account");
	}

	/// A group made at a host keeps its session, lets in only who it invites
	/// and says how to declare it.
	#[beet::test]
	async fn makes_a_group() {
		let provider =
			TestPds::spawn_with(did(ADA), TestPlc::spawn().await, |options| {
				options.handle_domains = vec!["example.com".into()];
			})
			.await;
		provider.make_next(&did(GARDEN), &did(ADA)).await.unwrap();
		provider.set_handle(&did(GARDEN), GARDEN).await;
		provider
			.set_join_policy(&did(GARDEN), JoinPolicy::Open)
			.await
			.unwrap();
		let store = SecretStore::new(MemorySecretStore::default());
		let mut world = crate::commands::render_world();
		world.insert_resource(provider.resolver());
		let sign_in = AtprotoSignIn::create(provider.url.as_str())
			.with_presenter(|url| Box::pin(TestPds::approve(url)));
		let kept = store.clone();
		world
			.run_async_local_then(async move |world| {
				make_group(&world, sign_in, kept, None).await
			})
			.await
			.unwrap()
			.xpect_contains(&format!(
				r#"<AtprotoAccount secret="GARDEN_EXAMPLE_COM_OAUTH" session_store="User" {{AtprotoIdentity{{handle:"{GARDEN}", did:"{}"}}}}/>"#,
				did(GARDEN)
			));
		store
			.require(&SecretRef::new("GARDEN_EXAMPLE_COM_OAUTH"), || {
				"kept".into()
			})
			.await
			.unwrap();
		provider
			.repo(&did(GARDEN))
			.await
			.space(SpaceRef::meta(did(GARDEN)))
			.unwrap()
			.get::<GroupConfigRecord>(&Rkey::SELF)
			.await
			.unwrap()
			.unwrap()
			.value
			.join_policy
			.xpect_eq(JoinPolicy::Invite);
	}

	/// A group moves to another host by its admin's sign in for that alone,
	/// and the answer says where it is.
	#[beet::test]
	async fn moves_a_group() {
		let old = TestPds::spawn(did(ADA)).await;
		old.add_group(&did(GARDEN), &did(ADA)).await.unwrap();
		let new = TestPds::spawn_with(did(BOB), old.plc.clone(), |options| {
			options.handle_domains = vec!["clubs.example".into()];
		})
		.await;
		old.meet(&new).unwrap();
		let mut world = crate::commands::render_world();
		world.insert_resource(old.resolver());
		let sign_in = AtprotoSignIn::public(did(ADA).as_str())
			.with_pds(old.url.as_str())
			.with_presenter(|url| Box::pin(TestPds::approve(url)));
		let url = new.url.clone();
		world
			.run_async_local_then(async move |world| {
				move_group(&world, sign_in, &did(GARDEN), &url).await
			})
			.await
			.unwrap()
			.xpect_eq(format!(
				"moved {} to {}: its members sign in again\n",
				did(GARDEN),
				new.url
			));
	}
}
