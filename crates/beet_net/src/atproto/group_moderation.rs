//! Moderating an atmosphere group, from both its sides: what a person asks of
//! it as themselves, through their [`PersonGroups`], and [`GroupModeration`],
//! what a group's moderators do as it. The records are `beet_core::atproto`'s.
//!
//! ```mermaid
//! flowchart TD
//! 	report["PersonGroups::report"] --> queue["GroupModeration::queue: open"]
//! 	queue -->|GroupModeration::label| label["a LabelRecord beside the subject"]
//! 	queue -->|GroupRoster::remove| out["the member put out"]
//! 	label --> resolved["GroupModeration::update: resolved"]
//! 	out --> resolved
//! 	queue -->|nothing to do| resolved
//! 	label -->|"PersonGroups::appeal, by whose it is"| queue
//! 	out -->|PersonGroups::appeal| queue
//! ```
use super::groups::*;
use crate::prelude::*;
use beet_core::prelude::*;

impl PersonGroups {
	/// Report something in `group` to its moderators, who alone learn who
	/// did.
	///
	/// ## Errors
	/// Errors where the person cannot read what they report, and where the
	/// group takes no such report.
	pub async fn report(&self, group: &Did, report: &ModReport) -> Result {
		let mut body = Value::from_serde(report)?;
		body.insert("group", group.as_str())?;
		self.call(group, GroupMethod::SUBMIT_REPORT, body).await?;
		OK
	}

	/// Ask `group` to look again at a label of its on the person or a record
	/// of theirs, or at putting them out, in it still or not.
	///
	/// ## Errors
	/// Errors where it did neither.
	pub async fn appeal(
		&self,
		group: &Did,
		subject: &LabelSubject,
		note: Option<&str>,
	) -> Result {
		let mut body = value!({
			"group": (group.as_str()),
			"subject": (subject.to_string()),
		});
		if let Some(note) = note {
			body.insert("note", note)?;
		}
		self.call(group, GroupMethod::SUBMIT_APPEAL, body).await?;
		OK
	}

	/// What `group` did about the person and their records, newest first,
	/// in it still or not: never who reported them, nor who acted.
	pub async fn moderation(&self, group: &Did) -> Result<Vec<ModEventView>> {
		let host = self.host(group).await?;
		listed(
			&GroupMethod::QUERY_SELF_HISTORY,
			"events",
			&[("group", group.to_string())],
			|request| self.account.proxy(&host, request),
		)
		.await
	}

	/// How `group` is moderated, as it where the person is signed in as it,
	/// else as they read it.
	pub(super) fn moderates(&self, group: &Did) -> GroupModeration {
		GroupModeration::read_by(self.account.clone(), group.clone())
	}

	/// What `group` moderates by, as far as the person may read it.
	pub async fn terms(&self, group: &Did) -> Result<GroupTerms> {
		fn readable<T: Default>(read: Result<T>) -> Result<T> {
			match read {
				Err(err) if Pds::is_unreadable(&err) => T::default().xok(),
				read => read,
			}
		}
		let moderation = self.moderates(group);
		GroupTerms {
			name: self.name(group).await,
			labeler: readable(moderation.labeler().await)?,
			rules: readable(moderation.rules().await)?,
		}
		.xok()
	}

	/// What `group` labels `subject` that is in force, none where the person
	/// may not read it.
	pub async fn labels(
		&self,
		group: &Did,
		subject: &LabelSubject,
	) -> Result<Vec<LabelValue>> {
		match self.moderates(group).labels_of(subject).await {
			Ok(labels) => {
				let mut values = labels
					.into_iter()
					.map(|(_, label)| label.val)
					.collect::<Vec<_>>();
				values.sort();
				values.dedup();
				values.xok()
			}
			Err(err) if Pds::is_unreadable(&err) => Vec::new().xok(),
			Err(err) => Err(err),
		}
	}
}

/// How a group is moderated, through a session signed in as it: the queue its
/// host keeps, its labels, and the rules and words it says it moderates by. A
/// member reads the last three as themselves ([`read_by`](Self::read_by)),
/// and has no say in them.
#[derive(Clone)]
pub struct GroupModeration {
	account: Pds,
	group: Did,
}

impl GroupModeration {
	/// Moderate the group `group` is signed in as.
	pub fn new(group: Pds) -> Self {
		Self {
			group: group.did().clone(),
			account: group,
		}
	}

	/// How `group` is moderated, as its member `account` reads it.
	pub fn read_by(account: Pds, group: Did) -> Self { Self { account, group } }

	/// Whether the session is the group's own, which alone moderates it.
	pub fn is_own(&self) -> bool { self.account.did() == &self.group }

	/// Refuse a session that is a member's.
	fn check_own(&self) -> Result {
		match self.is_own() {
			true => OK,
			false => bevybail!(
				"{} moderates nothing signed in as {}: sign in as the group",
				self.group,
				self.account.did()
			),
		}
	}

	/// What waits for the group's moderators, everyone named as `people`
	/// finds them, and nothing of it to a member's session.
	pub async fn reviews(&self, people: &PersonGroups) -> Result<GroupReviews> {
		let name = people.name(&self.group).await;
		if !self.is_own() {
			return GroupReviews {
				name,
				reviews: None,
				more: 0,
				rules: Vec::new(),
			}
			.xok();
		}
		let waiting = self.queue(Some(SubjectStatus::Open)).await?;
		let more = waiting.len().saturating_sub(GroupReviews::MAX);
		let mut reviews = Vec::new();
		for view in waiting.into_iter().take(GroupReviews::MAX) {
			let mut events = Vec::new();
			for event in self.history(&view.subject).await? {
				events.push(GroupReviewEvent {
					actor: match &event.created_by {
						Some(actor) => people.handle(actor).await,
						None => name.clone(),
					},
					event: event.event,
				});
			}
			reviews.push(GroupReview {
				author: people.handle(view.subject.account()).await,
				events,
				labels: people.labels(&self.group, &view.subject).await?,
				record: self.reviewed(&view.subject).await,
				subject: view,
			});
		}
		GroupReviews {
			name,
			reviews: Some(reviews),
			more,
			rules: self.rules().await?,
		}
		.xok()
	}

	/// The record `subject` is, taken down or not, `None` where the session
	/// does not read it.
	async fn reviewed(&self, subject: &LabelSubject) -> Option<Value> {
		let uri = subject.record()?;
		self.account
			.scoped(uri.scope().clone())
			.ok()?
			.reviewing()
			.get_record(uri.collection(), uri.rkey())
			.await
			.ok()?
			.map(|entry| entry.value.decode())
	}

	/// Do `op` about `subject`, which waits for the group's moderators, and
	/// resolve it.
	///
	/// ## Errors
	/// Errors for a member's session, and where the group's host refuses.
	pub async fn review(&self, subject: &LabelSubject, op: ReviewOp) -> Result {
		self.check_own()?;
		match op {
			ReviewOp::TakeDown => {
				self.label(subject, LabelValue::TAKEDOWN).await?;
			}
			ReviewOp::Restore => {
				self.unlabel(subject, &LabelValue::TAKEDOWN).await?;
			}
			ReviewOp::Eject => {
				GroupRoster::new(self.account.clone())
					.remove(subject.account())
					.await?
			}
			ReviewOp::Resolve => {}
		}
		self.resolve(subject, None).await?;
		OK
	}

	/// The group's repo of `space`.
	fn repo(&self, space: SpaceRef) -> Result<Pds> {
		self.account
			.scoped(RepoScope::space(space, self.group.clone()))
	}

	fn members(&self) -> Result<Pds> {
		self.repo(SpaceRef::members(self.group.clone()))
	}

	/// What was reported or appealed, or a moderator did something about, of
	/// `status` where one is named, the longest waiting first.
	pub async fn queue(
		&self,
		status: Option<SubjectStatus>,
	) -> Result<Vec<SubjectView>> {
		let params = status
			.map(|status| ("status", status.as_str().to_string()))
			.into_iter()
			.collect::<Vec<_>>();
		listed(
			&GroupMethod::QUERY_SUBJECTS,
			"subjects",
			&params,
			|request| self.account.xrpc(request),
		)
		.await
	}

	/// What happened to `subject`, newest first.
	pub async fn history(
		&self,
		subject: &LabelSubject,
	) -> Result<Vec<ModEventView>> {
		listed(
			&GroupMethod::QUERY_SUBJECT_HISTORY,
			"events",
			&[("subject", subject.to_string())],
			|request| self.account.xrpc(request),
		)
		.await
	}

	/// Change a subject of the queue, answering it as it is then.
	///
	/// ## Errors
	/// Errors where nobody has reported it.
	pub async fn update(&self, update: &SubjectUpdate) -> Result<SubjectView> {
		let method = GroupMethod::UPDATE_SUBJECT;
		let request = Request::post(Nsid::xrpc_path(&method))
			.with_json_body(&Value::from_serde(update)?)?;
		answered(&method, self.account.xrpc(request).await?)
			.await?
			.json::<SubjectView>()
			.await
	}

	/// Settle `subject`, saying `note` to the other moderators.
	///
	/// ## Errors
	/// As [`update`](Self::update).
	pub async fn resolve(
		&self,
		subject: &LabelSubject,
		note: Option<&str>,
	) -> Result<SubjectView> {
		let update = SubjectUpdate::new(subject.clone())
			.with_status(SubjectStatus::Resolved);
		self.update(&match note {
			Some(note) => update.with_note(note),
			None => update,
		})
		.await
	}

	/// The group's labels of `subject` in force, each with its address.
	pub async fn labels_of(
		&self,
		subject: &LabelSubject,
	) -> Result<Vec<(AtUri, LabelRecord)>> {
		let now = Timestamp::now();
		self.repo(self.space_of(subject)?)?
			.list_records(&LabelRecord::COLLECTION)
			.await?
			.into_iter()
			.filter_map(|entry| {
				let label = entry.value.into_serde::<LabelRecord>().ok()?;
				(&label.uri == subject && !label.is_expired(now))
					.then_some((entry.uri, label))
			})
			.collect::<Vec<_>>()
			.xok()
	}

	/// Label `subject` as `label` says, beside it, answering where: the label
	/// already there where the group said the same of it before.
	///
	/// ## Errors
	/// Errors where the subject is in no space of the group's, and where the
	/// group's host refuses.
	pub async fn label(
		&self,
		subject: &LabelSubject,
		label: LabelValue,
	) -> Result<AtUri> {
		if let Some((uri, _)) = self
			.labels_of(subject)
			.await?
			.into_iter()
			.find(|(_, held)| held.val == label && held.cid.is_none())
		{
			return uri.xok();
		}
		self.repo(self.space_of(subject)?)?
			.put(&Rkeyed::new(
				Rkey::from(Tid::now()),
				LabelRecord::new(subject.clone(), label),
			))
			.await?
			.uri
			.xok()
	}

	/// Take back each label of the group saying `label` of `subject`,
	/// answering how many.
	pub async fn unlabel(
		&self,
		subject: &LabelSubject,
		label: &LabelValue,
	) -> Result<usize> {
		let repo = self.repo(self.space_of(subject)?)?;
		let mut taken = 0;
		for (uri, held) in self.labels_of(subject).await? {
			if &held.val == label {
				repo.delete_record(&LabelRecord::COLLECTION, uri.rkey())
					.await?;
				taken += 1;
			}
		}
		taken.xok()
	}

	fn space_of(&self, subject: &LabelSubject) -> Result<SpaceRef> {
		subject.labeled_in(&self.group).ok_or_else(|| {
			bevyhow!("`{subject}` is in no space of {}", self.group)
		})
	}

	/// The words the group labels by and the reports it takes: every report
	/// where it never said.
	pub async fn labeler(&self) -> Result<LabelerRecord> {
		self.members()?
			.get::<LabelerRecord>(&Rkey::SELF)
			.await?
			.map(|entry| entry.value)
			.unwrap_or_default()
			.xok()
	}

	/// Say what the group labels by and takes reports of.
	pub async fn put_labeler(&self, labeler: LabelerRecord) -> Result {
		self.members()?
			.put(&Rkeyed::new(Rkey::SELF, labeler))
			.await?;
		OK
	}

	/// The group's rules, in the order it gives them.
	pub async fn rules(&self) -> Result<Vec<GroupRule>> {
		let mut rules = self
			.members()?
			.list_records(&RuleRecord::COLLECTION)
			.await?
			.into_iter()
			// one that does not read is no rule anyone broke
			.filter_map(|entry| {
				GroupRule {
					uri: entry.uri,
					rule: entry.value.into_serde().ok()?,
				}
				.xsome()
			})
			.collect::<Vec<_>>();
		rules.sort_by_key(|rule| rule.rule.order.unwrap_or(u64::MAX));
		rules.xok()
	}

	/// Add `rule`, answering where it is.
	pub async fn add_rule(&self, rule: RuleRecord) -> Result<AtUri> {
		self.members()?
			.put(&Rkeyed::new(Rkey::from(Tid::now()), rule))
			.await?
			.uri
			.xok()
	}

	/// Drop the rule at `rkey`.
	pub async fn remove_rule(&self, rkey: &Rkey) -> Result {
		self.members()?
			.delete_record(&RuleRecord::COLLECTION, rkey)
			.await
	}
}
