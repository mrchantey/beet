//! Beet's side of the atmosphere groups specification against the reference
//! implementation: Bluesky's `group-host` and its reference PDS, both on this
//! machine, the accounts thrown away with them.
//!
//! Ignored by default: `just test-group-host` fetches both, runs them
//! (`tests/group_host/world.mjs`) and opts in.
use crate::prelude::*;
#[cfg(feature = "pds_host")]
use alloc::sync::Arc;
use beet_core::prelude::*;
#[cfg(feature = "pds_host")]
use std::sync::OnceLock;

/// Where everything of the recipe's world is, as it writes it.
#[derive(Deserialize)]
struct GroupHostWorld {
	plc: SmolStr,
	/// The reference PDS.
	pds: String,
	/// Bluesky's group host.
	host: String,
	/// Who signs a person in on the pages a browser would show them.
	approver: String,
	/// Where a lexicon is published for the PDS to read.
	lexicons: String,
	alice: Did,
	bob: Did,
	carol: Did,
	erin: Did,
	/// Alice's group.
	riders: Did,
}

impl GroupHostWorld {
	/// The world the recipe wrote, beet's lexicons published in it as beet
	/// generates them.
	async fn read() -> Self {
		let path =
			AbsPath::new_workspace_rel("target/group_host/world.json").unwrap();
		let world = fs_ext::read_to_string(&path)
			.expect("`just test-group-host` runs this")
			.xmap(|text| json_ext::from_str::<Self>(&text))
			.unwrap();
		let lexicons = LexiconSet::beet("beet.org", []).unwrap();
		Request::post(&world.lexicons)
			.with_json_body(&lexicons.docs().collect::<Vec<_>>())
			.unwrap()
			.send()
			.await
			.unwrap()
			.into_result()
			.await
			.unwrap();
		world
	}

	/// What Bluesky's own client says to `atgrp group <args>`, run as Alice
	/// against the host at `host`, whose did is `did` or its usual one.
	#[cfg(feature = "pds_host")]
	async fn atgrp(
		&self,
		host: &str,
		did: Option<&Did>,
		args: &[&str],
	) -> String {
		let client = AbsPath::new_workspace_rel(
			"target/group_host/image/usr/local/bin/atgrp",
		)
		.unwrap();
		let client = ChildProcess::new(client.to_string())
			.with_args([&["group"], args].concat())
			.with_env("ATGRP_HOST", host)
			.with_env("ATGRP_AS", "alice.test")
			.with_env("ATGRP_PASSWORD", "password")
			.with_env("PDS_URL", &self.pds);
		match did {
			Some(did) => client.with_env("ATGRP_HOST_DID", did.as_str()),
			None => client,
		}
		.run_async_stdout()
		.await
		.unwrap()
	}

	fn resolver(&self) -> DidResolver {
		DidResolver {
			plc_directory: self.plc.clone(),
		}
	}

	/// The account `did` signed in as beet signs any in, `name` approving it.
	async fn sign_in(&self, did: &Did, name: &'static str) -> Pds {
		self.sign_in_for(did, name, AtprotoOAuth::SCOPE).await
	}

	/// [`sign_in`](Self::sign_in) for `scope`.
	async fn sign_in_for(
		&self,
		did: &Did,
		name: &'static str,
		scope: &str,
	) -> Pds {
		let approver = self.approver.clone();
		let session = AtprotoSignIn::public(did.as_str())
			.with_scope(scope)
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

/// Beet's own host on this machine, in the directory of `world`, its founder
/// Alice.
#[cfg(feature = "pds_host")]
async fn beet_host(world: &GroupHostWorld) -> PdsHost {
	let cell = Arc::new(OnceLock::<PdsHost>::new());
	let served = cell.clone();
	let url = HttpServer::spawn_test(exchange_ext::handler_async(
		move |request: Request| {
			let host = served.get().unwrap().clone();
			async move { host.answer(request).await }
		},
	))
	.await
	// the one name a PDS takes a `did:web` without TLS from
	.replace("127.0.0.1", "localhost");
	let mut options = PdsHostOptions::new(
		&url,
		TableStore::new(InMemoryTableStore::new()),
		BlobStore::temp(),
		HostSecret::generate().unwrap(),
		PlcSigner::new(Es256Key::generate().unwrap()),
	);
	options.handle_domains = vec!["clubs.test".into()];
	options.resolver = world.resolver();
	options.groups = Some(GroupHost {
		founders: vec![world.alice.clone()],
		..default()
	});
	let host = PdsHost::new(options).unwrap();
	cell.set(host.clone()).unwrap_or_else(|_| unreachable!());
	host
}

/// `person` reports `subject` to `group`, wherever each is kept.
async fn reports(person: &PersonGroups, group: &Did, subject: &LabelSubject) {
	person
		.report(
			group,
			&ModReport::new(subject.clone(), ReportReason::Spam)
				.with_reason("again"),
		)
		.await
		.unwrap();
}

/// `person`, whose account is `did`, reads that `group` labeled it and asks
/// for another look, and once the label is gone has nothing left to ask about.
async fn is_labeled_and_appeals(
	person: &PersonGroups,
	moderation: &GroupModeration,
	group: &Did,
	did: &Did,
) {
	let subject = LabelSubject::Account(did.clone());
	let label = LabelValue::parse("off-topic").unwrap();
	person.appeal(group, &subject, None).await.unwrap_err();
	moderation.label(&subject, label.clone()).await.unwrap();
	person
		.labels(group, &subject)
		.await
		.unwrap()
		.xpect_eq(vec![label.clone()]);
	let done = person.moderation(group).await.unwrap();
	done.is_empty().xpect_false();
	done.iter()
		.all(|event| event.created_by.is_none())
		.xpect_true();
	person
		.appeal(group, &subject, Some("I was on topic"))
		.await
		.unwrap();
	moderation
		.unlabel(&subject, &label)
		.await
		.unwrap()
		.xpect_eq(1);
	person.appeal(group, &subject, None).await.unwrap_err();
}

/// A login is granted on a PDS that resolves the permission sets it asks by,
/// and keeps the person's inbox and their packages.
#[ignore = "live: needs the world `just test-group-host` runs"]
#[beet_core::test(timeout_ms = 120_000)]
async fn a_person_signs_in_to_the_reference_pds() {
	let world = GroupHostWorld::read().await;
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
	let world = GroupHostWorld::read().await;
	let group = world
		.sign_in_for(
			&world.riders,
			"alice",
			&format!("{} {}", AtprotoOAuth::SCOPE, AtprotoOAuth::MODERATE),
		)
		.await;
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
		.invite(&world.bob, InviteRecord::new().with_message("ride with us"))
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

	// what he reports waits for the moderators, who settle it
	let moderation = GroupModeration::new(group.clone());
	let alice = LabelSubject::Account(world.alice.clone());
	reports(&person, &world.riders, &alice).await;
	let waiting = moderation.queue(Some(SubjectStatus::Open)).await.unwrap();
	waiting.len().xpect_eq(1);
	waiting[0].subject.clone().xpect_eq(alice.clone());
	waiting[0].report_count.xpect_eq(1);
	moderation.history(&alice).await.unwrap()[0]
		.created_by
		.clone()
		.xpect_eq(Some(world.bob.clone()));
	moderation.resolve(&alice, Some("a joke")).await.unwrap();
	moderation
		.queue(Some(SubjectStatus::Open))
		.await
		.unwrap()
		.xpect_empty();
	is_labeled_and_appeals(&person, &moderation, &world.riders, &world.bob)
		.await;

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

/// A group beet hosts, its people all of the reference PDS: Erin takes up an
/// invitation, reads it and leaves, asks to be let back in, and Alice, who
/// founded it, moves it to another of beet's hosts with Erin in it.
#[cfg(feature = "pds_host")]
#[ignore = "live: needs the world `just test-group-host` runs"]
#[beet_core::test(timeout_ms = 180_000)]
async fn beet_hosts_a_group_of_the_reference_pds() {
	let world = GroupHostWorld::read().await;
	let host = beet_host(&world).await;
	let garden = host
		.create_group("garden.clubs.test", NewGroup {
			founder: world.alice.clone(),
			name: "Garden".into(),
		})
		.await
		.unwrap();
	let roster =
		GroupRoster::new(Pds::new(host.account(&garden).await.unwrap()));
	let erin = world.sign_in(&world.erin, "erin").await;
	let person = PersonGroups::new(erin).with_resolver(world.resolver());
	let member = GroupStanding::Member {
		roles: vec![RoleId::MEMBER],
	};

	person.invitations().await.unwrap().xpect_empty();
	roster
		.invite(&world.erin, InviteRecord::new().with_message("come dig"))
		.await
		.unwrap();
	host.settle(&garden).await.unwrap();
	let invitations = person.invitations().await.unwrap();
	invitations.len().xpect_eq(1);
	invitations[0].group.clone().xpect_eq(garden.clone());
	person
		.join(&garden, None)
		.await
		.unwrap()
		.xpect_eq(JoinOutcome::Joined);
	let joined = person.read(&garden).await.unwrap();
	joined.name.as_str().xpect_eq("Garden");
	joined.standing.xpect_eq(member.clone());
	joined
		.members
		.iter()
		.any(|listed| listed.did == world.erin)
		.xpect_true();
	reports(
		&person,
		&garden,
		&LabelSubject::Account(world.alice.clone()),
	)
	.await;
	let moderation =
		GroupModeration::new(Pds::new(host.account(&garden).await.unwrap()));
	is_labeled_and_appeals(&person, &moderation, &garden, &world.erin).await;
	person.leave(&garden).await.unwrap();
	person
		.standing(&garden)
		.await
		.unwrap()
		.xpect_eq(GroupStanding::Outside);

	roster
		.admit(&world.erin, vec![RoleId::MEMBER])
		.await
		.unwrap();
	person
		.join(&garden, None)
		.await
		.unwrap()
		.xpect_eq(JoinOutcome::Joined);

	let next = beet_host(&world).await;
	let mover = world
		.sign_in_for(&world.alice, "alice", GroupMoveMethod::SCOPE)
		.await;
	PersonGroups::new(mover)
		.with_resolver(world.resolver())
		.move_group(&garden, next.url())
		.await
		.unwrap()
		.left
		.unwrap()
		.xpect_empty();
	person.standing(&garden).await.unwrap().xpect_eq(member);
	person.leave(&garden).await.unwrap();
}

/// A group leaves Bluesky's host for beet's, where a person of the reference
/// PDS asks to join it, is let in, reads it and leaves, an invitation they
/// had not taken up having stayed behind.
#[cfg(feature = "pds_host")]
#[ignore = "live: needs the world `just test-group-host` runs"]
#[beet_core::test(timeout_ms = 180_000)]
async fn a_group_moves_from_the_reference_host() {
	let world = GroupHostWorld::read().await;
	let host = beet_host(&world).await;
	let carol = world.sign_in(&world.carol, "carol").await;
	let person = PersonGroups::new(carol).with_resolver(world.resolver());
	person.inbox().await.unwrap();

	// one of its own, since moving it takes it from every other case
	let relay = world
		.atgrp(&world.host, None, &["create", "relay.groups.test"])
		.await
		.xmap(|said| {
			Did::parse(
				said.split_whitespace()
					.find(|word| word.starts_with("did:plc:"))
					.unwrap(),
			)
		})
		.unwrap();
	let group = world.sign_in(&relay, "alice").await;
	let roster = GroupRoster::new(group.clone());
	let members = async |roster: &GroupRoster| {
		roster
			.list()
			.await
			.unwrap()
			.into_iter()
			.map(|member| (member.did, member.roles))
			.collect::<Vec<_>>()
	};
	let before = members(&roster).await;
	roster
		.invite(&world.carol, InviteRecord::new())
		.await
		.unwrap();

	let mover = world
		.sign_in_for(&world.alice, "alice", GroupMoveMethod::SCOPE)
		.await;
	let moved = PersonGroups::new(mover)
		.with_resolver(world.resolver())
		.move_group(&relay, host.url())
		.await
		.unwrap();
	// its old host has no word for what stayed
	moved.left.xpect_none();
	world
		.resolver()
		.resolve(&relay)
		.await
		.unwrap()
		.pds_endpoint()
		.unwrap()
		.xpect_eq(host.url());

	let group = Pds::new(host.account(&relay).await.unwrap());
	let roster = GroupRoster::new(group);
	members(&roster).await.xpect_eq(before);
	person
		.join(&relay, Some("Carol from the corner"))
		.await
		.unwrap()
		.xpect_eq(JoinOutcome::Waiting);
	roster
		.admit(&world.carol, vec![RoleId::MEMBER])
		.await
		.unwrap();
	person
		.join(&relay, None)
		.await
		.unwrap()
		.xpect_eq(JoinOutcome::Joined);
	let joined = person.read(&relay).await.unwrap();
	joined.standing.xpect_eq(GroupStanding::Member {
		roles: vec![RoleId::MEMBER],
	});
	person.leave(&relay).await.unwrap();
	person
		.standing(&relay)
		.await
		.unwrap()
		.xpect_eq(GroupStanding::Outside);
}

/// A group founded on beet's host moves to Bluesky's by Bluesky's own client,
/// and is read there as it was.
#[cfg(feature = "pds_host")]
#[ignore = "live: needs the world `just test-group-host` runs"]
#[beet_core::test(timeout_ms = 180_000)]
async fn the_reference_client_moves_a_group_from_beet() {
	let world = GroupHostWorld::read().await;
	let host = beet_host(&world).await;
	let choir = host
		.create_group("choir.clubs.test", NewGroup {
			founder: world.alice.clone(),
			name: "Choir".into(),
		})
		.await
		.unwrap();
	let group = Pds::new(host.account(&choir).await.unwrap());
	let songs = nsid!("com.example.song");
	let first = Rkey::parse("first").unwrap();
	let song = value!({ "title": "Down the river" }).try_into().unwrap();
	group
		.put_record(&songs, Rkeyed::new(first.clone(), song))
		.await
		.unwrap();
	let before = group.get_record(&songs, &first).await.unwrap().unwrap();

	let moves = ["move", choir.as_str(), "--to", &world.host];
	world
		.atgrp(host.url(), Some(&host.did().unwrap()), &moves)
		.await
		.xpect_contains("switched on");

	world
		.resolver()
		.resolve(&choir)
		.await
		.unwrap()
		.pds_endpoint()
		.unwrap()
		.xpect_eq(world.host.as_str());
	let group = world.sign_in(&choir, "alice").await;
	group
		.get_record(&songs, &first)
		.await
		.unwrap()
		.unwrap()
		.xpect_eq(before);
	GroupRoster::new(group)
		.list()
		.await
		.unwrap()
		.into_iter()
		.map(|member| member.did)
		.collect::<Vec<_>>()
		.xpect_eq(vec![world.alice.clone()]);
}
