//! One conformance suite for every [`Pds`]: the same cases over a copy on
//! this machine, an account Beet hosts and one reached over the wire at any
//! server, so a caller cannot tell them apart.
use crate::prelude::*;
use beet_core::prelude::*;

fn collection() -> Nsid { nsid!("com.example.note") }

fn note(key: &str, value: Value) -> Rkeyed<AtprotoValue> {
	Rkeyed::new(Rkey::parse(key).unwrap(), value.try_into().unwrap())
}

/// Every case over the account whose public repo is `public`.
pub async fn run(public: &Pds) {
	let space = public.package_space("todos").unwrap();
	// a write to the authority's own space before it exists is refused
	space
		.put_record(&collection(), note("a", value!({})))
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("SpaceNotFound");
	space.get_space().await.unwrap().xpect_none();
	// created, then created again: present, never refused
	space.create_space().await.unwrap().xpect_true();
	space.create_space().await.unwrap().xpect_false();
	space
		.get_space()
		.await
		.unwrap()
		.unwrap()
		.r#type()
		.unwrap()
		.xpect_eq(SpacePolicy::PERSONAL);
	public
		.packages()
		.await
		.unwrap()
		.xpect_eq(vec![Rkey::parse("todos").unwrap()]);
	// its own is none it wrote in as another's guest
	public
		.written_spaces(&SpaceRef::PACKAGE)
		.await
		.unwrap()
		.xpect_empty();

	// written, read back and listed past a page, in rkey order
	let written = space
		.put_record(&collection(), note("a", value!({ "n": 1 })))
		.await
		.unwrap();
	written.uri.scope().xpect_eq(space.scope().clone());
	space
		.get_record(&collection(), &Rkey::parse("a").unwrap())
		.await
		.unwrap()
		.unwrap()
		.strong_ref()
		.xpect_eq(written.clone());
	let batch = (0..105)
		.map(|index| RecordWrite::Create {
			collection: collection(),
			record: note(&format!("b{index:03}"), value!({ "n": index })),
		})
		.collect::<Vec<_>>();
	space.apply_writes(batch).await.unwrap().len().xpect_eq(105);
	let listed = space.list_records(&collection()).await.unwrap();
	listed.len().xpect_eq(106);
	listed
		.windows(2)
		.all(|pair| pair[0].rkey() < pair[1].rkey())
		.xpect_true();

	// a create over a record refused naming what is there, a stale swap
	// refused, a current one written
	let refused = space
		.put_record_if(
			&collection(),
			note("a", value!({ "n": 2 })),
			Precondition::Absent,
		)
		.await
		.unwrap_err();
	RecordConflict::of(&refused)
		.unwrap()
		.found
		.clone()
		.xpect_eq(Some(written.cid.clone()));
	let swapped = space
		.put_record_if(
			&collection(),
			note("a", value!({ "n": 3 })),
			Precondition::Matches(written.cid.clone()),
		)
		.await
		.unwrap();
	space
		.put_record_if(
			&collection(),
			note("a", value!({ "n": 4 })),
			Precondition::Matches(written.cid.clone()),
		)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains(swapped.cid.as_str());

	// a batch is all or none: a create over a record refuses the lot
	space
		.apply_writes(vec![
			RecordWrite::Create {
				collection: collection(),
				record: note("c", value!({})),
			},
			RecordWrite::Create {
				collection: collection(),
				record: note("a", value!({})),
			},
		])
		.await
		.unwrap_err();
	space
		.get_record(&collection(), &Rkey::parse("c").unwrap())
		.await
		.unwrap()
		.xpect_none();
	space
		.apply_writes(vec![RecordWrite::Update {
			collection: collection(),
			record: note("missing", value!({})),
		}])
		.await
		.unwrap_err();

	// a blob a space record references is the space's, never public
	let blob = space.upload_blob("private", MediaType::Png).await.unwrap();
	let picture = |key: &str| {
		note(
			key,
			value!({ "image": (Value::from_serde(&blob).unwrap()) }),
		)
	};
	space
		.put_record(&collection(), picture("img-draft"))
		.await
		.unwrap();
	// handed from one record to another in a batch, it stays
	space
		.apply_writes(vec![
			RecordWrite::Delete {
				collection: collection(),
				rkey: Rkey::parse("img-draft").unwrap(),
			},
			RecordWrite::Create {
				collection: collection(),
				record: picture("img-final"),
			},
		])
		.await
		.unwrap();
	space
		.put_record(&collection(), picture("img"))
		.await
		.unwrap();
	space
		.get_blob(&blob.cid)
		.await
		.unwrap()
		.unwrap()
		.as_ref()
		.xpect_eq(b"private".as_slice());
	space
		.list_blobs()
		.await
		.unwrap()
		.contains(&blob.cid)
		.xpect_true();
	public.get_blob(&blob.cid).await.unwrap().xpect_none();

	commits(&space).await;
	members(&space).await;
	access(&space).await;

	// emptied, then deleted, refusing every write after
	space.clear_records().await.unwrap();
	space
		.list_records(&collection())
		.await
		.unwrap()
		.xpect_empty();
	space.delete_space().await.unwrap();
	space
		.put_record(&collection(), note("z", value!({})))
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("SpaceNotFound");
	public.packages().await.unwrap().xpect_empty();

	// the public repo was never touched, and refuses a space's verbs
	public
		.list_records(&collection())
		.await
		.unwrap()
		.xpect_empty();
	public.clear_records().await.unwrap_err();
	public.create_space().await.unwrap_err();
}

/// A personalspace lists no members; migrated to a memberspace, its
/// authority lists, reads back and removes them.
async fn members(space: &Pds) {
	if space.is_dry_run() {
		return;
	}
	let member = SpaceMember::writer(
		Did::parse("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb").unwrap(),
	);
	space
		.put_members(vec![member.clone()])
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("PolicyMismatch");
	space
		.update_space(SpacePolicy::member(false))
		.await
		.unwrap();
	space.put_members(vec![member.clone()]).await.unwrap();
	space
		.list_members()
		.await
		.unwrap()
		.xpect_eq(vec![member.clone()]);
	space.remove_members(vec![member.did]).await.unwrap();
	space.list_members().await.unwrap().xpect_empty();
	space.update_space(SpacePolicy::personal()).await.unwrap();
}

/// A personal space is its authority's, and a memberspace also whoever it
/// lists.
async fn access(space: &Pds) {
	if space.is_dry_run() {
		return;
	}
	let authority = space.did().clone();
	let ada = Did::parse("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb").unwrap();
	let access = async |did: &Did| space.member_access(did).await.unwrap();
	access(&authority)
		.await
		.xpect_eq(MemberAccess::authority(authority.clone()));
	access(&ada).await.xpect_eq(MemberAccess::none(ada.clone()));
	// listed, she is a member
	space
		.update_space(SpacePolicy::member(false))
		.await
		.unwrap();
	space
		.put_members(vec![SpaceMember::writer(ada.clone())])
		.await
		.unwrap();
	access(&ada)
		.await
		.xpect_eq(MemberAccess::listed(ada.clone(), true, true));
	space.update_space(SpacePolicy::personal()).await.unwrap();
	access(&ada).await.xpect_eq(MemberAccess::none(ada.clone()));
}

/// What a host that keeps groups adds to [`run`], over the same account: a
/// group's space is read and written by the roles its members hold, and its
/// policy published where a hand never writes it.
pub async fn run_groups(public: &Pds) {
	let space = public.package_space("todos").unwrap();
	space.create_space().await.unwrap();
	let authority = public.did().clone();
	let ada = Did::parse("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb").unwrap();
	let access = async |did: &Did| space.member_access(did).await.unwrap();

	// the account made a group: its roles, and ada a treasurer
	let role = |text: &str| RoleId::parse(text).unwrap();
	let members = public.space(SpaceRef::members(authority.clone())).unwrap();
	members.create_space().await.unwrap();
	members
		.update_space(SpacePolicy::of_group(&GroupPolicy::package()))
		.await
		.unwrap();
	for (id, record) in [
		(RoleId::ADMIN, RoleRecord::admin()),
		(RoleId::MEMBER, RoleRecord::member()),
		(role("treasurer"), RoleRecord::default()),
	] {
		members.put(&Rkeyed::new(id.rkey(), record)).await.unwrap();
	}
	let hold = async |roles: Vec<RoleId>| {
		members
			.put(&Rkeyed::new(
				MembershipRecord::rkey_of(&ada).unwrap(),
				MembershipRecord::new(roles),
			))
			.await
			.unwrap();
	};
	hold(vec![role("treasurer")]).await;
	let mut policy = GroupPolicy::package();
	space
		.update_space(SpacePolicy::of_group(&policy))
		.await
		.unwrap();
	space
		.get_space()
		.await
		.unwrap()
		.unwrap()
		.group()
		.unwrap()
		.xpect_eq(Some(policy.clone()));
	// a role that reads nothing here is held, and lets no one in
	let treasurer = access(&ada).await;
	treasurer.holds(&role("treasurer")).xpect_true();
	(treasurer.read, treasurer.write).xpect_eq((false, false));
	hold(vec![RoleId::MEMBER, role("treasurer")]).await;
	let member = access(&ada).await;
	(member.read, member.write).xpect_eq((true, false));
	// the group itself holds every role it has
	let group = access(&authority).await;
	group.holds(&role("treasurer")).xpect_true();
	(group.read, group.write).xpect_eq((true, true));

	// the policy is published, and only by updating the space
	policy.set_grant(RoleGrant::new(role("treasurer")).with_write(true));
	space
		.update_space(SpacePolicy::of_group(&policy))
		.await
		.unwrap();
	let published = async || {
		space
			.get::<SpacePolicyRecord>(&Rkey::SELF)
			.await
			.unwrap()
			.map(|entry| entry.value.policy.group().unwrap().unwrap())
	};
	published().await.xpect_eq(Some(policy.clone()));
	access(&ada).await.write.xpect_true();
	space
		.delete_record(&SpacePolicyRecord::COLLECTION, &Rkey::SELF)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("written by its host");
	space.clear_records().await.unwrap();
	published().await.xpect_eq(Some(policy));

	// personal again: nothing published, no one listed
	space.update_space(SpacePolicy::personal()).await.unwrap();
	published().await.xpect_none();
	access(&ada).await.xpect_eq(MemberAccess::none(ada.clone()));
	members.clear_records().await.unwrap();
	space.delete_space().await.unwrap();
}

/// The commit digests every record, the log folds to it from empty and
/// from any revision, and the archive holds every record; a dry run
/// that wrote keeps no commit, and says so.
async fn commits(space: &Pds) {
	if space.is_dry_run() {
		space
			.latest_commit()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("keeps no commit");
		return;
	}
	let commit = space.latest_commit().await.unwrap().unwrap();
	commit.repo.clone().xpect_eq(space.did().clone());
	let refs = space.list_refs().await.unwrap();
	refs.len().xpect_eq(108);
	let mut hash = LtHash::default();
	for reference in &refs {
		hash.add(&LtHash::element(
			reference.uri.collection(),
			reference.uri.rkey(),
			&reference.cid,
		));
	}
	hash.digest().xpect_eq(commit.data);
	let log = space.list_repo_ops(None).await.unwrap();
	log.commit.clone().xpect_eq(commit.clone());
	let mut folded = LtHash::default();
	for op in &log.ops {
		op.apply_to(&mut folded);
	}
	folded.digest().xpect_eq(commit.data);
	// a batch shares one revision, and the log after the one before the
	// last holds the last write alone
	let revs = log.ops.iter().map(|op| op.rev).collect::<Vec<_>>();
	revs.windows(2).all(|pair| pair[0] <= pair[1]).xpect_true();
	let before = revs.iter().rev().find(|rev| **rev < commit.rev).copied();
	let last = space.list_repo_ops(before).await.unwrap();
	last.ops.len().xpect_eq(1);
	last.ops[0].rkey.as_str().xpect_eq("img");
	last.ops[0].value.clone().xpect_some();
	let (archived, records) = space.get_repo().await.unwrap().unwrap();
	archived.xpect_eq(commit);
	records.len().xpect_eq(refs.len());
	RepoArchive::write(&archived, &records).unwrap();
}

#[beet_core::test]
async fn over_the_emulator() {
	let pds = Pds::temp();
	run(&pds).await;
	run_groups(&pds).await;
}

#[beet_core::test]
async fn over_a_dry_run() { run(&Pds::temp().dry()).await; }
