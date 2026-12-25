//! How a [`HostedPds`] moderates the atmosphere group it is: where its labels
//! may be, the queue of what was reported, and what is held out of its spaces.
//!
//! The queue is the host's own, private and no record: a group that moves
//! between two of beet's hosts takes it along ([`KeptModeration`]), and
//! begins another at any other host, whose move has no place for one.
use super::hosted_batch::*;
use super::hosted_group::*;
use crate::prelude::*;
use alloc::collections::BTreeMap;
use beet_core::prelude::*;

/// Which subjects of a queue to list, and from where.
#[derive(Debug, Default, Clone)]
pub(super) struct SubjectPage<'a> {
	pub status: Option<SubjectStatus>,
	/// Any of these, all where there are none.
	pub tags: Vec<LabelValue>,
	pub sort: SubjectSort,
	pub limit: usize,
	pub cursor: Option<&'a str>,
}

/// What a queue is listed by.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum SubjectSort {
	#[default]
	Oldest,
	Newest,
	Updated,
}

impl SubjectSort {
	pub fn parse(text: Option<&str>) -> Result<Self> {
		match text {
			None | Some("oldest") => Self::Oldest,
			Some("newest") => Self::Newest,
			Some("updated") => Self::Updated,
			Some(sort) => return Err(HostedPds::no_sort(sort)),
		}
		.xok()
	}

	/// What `view` is sorted by, the least first.
	fn rank(self, view: &SubjectView) -> i64 {
		let millis = |time: Timestamp| time.millis();
		match self {
			Self::Oldest => millis(view.created_at),
			Self::Newest => -millis(view.created_at),
			Self::Updated => -millis(view.updated_at),
		}
	}
}

/// Which of the events that happened to a subject to list, and from where.
#[derive(Debug, Clone)]
pub(super) struct EventPage<'a> {
	pub newest: bool,
	pub limit: usize,
	pub cursor: Option<&'a str>,
}

impl EventPage<'_> {
	pub fn is_newest(sort: Option<&str>) -> Result<bool> {
		match sort {
			None | Some("newest") => Ok(true),
			Some("oldest") => Ok(false),
			Some(sort) => Err(HostedPds::no_sort(sort)),
		}
	}

	/// This page of `events`, and where the next begins.
	fn of(
		&self,
		mut events: Vec<ModEventView>,
	) -> Result<(Vec<ModEventView>, Option<SmolStr>)> {
		let cursor = self
			.cursor
			.map(|cursor| {
				Tid::parse(cursor).map_err(|_| HostedPds::no_cursor())?;
				cursor.xok::<BevyError>()
			})
			.transpose()?;
		events.sort_by(|one, other| {
			let order = one.event_id.cmp(&other.event_id);
			if self.newest { order.reverse() } else { order }
		});
		if let Some(cursor) = cursor {
			events.retain(|event| match self.newest {
				true => event.event_id.as_str() < cursor,
				false => event.event_id.as_str() > cursor,
			});
		}
		let more = events.len() > self.limit;
		events.truncate(self.limit);
		let next = events
			.last()
			.filter(|_| more)
			.map(|event| event.event_id.clone());
		(events, next).xok()
	}
}

/// Everything in a group's queue and everything that happened to it, which
/// moves with the group.
#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct KeptModeration {
	pub subjects: Vec<SubjectView>,
	pub events: Vec<ModEventView>,
}

/// Something that happens to a subject as a batch lands.
struct ModAct {
	subject: LabelSubject,
	cid: Option<Cid>,
	actor: Did,
	event: ModEvent,
}

impl HostedPds {
	/// The most subjects that wait on what strangers reported of a space
	/// anyone may read, so one with many accounts never fills the queue.
	const MAX_OPEN: usize = 1000;
	/// The most tags one change puts on a subject or takes off it.
	const MAX_TAGS: usize = 25;

	fn no_sort(sort: &str) -> BevyError {
		PdsRefusal::invalid(format!("a queue has no order `{sort}`")).into()
	}

	fn no_cursor() -> BevyError {
		PdsRefusal::new("InvalidCursor", "the cursor is none given here").into()
	}

	fn no_subject(message: impl Into<String>) -> BevyError {
		PdsRefusal::new("InvalidSubject", message).into()
	}

	/// The most said in words to a group, as its lexicons have it.
	pub(super) fn check_words(words: Option<&str>) -> Result {
		match words.is_some_and(|words| {
			words.len() > 20_000 || words.chars().count() > 2_000
		}) {
			true => Err(PdsRefusal::invalid(
				"what is said to the group is at most 2000 characters",
			)
			.into()),
			false => OK,
		}
	}

	/// The labels the group the account is wrote in `space`, one of its own,
	/// each with its key: one that does not read says nothing.
	async fn labels_in(
		&self,
		space: &SpaceRef,
	) -> Result<Vec<(Rkey, LabelRecord)>> {
		let repo =
			self.with_scope(RepoScope::space(space.clone(), self.did.clone()));
		self.collection::<LabelRecord>(&repo)
			.await?
			.into_iter()
			.filter_map(|row| {
				row.value.into_serde().ok().map(|label| (row.rkey, label))
			})
			.collect::<Vec<_>>()
			.xok()
	}

	/// What the group the account is takes down by its members space: whole
	/// accounts, held out of all its other spaces.
	async fn taken_down(&self) -> Result<Takedowns> {
		self.labels_in(&SpaceRef::members(self.did.clone()))
			.await?
			.into_iter()
			.map(|(_, label)| label)
			.xmap(Takedowns::new)
			.xok()
	}

	/// Whether `account` is held out of `space`, one the account created.
	pub(super) async fn is_held_out(
		&self,
		space: &SpaceRef,
		account: &Did,
	) -> Result<bool> {
		if account == &space.authority || space.r#type == SpaceRef::MEMBERS {
			return Ok(false);
		}
		self.taken_down()
			.await?
			.hides_account(account, Timestamp::now())
			.xok()
	}

	/// The writer set of this scope's space as anyone is told it: without
	/// who is taken down.
	pub(super) async fn told_writers(&self) -> Result<Vec<WriterState>> {
		let space = self.scoped_space("list writers")?;
		let writers = self.writers().await?;
		if space.r#type == SpaceRef::MEMBERS {
			return Ok(writers);
		}
		let down = self.taken_down().await?;
		let now = Timestamp::now();
		writers
			.into_iter()
			.filter(|writer| {
				writer.repo == space.authority
					|| !down.hides_account(&writer.repo, now)
			})
			.collect::<Vec<_>>()
			.xok()
	}

	/// Whether `deltas` are to labels a group writes, in this scope's repo.
	fn labels_among(&self, deltas: &[RecordDelta]) -> bool {
		self.scope.space_ref().is_some_and(|space| {
			space.authority == self.did
				&& self.scope.repo(&self.did) == &self.did
		}) && deltas
			.iter()
			.any(|delta| delta.collection == LabelRecord::COLLECTION)
	}

	/// Refuse a label of a group among `deltas` that is not where its subject
	/// is, so exactly who reads the one reads the other: a record's in the
	/// record's space, an account's in any, a member's public record's in
	/// the members space.
	pub(super) async fn check_labels(&self, deltas: &[RecordDelta]) -> Result {
		if !self.labels_among(deltas)
			|| !Pds::new(self.clone()).is_group().await?
		{
			return OK;
		}
		let here = self.scoped_space("label")?;
		for value in deltas
			.iter()
			.filter(|delta| delta.collection == LabelRecord::COLLECTION)
			.filter_map(|delta| delta.value.clone())
		{
			let label = value.into_serde::<LabelRecord>().map_err(|err| {
				PdsRefusal::invalid(format!("the label is malformed: {err}"))
			})?;
			let is_beside = match &label.uri {
				LabelSubject::Account(_) => true,
				LabelSubject::Record(uri) => match uri.scope().space_ref() {
					Some(space) => space == here,
					None => {
						here.r#type == SpaceRef::MEMBERS
							&& self.is_member(uri.did()).await?
					}
				},
			};
			if !is_beside {
				return Err(PdsRefusal::invalid(format!(
					"`{}` is not labeled in `{here}`: a label is written in \
					 the space of its subject, a member's public record's in \
					 the members space",
					label.uri
				))
				.into());
			}
		}
		OK
	}

	/// Whether `did` is in the group the account is.
	async fn is_member(&self, did: &Did) -> Result<bool> {
		GroupBook::of_member(self, did)
			.await?
			.is_some_and(|book| book.holds(did))
			.xok()
	}

	/// Take `person`'s report of something in the group the account is,
	/// where they read it, opening it in the queue.
	pub(super) async fn submit_report(
		&self,
		person: &Did,
		report: &ModReport,
	) -> Result<ModEventView> {
		Self::check_words(report.reason.as_deref())?;
		let members = SpaceRef::members(self.did.clone());
		if report.rule.as_ref().is_some_and(|rule| {
			rule.scope().space_ref() != Some(&members)
				|| rule.collection() != &RuleRecord::COLLECTION
		}) {
			return Err(PdsRefusal::invalid(
				"the rule cited is none of this group's",
			)
			.into());
		}
		let labeler = self
			.with_scope(RepoScope::space(members, self.did.clone()))
			.value(&LabelerRecord::COLLECTION, &Rkey::SELF)
			.await?
			.and_then(|value| value.into_serde::<LabelerRecord>().ok())
			.unwrap_or_default();
		if !labeler.takes_reason(&report.reason_type) {
			return Err(PdsRefusal::invalid(format!(
				"the group takes no report for `{}`",
				report.reason_type.as_str()
			))
			.into());
		}
		let subject = &report.subject;
		if !labeler.takes_subject(subject) {
			return Err(Self::no_subject(
				"the group takes no report of this kind",
			));
		}
		let missing =
			|| Self::no_subject(format!("`{subject}` is not in this group"));
		let space = subject.labeled_in(&self.did).ok_or_else(missing)?;
		if subject.space().is_none()
			&& !self.is_member(subject.account()).await?
		{
			return Err(missing());
		}
		// a space that is none reads the same as one they do not read
		if !self
			.rights(&space, Some(person))
			.await
			.is_ok_and(|rights| rights.read)
		{
			return Err(missing());
		}
		let is_stranger = !self.is_member(person).await?;
		ConflictRetry::default()
			.run(|| async {
				let mut batch = self.open_active().await?;
				if is_stranger
					&& self
						.rows
						.table::<HostedModSubject>()
						.get_all()
						.await?
						.iter()
						.filter(|row| row.view.status == SubjectStatus::Open)
						.count() >= Self::MAX_OPEN
				{
					return Err(Self::asked_too_often());
				}
				self.spend_ask(&mut batch, person).await?;
				let event = batch
					.moderate(self, vec![ModAct {
						subject: subject.clone(),
						cid: report.cid.clone(),
						actor: person.clone(),
						event: ModEvent::Report {
							reason_type: report.reason_type.clone(),
							reason: report.reason.clone(),
							rule: report.rule.clone(),
						},
					}])
					.await?
					.pop()
					.ok_or_else(missing)?;
				batch.land().await?;
				event.xok()
			})
			.await
	}

	/// Take `person`'s appeal of what the group the account is did to them
	/// or a record of theirs, member still or not, reopening it.
	pub(super) async fn submit_appeal(
		&self,
		person: &Did,
		subject: &LabelSubject,
		note: Option<SmolStr>,
	) -> Result<ModEventView> {
		Self::check_words(note.as_deref())?;
		self.check_own(person, subject)?;
		if !self.is_appealable(subject).await? {
			return Err(PdsRefusal::new(
				"NotAppealable",
				"the group has neither labeled it nor put you out",
			)
			.into());
		}
		ConflictRetry::default()
			.run(|| async {
				let mut batch = self.open_active().await?;
				self.spend_ask(&mut batch, person).await?;
				let event = batch
					.moderate(self, vec![ModAct {
						subject: subject.clone(),
						cid: None,
						actor: person.clone(),
						event: ModEvent::Appeal { note: note.clone() },
					}])
					.await?
					.pop()
					.ok_or_else(|| Self::no_subject("no such subject"))?;
				batch.land().await?;
				event.xok()
			})
			.await
	}

	/// Whether `subject` bears a label of the group's now, or was put out of
	/// it and has not come back.
	async fn is_appealable(&self, subject: &LabelSubject) -> Result<bool> {
		let Some(space) = subject.labeled_in(&self.did) else {
			return Ok(false);
		};
		let now = Timestamp::now();
		if self
			.labels_in(&space)
			.await?
			.iter()
			.any(|(_, label)| &label.uri == subject && !label.is_expired(now))
		{
			return Ok(true);
		}
		let LabelSubject::Account(did) = subject else {
			return Ok(false);
		};
		if self.is_member(did).await? {
			return Ok(false);
		}
		self.events_of(subject)
			.await?
			.iter()
			.any(|event| event.event == ModEvent::Eject {})
			.xok()
	}

	/// Refuse a `subject` that is not `person`, nor a record of theirs here.
	fn check_own(&self, person: &Did, subject: &LabelSubject) -> Result {
		match subject.account() == person
			&& subject.labeled_in(&self.did).is_some()
		{
			true => OK,
			false => Err(Self::no_subject(
				"that is neither your account nor a record of yours here",
			)),
		}
	}

	fn asked_too_often() -> BevyError {
		PdsRefusal::new(
			"RateLimitExceeded",
			"too many reports: ask again later",
		)
		.with_status(StatusCode::TOO_MANY_REQUESTS)
		.into()
	}

	/// Count `person` asking the moderators to look at something.
	async fn spend_ask(
		&self,
		batch: &mut HostedBatch<'_>,
		person: &Did,
	) -> Result {
		let mut row = self
			.rows
			.table::<HostedReporter>()
			.get(person.as_str())
			.await?
			.unwrap_or_else(|| HostedReporter {
				reporter: person.clone(),
				asked: Vec::new(),
			});
		match row.ask(Timestamp::now()) {
			true => batch.put(row),
			false => Err(Self::asked_too_often()),
		}
	}

	/// The queue of the group the account is, and where its next page
	/// begins.
	pub(super) async fn mod_subjects(
		&self,
		page: SubjectPage<'_>,
	) -> Result<(Vec<SubjectView>, Option<SmolStr>)> {
		let place = |view: &SubjectView| {
			(page.sort.rank(view), view.subject.to_string())
		};
		let cursor = page
			.cursor
			.map(|cursor| {
				let (rank, subject) =
					cursor.split_once(' ').ok_or_else(Self::no_cursor)?;
				let rank =
					rank.parse::<i64>().map_err(|_| Self::no_cursor())?;
				(rank, subject.to_string()).xok::<BevyError>()
			})
			.transpose()?;
		let mut subjects = self
			.rows
			.table::<HostedModSubject>()
			.get_all()
			.await?
			.into_iter()
			.map(|row| row.view)
			.filter(|view| {
				page.status.is_none_or(|status| view.status == status)
					&& (page.tags.is_empty()
						|| page.tags.iter().any(|tag| view.tags.contains(tag)))
					&& cursor
						.as_ref()
						.is_none_or(|cursor| &place(view) > cursor)
			})
			.collect::<Vec<_>>();
		subjects.sort_by_cached_key(place);
		let more = subjects.len() > page.limit;
		subjects.truncate(page.limit);
		let next = subjects.last().filter(|_| more).map(|view| {
			let (rank, subject) = place(view);
			format!("{rank} {subject}").into()
		});
		(subjects, next).xok()
	}

	async fn events_of(
		&self,
		subject: &LabelSubject,
	) -> Result<Vec<ModEventView>> {
		self.rows
			.table::<HostedModEvent>()
			.scan_all(Self::beneath(&subject.to_string()))
			.await?
			.into_iter()
			.map(|row| row.view)
			.collect::<Vec<_>>()
			.xok()
	}

	/// What happened to `subject`, to the version `cid` of it where one is
	/// named, and where the next page begins.
	pub(super) async fn mod_history(
		&self,
		subject: &LabelSubject,
		cid: Option<&Cid>,
		page: EventPage<'_>,
	) -> Result<(Vec<ModEventView>, Option<SmolStr>)> {
		self.check_subject(subject)?;
		let mut events = self.events_of(subject).await?;
		events.retain(|event| cid.is_none() || event.cid.as_ref() == cid);
		page.of(events)
	}

	/// What the group the account is did about `person` and their records,
	/// or `subject` of them alone: never who, nor what was said of it.
	pub(super) async fn own_history(
		&self,
		person: &Did,
		subject: Option<&LabelSubject>,
		page: EventPage<'_>,
	) -> Result<(Vec<ModEventView>, Option<SmolStr>)> {
		let subjects = match subject {
			Some(subject) => {
				self.check_own(person, subject)?;
				vec![subject.clone()]
			}
			None => self
				.rows
				.table::<HostedModSubject>()
				.get_all()
				.await?
				.into_iter()
				.map(|row| row.view.subject)
				.filter(|subject| subject.account() == person)
				.collect(),
		};
		let mut events = Vec::new();
		for subject in &subjects {
			events.extend(
				self.events_of(subject)
					.await?
					.into_iter()
					.filter(|event| event.event.is_told())
					.map(|event| ModEventView {
						created_by: None,
						event: event.event.told(),
						..event
					}),
			);
		}
		page.of(events)
	}

	/// The whole queue of the group the account is, as it moves.
	pub(super) async fn moderation_kept(&self) -> Result<KeptModeration> {
		let subjects = self.rows.table::<HostedModSubject>().get_all().await?;
		let events = self.rows.table::<HostedModEvent>().get_all().await?;
		KeptModeration {
			subjects: subjects.into_iter().map(|row| row.view).collect(),
			events: events.into_iter().map(|row| row.view).collect(),
		}
		.xok()
	}

	/// Keep `kept` as the queue of the group the account is, which arrives
	/// with it, in place of what its records arriving made of one: what is of
	/// no space of the group's is left.
	pub(super) async fn import_moderation(
		&self,
		kept: KeptModeration,
	) -> Result {
		let is_its =
			|subject: &LabelSubject| subject.labeled_in(&self.did).is_some();
		let subjects = self.rows.table::<HostedModSubject>();
		for row in subjects.get_all().await? {
			subjects.remove(row.key()).await?;
		}
		for view in kept.subjects {
			if is_its(&view.subject) {
				subjects.put(HostedModSubject { view }).await?;
			}
		}
		let events = self.rows.table::<HostedModEvent>();
		for row in events.get_all().await? {
			events.remove(row.key()).await?;
		}
		for view in kept.events {
			if is_its(&view.subject) {
				events.put(HostedModEvent { view }).await?;
			}
		}
		OK
	}

	/// Refuse a `subject` in no space of the group the account is.
	fn check_subject(&self, subject: &LabelSubject) -> Result {
		match subject.labeled_in(&self.did) {
			Some(_) => OK,
			None => Err(Self::no_subject(format!(
				"`{subject}` is not in this group"
			))),
		}
	}

	/// Change a subject of the queue as `moderator` asks, answering it as it
	/// is then.
	pub(super) async fn update_subject(
		&self,
		moderator: &Did,
		update: &SubjectUpdate,
	) -> Result<SubjectView> {
		Self::check_words(update.note.as_deref())?;
		self.check_subject(&update.subject)?;
		for tags in [&update.add_tags, &update.remove_tags] {
			if tags.len() > Self::MAX_TAGS
				|| !tags.iter().all(LabelValue::is_custom)
			{
				return Err(PdsRefusal::invalid(format!(
					"at most {} tags at once, each of lowercase letters and \
					 `-`",
					Self::MAX_TAGS
				))
				.into());
			}
		}
		let table = self.rows.table::<HostedModSubject>();
		let key = update.subject.to_string();
		let missing = || {
			PdsRefusal::new("SubjectNotFound", "nobody has reported it").into()
		};
		ConflictRetry::default()
			.run(|| async {
				let mut batch = self.open_active().await?;
				let Some(found) = table.get(key.as_str()).await? else {
					return Err(missing());
				};
				let mut events = Vec::new();
				if update.status.is_some() || update.note.is_some() {
					events.push(ModEvent::Status {
						status: update.status.unwrap_or(found.view.status),
						note: update.note.clone(),
					});
				}
				if !update.add_tags.is_empty() || !update.remove_tags.is_empty()
				{
					events.push(ModEvent::Tag {
						add: update.add_tags.clone(),
						remove: update.remove_tags.clone(),
					});
				}
				if events.is_empty() {
					return found.view.xok();
				}
				let acts = events
					.into_iter()
					.map(|event| ModAct {
						subject: update.subject.clone(),
						cid: update.cid.clone(),
						actor: moderator.clone(),
						event,
					})
					.collect();
				batch.moderate(self, acts).await?;
				batch.land().await?;
				table
					.get(key.as_str())
					.await?
					.map(|row| row.view)
					.ok_or_else(missing)
			})
			.await
	}
}

impl HostedBatch<'_> {
	/// Follow `deltas` to the labels and members of the group `scope` is:
	/// each label written or taken back and each member put out is history,
	/// by whoever approved it, and the syncers of each space hear who is
	/// taken down or back in it.
	pub async fn settle_moderation(
		&mut self,
		scope: &HostedPds,
		deltas: &[RecordDelta],
	) -> Result {
		let labels = scope.labels_among(deltas);
		let puts_out = scope.is_group_book()
			&& deltas.iter().any(|delta| {
				delta.collection == MembershipRecord::COLLECTION
					&& delta.value.is_none()
			});
		if !(labels || puts_out) || !Pds::new(scope.clone()).is_group().await? {
			return OK;
		}
		let space = scope.scoped_space("moderate")?.clone();
		let actor = scope.approver.as_ref().unwrap_or(&scope.did).clone();
		let mut acts = Vec::new();
		for delta in deltas {
			if delta.collection == MembershipRecord::COLLECTION {
				if puts_out
					&& delta.value.is_none()
					&& delta.previous.is_some()
					&& let Ok(member) = Did::parse(delta.rkey.as_str())
					&& member != actor
				{
					acts.push(ModAct {
						subject: LabelSubject::Account(member),
						cid: None,
						actor: actor.clone(),
						event: ModEvent::Eject {},
					});
				}
				continue;
			}
			if delta.collection != LabelRecord::COLLECTION {
				continue;
			}
			let [previous, value] =
				[&delta.previous, &delta.value].map(|value| {
					value.clone().and_then(|value| {
						value.into_serde::<LabelRecord>().ok()
					})
				});
			let is_same = previous.as_ref().zip(value.as_ref()).is_some_and(
				|(previous, value)| {
					previous.uri == value.uri
						&& previous.cid == value.cid
						&& previous.val == value.val
				},
			);
			let uri = scope.uri(&delta.collection, &delta.rkey);
			for (label, deleted) in previous
				.filter(|_| !is_same)
				.map(|label| (label, true))
				.into_iter()
				.chain(value.map(|label| (label, false)))
			{
				acts.push(ModAct {
					subject: label.uri,
					cid: label.cid,
					actor: actor.clone(),
					event: ModEvent::Label {
						uri: uri.clone(),
						val: label.val,
						deleted,
					},
				});
			}
		}
		self.moderate(scope, acts).await?;
		match labels && space.r#type == SpaceRef::MEMBERS {
			true => self.settle_taken_down(scope, &space, deltas).await,
			false => OK,
		}
	}

	/// Tell each space's syncers of the accounts `deltas` take down or let
	/// back, as if their repos had left it or were written again.
	async fn settle_taken_down(
		&mut self,
		scope: &HostedPds,
		members: &SpaceRef,
		deltas: &[RecordDelta],
	) -> Result {
		let before = scope
			.labels_in(members)
			.await?
			.into_iter()
			.collect::<BTreeMap<_, _>>();
		let mut after = before.clone();
		for delta in deltas
			.iter()
			.filter(|delta| delta.collection == LabelRecord::COLLECTION)
		{
			match delta
				.value
				.clone()
				.and_then(|value| value.into_serde::<LabelRecord>().ok())
			{
				Some(label) => after.insert(delta.rkey.clone(), label),
				None => after.remove(&delta.rkey),
			};
		}
		let accounts = before
			.values()
			.chain(after.values())
			.filter(|label| label.uri.record().is_none())
			.map(|label| label.uri.account().clone())
			.filter(|account| account != &members.authority)
			.collect::<HashSet<_>>();
		let [before, after] =
			[before, after].map(|labels| Takedowns::new(labels.into_values()));
		let now = Timestamp::now();
		let spaces = scope
			.rows
			.table::<HostedSpace>()
			.get_all()
			.await?
			.into_iter()
			.filter(|row| !row.deleted && &row.space != members)
			.map(|row| row.space)
			.collect::<Vec<_>>();
		for account in accounts {
			let is_down = after.hides_account(&account, now);
			if is_down == before.hides_account(&account, now) {
				continue;
			}
			for space in &spaces {
				self.tell_held_out(space, &account, is_down).await?;
			}
		}
		OK
	}

	/// Have `acts` happen, each to a subject the queue then holds, answering
	/// each as its moderators read it. A report or an appeal has it wait
	/// again; what a moderator does leaves it as they say, or as it is.
	async fn moderate(
		&mut self,
		scope: &HostedPds,
		acts: Vec<ModAct>,
	) -> Result<Vec<ModEventView>> {
		let table = scope.rows.table::<HostedModSubject>();
		let mut subjects = BTreeMap::<LabelSubject, SubjectView>::new();
		let mut events = Vec::with_capacity(acts.len());
		let now = Timestamp::now();
		for ModAct {
			subject,
			cid,
			actor,
			event,
		} in acts
		{
			if !subjects.contains_key(&subject) {
				let held = table.get(subject.to_string().as_str()).await?;
				let view = match held {
					Some(row) => row.view,
					None => SubjectView {
						subject: subject.clone(),
						// what a moderator did of their own accord waits for
						// nobody
						status: SubjectStatus::Resolved,
						created_at: now,
						updated_at: now,
						report_count: 0,
						tags: Vec::new(),
					},
				};
				subjects.insert(subject.clone(), view);
			}
			let Some(view) = subjects.get_mut(&subject) else {
				continue;
			};
			view.updated_at = now;
			match &event {
				ModEvent::Report { .. } => {
					view.report_count += 1;
					view.status = SubjectStatus::Open;
				}
				ModEvent::Appeal { .. } => view.status = SubjectStatus::Open,
				ModEvent::Status { status, .. } => view.status = *status,
				ModEvent::Tag { add, remove } => {
					view.tags.retain(|tag| !remove.contains(tag));
					for tag in add {
						if !view.tags.contains(tag) {
							view.tags.push(tag.clone());
						}
					}
				}
				ModEvent::Label { .. }
				| ModEvent::Eject {}
				| ModEvent::Other => {}
			}
			let view = ModEventView {
				event_id: self.account_mut()?.next_owed().to_string().into(),
				created_at: now,
				subject,
				cid,
				created_by: Some(actor),
				event,
			};
			self.put(HostedModEvent { view: view.clone() })?;
			events.push(view);
		}
		for view in subjects.into_values() {
			self.put(HostedModSubject { view })?;
		}
		events.xok()
	}
}
