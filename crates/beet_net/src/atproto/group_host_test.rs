//! Beet's side of the atmosphere groups specification against the reference
//! implementation: Bluesky's `group-host` and its reference PDS, both on this
//! machine, the accounts thrown away with them.
//!
//! Ignored by default: `just test-group-host` fetches both, runs them
//! (`tests/group_host/world.mjs`) and opts in.
use crate::prelude::*;
use beet_core::prelude::*;

/// Where everything of the recipe's world is, as it writes it.
#[derive(Deserialize)]
struct GroupHostWorld {
	plc: SmolStr,
	/// Who signs a person in on the pages a browser would show them.
	approver: String,
	alice: Did,
	bob: Did,
	/// Alice's group.
	riders: Did,
}

impl GroupHostWorld {
	/// The world the recipe wrote.
	fn read() -> Self {
		let path = AbsPath::new_workspace_rel("target/group_host/world.json")
			.unwrap();
		fs_ext::read_to_string(&path)
			.expect("`just test-group-host` runs this")
			.xmap(|text| json_ext::from_str(&text))
			.unwrap()
	}

	fn resolver(&self) -> DidResolver {
		DidResolver {
			plc_directory: self.plc.clone(),
		}
	}

	/// The account `did` signed in as beet signs any in, `name` approving it.
	async fn sign_in(&self, did: &Did, name: &'static str) -> Pds {
		let approver = self.approver.clone();
		let session = AtprotoSignIn::public(did.as_str())
			.with_resolver(self.resolver())
			.with_presenter(move |url| {
				let approver = approver.clone();
				Box::pin(async move {
					Request::post(approver)
						.with_json_body(&value!({ "url": url, "name": name }))?
						.send()
						.await?
						.into_result()
						.await?;
					Ok(None)
				})
			})
			.login(&crate::oauth::threaded_world())
			.await
			.unwrap();
		let slot = SecretRef::new_static("SESSION");
		let store = SecretStore::new(MemorySecretStore::default());
		store
			.overwrite(&slot, &session.to_secret().unwrap(), None, None)
			.await
			.unwrap();
		Pds::new(
			XrpcPds::new(did.clone())
				.with_resolver(self.resolver())
				.with_auth(Some(AtprotoOAuth::new(
					did.clone(),
					StoredSecret::new(store, slot),
				))),
		)
	}
}

/// A login is granted on a PDS that resolves the permission sets it asks by,
/// and keeps the person's inbox and their packages.
#[ignore = "live: needs the world `just test-group-host` runs"]
#[beet_core::test(timeout_ms = 120_000)]
async fn a_person_signs_in_to_the_reference_pds() {
	let world = GroupHostWorld::read();
	let alice = world.sign_in(&world.alice, "alice").await;
	let groups =
		PersonGroups::new(alice.clone()).with_resolver(world.resolver());
	groups.invitations().await.unwrap().xpect_empty();
	let package = alice.package_space("todos").unwrap();
	package.create_space().await.unwrap();
	let list = nsid!("com.example.list");
	let entry = Rkeyed::new(
		Rkey::parse("garden").unwrap(),
		value!({ "title": "Garden" }).try_into().unwrap(),
	);
	package.put_record(&list, entry).await.unwrap();
	package.list_records(&list).await.unwrap().len().xpect_eq(1);
}

/// A member signs in as their group, invites Bob, who joins, reads the
/// group's package, asks after leaving and is refused what members read.
#[ignore = "live: needs the world `just test-group-host` runs"]
#[beet_core::test(timeout_ms = 120_000)]
async fn joins_and_leaves_a_group_on_the_reference_host() {
	let world = GroupHostWorld::read();
	let group = world.sign_in(&world.riders, "alice").await;
	let bob = world.sign_in(&world.bob, "bob").await;
	let person = PersonGroups::new(bob.clone()).with_resolver(world.resolver());
	let roster = GroupRoster::new(group.clone());

	let package = group.package_space("todos").unwrap();
	package
		.create_space_under(SpacePolicy::of_group(&GroupPolicy::package()))
		.await
		.unwrap();
	let read = bob
		.scoped(RepoScope::space(
			package.scope().space_ref().unwrap().clone(),
			world.riders.clone(),
		))
		.unwrap();

	person.invitations().await.unwrap().xpect_empty();
	roster
		.invite(
			&world.bob,
			InviteRecord::new().with_message("ride with us"),
		)
		.await
		.unwrap();
	let invitations = person.invitations().await.unwrap();
	invitations.len().xpect_eq(1);
	invitations[0].group.clone().xpect_eq(world.riders.clone());
	person
		.standing(&world.riders)
		.await
		.unwrap()
		.xpect_eq(GroupStanding::Invited);
	person
		.join(&world.riders, None)
		.await
		.unwrap()
		.xpect_eq(JoinOutcome::Joined);

	let joined = person.read(&world.riders).await.unwrap();
	joined.name.as_str().xpect_eq("Riders");
	joined.standing.xpect_eq(GroupStanding::Member {
		roles: vec![RoleId::MEMBER],
	});
	joined
		.members
		.iter()
		.any(|member| member.did == world.bob)
		.xpect_true();
	read.get::<SpacePolicyRecord>(&Rkey::SELF)
		.await
		.unwrap()
		.xpect_some();

	person.leave(&world.riders).await.unwrap();
	read.get::<SpacePolicyRecord>(&Rkey::SELF)
		.await
		.unwrap_err();

	// asked rather than invited, a member lets him in
	person
		.join(&world.riders, Some("Bob from the corner"))
		.await
		.unwrap()
		.xpect_eq(JoinOutcome::Waiting);
	roster.requests().await.unwrap()[0]
		.member
		.clone()
		.xpect_eq(world.bob.clone());
	roster
		.admit(&world.bob, vec![RoleId::MEMBER])
		.await
		.unwrap();
	person
		.join(&world.riders, None)
		.await
		.unwrap()
		.xpect_eq(JoinOutcome::Joined);
	roster.remove(&world.bob).await.unwrap();
	person
		.standing(&world.riders)
		.await
		.unwrap()
		.xpect_eq(GroupStanding::Outside);
}
