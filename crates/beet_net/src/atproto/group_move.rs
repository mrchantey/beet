//! A group carried from one host to another by someone who runs it
//! ([`PersonGroups::move_group`]).
use super::groups::*;
use crate::prelude::*;
use beet_core::prelude::*;

/// The methods a group moves between hosts by, called by a person who runs
/// it through their PDS. They are Bluesky's group host's own, spoken here so
/// a group moves to and from it as it does between beet's: the specification
/// has none.
pub struct GroupMoveMethod;

impl GroupMoveMethod {
	/// Of the host it leaves: leave for another to pull it.
	pub const PREPARE: Nsid = nsid!("org.atgrp.internal.migratePrepare");
	/// Of the host it leaves, by the other: one part of it.
	pub const EXPORT: Nsid = nsid!("org.atgrp.internal.migrateExport");
	/// Of the host it comes to: pull it, and keep it closed.
	pub const RECEIVE: Nsid = nsid!("org.atgrp.internal.migrateReceive");
	/// Of the host it leaves: point its did at the other, and close it.
	pub const COMPLETE: Nsid = nsid!("org.atgrp.internal.migrateComplete");
	/// Of the host it comes to: open it.
	pub const ACTIVATE: Nsid = nsid!("org.atgrp.internal.migrateActivate");
	/// The error a host refuses to let go of a group with, one written to
	/// since it was pulled.
	pub const CHANGED: &'static str = "GroupChanged";

	/// What a person signs in with to move a group and do nothing else: no
	/// everyday session may.
	pub const SCOPE: &'static str = "atproto \
		rpc:org.atgrp.internal.migratePrepare?aud=* \
		rpc:org.atgrp.internal.migrateReceive?aud=* \
		rpc:org.atgrp.internal.migrateComplete?aud=* \
		rpc:org.atgrp.internal.migrateActivate?aud=*";
}

/// What came of moving a group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupMoved {
	/// The address of the host it is at.
	pub host: SmolStr,
	/// The spaces of others whose part of the group its new host did not
	/// take, an invitation nobody has taken up being one: it is made again
	/// from there. `None` where neither host said.
	pub left: Option<Vec<SpaceRef>>,
	/// The files its records name that the host it left had not, so its new
	/// one has not either. `None` where neither host said.
	pub missing: Option<Vec<Cid>>,
}

/// What the host a group leaves answers.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Prepared {
	service_jwt: String,
	/// For the other host alone, but for the spaces it names.
	snapshot: Value,
	export_token: String,
}

/// What the host it comes to answers.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Received {
	recommended_creds: Value,
	/// The spaces of others it took the group's part of, said by none but
	/// beet's.
	#[serde(default)]
	repos: Vec<SpaceRef>,
	/// The files it found lost where the group was, said by none but beet's.
	#[serde(default)]
	missing: Option<Vec<Cid>>,
}

impl PersonGroups {
	/// How often a group written to while it moved is taken in again.
	const MOVE_TRIES: usize = 5;
	/// How often its new host is asked to open it, its did a moment old.
	const OPEN_TRIES: usize = 10;
	/// The time one step of a move may take, a whole group pulled in one.
	const MOVE_BOUNDS: AnswerBounds = AnswerBounds {
		max_bytes: 1_000_000,
		timeout: Duration::from_mins(30),
	};

	/// Move `group`, which this person runs, to the group host at `host`:
	/// everything it holds first, then its did, so it is whole at exactly one
	/// of them throughout. Its members' own records stay where they are, and
	/// its members sign in to it again.
	///
	/// One stopped partway is finished by moving it again.
	///
	/// ## Errors
	/// Errors where either host refuses, the group left open where it was
	/// unless its did already names the other.
	pub async fn move_group(
		&self,
		group: &Did,
		host: &str,
	) -> Result<GroupMoved> {
		let host = host.trim_end_matches('/');
		let from: SmolStr =
			self.resolver.resolve(group).await?.pds_endpoint()?.into();
		// its did names it already where an earlier try got so far
		let (left, missing) = match from == host {
			true => (None, None),
			false => self.hand_over(group, &from, host).await?,
		};
		let arriving = value!({ "did": (group.as_str()) });
		for attempt in 1.. {
			let opened = self
				.call_host(host, &GroupMoveMethod::ACTIVATE, arriving.clone())
				.await;
			match opened {
				Err(err)
					if XrpcError::is(&err, "NotYet")
						&& attempt < Self::OPEN_TRIES =>
				{
					time_ext::sleep(Duration::from_secs(3)).await;
				}
				opened => {
					opened?;
					break;
				}
			}
		}
		GroupMoved {
			host: host.into(),
			left,
			missing,
		}
		.xok()
	}

	/// Have `host` take `group` in and the one at `from` let it go, answering
	/// what stayed behind and which files were lost there.
	async fn hand_over(
		&self,
		group: &Did,
		from: &str,
		host: &str,
	) -> Result<(Option<Vec<SpaceRef>>, Option<Vec<Cid>>)> {
		let service = XrpcPds::host_did(host).await?;
		for attempt in 1.. {
			let prepared = self
				.call_host(
					from,
					&GroupMoveMethod::PREPARE,
					value!({
						"group": (group.as_str()),
						"destDid": (service.as_str()),
					}),
				)
				.await?
				.json::<Prepared>()
				.await?;
			let kept = match &prepared.snapshot["repos"] {
				Value::Null => None,
				repos => Some(repos.clone().into_serde::<Vec<SpaceRef>>()?),
			};
			let received = self
				.call_host(
					host,
					&GroupMoveMethod::RECEIVE,
					value!({
						"did": (group.as_str()),
						"serviceJwt": (prepared.service_jwt),
						"snapshot": (prepared.snapshot),
						"exportToken": (prepared.export_token),
					}),
				)
				.await?
				.json::<Received>()
				.await?;
			let completed = self
				.call_host(
					from,
					&GroupMoveMethod::COMPLETE,
					value!({
						"group": (group.as_str()),
						"recommendedCreds": (received.recommended_creds),
					}),
				)
				.await;
			match completed {
				Err(err)
					if XrpcError::is(&err, GroupMoveMethod::CHANGED)
						&& attempt < Self::MOVE_TRIES => {}
				completed => {
					completed?;
					let left = kept.map(|kept| {
						kept.into_iter()
							.filter(|space| !received.repos.contains(space))
							.collect()
					});
					return (left, received.missing).xok();
				}
			}
		}
		unreachable!("the last try returns")
	}

	/// Call `method` of the group host at `host` as this person, with a token
	/// their PDS signs: a step may take longer than a PDS waits on one it
	/// passes on.
	async fn call_host(
		&self,
		host: &str,
		method: &Nsid,
		body: Value,
	) -> Result<Response> {
		let service = GroupMethod::service(&XrpcPds::host_did(host).await?);
		let token = self.account.service_token(&service, method).await?;
		let response =
			Request::post(format!("{host}{}", Nsid::xrpc_path(method)))
				.with_auth_bearer(&token)
				.with_json_body(&body)?
				.with_bounds(Self::MOVE_BOUNDS)
				.send()
				.await?;
		answered(method, response).await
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
	use crate::prelude::*;
	use beet_core::prelude::*;

	fn group() -> Did {
		Did::parse("did:plc:gardengardengardengarden").unwrap()
	}
	fn ada() -> Did { Did::parse("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb").unwrap() }
	fn bob() -> Did { Did::parse("did:plc:cccccccccccccccccccccccc").unwrap() }
	fn cat() -> Did { Did::parse("did:plc:dddddddddddddddddddddddd").unwrap() }

	/// Two group hosts knowing each other, Ada's garden club at the first,
	/// where Bob is too, and Cat at the second, which `founders` may bring
	/// groups to.
	async fn hosts(founders: Vec<Did>) -> (TestPds, TestPds) {
		let old = TestPds::spawn(bob()).await;
		old.add_account(&ada()).await;
		old.add_group(&group(), &ada()).await.unwrap();
		let new = TestPds::spawn_with(cat(), old.plc.clone(), |options| {
			options.handle_domains = vec!["clubs.example".into()];
			options.groups = Some(GroupHost {
				founders,
				..default()
			});
		})
		.await;
		old.meet(&new).unwrap();
		(old, new)
	}

	/// `did` signed in at `host` for the move alone.
	async fn mover(host: &TestPds, did: &Did) -> PersonGroups {
		let session = AtprotoSignIn::public(did.as_str())
			.with_pds(host.url.as_str())
			.with_scope(GroupMoveMethod::SCOPE)
			.with_presenter(|url| Box::pin(TestPds::approve(url)))
			.login(&crate::oauth::threaded_world())
			.await
			.unwrap();
		PersonGroups::new(host.pds(&session).0).with_resolver(host.resolver())
	}

	/// `did` signed in at `host`.
	async fn account(host: &TestPds, did: &Did) -> Pds {
		host.pds(&host.login_as(did).await).0
	}

	async fn person(host: &TestPds, did: &Did) -> PersonGroups {
		PersonGroups::new(account(host, did).await)
			.with_resolver(host.resolver())
	}

	/// Every record of the group and every file, by path.
	async fn holds(host: &TestPds) -> Vec<String> {
		let group = host.host.account(&group()).await.unwrap();
		let mut held = Vec::new();
		for record in group
			.rows()
			.table::<HostedRecord>()
			.get_all()
			.await
			.unwrap()
		{
			held.push(record.key().to_string());
		}
		for blob in group.rows().table::<HostedBlob>().get_all().await.unwrap()
		{
			held.push(format!("{} {}", blob.cid, blob.mime_type));
		}
		held.sort();
		held
	}

	/// A group moves whole to another host and back again: its records, files
	/// and members, whoever waits to be let in, and an invitation nobody has
	/// taken up, which lets them in at its new host, and what its moderators
	/// were asked and did.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn a_group_moves_there_and_back() {
		let (old, new) = hosts(vec![ada()]).await;
		let garden = account(&old, &group()).await;
		let members = GroupRoster::new(garden.clone());
		let package = garden.package_space("todos").unwrap();
		package
			.create_space_under(SpacePolicy::of_group(&GroupPolicy::package()))
			.await
			.unwrap();
		let file = package
			.upload_blob("a seed", MediaType::Text)
			.await
			.unwrap();
		for repo in [&package, &garden] {
			repo.put_record(
				&nsid!("com.example.note"),
				Rkeyed::new(
					Rkey::parse("main").unwrap(),
					value!({ "text": "dig" }).try_into().unwrap(),
				),
			)
			.await
			.unwrap();
		}
		package
			.put_record(
				&nsid!("com.example.file"),
				Rkeyed::new(
					Rkey::parse("main").unwrap(),
					AtprotoValue::from_wire(value!({
						"file": (Value::from_serde(&file).unwrap()),
					}))
					.unwrap(),
				),
			)
			.await
			.unwrap();
		// Bob waits to be let in, and Cat is invited from the other host
		old.set_join_policy(&group(), JoinPolicy::Approval)
			.await
			.unwrap();
		let bob_groups = person(&old, &bob()).await;
		bob_groups
			.join(&group(), Some("I dig"))
			.await
			.unwrap()
			.xpect_eq(JoinOutcome::Waiting);
		let cat_groups = person(&new, &cat()).await;
		cat_groups.inbox().await.unwrap();
		members.invite(&cat(), InviteRecord::new()).await.unwrap();
		old.deliver().await.unwrap();
		// Ada is reported, and labeled for it
		let subject = LabelSubject::Account(ada());
		let label = LabelValue::parse("off-topic").unwrap();
		person(&old, &ada())
			.await
			.report(
				&group(),
				&ModReport::new(subject.clone(), ReportReason::Spam),
			)
			.await
			.unwrap();
		let moderation = GroupModeration::new(garden.clone());
		moderation.label(&subject, label.clone()).await.unwrap();
		let queue = moderation.queue(None).await.unwrap();
		queue[0].status.xpect_eq(SubjectStatus::Open);
		let history = moderation.history(&subject).await.unwrap();
		history.len().xpect_eq(2);
		let before = holds(&old).await;

		let moved = mover(&old, &ada())
			.await
			.move_group(&group(), &new.url)
			.await
			.unwrap();
		moved.left.unwrap().xpect_empty();
		moved.host.as_str().xpect_eq(new.url.as_str());
		holds(&new).await.xpect_eq(before.clone());
		new.plc.latest(&group()).services["atproto_pds"]
			.endpoint
			.as_str()
			.xpect_eq(new.url.as_str());
		// the host it left lets nobody act as it, or read it
		garden
			.get_record(
				&nsid!("com.example.note"),
				&Rkey::parse("main").unwrap(),
			)
			.await
			.unwrap_err();

		new.approve_as(&group(), &ada());
		let members = GroupRoster::new(account(&new, &group()).await);
		members.requests().await.unwrap().len().xpect_eq(1);
		let moderation = GroupModeration::new(account(&new, &group()).await);
		moderation.queue(None).await.unwrap().xpect_eq(queue);
		moderation
			.history(&subject)
			.await
			.unwrap()
			.xpect_eq(history);
		moderation
			.unlabel(&subject, &label)
			.await
			.unwrap()
			.xpect_eq(1);
		moderation.history(&subject).await.unwrap()[0]
			.event
			.clone()
			.xmap(|event| {
				matches!(event, ModEvent::Label { deleted: true, .. })
			})
			.xpect_true();
		cat_groups
			.join(&group(), None)
			.await
			.unwrap()
			.xpect_eq(JoinOutcome::Joined);
		members.admit(&bob(), vec![RoleId::MEMBER]).await.unwrap();
		bob_groups
			.join(&group(), None)
			.await
			.unwrap()
			.xpect_eq(JoinOutcome::Joined);

		let member = GroupStanding::Member {
			roles: vec![RoleId::MEMBER],
		};
		bob_groups
			.standing(&group())
			.await
			.unwrap()
			.xpect_eq(member.clone());

		// and back, over what it left there
		old.deliver().await.unwrap();
		new.deliver().await.unwrap();
		let before = holds(&new).await;
		mover(&old, &ada())
			.await
			.move_group(&group(), &old.url)
			.await
			.unwrap();
		holds(&old).await.xpect_eq(before);
		let members = GroupRoster::new(account(&old, &group()).await);
		members
			.list()
			.await
			.unwrap()
			.into_iter()
			.map(|member| (member.did, member.is_confirmed))
			.collect::<Vec<_>>()
			.xpect_eq(vec![(ada(), false), (bob(), true), (cat(), true)]);
		// who was reading it where it was follows it
		bob_groups
			.standing(&group())
			.await
			.unwrap()
			.xpect_eq(member);
	}

	/// Only an admin moves a group, and only to a host that lets them bring
	/// one, the group staying open where it was.
	#[beet_core::test]
	async fn only_an_admin_moves_it_to_a_host_they_may() {
		let (old, new) = hosts(vec![bob()]).await;
		GroupRoster::new(account(&old, &group()).await)
			.admit(&bob(), vec![RoleId::MEMBER])
			.await
			.unwrap();
		for (did, refusal) in [(bob(), "Forbidden"), (ada(), "NotAllowed")] {
			mover(&old, &did)
				.await
				.move_group(&group(), &new.url)
				.await
				.unwrap_err()
				.to_string()
				.xpect_contains(refusal);
		}
		// an everyday sign in moves nothing
		person(&old, &ada())
			.await
			.move_group(&group(), &new.url)
			.await
			.unwrap_err();
		old.host
			.account(&group())
			.await
			.unwrap()
			.account()
			.await
			.unwrap()
			.unwrap()
			.status
			.xpect_eq(AccountStatus::Active);
		new.host.account(&group()).await.unwrap_err();
	}

	/// A group moves without a file its host has lost, and is told which.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn a_group_moves_without_a_lost_file() {
		let (old, new) = hosts(vec![ada()]).await;
		let garden = old.repo(&group()).await;
		let mut files = Vec::new();
		for name in ["kept", "lost"] {
			let file = garden.upload_blob(name, MediaType::Text).await.unwrap();
			garden
				.put_record(
					&nsid!("com.example.file"),
					Rkeyed::new(
						Rkey::parse(name).unwrap(),
						AtprotoValue::from_wire(value!({
							"file": (Value::from_serde(&file).unwrap()),
						}))
						.unwrap(),
					),
				)
				.await
				.unwrap();
			files.push(file);
		}
		let store = &old.host.options().files;
		for path in store.list().await.unwrap() {
			if store.get(&path).await.unwrap() == "lost" {
				store.remove(&path).await.unwrap();
			}
		}
		mover(&old, &ada())
			.await
			.move_group(&group(), &new.url)
			.await
			.unwrap()
			.missing
			.xpect_eq(Some(vec![files[1].cid.clone()]));
		let garden = new.repo(&group()).await;
		garden.has_blob(&files[0]).await.unwrap().xpect_true();
		garden.has_blob(&files[1]).await.unwrap().xpect_false();
	}

	/// A group written to after it was pulled is not let go of until it is
	/// pulled again.
	#[beet_core::test]
	async fn a_write_amid_a_move_is_not_lost() {
		let (old, new) = hosts(vec![ada()]).await;
		let groups = mover(&old, &ada()).await;
		let prepare = async || {
			groups
				.call_host(
					&old.url,
					&GroupMoveMethod::PREPARE,
					value!({
						"group": (group().as_str()),
						"destDid": (new.host.did().unwrap().as_str()),
					}),
				)
				.await
				.unwrap()
				.json::<super::Prepared>()
				.await
				.unwrap()
		};
		let receive = async |prepared: super::Prepared| {
			groups
				.call_host(
					&new.url,
					&GroupMoveMethod::RECEIVE,
					value!({
						"did": (group().as_str()),
						"serviceJwt": (prepared.service_jwt),
						"snapshot": (prepared.snapshot),
						"exportToken": (prepared.export_token),
					}),
				)
				.await
		};
		let creds = receive(prepare().await)
			.await
			.unwrap()
			.json::<super::Received>()
			.await
			.unwrap()
			.recommended_creds;
		// written to, and then the directory's word lost as it is moved
		let garden = old.repo(&group()).await;
		garden
			.put_record(
				&nsid!("com.example.note"),
				Rkeyed::new(
					Rkey::parse("late").unwrap(),
					value!({ "text": "dig" }).try_into().unwrap(),
				),
			)
			.await
			.unwrap();
		let complete = async || {
			groups
				.call_host(
					&old.url,
					&GroupMoveMethod::COMPLETE,
					value!({
						"group": (group().as_str()),
						"recommendedCreds": (creds.clone()),
					}),
				)
				.await
		};
		XrpcError::is(&complete().await.unwrap_err(), GroupMoveMethod::CHANGED)
			.xpect_true();
		// and not opened there before its did says so
		let open = value!({ "did": (group().as_str()) });
		groups
			.call_host(&new.url, &GroupMoveMethod::ACTIVATE, open)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("NotYet");

		// the whole of it again takes the late one along
		old.plc.lose_answer();
		groups.move_group(&group(), &new.url).await.unwrap();
		holds(&new).await.xpect_eq(holds(&old).await);
		new.repo(&group())
			.await
			.get_record(
				&nsid!("com.example.note"),
				&Rkey::parse("late").unwrap(),
			)
			.await
			.unwrap()
			.xpect_some();
	}
}
