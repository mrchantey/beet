//! The controls a page moderates what its group writes with:
//! [`ReportControl`], [`RecordLabels`] and [`ModerationNotices`] for who
//! reads and writes it, and [`ModerationQueue`] for its moderators.
use super::group_view::GroupRefusal;
use super::group_view::GroupView;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

/// Reporting a record to a group's moderators, placed inside what it reports:
///
/// ```html
/// <ul bx:for="$collection:org.beet.beetmania.message">
/// 	<li>{$record:text} <RecordLabels/> <ReportControl/></li>
/// </ul>
/// <ReportControl subject="did:plc:bobbobbobbobbobbobbobbob"/>
/// ```
///
/// A button opens the form, which is read only then: why, from the reasons
/// the group takes (its `org.atgrp.labeler`), the rule it breaks where the
/// group has rules, and a note. Only the group's moderators learn who
/// reported what.
///
/// What is reported is the nearest record of a collection the package keeps,
/// or the `subject` named, an account's did or a record's address in a space
/// of the group's. The group is the `group` named, else the account the
/// page's package belongs to, as every control of a group's. The group's host
/// answers whether the user may, who reads the package's space there.
#[template]
pub fn ReportControl(
	group: Option<Did>,
	subject: Option<SmolStr>,
) -> impl Bundle {
	let view = ReportView {
		target: ModerationTarget { group, subject },
		stage: ReportStage::Closed,
	};
	rsx! {
		<div {(view, Classes::new([ReportView::CLASS, ClassName::new_static("report-control")]))}>
			{ReportView::opener()}
		</div>
	}
}

/// What a record or an account is labeled by its group's moderators, each by
/// the name the group gives the word:
///
/// ```html
/// <RecordLabels/>
/// <RecordLabels subject="did:plc:bobbobbobbobbobbobbobbob"/>
/// ```
///
/// What it is of is as [`ReportControl`]'s, and it shows nothing where
/// nothing is said. A record taken down is left out of every list but its
/// author's and the moderators' own, so there it says so, and its author asks
/// the moderators to look again.
#[template]
pub fn RecordLabels(
	group: Option<Did>,
	subject: Option<SmolStr>,
) -> impl Bundle {
	let view = LabelsView {
		target: ModerationTarget { group, subject },
	};
	rsx! {
		<div {(view, Classes::new([LabelsView::CLASS, ClassName::new_static("record-labels")]))}/>
	}
}

/// What a group's moderators did about its user and what they wrote, and a
/// way to ask them to look again, for one put out of it too:
///
/// ```html
/// <ModerationNotices/>
/// <ModerationNotices group="did:plc:gardengardengardengarden"/>
/// ```
///
/// Nobody is told who reported them, nor which moderator did what. The group,
/// and how the control is served, are as [`GroupMembership`]'s.
#[template]
pub fn ModerationNotices(group: Option<Did>) -> impl Bundle {
	let view = NoticesView { group };
	rsx! {
		<div {(view, Classes::new([NoticesView::CLASS, ClassName::new_static("moderation-notices")]))}>
			<p>{NoticesView::SIGNED_OUT}</p>
		</div>
	}
}

/// What waits for a group's moderators, reported or appealed, the longest
/// first, and what they do about it:
///
/// ```html
/// <ModerationQueue/>
/// <ModerationQueue group="did:plc:gardengardengardengarden"/>
/// ```
///
/// Taking something down labels it `!takedown`, so every runtime hides it
/// from all but its author, and putting an account out ends its membership.
/// The queue is private to the group's host, which shows it to a user signed
/// in as the group, by their own account's roles in it: the site asks for
/// what that needs by `<AtprotoSignInRoutes moderation=true/>`. A row the
/// package keeps is labeled in the collection declared for it
/// (`<Collection labels=..>`), so that grants the group's roles its verbs.
/// The group, and how the control is served, are as [`GroupMembership`]'s.
#[template]
pub fn ModerationQueue(group: Option<Did>) -> impl Bundle {
	let view = QueueView { group };
	rsx! {
		<div {(view, Classes::new([QueueView::CLASS, ClassName::new_static("moderation-queue")]))}>
			<p>{QueueView::SIGNED_OUT}</p>
		</div>
	}
}

/// A page holding one reports as its user.
impl NeedsRuntime for ReportControl {}
/// A page holding one shows its user what is said of their own.
impl NeedsRuntime for RecordLabels {}
/// A page holding one shows its user's own as it opens.
impl NeedsRuntime for ModerationNotices {}
/// A page holding one shows its group's as it opens.
impl NeedsRuntime for ModerationQueue {}

/// What a control moderates, as its page names it: the nearest record of the
/// package's own where it names nothing.
#[derive(Debug, Clone)]
struct ModerationTarget {
	group: Option<Did>,
	subject: Option<SmolStr>,
}

/// A record of the package's own.
struct PackageRow {
	collections: PackageCollections,
	id: RecordId,
}

/// Something a group moderates.
#[derive(Debug, Clone)]
pub(crate) struct Moderated {
	group: Did,
	subject: LabelSubject,
}

impl ModerationTarget {
	/// The nearest named record of `view`, `None` where a subject is named.
	async fn row(&self, view: &AsyncEntity) -> Result<Option<PackageRow>> {
		if self.subject.is_some() {
			return None.xok();
		}
		let entity = view
			.with_state::<RecordResolver, _>(|view, records| {
				records.entity(view, &RecordPath::Ancestor)
			})
			.await?;
		let id = view
			.world()
			.entity(entity)
			.get::<Record, _>(|record| record.id.clone())
			.await
			.ok()
			.flatten();
		match id {
			Some(id @ RecordId::Named { .. }) => PackageRow {
				collections: PackageCollections::of(view).await?,
				id,
			}
			.xsome()
			.xok(),
			_ => bevybail!(
				"name the `subject`, or place this inside a record of one of \
				 the package's collections"
			),
		}
	}

	/// What it names and whose it is to moderate.
	async fn resolve(&self, view: &AsyncEntity) -> Result<Moderated> {
		let group = ReportView::group(view, self.group.clone()).await?;
		let subject = match &self.subject {
			Some(subject) => LabelSubject::parse(subject)?,
			None => {
				let Some(row) = self.row(view).await? else {
					bevybail!("nothing is named here");
				};
				row.collections.subject_of(&group, &row.id).await?
			}
		};
		Moderated { group, subject }.xok()
	}
}

/// The words of `values`' field `name`, `None` where it says none.
fn said(values: &Value, name: &str) -> Option<SmolStr> {
	values[name]
		.as_str()
		.ok()
		.map(str::trim)
		.filter(|words| !words.is_empty())
		.map(SmolStr::from)
}

/// Do `task` on the control a button sits in as it is pressed.
fn on_press<View, Task, Fut>(task: Task) -> OnSpawn
where
	View: GroupView,
	Task: 'static + Send + Sync + Clone + Fn(AsyncEntity) -> Fut,
	Fut: 'static + Future<Output = Result>,
{
	OnSpawn::observe(
		move |ev: On<PointerUp>,
		      views: AncestorQuery<Entity, With<View>>,
		      mut commands: Commands|
		      -> Result {
			let view = views.get(ev.event_target())?;
			GroupRefusal::attempt(&mut commands, view, task.clone());
			OK
		},
	)
}

/// Do `task` on the control a form sits in with what it holds as it is sent.
fn on_submit<View, Task, Fut>(task: Task) -> OnSpawn
where
	View: GroupView,
	Task: 'static + Send + Sync + Clone + Fn(AsyncEntity, Value) -> Fut,
	Fut: 'static + Future<Output = Result>,
{
	OnSpawn::observe(
		move |ev: On<Submit>,
		      views: AncestorQuery<Entity, With<View>>,
		      mut commands: Commands|
		      -> Result {
			let view = views.get(ev.form)?;
			let (task, values) = (task.clone(), ev.values.clone());
			GroupRefusal::attempt(&mut commands, view, move |view| {
				task(view, values)
			});
			OK
		},
	)
}

/// The form asking `group`'s moderators to look at `subject` again, for a
/// `View`.
fn appeal_form<View: GroupView>(moderated: Moderated) -> impl Bundle {
	let send = on_submit::<View, _, _>(move |view, values| {
		let Moderated { group, subject } = moderated.clone();
		async move {
			let note = said(&values, "note");
			// a row a package labels itself is one the group's host knows no
			// label of, so its author's word reaches the queue as a report
			let row = PackageCollections::of(&view)
				.await
				.ok()
				.and_then(|package| package.row_of(&group, &subject));
			match row {
				Some(_) => {
					let mut report =
						ModReport::new(subject, ReportReason::Other);
					report.reason = Some(match note {
						Some(note) => format!("From its author: {note}").into(),
						None => "Its author asks for another look".into(),
					});
					AskGroups::ask(&view, ReportToGroup { group, report })
						.await?
				}
				None => {
					AskGroups::ask(&view, AppealToGroup {
						group,
						subject,
						note,
					})
					.await?
				}
			}
			view.with(|mut entity: EntityWorldMut| {
				entity.despawn_children();
				let view = entity.id();
				entity.world_scope(|world| {
					world.spawn((ChildOf(view), rsx! {
						<p role="status">"Its moderators will look again"</p>
					}));
				});
			})
			.await
		}
	});
	rsx! {
		<details>
			<summary>"Ask them to look again"</summary>
			<Form {send}>
				<TextArea name="note" placeholder="What they should know" {Attribute::bundle("aria-label", "What the moderators should know")}/>
				<Button>"Ask"</Button>
			</Form>
		</details>
	}
}

/// `subject` in a word, `own` where it is the reader's.
fn described(subject: &LabelSubject, own: bool) -> SmolStr {
	match (subject, own) {
		(LabelSubject::Account(_), true) => "Your account".into(),
		(LabelSubject::Account(_), false) => "Their account".into(),
		(LabelSubject::Record(uri), own) => {
			let collection = uri.collection().as_str();
			let name = collection.rsplit('.').next().unwrap_or(collection);
			match own {
				true => format!("Your {name}").into(),
				false => name.into(),
			}
		}
	}
}

/// The root of a [`ReportControl`].
#[derive(Debug, Clone, Component)]
pub(crate) struct ReportView {
	target: ModerationTarget,
	stage: ReportStage,
}

/// How far a report got.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ReportStage {
	/// Its button is shown.
	Closed,
	/// Its form is.
	Open,
	/// It was sent, to the group of this name.
	Sent(SmolStr),
}

/// What a [`ReportControl`] shows.
pub(crate) enum ReportShown {
	/// Its button.
	Closed,
	/// Its form.
	Open(Box<(Moderated, GroupTerms)>),
	/// That the group of this name has it.
	Sent(SmolStr),
}

impl GroupView for ReportView {
	type Shown = ReportShown;

	fn signed_out(&self) -> Option<&'static str> {
		(self.stage == ReportStage::Open).then_some("Sign in to report this")
	}

	/// Placed closed, so nothing is read until it is opened.
	fn install(app: &mut App) { app.add_observer(Self::user_changed); }

	async fn read(self, view: &AsyncEntity) -> Result<ReportShown> {
		match self.stage {
			ReportStage::Closed => ReportShown::Closed,
			ReportStage::Sent(name) => ReportShown::Sent(name),
			ReportStage::Open => {
				let moderated = self.target.resolve(view).await?;
				let terms = AskGroups::ask(view, ReadGroupTerms {
					group: moderated.group.clone(),
				})
				.await?;
				ReportShown::Open(Box::new((moderated, terms)))
			}
		}
		.xok()
	}

	fn draw(self, world: &mut World, view: Entity, shown: ReportShown) {
		match shown {
			ReportShown::Closed => {
				world.spawn((ChildOf(view), Self::opener()));
			}
			ReportShown::Sent(name) => {
				world.spawn((ChildOf(view), rsx! {
					<p role="status">{format!("The moderators of {name} will look at it")}</p>
				}));
			}
			ReportShown::Open(open) => {
				let (moderated, terms) = *open;
				Self::draw_form(world, view, moderated, terms);
			}
		}
	}
}

impl ReportView {
	/// The button opening the form.
	fn opener() -> impl Bundle {
		let open = on_press::<Self, _, _>(async |view| {
			Self::advance(&view, ReportStage::Open).await
		});
		rsx! {
			<Button variant=ButtonVariant::Text action=true {open}>"Report"</Button>
		}
	}

	/// Go on to `stage` and draw it.
	async fn advance(view: &AsyncEntity, stage: ReportStage) -> Result {
		view.with_world(move |world, view| {
			if let Some(mut held) = world.get_mut::<Self>(view) {
				held.stage = stage;
			}
			Self::refresh(world, view);
		})
		.await
	}

	/// The form, reporting `moderated` in `terms`.
	fn draw_form(
		world: &mut World,
		view: Entity,
		moderated: Moderated,
		terms: GroupTerms,
	) {
		let GroupTerms {
			name,
			labeler,
			rules,
		} = terms;
		if !labeler.takes_subject(&moderated.subject) {
			let refusal = format!("{name} takes no reports of this");
			world.spawn((ChildOf(view), rsx! { <p>{refusal}</p> }));
			return;
		}
		let reasons = match labeler.reason_types {
			Some(reasons) => reasons,
			None => ReportReason::ALL.to_vec(),
		}
		.into_iter()
		.map(|reason| {
			let (token, title) =
				(reason.as_str().to_string(), reason.title().to_string());
			rsx! { <option value=token>{title}</option> }
		})
		.collect::<Vec<_>>();
		let rules = (!rules.is_empty()).then(|| {
			let rules = rules
				.into_iter()
				.map(|rule| {
					let (uri, title) =
						(rule.uri.to_string(), rule.rule.title.to_string());
					rsx! { <option value=uri>{title}</option> }
				})
				.collect::<Vec<_>>();
			rsx! {
				<Select name="rule" {Attribute::bundle("aria-label", "The rule it breaks")}>
					<option value="">"No rule in particular"</option>
					{rules}
				</Select>
			}
		});
		let send_label = format!("Report to {name}");
		let send_to = name;
		let send = on_submit::<Self, _, _>(move |view, values| {
			let (Moderated { group, subject }, name) =
				(moderated.clone(), send_to.clone());
			async move {
				let reason = said(&values, "reason")
					.map(ReportReason::from)
					.unwrap_or(ReportReason::Other);
				let mut report = ModReport::new(subject, reason);
				report.reason = said(&values, "note");
				report.rule = said(&values, "rule")
					.map(|rule| AtUri::parse(&rule))
					.transpose()?;
				AskGroups::ask(&view, ReportToGroup { group, report }).await?;
				Self::advance(&view, ReportStage::Sent(name)).await
			}
		});
		let close = on_press::<Self, _, _>(async |view| {
			Self::advance(&view, ReportStage::Closed).await
		});
		world.spawn((ChildOf(view), rsx! {
			<Form {send}>
				<Select name="reason" {Attribute::bundle("aria-label", "Why")}>
					{reasons}
				</Select>
				{rules}
				<TextArea name="note" placeholder="What is wrong" {Attribute::bundle("aria-label", "What is wrong")}/>
				<Button>{send_label}</Button>
				" "<Button variant=ButtonVariant::Text action=true {close}>"Never mind"</Button>
			</Form>
		}));
	}
}

/// The root of a [`RecordLabels`].
#[derive(Debug, Clone, Component)]
pub(crate) struct LabelsView {
	target: ModerationTarget,
}

/// What a [`RecordLabels`] shows.
pub(crate) struct LabelsShown {
	/// What each label is called.
	names: Vec<SmolStr>,
	/// What its author, reading it, asks to be looked at again.
	appeal: Option<Moderated>,
}

impl GroupView for LabelsView {
	type Shown = LabelsShown;

	fn signed_out(&self) -> Option<&'static str> { None }

	async fn read(self, view: &AsyncEntity) -> Result<LabelsShown> {
		let none = LabelsShown {
			names: Vec::new(),
			appeal: None,
		};
		let user = view
			.world()
			.with(|world: &mut World| Self::user(world))
			.await;
		let row = self.target.row(view).await?;
		let labels = match (&row, &user) {
			(Some(PackageRow { collections, id }), _) => {
				let RecordId::Named { collection, key } = id else {
					return none.xok();
				};
				// a user's own is nobody's to label
				if !collections
					.collections
					.get(collection)
					.is_some_and(CollectionDecl::is_package_kept)
				{
					return none.xok();
				}
				collections.records.known(collection, key).await?.labels
			}
			(None, Some(_)) => {
				let Moderated { group, subject } =
					self.target.resolve(view).await?;
				AskGroups::ask(view, ReadGroupLabels { group, subject }).await?
			}
			// a group tells who is in it alone what it labels
			(None, None) => return none.xok(),
		};
		if labels.is_empty() {
			return none.xok();
		}
		// a word is shown by what the group calls it where it says so
		let moderated = match &user {
			Some(_) => self.target.resolve(view).await.ok(),
			None => None,
		};
		let policies = match &moderated {
			Some(moderated) if labels.iter().any(LabelValue::is_custom) => {
				AskGroups::ask(view, ReadGroupTerms {
					group: moderated.group.clone(),
				})
				.await
				.map(|terms| terms.labeler.policies)
				.unwrap_or_default()
			}
			_ => default(),
		};
		LabelsShown {
			names: labels
				.iter()
				.map(|label| policies.name(label, "en"))
				.collect(),
			appeal: moderated.filter(|moderated| {
				labels.contains(&LabelValue::TAKEDOWN)
					&& user.as_ref() == Some(moderated.subject.account())
					&& user.as_ref() != Some(&moderated.group)
			}),
		}
		.xok()
	}

	fn draw(self, world: &mut World, view: Entity, shown: LabelsShown) {
		for name in shown.names {
			world.spawn((ChildOf(view), rsx! {
				<span {Classes::new([classes::RECORD_LABEL])}>{name}</span>
			}));
		}
		if let Some(moderated) = shown.appeal {
			world.spawn((ChildOf(view), appeal_form::<Self>(moderated)));
		}
	}
}

/// The root of a [`ModerationNotices`].
#[derive(Debug, Clone, Component)]
pub(crate) struct NoticesView {
	group: Option<Did>,
}

impl NoticesView {
	const SIGNED_OUT: &'static str =
		"Sign in to see what its moderators did about you";
}

impl GroupView for NoticesView {
	type Shown = (Did, GroupNotices);

	fn signed_out(&self) -> Option<&'static str> { Some(Self::SIGNED_OUT) }

	async fn read(self, view: &AsyncEntity) -> Result<(Did, GroupNotices)> {
		let group = Self::group(view, self.group).await?;
		let notices = AskGroups::ask(view, ReadGroupNotices {
			group: group.clone(),
		})
		.await?;
		(group, notices).xok()
	}

	fn draw(
		self,
		world: &mut World,
		view: Entity,
		(group, notices): (Did, GroupNotices),
	) {
		let name = notices.name;
		if notices.events.is_empty() {
			let nothing =
				format!("The moderators of {name} did nothing about you");
			world.spawn((ChildOf(view), rsx! { <p>{nothing}</p> }));
			return;
		}
		// the newest thing done to each is what may be asked about
		let mut judged = HashSet::<LabelSubject>::default();
		let notices = notices
			.events
			.into_iter()
			.filter_map(|notice| {
				let words = Self::words(&notice.event, &name)?;
				let is_first = !matches!(notice.event, ModEvent::Status { .. })
					&& judged.insert(notice.subject.clone());
				let may_ask = matches!(
					notice.event,
					ModEvent::Eject {} | ModEvent::Label { deleted: false, .. }
				);
				let appeal = (is_first && may_ask).then(|| {
					appeal_form::<Self>(Moderated {
						group: group.clone(),
						subject: notice.subject.clone(),
					})
				});
				let what = described(&notice.subject, true);
				let day = notice.created_at.format_iso8601();
				let day = day.split('T').next().unwrap_or_default().to_string();
				rsx! {
					<li>
						<strong>{what}</strong>{format!(": {words}, {day}")}
						{appeal}
					</li>
				}
				.xsome()
			})
			.collect::<Vec<_>>();
		world.spawn((ChildOf(view), rsx! { <ul>{notices}</ul> }));
	}
}

impl NoticesView {
	/// What `event` tells whose subject it is, of the group `name`, `None`
	/// where it says nothing to them.
	fn words(event: &ModEvent, name: &str) -> Option<String> {
		match event {
			ModEvent::Label {
				val,
				deleted: false,
				..
			} if *val == LabelValue::TAKEDOWN => format!("{name} took it down").xsome(),
			ModEvent::Label { val, deleted, .. } => {
				if *val == LabelValue::TAKEDOWN {
					return format!("{name} put it back").xsome();
				}
				let title = val.title();
				match deleted {
					false => format!("{name} labeled it {title}"),
					true => format!("{name} no longer labels it {title}"),
				}
				.xsome()
			}
			ModEvent::Eject {} => format!("{name} put you out").xsome(),
			ModEvent::Appeal { .. } => {
				"you asked for another look".to_string().xsome()
			}
			ModEvent::Status {
				status: SubjectStatus::Resolved,
				..
			} => "its moderators settled it".to_string().xsome(),
			_ => None,
		}
	}
}

/// The root of a [`ModerationQueue`].
#[derive(Debug, Clone, Component)]
pub(crate) struct QueueView {
	group: Option<Did>,
}

impl QueueView {
	const SIGNED_OUT: &'static str = "Sign in as the group to moderate it";
}

impl GroupView for QueueView {
	type Shown = (Did, GroupReviews);

	fn signed_out(&self) -> Option<&'static str> { Some(Self::SIGNED_OUT) }

	async fn read(self, view: &AsyncEntity) -> Result<(Did, GroupReviews)> {
		let group = Self::group(view, self.group).await?;
		let mut waiting = AskGroups::ask(view, ReadGroupReviews {
			group: group.clone(),
		})
		.await?;
		// what the package keeps is read and labeled as the package does
		if let Ok(package) = PackageCollections::of(view).await {
			for review in waiting.reviews.iter_mut().flatten() {
				if let Some(id @ RecordId::Named { collection, key }) =
					&package.row_of(&group, &review.subject.subject)
				{
					review.record = package.records.stored(id).await?;
					review.labels =
						package.records.known(collection, key).await?.labels;
				}
			}
		}
		(group, waiting).xok()
	}

	fn draw(
		self,
		world: &mut World,
		view: Entity,
		(group, waiting): (Did, GroupReviews),
	) {
		let GroupReviews {
			name,
			reviews,
			more,
			rules,
		} = waiting;
		let words = match &reviews {
			None => format!("Sign in as {name} to moderate it"),
			Some(reviews) if reviews.is_empty() => {
				format!("Nothing waits for the moderators of {name}")
			}
			Some(_) => {
				let reviews = reviews
					.into_iter()
					.flatten()
					.map(|review| Self::review(&group, &rules, review))
					.collect::<Vec<_>>();
				let more = (more > 0).then(|| {
					rsx! { <p>{format!("{more} more wait after these")}</p> }
				});
				world.spawn((ChildOf(view), rsx! {
					<ul>{reviews}</ul>
					{more}
				}));
				return;
			}
		};
		world.spawn((ChildOf(view), rsx! { <p>{words}</p> }));
	}
}

impl QueueView {
	/// Observer: read every queue again as what waits is dealt with.
	fn labels_changed(
		_ev: On<LabelsChanged>,
		queues: Query<Entity, With<QueueView>>,
		mut commands: Commands,
	) {
		for view in queues.iter() {
			commands.queue(move |world: &mut World| Self::refresh(world, view));
		}
	}

	/// One thing waiting: whose it is, what was said of it, and what to do.
	fn review(
		group: &Did,
		rules: &[GroupRule],
		review: GroupReview,
	) -> impl Bundle {
		let GroupReview {
			subject: SubjectView {
				subject,
				report_count,
				..
			},
			author,
			events,
			labels,
			record,
		} = review;
		let what = match report_count {
			1 => format!("{}, reported once", described(&subject, false)),
			count => format!(
				"{}, reported {count} times",
				described(&subject, false)
			),
		};
		let record = record.map(|record| {
			let words = Self::record_words(&record);
			rsx! { <blockquote>{words}</blockquote> }
		});
		let events = events
			.into_iter()
			.filter_map(|event| {
				let words = Self::words(&event.event, rules)?;
				rsx! { <li>{format!("{}: {words}", event.by)}</li> }.xsome()
			})
			.collect::<Vec<_>>();
		let button = |op: ReviewOp| {
			let (group, subject) = (group.clone(), subject.clone());
			on_press::<Self, _, _>(move |view| {
				let (group, subject) = (group.clone(), subject.clone());
				async move { Self::decide(&view, group, subject, op).await }
			})
		};
		let (op, label) = match (
			labels.contains(&LabelValue::TAKEDOWN),
			subject.record().is_some(),
		) {
			(true, _) => (ReviewOp::PutBack, "Put it back"),
			(false, true) => (ReviewOp::TakeDown, "Take it down"),
			(false, false) => {
				(ReviewOp::TakeDown, "Take down all they wrote here")
			}
		};
		let is_groups = subject.account() == group;
		let put_out = (!is_groups).then(|| {
			let (words, out) =
				(format!("Put {author} out"), button(ReviewOp::PutOut));
			rsx! {
				<details>
					<summary>"Put them out"</summary>
					<p>"They no longer read what its members do."</p>
					<Button variant=ButtonVariant::Error action=true {out}>{words}</Button>
				</details>
			}
		});
		rsx! {
			<li>
				<p><strong>{author}</strong>" "{what}</p>
				{record}
				<ul>{events}</ul>
				<Button action=true {button(op)}>{label}</Button>
				" "<Button variant=ButtonVariant::Text action=true {button(ReviewOp::Settle)}>"Leave it as it is"</Button>
				{put_out}
			</li>
		}
	}

	/// Do `op` about `subject`, a row of the package's own labeled as the
	/// package does.
	async fn decide(
		view: &AsyncEntity,
		group: Did,
		subject: LabelSubject,
		op: ReviewOp,
	) -> Result {
		let row = match op {
			ReviewOp::TakeDown | ReviewOp::PutBack => {
				PackageCollections::of(view).await.ok().and_then(|package| {
					let id = package.row_of(&group, &subject)?;
					Some((package, id))
				})
			}
			_ => None,
		};
		let op = match row {
			Some((package, id)) => {
				let is_labeled = op == ReviewOp::TakeDown;
				package.label(&id, LabelValue::TAKEDOWN, is_labeled).await?;
				ReviewOp::Settle
			}
			None => op,
		};
		AskGroups::ask(view, ReviewInGroup { group, subject, op }).await
	}

	/// What `record` says in words, each field named where it has several.
	fn record_words(record: &Value) -> String {
		let Ok(fields) = record.as_map() else {
			return record.to_string();
		};
		let words = fields
			.iter()
			.filter(|(name, _)| !name.starts_with('$'))
			.filter_map(|(name, value)| {
				Some((
					name,
					value.as_str().ok().filter(|text| !text.is_empty())?,
				))
			})
			.collect::<Vec<_>>();
		match words.as_slice() {
			[] => record.to_string(),
			[(_, text)] => text.to_string(),
			words => words
				.iter()
				.map(|(name, text)| format!("{name}: {text}"))
				.collect::<Vec<_>>()
				.join(", "),
		}
	}

	/// What `event` tells a moderator, `None` where it says nothing.
	fn words(event: &ModEvent, rules: &[GroupRule]) -> Option<String> {
		let with = |words: &str, note: &Option<SmolStr>| match note {
			Some(note) => format!("{words}: {note}"),
			None => words.to_string(),
		};
		match event {
			ModEvent::Report {
				reason_type,
				reason,
				rule,
			} => {
				let rule = rule
					.as_ref()
					.and_then(|uri| rules.iter().find(|rule| &rule.uri == uri));
				let words = match rule {
					Some(rule) => {
						format!("{} ({})", reason_type.title(), rule.rule.title)
					}
					None => reason_type.title().to_string(),
				};
				with(&words, reason)
			}
			ModEvent::Appeal { note } => with("asks for another look", note),
			ModEvent::Status { status, note } => with(
				match status {
					SubjectStatus::Open => "opened it again",
					SubjectStatus::Resolved => "settled it",
				},
				note,
			),
			ModEvent::Label { val, deleted, .. } => match deleted {
				false => format!("labeled it {}", val.title()),
				true => format!("no longer labels it {}", val.title()),
			},
			ModEvent::Eject {} => "put them out".into(),
			ModEvent::Tag { .. } | ModEvent::Other => return None,
		}
		.xsome()
	}
}

impl LabelsView {
	/// Observer: read every label again as one is given or taken back.
	fn labels_changed(
		_ev: On<LabelsChanged>,
		views: Query<Entity, With<LabelsView>>,
		mut commands: Commands,
	) {
		for view in views.iter() {
			commands.queue(move |world: &mut World| Self::refresh(world, view));
		}
	}
}

/// Registers the moderation controls, and keeps what each shows its user's.
#[derive(Debug, Default, Clone, Copy)]
pub struct ModerationControlsPlugin;

impl Plugin for ModerationControlsPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<(
			ReportControl,
			RecordLabels,
			ModerationNotices,
			ModerationQueue,
		)>()
		.register_type_data::<ReportControl, ReflectNeedsRuntime>()
		.register_type_data::<RecordLabels, ReflectNeedsRuntime>()
		.register_type_data::<ModerationNotices, ReflectNeedsRuntime>()
		.register_type_data::<ModerationQueue, ReflectNeedsRuntime>()
		.add_observer(LabelsView::labels_changed)
		.add_observer(QueueView::labels_changed);
		ReportView::install(app);
		LabelsView::install(app);
		NoticesView::install(app);
		QueueView::install(app);
	}
}

#[cfg(test)]
mod test {
	use super::super::group_view::test_ext::*;
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	const GARDEN: &str = "did:plc:gardengardengardengarden";
	const POST: &str = "at:space/did:plc:gardengardengardengarden/\
		com.example.club/self/did:web:pds.example/com.example.post/3lf2a7kq3xc2a";

	fn garden() -> Did { Did::parse(GARDEN).unwrap() }
	fn user() -> Did { Did::parse(EmulatorPds::TEST_DID).unwrap() }

	fn rule() -> GroupRule {
		GroupRule {
			uri: AtUri::scoped(
				garden(),
				RepoScope::space(SpaceRef::members(garden()), garden()),
				RuleRecord::COLLECTION,
				Rkey::parse("3lf2a7kq3xc2b").unwrap(),
			),
			rule: RuleRecord::new("Be kind", "To everyone"),
		}
	}

	/// What the garden's host was told, and what it labels everything.
	#[derive(Debug, Default, Resource)]
	struct Garden {
		reports: Vec<ModReport>,
		appeals: Vec<AppealToGroup>,
		reviews: Vec<ReviewOp>,
		labels: Vec<LabelValue>,
	}

	fn answer<Ask: GroupAsk>(ev: &AskGroups<Ask>, answer: Ask::Answer) {
		ev.reply.claim().unwrap().signal(Ok(answer));
	}

	/// `markup` in a garden whose host takes what it is told.
	async fn world(markup: impl Template<Output = ()>) -> (World, Entity) {
		let mut world = group_world();
		world.init_resource::<Garden>();
		world.add_observer(|ev: On<AskGroups<ReadGroupTerms>>| {
			let labeler = LabelerRecord {
				policies: LabelerPolicies {
					label_value_definitions: vec![LabelDefinition::new(
						LabelValue::parse("off-topic").unwrap(),
						"en",
						"Off topic",
						"Not of the garden",
					)],
					..default()
				},
				..default()
			}
			.with_reason_types(vec![
				ReportReason::Spam,
				ReportReason::Violation,
			]);
			answer(&ev, GroupTerms {
				name: "Garden club".into(),
				labeler,
				rules: vec![rule()],
			});
		});
		world.add_observer(
			|ev: On<AskGroups<ReportToGroup>>, mut garden: ResMut<Garden>| {
				garden.reports.push(ev.ask.report.clone());
				answer(&ev, ());
			},
		);
		world.add_observer(
			|ev: On<AskGroups<AppealToGroup>>, mut garden: ResMut<Garden>| {
				garden.appeals.push(ev.ask.clone());
				answer(&ev, ());
			},
		);
		world.add_observer(
			|ev: On<AskGroups<ReadGroupLabels>>, garden: Res<Garden>| {
				answer(&ev, garden.labels.clone());
			},
		);
		world.add_observer(
			|ev: On<AskGroups<ReviewInGroup>>,
			 mut garden: ResMut<Garden>,
			 mut commands: Commands| {
				garden.reviews.push(ev.ask.op);
				if ev.ask.op == ReviewOp::TakeDown {
					garden.labels.push(LabelValue::TAKEDOWN);
				}
				commands.trigger(LabelsChanged {
					subject: ev.ask.subject.clone(),
				});
				answer(&ev, ());
			},
		);
		world.add_observer(
			|ev: On<AskGroups<ReadGroupReviews>>,
			 garden: Res<Garden>,
			 mut commands: Commands| {
				let reply = ev.reply.claim().unwrap();
				let asked = ev.ask.group.clone();
				let is_settled = !garden.reviews.is_empty();
				commands.queue(move |world: &mut World| {
					let is_group = world
						.global_mut()
						.get::<UserAccount>()
						.and_then(|account| account.did.clone())
						== Some(asked);
					let reviews = is_group.then(|| match is_settled {
						true => Vec::new(),
						false => vec![review()],
					});
					reply.signal(Ok(GroupReviews {
						name: "Garden club".into(),
						reviews,
						more: 0,
						rules: vec![rule()],
					}));
				});
			},
		);
		world.add_observer(|ev: On<AskGroups<ReadGroupNotices>>| {
			let notice = |subject: LabelSubject, event| ModEventView {
				event_id: "1".into(),
				created_at: Timestamp::parse_iso8601("2026-01-02T03:04:05Z")
					.unwrap(),
				subject,
				cid: None,
				created_by: None,
				event,
			};
			let label = |deleted| ModEvent::Label {
				uri: AtUri::parse(POST).unwrap(),
				val: LabelValue::TAKEDOWN,
				deleted,
			};
			answer(&ev, GroupNotices {
				name: "Garden club".into(),
				events: vec![
					notice(LabelSubject::Account(user()), ModEvent::Eject {}),
					notice(LabelSubject::parse(POST).unwrap(), label(true)),
					notice(LabelSubject::parse(POST).unwrap(), label(false)),
				],
			});
		});
		let root = world.spawn_template(markup).unwrap().id();
		AsyncRunner::settle_async_tasks(&mut world).await;
		(world, root)
	}

	/// One post reported for breaking the garden's rule.
	fn review() -> GroupReview {
		let now = Timestamp::now();
		GroupReview {
			subject: SubjectView {
				subject: LabelSubject::parse(POST).unwrap(),
				status: SubjectStatus::Open,
				created_at: now,
				updated_at: now,
				report_count: 1,
				tags: Vec::new(),
			},
			author: "ada.example".into(),
			events: vec![GroupReviewEvent {
				by: "bob.example".into(),
				event: ModEvent::Report {
					reason_type: ReportReason::Violation,
					reason: Some("shouting".into()),
					rule: Some(rule().uri),
				},
			}],
			labels: Vec::new(),
			record: Some(value!({
				"$type": "com.example.post",
				"text": "DIG FASTER",
			})),
		}
	}

	/// A form opens on the reasons and rules the group reports by, sends what
	/// it holds and says so, for a user who is signed in.
	#[beet_core::test]
	async fn reports_to_the_moderators() {
		let (mut world, root) = world(rsx! {
			<main><ReportControl group={garden()} subject={POST}/></main>
		})
		.await;
		text(&mut world, root).xpect_contains("Report");
		press(&mut world, "Report").await;
		text(&mut world, root).xpect_contains("Sign in to report this");
		sign_in(&mut world, &user()).await;
		text(&mut world, root)
			.xpect_contains("Report to Garden club")
			.xpect_contains("Breaks a rule")
			.xpect_contains("Be kind")
			.xnot()
			.xpect_contains("Misleading");
		submit(
			&mut world,
			value!({
				"reason": "org.atgrp.mod.defs#reasonViolation",
				"rule": (rule().uri.to_string()),
				"note": " shouting ",
			}),
		)
		.await;
		text(&mut world, root)
			.xpect_contains("The moderators of Garden club will look at it");
		world.resource::<Garden>().reports.clone().xpect_eq(vec![
			ModReport::new(
				LabelSubject::parse(POST).unwrap(),
				ReportReason::Violation,
			)
			.with_reason("shouting")
			.with_rule(rule().uri),
		]);
	}

	/// The group's own session is shown what waits and takes it down, every
	/// label of it then saying so, and nobody else is shown any.
	#[beet_core::test]
	async fn a_moderator_answers_the_queue() {
		let (mut world, root) = world(rsx! {
			<main>
				<ModerationQueue group={garden()}/>
				<RecordLabels group={garden()} subject={POST}/>
			</main>
		})
		.await;
		sign_in(&mut world, &user()).await;
		text(&mut world, root)
			.xpect_contains("Sign in as Garden club to moderate it");
		sign_in(&mut world, &garden()).await;
		text(&mut world, root)
			.xpect_contains("ada.example")
			.xpect_contains("post, reported once")
			.xpect_contains("DIG FASTER")
			.xpect_contains("bob.example: Breaks a rule (Be kind): shouting")
			.xnot()
			.xpect_contains("Taken down");
		press(&mut world, "Take it down").await;
		text(&mut world, root)
			.xpect_contains("Nothing waits for the moderators of Garden club")
			.xpect_contains("Taken down");
		world
			.resource::<Garden>()
			.reviews
			.clone()
			.xpect_eq(vec![ReviewOp::TakeDown]);
	}

	/// A label reads as its group calls it.
	#[beet_core::test]
	async fn a_label_is_named_by_its_group() {
		let (mut world, root) = world(rsx! {
			<main><RecordLabels group={garden()} subject={POST}/></main>
		})
		.await;
		world
			.resource_mut::<Garden>()
			.labels
			.push(LabelValue::parse("off-topic").unwrap());
		sign_in(&mut world, &user()).await;
		text(&mut world, root)
			.xpect_contains("Off topic")
			.xnot()
			.xpect_contains("look again");
	}

	/// Someone put out reads so, and asks for another look at that, not at
	/// what was put back since.
	#[beet_core::test]
	async fn a_notice_is_appealed() {
		let (mut world, root) = world(rsx! {
			<main><ModerationNotices group={garden()}/></main>
		})
		.await;
		sign_in(&mut world, &user()).await;
		let shown = text(&mut world, root);
		shown
			.as_str()
			.xpect_contains("Garden club put you out, 2026-01-02")
			.xpect_contains("Garden club took it down")
			.xpect_contains("Garden club put it back");
		shown.matches("Ask them to look again").count().xpect_eq(1);
		submit(&mut world, value!({ "note": "it was my cat" })).await;
		world.resource::<Garden>().appeals.clone().xpect_eq(vec![
			AppealToGroup {
				group: garden(),
				subject: LabelSubject::Account(user()),
				note: Some("it was my cat".into()),
			},
		]);
	}
}
