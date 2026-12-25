//! A [`PdsHost`] as an atmosphere group host: groups founded, and the
//! methods people join, leave and moderate them by.
use super::account_mail::AccountPerson;
use super::hosted_moderation::*;
use super::pds_call::*;
use super::pds_host::*;
use crate::prelude::*;
use beet_core::prelude::*;

/// Beside a [`PdsService`], has it host atmosphere groups too, ie
/// `<PdsService .. {GroupHost}/>`: it says so to the network, founds groups
/// and serves the methods people join, leave and moderate them by.
///
/// A group is an account with no password, signed in to by its members as
/// themselves and acting, at every request, within the roles they hold then.
/// That much holds of any group account here, whether or not this is
/// declared.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub struct GroupHost {
	/// Whether anyone with an account on the network may found a group here
	/// or bring one.
	#[reflect(default)]
	pub open: bool,
	/// Who else may, beside whoever runs the host.
	#[reflect(default)]
	pub founders: Vec<Did>,
}

impl GroupHost {
	/// Whether `person` may found a group here or bring one.
	pub fn is_founder(&self, person: &Did) -> bool {
		self.open || self.founders.contains(person)
	}
}

/// A group to be made: its first admin and what it is called.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewGroup {
	/// Who holds its `admin` role to begin with, on any host.
	pub founder: Did,
	/// Its name, as people read it.
	pub name: SmolStr,
}

impl NewGroup {
	/// Make `account` the group: its meta and members spaces, which every
	/// member reads, its `admin` and `member` roles, its founder holding
	/// both, and what it says of itself. It lets in whoever it invites.
	///
	/// Safe to do again where it was stopped partway, the founder coming
	/// last: until someone holds a role the account is nobody's.
	pub(super) async fn found(&self, account: HostedPds) -> Result {
		let pds = Pds::new(account);
		let did = pds.did().clone();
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
		let members = pds.group_members(&did)?;
		let founder = MembershipRecord::rkey_of(&self.founder)?;
		if members.get::<MembershipRecord>(&founder).await?.is_some() {
			return OK;
		}
		// a member writes their confirmation there
		members
			.create_space_under(policy(member.clone().with_write(true)))
			.await?;
		for (role, record) in [
			(RoleId::ADMIN, RoleRecord::admin()),
			(RoleId::MEMBER, RoleRecord::member()),
		] {
			members.put(&Rkeyed::new(role.rkey(), record)).await?;
		}
		let meta = pds.space(SpaceRef::meta(did))?;
		meta.create_space_under(policy(member)).await?;
		meta.put(&Rkeyed::new(
			Rkey::SELF,
			GroupAboutRecord::new(self.name.clone()),
		))
		.await?;
		meta.put(&Rkeyed::new(Rkey::SELF, GroupConfigRecord {
			join_policy: JoinPolicy::Invite,
		}))
		.await?;
		members
			.put(&Rkeyed::new(
				founder,
				MembershipRecord::new([RoleId::ADMIN, RoleId::MEMBER]),
			))
			.await?;
		OK
	}
}

impl PdsHost {
	/// The service a group's methods are called at, a fragment of this
	/// host's did.
	pub(super) const GROUP_SERVICE: &'static str = "atgrp";
	/// What that service is, in the host's document.
	pub(super) const GROUP_SERVICE_TYPE: &'static str = "AtgrpGroupHost";

	/// The did and fragment a group's methods are called at here.
	pub fn group_service(&self) -> Result<SmolStr> {
		format!("{}#{}", self.did()?, Self::GROUP_SERVICE)
			.xmap(SmolStr::from)
			.xok()
	}

	/// Found `group` under `handle`, answering its did. It is made whole or
	/// finished later, and opens to the network with its founder in it.
	///
	/// ## Errors
	/// Errors where this hosts no groups, and as
	/// [`create_account`](Self::create_account) does.
	pub async fn create_group(
		&self,
		handle: &str,
		group: NewGroup,
	) -> Result<Did> {
		if self.options().groups.is_none() {
			bevybail!(
				"this host makes no groups: declare `{{GroupHost}}` beside its \
				 `<PdsService/>`"
			);
		}
		self.create_account_of(handle, Vec::new(), AccountPerson {
			group: Some(group),
			..GroupLogin::person()?
		})
		.await
	}

	/// The answer to the group method `method`, `None` for one this host
	/// does not serve.
	pub(super) async fn group_call(
		&self,
		method: &Nsid,
		call: &PdsCall,
	) -> Result<Option<Response>> {
		if self.options().groups.is_none() {
			return Ok(None);
		}
		if method == &GroupMethod::LIST_JOIN_REQUESTS {
			let group = self.acting_group(method, call).await?;
			let (requests, cursor) = group
				.join_requests(call.limit(50, 100)?, call.param("cursor"))
				.await?;
			return Self::list_page("requests", (requests, cursor))?
				.xsome()
				.xok();
		}
		if method == &GroupMethod::DENY_JOIN_REQUEST {
			let group = self.acting_group(method, call).await?;
			group
				.end_join_request(&call.input()?.need("member", Did::parse)?)
				.await?;
			return PdsAnswer::done().xsome().xok();
		}
		if GroupMethod::OF_GROUP.contains(method) {
			let group = self.acting_group(method, call).await?;
			return Self::queue_call(&group, method, call).await?.xsome().xok();
		}
		if !GroupMethod::PERSONAL.contains(method) {
			return Ok(None);
		}
		let person = self.group_caller(call, method).await?;
		if method == &GroupMethod::QUERY_SELF_HISTORY {
			let group = self.group(&call.need("group", Did::parse)?).await?;
			let events = group
				.own_history(
					&person,
					call.parsed("subject", LabelSubject::parse)?.as_ref(),
					Self::event_page(call)?,
				)
				.await?;
			return Self::list_page("events", events)?.xsome().xok();
		}
		let input = call.input()?;
		let group = self.group(&input.need("group", Did::parse)?).await?;
		if method == &GroupMethod::REQUEST_JOIN {
			let invite = match input.text("invite") {
				Some(_) => Some(input.need("invite", AtUri::parse)?),
				None => None,
			};
			let answer = group
				.request_join(&person, invite.as_ref(), input.text("message"))
				.await?;
			return PdsAnswer::json(Value::from_serde(&answer)?).xsome().xok();
		}
		let filed = match method == &GroupMethod::SUBMIT_REPORT {
			true => {
				let report = input.whole::<ModReport>()?;
				group.submit_report(&person, &report).await?.xsome()
			}
			false if method == &GroupMethod::SUBMIT_APPEAL => group
				.submit_appeal(
					&person,
					&input.need("subject", LabelSubject::parse)?,
					input.text("note").map(SmolStr::new),
				)
				.await?
				.xsome(),
			false => None,
		};
		if let Some(event) = filed {
			return PdsAnswer::json(value!({
				"eventId": (event.event_id.as_str()),
				"createdAt": (event.created_at.format_iso8601()),
			}))
			.xsome()
			.xok();
		}
		match method == &GroupMethod::LEAVE_GROUP {
			true => group.leave_group(&person).await?,
			false => group.end_join_request(&person).await?,
		}
		PdsAnswer::done().xsome().xok()
	}

	/// The answer to `method` of `group`'s queue, called by it.
	async fn queue_call(
		group: &HostedPds,
		method: &Nsid,
		call: &PdsCall,
	) -> Result<Response> {
		if method == &GroupMethod::QUERY_SUBJECTS {
			let page = group
				.mod_subjects(SubjectPage {
					status: call.parsed("status", |status| {
						Value::from(status).into_serde::<SubjectStatus>()?.xok()
					})?,
					tags: call
						.parts
						.get_params("tags")
						.into_iter()
						.map(LabelValue::parse)
						.collect::<Result<Vec<_>>>()
						.map_err(|err| PdsRefusal::invalid(err.to_string()))?,
					sort: SubjectSort::parse(call.param("sort"))?,
					limit: call.limit(50, 100)?,
					cursor: call.param("cursor"),
				})
				.await?;
			return Self::list_page("subjects", page);
		}
		if method == &GroupMethod::QUERY_SUBJECT_HISTORY {
			let page = group
				.mod_history(
					&call.need("subject", LabelSubject::parse)?,
					call.parsed("cid", Cid::parse)?.as_ref(),
					Self::event_page(call)?,
				)
				.await?;
			return Self::list_page("events", page);
		}
		let update = call.input()?.whole::<SubjectUpdate>()?;
		// a session of the group's own is nobody else's doing
		let moderator = group.approver.as_ref().unwrap_or(&group.did);
		group
			.update_subject(moderator, &update)
			.await?
			.xmap(Value::from_serde)?
			.xmap(PdsAnswer::json)
			.xok()
	}

	fn event_page(call: &PdsCall) -> Result<EventPage<'_>> {
		EventPage {
			newest: EventPage::is_newest(call.param("sort"))?,
			limit: call.limit(50, 100)?,
			cursor: call.param("cursor"),
		}
		.xok()
	}

	/// One page of a list, `name`d, and where the next begins.
	fn list_page<T: Serialize>(
		name: &str,
		(items, cursor): (Vec<T>, Option<SmolStr>),
	) -> Result<Response> {
		let mut answer = Map::default();
		answer.insert(name, Value::from_serde(&items)?);
		if let Some(cursor) = cursor {
			answer.insert("cursor", cursor.as_str());
		}
		PdsAnswer::json(Value::Map(answer)).xok()
	}

	/// The person whose PDS makes a `call` of `method` for them.
	pub(super) async fn group_caller(
		&self,
		call: &PdsCall,
		method: &Nsid,
	) -> Result<Did> {
		let (host, service) = (self.did()?, self.group_service()?);
		let (person, _) = self
			.service_caller(call, method.clone(), |aud| {
				aud == service || aud == host.as_str()
			})
			.await?;
		person.xok()
	}

	/// Whether a call of `method` at `service` is a group's own here, asked
	/// of its host as of any other service.
	pub(super) fn is_own_group_call(
		&self,
		service: &str,
		method: &Nsid,
	) -> Result<bool> {
		(GroupMethod::OF_GROUP.contains(method)
			&& self.group_service()?.as_str() == service)
			.xok()
	}

	/// The group whose session makes a `call` of `method`.
	async fn acting_group(
		&self,
		method: &Nsid,
		call: &PdsCall,
	) -> Result<HostedPds> {
		let caller = self.caller(call).await?;
		caller.rpc(method.as_str(), &self.group_service()?)?;
		self.group(&caller.did)
			.await?
			.with_approver(caller.approver().cloned())
			.xok()
	}

	/// The group `did`, open here.
	async fn group(&self, did: &Did) -> Result<HostedPds> {
		if let Ok(account) = self.open_account(did).await
			&& Pds::new(account.clone()).is_group().await?
		{
			return account.xok();
		}
		Err(Self::no_group(did))
	}

	pub(super) fn no_group(did: &Did) -> BevyError {
		PdsRefusal::new(
			"GroupNotFound",
			format!("{did} is no group of this host"),
		)
		.into()
	}
}
