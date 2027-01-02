//! The [`TestPds`] as an atmosphere group's host: groups founded with no
//! sign in, and who answers when one is asked to approve.
use super::pds_host::*;
use super::test_pds::*;
use crate::prelude::*;
use beet_core::prelude::*;
use std::sync::Mutex;

/// Who stands in for the people behind each group a [`TestPds`] hosts.
#[derive(Default)]
pub(super) struct TestGroups {
	/// Which member approves the next sign in as each.
	approvers: Mutex<HashMap<Did, Did>>,
	/// The group the next sign in for a new account makes, `None` where the
	/// server makes none.
	makes: Mutex<Option<Did>>,
}

impl TestPds {
	/// Host the group `did`, founded by `founder`, who approves each sign in
	/// as it. It lets in whoever it invites.
	pub async fn add_group(&self, did: &Did, founder: &Did) -> Result {
		self.add_account(did).await;
		self.add_service(&self.host.group_service()?, &self.url);
		NewGroup {
			founder: founder.clone(),
			name: "Garden club".into(),
		}
		.found(self.host.account(did).await?)
		.await?;
		self.approve_as(did, founder);
		OK
	}

	/// Have this host and `other` know where each other's groups are.
	pub fn meet(&self, other: &Self) -> Result {
		for host in [self, other] {
			for named in [self, other] {
				host.add_service(&named.host.group_service()?, &named.url);
			}
		}
		OK
	}

	/// Have `group` let people in by `join_policy`.
	pub async fn set_join_policy(
		&self,
		group: &Did,
		join_policy: JoinPolicy,
	) -> Result {
		GroupRoster::new(self.repo(group).await)
			.set_join_policy(join_policy)
			.await
	}

	/// Have `member` approve each sign in as `group` from here on.
	pub fn approve_as(&self, group: &Did, member: &Did) {
		lock(&self.groups().approvers).insert(group.clone(), member.clone());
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
		lock(&self.approvers)
			.get(account)
			.unwrap_or(account)
			.clone()
	}

	/// The group a sign in for a new account makes, `None` where the server
	/// makes none.
	pub fn makes(&self) -> Option<Did> { lock(&self.makes).clone() }

	/// Say `did` is made, so no other sign in makes it.
	pub fn made(&self, did: &Did) {
		lock(&self.makes).take_if(|makes| makes == did);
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
	#[beet_core::test(timeout_ms = 60_000)]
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

	/// A stranger to a group stands outside it, and learns of its package no
	/// more than of one that never was, whether they sign in or not.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn a_stranger_learns_of_no_package() {
		let host = garden().await;
		let garden = account(&host, &group()).await;
		let kept = package(&garden).await;
		let absent =
			SpaceRef::parse(&kept.to_string().replace("todos", "plan"))
				.unwrap();
		let bob_account = account(&host, &bob()).await;
		PersonGroups::new(bob_account.clone())
			.with_resolver(host.resolver())
			.standing(&group())
			.await
			.unwrap()
			.xpect_eq(GroupStanding::Outside);
		let anonymous =
			Pds::new(XrpcPds::new(bob()).with_resolver(host.resolver()));
		for reader in [bob_account, anonymous] {
			let refused = async |space: &SpaceRef| {
				let err = reader
					.scoped(RepoScope::space(space.clone(), group()))
					.unwrap()
					.get::<SpacePolicyRecord>(&Rkey::SELF)
					.await
					.unwrap_err();
				let err = err.downcast_ref::<XrpcError>().unwrap();
				err.error.as_str().xpect_eq("SpaceNotFound");
				(err.status, err.message.replace(space.key.as_str(), ""))
			};
			refused(&kept).await.xpect_eq(refused(&absent).await);
		}
	}

	/// The garden's package, its members writing in it, where Bob, let in,
	/// wrote the post answered.
	async fn bobs_post(garden: &Pds, bob_account: &Pds) -> AtUri {
		let space = package(garden).await;
		let mut policy = GroupPolicy::package();
		policy.set_grant(
			RoleGrant::new(RoleId::MEMBER)
				.with_read(true)
				.with_write(true),
		);
		garden
			.space(space.clone())
			.unwrap()
			.update_space(SpacePolicy::of_group(&policy))
			.await
			.unwrap();
		GroupRoster::new(garden.clone())
			.admit(&bob(), vec![RoleId::MEMBER])
			.await
			.unwrap();
		bob_account
			.space(space)
			.unwrap()
			.put_record(
				&nsid!("com.example.post"),
				Rkeyed::new(
					Rkey::parse("a").unwrap(),
					value!({ "text": "buy" }).try_into().unwrap(),
				),
			)
			.await
			.unwrap()
			.uri
	}

	/// A post reported waits for a moderator, who learns who reported it and
	/// labels it, which its author appeals, learning what was done and never
	/// by whom: each step in the queue and none of it a record but the label.
	#[beet_core::test]
	async fn a_report_is_settled_and_appealed() {
		let host = garden().await;
		host.set_join_policy(&group(), JoinPolicy::Open)
			.await
			.unwrap();
		let garden = account(&host, &group()).await;
		let moderation = GroupModeration::new(garden.clone());
		let bob_account = account(&host, &bob()).await;
		let bob_groups = PersonGroups::new(bob_account.clone())
			.with_resolver(host.resolver());
		let ada_groups = person(&host, &ada()).await;
		let post = LabelSubject::Record(bobs_post(&garden, &bob_account).await);

		// nothing done yet, so nothing to appeal
		bob_groups
			.appeal(&group(), &post, None)
			.await
			.unwrap_err()
			.xmap(|err| XrpcError::is(&err, "NotAppealable"))
			.xpect_true();
		let rule = moderation
			.add_rule(RuleRecord::new("No selling", "Swap instead"))
			.await
			.unwrap();
		let report = ModReport::new(post.clone(), ReportReason::Violation)
			.with_rule(rule)
			.with_reason("again");
		ada_groups.report(&group(), &report).await.unwrap();
		ada_groups.report(&group(), &report).await.unwrap();
		let open =
			async || moderation.queue(Some(SubjectStatus::Open)).await.unwrap();
		let waiting = open().await;
		waiting.len().xpect_eq(1);
		waiting[0].report_count.xpect_eq(2);
		moderation.history(&post).await.unwrap()[0]
			.created_by
			.clone()
			.xpect_eq(Some(ada()));

		// labeled twice is labeled once
		let label =
			moderation.label(&post, LabelValue::TAKEDOWN).await.unwrap();
		moderation
			.label(&post, LabelValue::TAKEDOWN)
			.await
			.unwrap()
			.xpect_eq(label);
		moderation.resolve(&post, Some("sold")).await.unwrap();
		open().await.xpect_empty();
		let told = bob_groups.moderation(&group()).await.unwrap();
		told.iter()
			.map(|event| (event.created_by.clone(), event.event.clone()))
			.collect::<Vec<_>>()
			.xmap(|events| match events.as_slice() {
				[
					(
						None,
						ModEvent::Status {
							status: SubjectStatus::Resolved,
							note: None,
						},
					),
					(None, ModEvent::Label { deleted: false, .. }),
				] => true,
				other => panic!("{other:?}"),
			})
			.xpect_true();
		// nobody appeals for them
		ada_groups
			.appeal(&group(), &post, None)
			.await
			.unwrap_err()
			.xmap(|err| XrpcError::is(&err, "InvalidSubject"))
			.xpect_true();
		bob_groups
			.appeal(&group(), &post, Some("a gift"))
			.await
			.unwrap();
		open().await[0].subject.clone().xpect_eq(post.clone());
		moderation
			.unlabel(&post, &LabelValue::TAKEDOWN)
			.await
			.unwrap()
			.xpect_eq(1);
		moderation.labels_of(&post).await.unwrap().xpect_empty();
		// a member has no say, nor sees the queue
		let read = GroupModeration::read_by(bob_account, group());
		read.rules().await.unwrap().len().xpect_eq(1);
		read.label(&post, LabelValue::TAKEDOWN).await.unwrap_err();
		read.queue(None).await.unwrap_err();
	}

	/// Whoever is put out appeals it though they are out, reaching the queue,
	/// where one who left has nothing to appeal.
	#[beet_core::test]
	async fn an_ejected_member_appeals() {
		let host = garden().await;
		host.set_join_policy(&group(), JoinPolicy::Open)
			.await
			.unwrap();
		let garden = account(&host, &group()).await;
		let moderation = GroupModeration::new(garden.clone());
		let groups = person(&host, &bob()).await;
		let me = LabelSubject::Account(bob());
		groups.join(&group(), None).await.unwrap();
		groups.leave(&group()).await.unwrap();
		groups.appeal(&group(), &me, None).await.unwrap_err();

		groups.join(&group(), None).await.unwrap();
		GroupRoster::new(garden).remove(&bob()).await.unwrap();
		moderation
			.queue(Some(SubjectStatus::Open))
			.await
			.unwrap()
			.xpect_empty();
		groups
			.appeal(&group(), &me, Some("I only asked"))
			.await
			.unwrap();
		let open = moderation.queue(Some(SubjectStatus::Open)).await.unwrap();
		open.len().xpect_eq(1);
		open[0].subject.clone().xpect_eq(me.clone());
		moderation
			.history(&me)
			.await
			.unwrap()
			.into_iter()
			.map(|event| event.event)
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				ModEvent::Appeal {
					note: Some("I only asked".into()),
				},
				ModEvent::Eject {},
			]);
	}

	/// Only what a person reads can they report, of the kinds the group
	/// takes, and a label goes only beside what it is of.
	#[beet_core::test]
	async fn refuses_what_is_not_its_own() {
		let host = garden().await;
		let garden = account(&host, &group()).await;
		let bob_account = account(&host, &bob()).await;
		let moderation = GroupModeration::new(garden.clone());
		let bob_groups = PersonGroups::new(bob_account.clone())
			.with_resolver(host.resolver());
		let uri = bobs_post(&garden, &bob_account).await;
		let post = LabelSubject::Record(uri.clone());
		let refused = async |groups: &PersonGroups, subject: &LabelSubject| {
			let report = ModReport::new(subject.clone(), ReportReason::Spam);
			let err = groups.report(&group(), &report).await.unwrap_err();
			err.downcast_ref::<XrpcError>()
				.unwrap()
				.error
				.as_str()
				.xpect_eq("InvalidSubject");
		};
		let cat = Did::parse("did:plc:dddddddddddddddddddddddd").unwrap();
		host.add_account(&cat).await;
		refused(&person(&host, &cat).await, &post).await;
		refused(&bob_groups, &LabelSubject::Account(cat.clone())).await;
		moderation
			.put_labeler(
				LabelerRecord::default()
					.with_subject_types(vec!["account".into()]),
			)
			.await
			.unwrap();
		refused(&bob_groups, &post).await;

		// a member's public record is no group's to say anything of
		let public =
			LabelSubject::parse(&format!("at://{}/com.example.post/a", bob()))
				.unwrap();
		refused(&bob_groups, &public).await;
		// a label of the post in the members space, where more may read it, of
		// him where no appeal reads it, and of what he wrote publicly
		let members = garden.group_members(&group()).unwrap();
		let todos = garden
			.space(uri.scope().space_ref().unwrap().clone())
			.unwrap();
		for (space, subject) in [
			(&members, post),
			(&todos, LabelSubject::Account(bob())),
			(&members, public),
		] {
			space
				.put(&Rkeyed::new(
					Rkey::from(Tid::now()),
					LabelRecord::new(subject, LabelValue::TAKEDOWN),
				))
				.await
				.unwrap_err()
				.to_string()
				.xpect_contains("written in the space of its subject");
		}
	}

	/// Whoever is taken down leaves the writer set each space's syncers are
	/// told, but for the members space, and is back in it once they are not.
	#[beet_core::test]
	async fn holds_out_who_is_taken_down() {
		let host = garden().await;
		let garden = account(&host, &group()).await;
		let bob_account = account(&host, &bob()).await;
		let moderation = GroupModeration::new(garden.clone());
		let uri = bobs_post(&garden, &bob_account).await;
		let space = garden
			.space(uri.scope().space_ref().unwrap().clone())
			.unwrap();
		let writers = async || {
			space
				.list_writers()
				.await
				.unwrap()
				.into_iter()
				.map(|writer| writer.repo)
				.collect::<HashSet<_>>()
				.contains(&bob())
		};
		let account = LabelSubject::Account(bob());
		writers().await.xpect_true();
		moderation
			.label(&account, LabelValue::TAKEDOWN)
			.await
			.unwrap();
		writers().await.xpect_false();
		moderation
			.unlabel(&account, &LabelValue::TAKEDOWN)
			.await
			.unwrap();
		writers().await.xpect_true();
	}

	/// An open group lets anyone in, one approving keeps them waiting until
	/// a member who may lets them in or turns them down, and one inviting
	/// lets in nobody else.
	#[beet_core::test(timeout_ms = 60_000)]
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
		// asking again is the same request, whatever the group says since
		for join_policy in [JoinPolicy::Invite, JoinPolicy::Approval] {
			members.set_join_policy(join_policy).await.unwrap();
			ask().await.xpect_eq(JoinOutcome::Waiting);
		}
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
		// put out, what they said of it is still theirs to take back
		members.remove(&bob()).await.unwrap();
		groups.list().await.unwrap().len().xpect_eq(1);
		groups.leave(&group()).await.unwrap();
		groups.list().await.unwrap().xpect_empty();

		host.set_join_policy(&group(), JoinPolicy::Open)
			.await
			.unwrap();
		ask().await.xpect_eq(JoinOutcome::Joined);
	}

	/// An invitation declined is gone from the inbox until the group invites
	/// them again, and one that lapsed lets nobody in.
	#[beet_core::test(timeout_ms = 60_000)]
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
	#[beet_core::test(timeout_ms = 60_000)]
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
				"space:org.beet.space.package?collection=com.example.note&action=update",
			)
			.xpect_contains("beet roles/set");
		garden
			.put_record(&release, note())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("repo:org.beet.release?action=update");

		members.remove(&bob()).await.unwrap();
		garden.put_record(&release, note()).await.unwrap_err();
	}

	/// Nobody lets anybody in beyond what their roles give: a plain member,
	/// and a stranger forced to act as the group, are each refused the role
	/// they cannot give, and the newcomer waiting to join is let in only once
	/// an admin does it.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn a_member_without_the_role_admits_nobody() {
		let host = garden().await;
		let admin = GroupRoster::new(account(&host, &group()).await);
		// ada, the admin, lets bob in as a plain member
		admin.admit(&bob(), vec![RoleId::MEMBER]).await.unwrap();
		// a newcomer asks to join, so a request waits for whoever may admit
		let cat = Did::parse("did:plc:dddddddddddddddddddddddd").unwrap();
		host.add_account(&cat).await;
		host.set_join_policy(&group(), JoinPolicy::Approval)
			.await
			.unwrap();
		person(&host, &cat)
			.await
			.join(&group(), Some("let me in"))
			.await
			.unwrap()
			.xpect_eq(JoinOutcome::Waiting);

		// bob, a member, acts as the group no further than his role: the host
		// refuses the membership write his roles do not reach
		host.approve_as(&group(), &bob());
		GroupRoster::new(account(&host, &group()).await)
			.admit(&cat, vec![RoleId::MEMBER])
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("your roles in the group don't allow this");

		// a stranger, forced to act as the group, holds no role at all and is
		// refused as well
		host.approve_as(&group(), &cat);
		GroupRoster::new(account(&host, &group()).await)
			.admit(&cat, vec![RoleId::MEMBER])
			.await
			.unwrap_err();

		// cat waited throughout, in nobody's roster as a member
		admin
			.list()
			.await
			.unwrap()
			.iter()
			.any(|member| member.did == cat)
			.xpect_false();
		// only the admin lets the newcomer in, and now they are on the roster
		admin.admit(&cat, vec![RoleId::MEMBER]).await.unwrap();
		admin
			.list()
			.await
			.unwrap()
			.iter()
			.any(|member| member.did == cat)
			.xpect_true();
	}

	/// An app is let act as the group only by what the member's roles hold
	/// any of as they let it in, and told so.
	#[beet_core::test]
	async fn an_app_is_granted_what_its_member_holds() {
		let host = garden().await;
		let garden = account(&host, &group()).await;
		package(&garden).await;
		GroupRoster::new(garden)
			.admit(&bob(), vec![RoleId::MEMBER])
			.await
			.unwrap();
		let everything = host.login_as(&group()).await.scope.to_string();
		everything.as_str().xpect_contains("repo:");
		host.approve_as(&group(), &bob());
		host.login_as(&group())
			.await
			.scope
			.as_str()
			.xpect_contains("atproto")
			.xpect_contains("space:")
			.xnot()
			.xpect_contains("repo:");
	}

	/// A session granted less than a beet login asks works for what it was
	/// given, and a write beyond it names the permission and the way to it.
	#[beet_core::test(timeout_ms = 60_000)]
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
				"space:org.atgrp.members?collection=org.atgrp.role&action=update",
			)
			.xpect_contains("beet atproto/login");
	}

	/// A host founds a group with its founder in it, open to the network and
	/// inviting nobody yet, and one stopped partway is finished.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn a_host_founds_a_group() {
		let host = TestPds::spawn(ada()).await;
		let garden = NewGroup {
			founder: ada(),
			name: "Garden club".into(),
		};
		let did = host
			.host
			.create_group("garden.pds.example", garden.clone())
			.await
			.unwrap();
		let account = host.host.account(&did).await.unwrap();
		account
			.account()
			.await
			.unwrap()
			.unwrap()
			.status
			.xpect_eq(AccountStatus::Active);
		let pds = Pds::new(account.clone());
		pds.is_group().await.unwrap().xpect_true();
		let roster = GroupRoster::new(pds.clone()).list().await.unwrap();
		roster.len().xpect_eq(1);
		roster[0].did.clone().xpect_eq(ada());
		pds.space(SpaceRef::meta(did.clone()))
			.unwrap()
			.get::<GroupConfigRecord>(&Rkey::SELF)
			.await
			.unwrap()
			.unwrap()
			.value
			.join_policy
			.xpect_eq(JoinPolicy::Invite);
		// founding it again changes nothing
		garden.found(account).await.unwrap();
		// a password would act within nobody's roles
		host.host
			.create_app_password(
				&ProvenSignIn::operator(did.clone()),
				"phone",
				false,
			)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("a group has no password");

		// the account made, then the host stopped before any of its spaces
		let half = Did::parse("did:plc:halfhalfhalfhalfhalfhalf").unwrap();
		host.add_account(&half).await;
		let account = host.host.account(&half).await.unwrap();
		Pds::new(account.clone())
			.group_members(&half)
			.unwrap()
			.create_space_under(SpacePolicy::of_group(&GroupPolicy::package()))
			.await
			.unwrap();
		garden.found(account.clone()).await.unwrap();
		GroupRoster::new(Pds::new(account))
			.list()
			.await
			.unwrap()
			.len()
			.xpect_eq(1);
	}

	/// A role is said to read a group's package where its holder, acting as
	/// the group, does.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn a_role_reads_a_package_as_its_host_says() {
		let host = garden().await;
		let garden = account(&host, &group()).await;
		let space = package(&garden).await;
		let keeper = RoleId::parse("keeper").unwrap();
		GroupRoster::new(garden.clone())
			.admit(&bob(), vec![keeper.clone()])
			.await
			.unwrap();
		let package = garden.space(space.clone()).unwrap();
		let roles = garden.group_members(&group()).unwrap();
		for (permission, reads) in [
			("space:*", true),
			("space:org.beet.space.package?action=read_self", true),
			("space:org.beet.space.package?skey=todos&action=read", true),
			("space:org.beet.space.package?action=create", false),
			("space:org.beet.space.package?skey=notes", false),
			("repo:*", false),
		] {
			roles
				.put(&Rkeyed::new(keeper.rkey(), RoleRecord {
					permissions: vec![permission.into()],
					..default()
				}))
				.await
				.unwrap();
			package
				.package_readers()
				.await
				.unwrap()
				.contains(&PackageReader::Role {
					role: keeper.clone(),
					is_let_in: false,
				})
				.xpect_eq(reads);
			host.approve_as(&group(), &bob());
			account(&host, &group())
				.await
				.space(space.clone())
				.unwrap()
				.list_records(&BackupRecord::COLLECTION)
				.await
				.is_ok()
				.xpect_eq(reads);
			host.approve_as(&group(), &ada());
		}
	}

	/// Who a group's package is said to let in is who its host lets read it.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn a_packages_readers_are_who_its_host_lets_in() {
		let host = garden().await;
		let garden = account(&host, &group()).await;
		let space = package(&garden).await;
		GroupRoster::new(garden.clone())
			.admit(&bob(), vec![RoleId::MEMBER])
			.await
			.unwrap();
		let cat = Did::parse("did:plc:dddddddddddddddddddddddd").unwrap();
		host.add_account(&cat).await;
		let package = garden.space(space.clone()).unwrap();
		for (policy, readers) in [
			(GroupPolicy::package(), vec![PackageReader::Role {
				role: RoleId::MEMBER,
				is_let_in: true,
			}]),
			(
				GroupPolicy {
					public_read: true,
					..GroupPolicy::package()
				},
				vec![PackageReader::Anyone],
			),
		] {
			package
				.update_space(SpacePolicy::of_group(&policy))
				.await
				.unwrap();
			package
				.package_readers()
				.await
				.unwrap()
				.xpect_eq(readers.clone());
			for (did, reads) in [
				(ada(), true),
				(bob(), true),
				(cat.clone(), readers == vec![PackageReader::Anyone]),
			] {
				account(&host, &did)
					.await
					.scoped(RepoScope::space(space.clone(), group()))
					.unwrap()
					.list_records(&BackupRecord::COLLECTION)
					.await
					.is_ok()
					.xpect_eq(reads);
			}
		}
	}

	/// A sign in for a new account signs its founder in as the group made,
	/// and a host making none that way says so.
	#[beet_core::test(timeout_ms = 60_000)]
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
