//! [`BoardCard`]: a card of a board, and [`IssueCards`], an issue drawn as one,
//! what somebody sees of it without opening it.
use crate::prelude::*;
use beet_ui::prelude::style::material::colors;
use beet_ui::prelude::style::properties::*;
use beet_ui::prelude::style::*;
use beet_ui::prelude::*;
use std::collections::BTreeMap;

/// Draws the issues of an [`IssueTree`] as cards, holding what the tree does
/// not: where each document is served, and who each actor is.
///
/// A card shows an issue's title, description, state and assignee, how far
/// along the work beneath it is, and what its state asks of somebody: who is to
/// review it, what a blocked one waits on, how a done one ended, every mistake
/// of a broken one.
/// The whole card opens the issue, any link in it its own page, and nothing on
/// it changes the issue.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_project::prelude::*;
/// # use std::collections::BTreeMap;
/// # let ada = FwdPath::new("actors/ada.md").unwrap();
/// # let judging = FwdPath::new("issues/judging.md").unwrap();
/// let tree = IssueTree::new(&FwdPath::new("issues").unwrap(), [
/// 	IssueDocument::new(FwdPath::new("issues/index.md").unwrap(), default()),
/// 	IssueDocument::new(judging.clone(), Issue {
/// 		assignee: Some(DocPath::parse("actors/ada.md").unwrap()),
/// 		..default()
/// 	}),
/// ]);
/// let cards = IssueCards::default()
/// 	.with_url(judging.clone(), "/issues/judging")
/// 	.with_actors(BTreeMap::from([(ada, ProjectActor {
/// 		name: "Ada Lovelace".into(),
/// 		picture: None,
/// 	})]));
/// let card = cards.card(&tree.get(&judging).unwrap());
/// ```
#[derive(Debug, Default, Clone)]
pub struct IssueCards {
	/// The url serving each document, by its path.
	urls: HashMap<FwdPath, SmolStr>,
	/// Each actor, by their document's path.
	actors: BTreeMap<FwdPath, ProjectActor>,
}

/// A card of a board: a piece of work's title, where it stands and what that
/// asks of somebody. The whole card opens its [url](Self::with_url), any link
/// in it its own page.
///
/// [`IssueCards`] draws an issue as one. A board of anything else fills it in:
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_project::prelude::*;
/// let card = BoardCard::new("Borrow a stove", IssueState::Blocked)
/// 	.with_url("/errands/stove")
/// 	.with_notes([rsx! { "Waits on a van" }])
/// 	.markup();
/// ```
#[derive(Clone, SetWith)]
pub struct BoardCard {
	/// What the work is called.
	#[set_with(skip)]
	title: SmolStr,
	/// Whether the page it is on is headed by its title already, so the card
	/// leaves it out.
	is_headed: bool,
	/// Where it stands, which colors its label.
	#[set_with(skip)]
	state: IssueState,
	/// The page the card opens. One with none is named and not linked.
	#[set_with(unwrap_option, into)]
	url: Option<SmolStr>,
	/// Whether the work was dropped, its title struck through.
	is_dropped: bool,
	/// How far along the work is, said quietly beside its state.
	#[set_with(unwrap_option, into)]
	progress: Option<SmolStr>,
	/// What the work is, in a sentence or two.
	#[set_with(unwrap_option, into)]
	description: Option<SmolStr>,
	/// The file to mend, of one that is broken.
	#[set_with(unwrap_option)]
	path: Option<FwdPath>,
	/// What its state asks of somebody, a line each.
	#[set_with(skip)]
	notes: Vec<Snippet>,
	/// Who has it.
	#[set_with(unwrap_option)]
	holder: Option<Snippet>,
}

/// A [`BoardCard`], opening its page wherever it is pressed: in a browser by
/// its title's link reaching over it, and on a surface beet paints by handing
/// a press on to that link.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub(crate) struct IssueCard;

/// The link of a [`BoardCard`]'s title.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub(crate) struct IssueCardLink;

impl IssueCard {
	/// Observer: hands a press on a card to its title's link, unless it came
	/// through a link of its own.
	pub(crate) fn open_on_press(
		ev: On<PointerUp>,
		cards: Query<(), With<IssueCard>>,
		links: Query<(), With<IssueCardLink>>,
		elements: Query<&Element>,
		parents: Query<&ChildOf>,
		children: Query<&Children>,
		mut commands: Commands,
	) {
		let card = ev.event_target();
		if !cards.contains(card) {
			return;
		}
		let through_link = parents
			.iter_ancestors_inclusive(ev.original_event_target())
			.take_while(|entity| *entity != card)
			.any(|entity| {
				elements.get(entity).is_ok_and(|part| part.tag() == "a")
			});
		if !through_link
			&& let Some(link) = children
				.iter_descendants(card)
				.find(|part| links.contains(*part))
		{
			commands.entity(link).trigger(PointerUp::new(ev.pointer));
		}
	}
}

impl BoardCard {
	/// A card.
	const CARD: ClassName = ClassName::new_static("issue-card");
	/// The row of a card's state and progress.
	const STANDING: ClassName = ClassName::new_static("issue-card-standing");
	/// A card's state, beside the class of the state itself
	/// ([`state_class`](Self::state_class)).
	const STATE: ClassName = ClassName::new_static("issue-card-state");
	/// What says less than the rest of its card, how far along the work is and
	/// who has it.
	const QUIET: ClassName = ClassName::new_static("issue-card-quiet");
	/// A card's title.
	const TITLE: ClassName = ClassName::new_static("issue-card-title");
	/// The part of a title's link reaching over the whole card.
	const REACH: ClassName = ClassName::new_static("issue-card-reach");
	/// The title of work dropped or taken over.
	const DROPPED: ClassName = ClassName::new_static("issue-card-dropped");
	/// What a card's state adds, a line each.
	const NOTES: ClassName = ClassName::new_static("issue-card-notes");
	/// Who has the work.
	const HOLDER: ClassName = ClassName::new_static("issue-card-assignee");
	/// Their picture.
	const PICTURE: ClassName = ClassName::new_static("issue-card-picture");

	/// The card of work called `title`, standing at `state`.
	pub fn new(title: impl Into<SmolStr>, state: IssueState) -> Self {
		Self {
			title: title.into(),
			is_headed: false,
			state,
			url: None,
			is_dropped: false,
			progress: None,
			description: None,
			path: None,
			notes: default(),
			holder: None,
		}
	}

	/// Says each of `notes` on a line of its own, more than one as a list.
	pub fn with_notes(
		mut self,
		notes: impl IntoIterator<Item = Snippet>,
	) -> Self {
		self.notes.extend(notes);
		self
	}

	/// The card as a page shows it.
	pub fn markup(self) -> Snippet {
		let title = (!self.is_headed).then(|| self.title_markup());
		let progress = self.progress.map(|progress| {
			rsx! { <span {Classes::new([classes::TEXT_BODY_SMALL, Self::QUIET])}>{progress}</span> }
		});
		let description = self.description.map(|description| {
			rsx! { <p {Classes::new([classes::TEXT_BODY_MEDIUM])}>{description}</p> }
		});
		let path = self.path.map(|path| {
			let path = path.to_string();
			rsx! { <p {Classes::new([classes::TEXT_BODY_SMALL])}><code>{path}</code></p> }
		});
		let notes_classes =
			Classes::new([classes::TEXT_BODY_SMALL, Self::NOTES]);
		let notes = self.notes;
		let notes = match notes.len() {
			0 => None,
			1 => Some(rsx! { <p {notes_classes}>{notes}</p> }),
			_ => {
				let notes = notes
					.into_iter()
					.map(|note| rsx! { <li>{note}</li> })
					.collect::<Vec<_>>();
				Some(rsx! { <ul {notes_classes}>{notes}</ul> })
			}
		};
		let holder = self.holder.map(|holder| {
			rsx! { <div {Classes::new([classes::TEXT_BODY_SMALL, Self::QUIET, Self::HOLDER])}>{holder}</div> }
		});
		let state_classes = Classes::new([
			classes::TEXT_LABEL_MEDIUM,
			classes::SHAPE_SMALL,
			Self::STATE,
			Self::state_class(self.state),
		]);
		let state = self.state.to_string();
		rsx! {
			<article {(IssueCard, Classes::new([classes::CARD_OUTLINED, Self::CARD]))}>
				<div {Classes::new([Self::STANDING])}>
					<span {state_classes}>{state}</span>
					{progress}
				</div>
				{title}
				{description}
				{path}
				{notes}
				{holder}
			</article>
		}
	}

	/// The title, its link reaching over the whole card.
	fn title_markup(&self) -> Snippet {
		let mut title_classes = vec![classes::TEXT_TITLE_MEDIUM, Self::TITLE];
		if self.is_dropped {
			title_classes.push(Self::DROPPED);
		}
		let title = self.title.to_string();
		let title = match self.url.clone() {
			Some(href) => rsx! {
				<a {IssueCardLink} href=href>
					{title}
					<span {Classes::new([classes::TERMINAL_HIDDEN, Self::REACH])}></span>
				</a>
			},
			None => rsx! { <span>{title}</span> },
		};
		rsx! { <h3 {Classes::new(title_classes)}>{title}</h3> }
	}

	/// The class of `state`, ie `issue-to-verify`.
	fn state_class(state: IssueState) -> ClassName {
		ClassName::new_static(match state {
			IssueState::Broken => "issue-broken",
			IssueState::Done => "issue-done",
			IssueState::Draft => "issue-draft",
			IssueState::ToReview => "issue-to-review",
			IssueState::Blocked => "issue-blocked",
			IssueState::ToVerify => "issue-to-verify",
			IssueState::InProgress => "issue-in-progress",
			IssueState::Assigned => "issue-assigned",
			IssueState::Ready => "issue-ready",
		})
	}

	/// Every rule a card needs, in the cascade's order.
	pub(crate) fn rules() -> Vec<Rule> {
		let class = |class| Rule::new().with_selector(Selector::class(class));
		let within = |ancestor, tag: &'static str| {
			Rule::new().with_selector(Selector::descendant(
				Selector::class(ancestor),
				Selector::tag(tag),
			))
		};
		let mut rules = vec![
			// a column whose gaps are its own, no part's margin
			class(Self::CARD)
				.with_value(PositionProp, Position::Relative)
				.with_value(DisplayProp, Display::Flex)
				.with_value(FlexDirectionProp, Direction::Vertical)
				.with_value(AlignItemsProp, AlignItems::Stretch)
				.with_value(RowGapProp, Length::Rem(0.5))
				.with_value(MinWidth, Length::Px(0.)),
			// a row of a terminal is a gap already
			class(Self::CARD)
				.with_media(MediaQuery::Terminal)
				.with_value(RowGapProp, Length::Px(0.))
				.with_value(Padding, Self::beside(0.5)),
			Rule::new()
				.with_selector(Selector::descendant(
					Selector::class(Self::CARD),
					Selector::any_tag(["h3", "p", "ul"]),
				))
				.with_value(MarginProp, Spacing::DEFAULT),
			class(Self::STANDING)
				.with_value(DisplayProp, Display::Flex)
				.with_value(FlexWrapProp, FlexWrap::Wrap)
				.with_value(AlignItemsProp, AlignItems::Center)
				.with_value(ColumnGapProp, Length::Rem(0.5)),
			class(Self::STATE).with_value(Padding, Spacing {
				top: Length::Rem(0.125),
				bottom: Length::Rem(0.125),
				..Self::beside(0.5)
			}),
			class(Self::QUIET)
				.with_token(ForegroundColor, colors::OnSurfaceVariant)
				.unwrap(),
			within(Self::TITLE, "a")
				.with_token(ForegroundColor, colors::OnSurface)
				.unwrap()
				.with_canonical(DecorationLine::DEFAULT),
			class(Self::DROPPED).with_canonical(DecorationLine::line_through()),
			within(Self::DROPPED, "a")
				.with_canonical(DecorationLine::line_through()),
			class(Self::REACH)
				.with_value(PositionProp, Position::Absolute)
				.with_value(InsetTop, Length::Px(0.))
				.with_value(InsetRight, Length::Px(0.))
				.with_value(InsetBottom, Length::Px(0.))
				.with_value(InsetLeft, Length::Px(0.)),
			class(Self::HOLDER)
				.with_value(DisplayProp, Display::Flex)
				.with_value(AlignItemsProp, AlignItems::Center)
				.with_value(ColumnGapProp, Length::Rem(0.5)),
			class(Self::PICTURE)
				.with_value(Width, Length::Rem(1.5))
				.with_value(Height, Length::Rem(1.5)),
		];
		// a link of its own sits above the title's reach
		rules.extend([Self::NOTES, Self::HOLDER].map(|part| {
			within(part, "a")
				.with_value(PositionProp, Position::Relative)
				.with_value(ZIndexProp, 1)
		}));
		rules.extend(IssueState::ALL.map(Self::state_rule));
		rules
	}

	/// A space of `rem` to the left and right alone.
	fn beside(rem: f32) -> Spacing {
		Spacing {
			left: Length::Rem(rem),
			right: Length::Rem(rem),
			..Spacing::DEFAULT
		}
	}

	/// The colors of `state`: filled where somebody is needed, quiet where
	/// nobody is.
	fn state_rule(state: IssueState) -> Rule {
		let rule = Rule::new()
			.with_selector(Selector::class(Self::state_class(state)));
		macro_rules! colored {
			($background:ident, $text:ident) => {
				rule.with_token(BackgroundColor, colors::$background)
					.unwrap()
					.with_token(ForegroundColor, colors::$text)
					.unwrap()
			};
		}
		match state {
			IssueState::Broken => colored!(Error, OnError),
			IssueState::Blocked => colored!(ErrorContainer, OnErrorContainer),
			IssueState::ToReview | IssueState::ToVerify => {
				colored!(Tertiary, OnTertiary)
			}
			IssueState::Ready => colored!(Primary, OnPrimary),
			IssueState::InProgress | IssueState::Assigned => {
				colored!(SecondaryContainer, OnSecondaryContainer)
			}
			IssueState::Done | IssueState::Draft => {
				colored!(SurfaceContainerHighest, OnSurfaceVariant)
			}
		}
	}
}

impl IssueCards {
	/// Serves the document at `path` at `url`, so what names it links there.
	/// One with no url is named and not linked.
	pub fn with_url(mut self, path: FwdPath, url: impl Into<SmolStr>) -> Self {
		self.urls.insert(path, url.into());
		self
	}

	/// Each actor by their document, as [`ProjectIssues::actors`] holds them.
	/// One not given goes by that document's path.
	pub fn with_actors(
		mut self,
		actors: BTreeMap<FwdPath, ProjectActor>,
	) -> Self {
		self.actors = actors;
		self
	}

	/// The card of `issue`, on a page that is not its own.
	pub fn card(&self, issue: &IssueNode) -> Snippet {
		BoardCard {
			url: self.url(issue.path()),
			is_dropped: issue.is_done() && !issue.is_completed(),
			progress: (!issue.is_leaf())
				.then(|| issue.progress().to_string().into()),
			description: issue.description().map(SmolStr::from),
			path: issue.is_broken().then(|| issue.path().clone()),
			notes: self.notes(issue),
			holder: Some(self.assignee(issue)),
			..BoardCard::new(issue.title(), issue.state())
		}
		.markup()
	}

	/// Where `issue` stands, for its own page, which says its title and
	/// description already: what its [card](Self::card) says beside those, who
	/// reviewed it, what it waited on that is completed, and what waits on it.
	pub fn standing(&self, issue: &IssueNode) -> Snippet {
		let reviewed = issue.reviewed_by().iter().map(
			|reviewer| rsx! { "Reviewed by " {self.actor_name(reviewer)} },
		);
		let waits = issue.waits().filter_map(|wait| {
			match (wait.is_completed(), issue.state()) {
				(true, _) => Some(rsx! {
					"Waited on " {self.link(&wait)} ", completed"
				}),
				(false, IssueState::Draft | IssueState::ToReview) => {
					Some(rsx! {
						"Waits on " {self.link(&wait)} {self.wait_standing(&wait)}
					})
				}
				// one blocked says so already, and one ended waits no longer
				(false, _) => None,
			}
		});
		let waiters = issue.waiters().map(|waiter| {
			let verb = match waiter.is_done() || issue.is_completed() {
				true => " waited on this",
				false => " waits on this",
			};
			rsx! { {self.link(&waiter)} {verb} }
		});
		// read as text, a name alone would not say what it is
		let holder = match issue.assignee() {
			Some(_) => rsx! {
				<span>"Assigned to"</span> {self.assignee(issue)}
			},
			None => rsx! { <span>"Assigned to nobody"</span> },
		};
		BoardCard {
			is_headed: true,
			path: issue.is_broken().then(|| issue.path().clone()),
			notes: self
				.notes(issue)
				.into_iter()
				.chain(reviewed)
				.chain(waits)
				.chain(waiters)
				.collect(),
			holder: Some(holder),
			..BoardCard::new(issue.title(), issue.state())
		}
		.markup()
	}

	/// What the state of `issue` adds, so somebody can act on it, and what is
	/// wrong with its assignee's page.
	fn notes(&self, issue: &IssueNode) -> Vec<Snippet> {
		match issue.state() {
			IssueState::Broken => issue
				.faults()
				.iter()
				.map(|fault| Self::text(fault.to_string()))
				.collect(),
			IssueState::Done => self.ending(issue).into_iter().collect(),
			// a draft itself says so in its state
			IssueState::Draft if issue.is_draft() => default(),
			IssueState::Draft => issue
				.above()
				.find(IssueNode::is_draft)
				.map(|above| {
					rsx! { "Beneath " {self.link(&above)} ", a draft" }
				})
				.into_iter()
				.collect(),
			IssueState::ToReview => issue
				.awaits_review()
				.iter()
				.map(|reviewer| {
					rsx! { "For " {self.actor_name(reviewer)} " to review" }
				})
				.collect(),
			IssueState::Blocked => issue
				.blockers()
				.iter()
				.map(|blocker| self.blocker(blocker))
				.collect(),
			IssueState::ToVerify => {
				vec![match issue.assignee() {
					Some(assignee) => rsx! {
						"All beneath it is done, for "
						{self.actor_name(assignee)}
						" to check"
					},
					None => Self::text(
						"All beneath it is done, and nobody holds it to check",
					),
				}]
			}
			IssueState::InProgress | IssueState::Assigned => default(),
			IssueState::Ready => {
				vec![Self::text("Anybody able may take it")]
			}
		}
	}

	/// How `issue` ended, `None` while it is open.
	fn ending(&self, issue: &IssueNode) -> Option<Snippet> {
		Some(match (issue.outcome()?, issue.successor()) {
			(IssueOutcome::Completed, _) => Self::text("Completed"),
			(IssueOutcome::Canceled, _) => Self::text("Canceled"),
			(IssueOutcome::Rejected, _) => Self::text("Rejected"),
			(IssueOutcome::Superseded(_), Some(successor)) => rsx! {
				"Superseded by " {self.link(&successor)}
			},
			// one whose path names nothing is broken, never done
			(IssueOutcome::Superseded(path), None) => {
				Self::text(format!("Superseded by {path}"))
			}
		})
	}

	/// What a blocked issue waits on, with its state and who has it.
	fn blocker(&self, blocker: &IssueBlocker) -> Snippet {
		match blocker {
			IssueBlocker::Review(above) => {
				rsx! { "Beneath " {self.link(above)} ", which awaits a review" }
			}
			IssueBlocker::Broken(above) => {
				rsx! { "Beneath " {self.link(above)} ", which is broken" }
			}
			IssueBlocker::Wait {
				wait,
				holder,
				inherited,
			} => {
				let subject = match inherited {
					true => {
						rsx! { {self.link(holder)} ", above it, waits on " }
					}
					false => Self::text("Waits on "),
				};
				rsx! { {subject} {self.link(wait)} {self.wait_standing(wait)} }
			}
		}
	}

	/// Where an issue waited on stands. One dropped or taken over never clears
	/// by itself, so says which in place of who had it.
	fn wait_standing(&self, wait: &IssueNode) -> Snippet {
		match (wait.is_done(), wait.outcome(), wait.successor()) {
			(true, _, Some(successor)) => rsx! {
				", superseded by " {self.link(&successor)}
				", so this wait never clears by itself"
			},
			(true, Some(outcome), None) => Self::text(format!(
				", {outcome}, so this wait never clears by itself"
			)),
			_ => {
				let state = wait.state().to_string().to_ascii_lowercase();
				match wait.assignee() {
					Some(assignee) => {
						let held = match wait.state() {
							IssueState::Assigned => ", assigned to ".into(),
							_ => format!(", {state}, held by "),
						};
						rsx! { {held} {self.actor_name(assignee)} }
					}
					None => Self::text(format!(", {state}, held by nobody")),
				}
			}
		}
	}

	/// The assignee's name and picture, or that nobody holds it.
	fn assignee(&self, issue: &IssueNode) -> Snippet {
		match issue.assignee() {
			Some(assignee) => {
				let picture = self
					.actors
					.get(assignee)
					.and_then(|actor| actor.picture.as_ref())
					.map(|picture| {
						let picture = picture.to_string();
						// the name beside it says who it is
						let picture_classes = Classes::new([
							classes::SHAPE_FULL,
							BoardCard::PICTURE,
							classes::TERMINAL_HIDDEN,
						]);
						rsx! { <img {picture_classes} src=picture alt=""/> }
					});
				rsx! { {picture} {self.actor_name(assignee)} }
			}
			None => rsx! { <span>"Nobody"</span> },
		}
	}

	/// The name of the actor at `path`, linked to their page.
	fn actor_name(&self, path: &FwdPath) -> Snippet {
		let name = self
			.actors
			.get(path)
			.map(|actor| actor.name.to_string())
			.unwrap_or_else(|| path.to_string());
		self.link_to(path, name)
	}

	/// The title of `issue`, linked to its page.
	fn link(&self, issue: &IssueNode) -> Snippet {
		self.link_to(issue.path(), issue.title().to_string())
	}

	/// Where the document at `path` is served, `None` where it is not.
	pub(crate) fn url(&self, path: &FwdPath) -> Option<SmolStr> {
		self.urls.get(path).cloned()
	}

	/// `text`, linked to the document at `path` where it is served.
	fn link_to(&self, path: &FwdPath, text: String) -> Snippet {
		match self.url(path) {
			Some(href) => rsx! { <a href=href>{text}</a> },
			None => rsx! { <span>{text}</span> },
		}
	}

	/// `text` alone.
	fn text(text: impl Into<String>) -> Snippet {
		let text = text.into();
		rsx! { {text} }
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_net::prelude::*;
	use beet_ui::prelude::*;
	use bevy::math::IVec2;
	use bevy::math::UVec2;

	fn file(name: &str) -> FwdPath {
		FwdPath::new(format!("issues/{name}.md")).unwrap()
	}

	fn actor(name: &str) -> FwdPath {
		FwdPath::new(format!("actors/{name}.md")).unwrap()
	}

	/// The issue at `name` titled `title`, held and waiting as named.
	fn issue(
		name: &str,
		title: &str,
		assignee: Option<&str>,
		waits: &[&str],
	) -> IssueDocument {
		IssueDocument::new(file(name), Issue {
			assignee: assignee
				.map(|name| DocPath::parse(actor(name).as_str()).unwrap()),
			awaits_issues: waits
				.iter()
				.map(|name| DocPath::parse(file(name).as_str()).unwrap())
				.collect(),
			..default()
		})
		.with_title(title)
	}

	/// `document`, ended as `outcome` says.
	fn ended(
		mut document: IssueDocument,
		outcome: IssueOutcome,
	) -> IssueDocument {
		document.issue.as_mut().unwrap().outcome = Some(outcome);
		document
	}

	/// `document`, awaiting the review of each of `awaits`, and given that of
	/// each of `reviewed`.
	fn reviewing(
		mut document: IssueDocument,
		awaits: &[&str],
		reviewed: &[&str],
	) -> IssueDocument {
		let actors = |names: &[&str]| {
			names
				.iter()
				.map(|name| DocPath::parse(actor(name).as_str()).unwrap())
				.collect()
		};
		let issue = document.issue.as_mut().unwrap();
		issue.awaits_review = actors(awaits);
		issue.reviewed_by = actors(reviewed);
		document
	}

	/// A cooking contest with an issue in every state, and every way to end
	/// one or to wait.
	fn contest() -> IssueTree {
		let superseded = |name: &str| {
			IssueOutcome::Superseded(
				DocPath::parse(file(name).as_str()).unwrap(),
			)
		};
		IssueTree::new(&fwd_path!("issues"), [
			issue("index", "The cooking contest", Some("ada"), &[])
				.with_description("One afternoon, twelve cooks and a prize."),
			issue("kitchen", "Hire a kitchen", None, &[]).with_description(
				"Somewhere with four ovens, free on the last Saturday of the month.",
			),
			issue("entries", "Gather the entries", Some("sam"), &[])
				.with_description("Twelve cooks, each naming their dish."),
			issue("judging/index", "Judge the entries", Some("ada"), &[
				"entries", "tent", "posters",
			])
			.with_description("Taste each one and choose a winner."),
			issue("judging/scores", "Add up the scores", None, &[]),
			issue("venue/index", "Set up the room", Some("sam"), &[])
				.with_description("Tables, chairs and somewhere to wash up."),
			ended(
				issue("venue/tables", "Borrow the tables", None, &[]),
				IssueOutcome::Completed,
			),
			issue("venue/chairs", "Borrow the chairs", None, &[]),
			issue("venue/flowers", "Flowers", None, &[]).with_draft(true),
			issue("menu/index", "Print the menu", Some("ada"), &[]),
			ended(
				issue("menu/paper", "Buy the paper", Some("sam"), &[]),
				IssueOutcome::Completed,
			),
			issue("music/index", "Music", None, &[]),
			ended(
				issue("music/songs", "Choose the songs", None, &[]),
				IssueOutcome::Completed,
			),
			ended(
				issue("tent", "Put up a tent", Some("sam"), &[]),
				IssueOutcome::Canceled,
			),
			ended(
				issue("posters", "Print posters", None, &[]),
				superseded("invites"),
			),
			issue("invites", "Send invites", None, &[]),
			issue("party/index", "The party after", None, &[]).with_draft(true),
			issue("party/cake", "Bake a cake", None, &[]),
			issue("prize", "Choose the prize", Some("sam"), &[
				"prize", "ribbon",
			]),
			IssueDocument::unread(
				file("budget/index"),
				"unknown field `asignee`",
			),
			issue("budget/ovens", "Pay for the ovens", None, &[]),
			IssueDocument {
				faults: vec![IssueFault::NoActor {
					field: "assignee",
					actor: actor("max"),
				}],
				..issue("photos", "Take the photos", Some("max"), &[])
			},
			reviewing(
				issue("speech/index", "Write a speech", Some("sam"), &[
					"kitchen",
				]),
				&["ada", "bo"],
				&["sam"],
			),
			issue("speech/jokes", "Find some jokes", None, &[]),
			ended(
				reviewing(
					issue("fireworks", "Let off fireworks", Some("sam"), &[]),
					&["ada"],
					&[],
				),
				IssueOutcome::Rejected,
			),
		])
	}

	/// Cards serving every issue of [`contest`] and both its actors.
	fn cards() -> IssueCards {
		contest()
			.iter()
			.fold(IssueCards::default(), |cards, issue| {
				cards.with_url(
					issue.path().clone(),
					format!("/{}", issue.route()),
				)
			})
			.with_url(actor("ada"), "/actors/ada")
			.with_url(actor("sam"), "/actors/sam")
			.with_actors(BTreeMap::from([
				(actor("ada"), ProjectActor {
					name: "Ada Lovelace".into(),
					picture: Url::parse("/media/ada.svg").ok(),
				}),
				(actor("sam"), ProjectActor {
					name: "Sam".into(),
					picture: None,
				}),
			]))
	}

	/// `card` painted into `buffer`, and the root holding it.
	fn world(card: Snippet, buffer: impl Bundle) -> (World, Entity) {
		let mut world = (
			TemplatePlugin,
			RecordPlugin,
			CharcellPlugin,
			style::material::MaterialStylePlugin::default(),
			ProjectPlugin,
		)
			.into_world();
		let root = world
			.spawn_template(rsx! { <div>{card}</div> })
			.unwrap()
			.id();
		world.entity_mut(root).insert(buffer);
		world.update_local();
		world.run_schedule(PostParseTree);
		(world, root)
	}

	/// What the card of the issue at `name` says in a terminal, a line for
	/// each of its parts.
	fn lines(name: &str) -> Vec<String> { lines_of(name, IssueCards::card) }

	/// [`lines`] of what `draw` makes of the issue at `name`.
	fn lines_of(
		name: &str,
		draw: impl Fn(&IssueCards, &IssueNode) -> Snippet,
	) -> Vec<String> {
		let tree = contest();
		let card = draw(&cards(), &tree.get(&file(name)).unwrap());
		let (mut world, root) = world(card, FlexBuffer::new(160));
		world
			.entity_mut(root)
			.take::<FlexBuffer>()
			.unwrap()
			.render_plain()
			.lines()
			.filter_map(|line| line.trim().strip_prefix('│')?.strip_suffix('│'))
			.map(|line| line.trim().to_string())
			.collect()
	}

	/// The html of the card `cards` draws of the issue at `name`.
	fn html(cards: &IssueCards, name: &str) -> String {
		let tree = contest();
		let mut world = world_ext::ui_world();
		let root = world
			.spawn_template(cards.card(&tree.get(&file(name)).unwrap()))
			.unwrap()
			.id();
		HtmlRenderer::new()
			.render(&mut RenderContext::new(
				&mut world,
				root,
				&RequestParts::default(),
			))
			.unwrap()
			.to_string()
	}

	#[beet_core::test]
	fn a_ready_issue_is_for_anybody() {
		lines("kitchen").xpect_eq(vec![
			"Ready",
			"Hire a kitchen",
			"Somewhere with four ovens, free on the last Saturday of the month.",
			"Anybody able may take it",
			"Nobody",
		]);
	}

	#[beet_core::test]
	fn an_assigned_issue_says_nothing_more() {
		lines("entries").xpect_eq(vec![
			"Assigned",
			"Gather the entries",
			"Twelve cooks, each naming their dish.",
			"Sam",
		]);
	}

	#[beet_core::test]
	fn an_issue_in_progress_says_how_far_along_it_is() {
		lines("venue/index").xpect_eq(vec![
			"In progress   1 of 2 done, 1 draft",
			"Set up the room",
			"Tables, chairs and somewhere to wash up.",
			"Sam",
		]);
	}

	/// It names each yes it awaits, its own page those it has and what it waits
	/// on too, and what is beneath it waits with it.
	#[beet_core::test]
	fn an_issue_to_review_says_who_by() {
		lines("speech/index").xpect_eq(vec![
			"To review   0 of 1 done",
			"Write a speech",
			"• For Ada Lovelace to review",
			"• For actors/bo.md to review",
			"Sam",
		]);
		lines_of("speech/index", IssueCards::standing).xpect_eq(vec![
			"To review",
			"• For Ada Lovelace to review",
			"• For actors/bo.md to review",
			"• Reviewed by Sam",
			"• Waits on Hire a kitchen, ready, held by nobody",
			"Assigned to Sam",
		]);
		lines("speech/jokes").xpect_eq(vec![
			"Blocked",
			"Find some jokes",
			"• Beneath Write a speech, which awaits a review",
			"• Write a speech, above it, waits on Hire a kitchen, ready, held by nobody",
			"Nobody",
		]);
		lines("fireworks").xpect_eq(vec![
			"Done",
			"Let off fireworks",
			"Rejected",
			"Sam",
		]);
	}

	/// One canceled or taken over never clears, so says so.
	#[beet_core::test]
	fn a_blocked_issue_says_what_it_waits_on() {
		lines("judging/index").xpect_eq(vec![
			"Blocked   0 of 1 done",
			"Judge the entries",
			"Taste each one and choose a winner.",
			"• Waits on Gather the entries, assigned to Sam",
			"• Waits on Put up a tent, canceled, so this wait never clears by itself",
			"• Waits on Print posters, superseded by Send invites, so this wait never clears by itself",
			"Ada Lovelace",
		]);
	}

	#[beet_core::test]
	fn a_wait_from_above_names_whose_it_is() {
		lines("judging/scores").xpect_eq(vec![
			"Blocked",
			"Add up the scores",
			"• Judge the entries, above it, waits on Gather the entries, assigned to Sam",
			"• Judge the entries, above it, waits on Put up a tent, canceled, so this wait never clears by itself",
			"• Judge the entries, above it, waits on Print posters, superseded by Send invites, so this wait never clears by itself",
			"Nobody",
		]);
		lines("budget/ovens").xpect_eq(vec![
			"Blocked",
			"Pay for the ovens",
			"Beneath issues/budget, which is broken",
			"Nobody",
		]);
	}

	#[beet_core::test]
	fn an_issue_to_verify_says_who_checks_it() {
		lines("menu/index").xpect_eq(vec![
			"To verify   1 of 1 done",
			"Print the menu",
			"All beneath it is done, for Ada Lovelace to check",
			"Ada Lovelace",
		]);
		lines("music/index").xpect_eq(vec![
			"To verify   1 of 1 done",
			"Music",
			"All beneath it is done, and nobody holds it to check",
			"Nobody",
		]);
	}

	/// The draft itself adds nothing, one beneath it says which it is.
	#[beet_core::test]
	fn a_draft_names_the_draft_above_it() {
		lines("party/index").xpect_eq(vec![
			"Draft   1 draft",
			"The party after",
			"Nobody",
		]);
		lines("party/cake").xpect_eq(vec![
			"Draft",
			"Bake a cake",
			"Beneath The party after, a draft",
			"Nobody",
		]);
	}

	/// One dropped or taken over never looks like one completed.
	#[beet_core::test]
	fn a_done_issue_says_how_it_ended() {
		lines("menu/paper").xpect_eq(vec![
			"Done",
			"Buy the paper",
			"Completed",
			"Sam",
		]);
		lines("tent").xpect_eq(vec![
			"Done",
			"Put up a tent",
			"Canceled",
			"Sam",
		]);
		lines("posters").xpect_eq(vec![
			"Done",
			"Print posters",
			"Superseded by Send invites",
			"Nobody",
		]);
		let dropped =
			|name| html(&cards(), name).contains("issue-card-dropped");
		["menu/paper", "tent", "posters", "fireworks"]
			.map(dropped)
			.xpect_eq([false, true, true, true]);
	}

	/// Its file and every mistake, under its route where no title reads.
	#[beet_core::test]
	fn a_broken_issue_says_every_mistake() {
		lines("prize").xpect_eq(vec![
			"Broken",
			"Choose the prize",
			"issues/prize.md",
			"• `awaits_issues` names `issues/ribbon.md`, and there is no issue issues/ribbon.md",
			"• waits on itself",
			"Sam",
		]);
		lines("budget/index").xpect_eq(vec![
			"Broken   0 of 1 done",
			"issues/budget",
			"issues/budget/index.md",
			"does not read: unknown field `asignee`",
			"Nobody",
		]);
	}

	#[beet_core::test]
	fn a_broken_actor_is_named_on_what_they_hold() {
		lines("photos").xpect_eq(vec![
			"Broken",
			"Take the photos",
			"issues/photos.md",
			"`assignee` names actors/max.md, which is no actor",
			"actors/max.md",
		]);
	}

	#[beet_core::test]
	fn links_what_it_names() {
		html(&cards(), "judging/index")
			.xpect_contains(
				r#"<a href="/issues/judging">Judge the entries<span"#,
			)
			.xpect_contains(
				r#"<a href="/issues/entries">Gather the entries</a>"#,
			)
			.xpect_contains(r#"<a href="/issues/tent">Put up a tent</a>"#)
			.xpect_contains(r#"<a href="/issues/invites">Send invites</a>"#)
			.xpect_contains(r#"<a href="/actors/sam">Sam</a>"#)
			.xpect_contains(r#"src="/media/ada.svg""#)
			.xpect_contains(r#"<a href="/actors/ada">Ada Lovelace</a>"#);
		html(&cards(), "judging/scores").xpect_contains(
			r#"<a href="/issues/judging">Judge the entries</a>"#,
		);
	}

	/// What is served nowhere, and an actor nobody described, are named still.
	#[beet_core::test]
	fn names_what_it_cannot_link() {
		html(&IssueCards::default(), "judging/index")
			.xpect_contains("Gather the entries")
			.xpect_contains("actors/ada.md")
			.xnot()
			.xpect_contains("<a ")
			.xnot()
			.xpect_contains("<img");
	}

	/// A press anywhere on a card opens its issue, one on a link in it that
	/// link.
	#[beet_core::test]
	fn the_whole_card_opens_its_issue() {
		let tree = contest();
		let card = cards().card(&tree.get(&file("judging/index")).unwrap());
		let (mut world, root) =
			world(card, Buffer::new(UVec2::new(80, 12)).into_double_buffer());
		let frame = world
			.get::<DoubleBuffer>(root)
			.unwrap()
			.current_buffer()
			.render_plain();
		// the url a press on the first letter of `text` opens
		let mut opens = |text: &str| {
			let (row, line) = frame
				.lines()
				.enumerate()
				.find(|(_, line)| line.contains(text))
				.unwrap();
			let column = line[..line.find(text).unwrap()].chars().count();
			let point = IVec2::new(column as i32, row as i32);
			let pressed = world.with_state::<SurfaceHit, _>(|hit| {
				hit.entity_at(root, point).unwrap()
			});
			let opened = Store::<Vec<String>>::default();
			let observer = world
				.add_observer(
					move |ev: On<PointerUp>, elements: ElementQuery| {
						if let Ok(element) = elements.get(ev.event_target())
							&& element.tag() == "a"
						{
							opened.push(element.attribute_string("href"));
						}
					},
				)
				.id();
			world.entity_mut(pressed).trigger(PointerUp::new(pressed));
			world.flush();
			world.despawn(observer);
			opened.get()
		};
		for text in ["Blocked", "0 of 1", "Judge", "Taste", "Waits on Put"] {
			opens(text).xpect_eq(vec!["/issues/judging".to_string()]);
		}
		opens("Put up a tent").xpect_eq(vec!["/issues/tent".to_string()]);
		opens("Ada").xpect_eq(vec!["/actors/ada".to_string()]);
	}
}
