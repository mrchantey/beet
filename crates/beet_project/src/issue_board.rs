//! [`IssueBoard`]: the work beneath an issue as columns of cards, on the
//! issue's own page, and [`CardColumns`], the columns any board draws.
use crate::prelude::*;
use beet_router::prelude::*;
use beet_scene::prelude::*;
use beet_ui::prelude::style::material::colors;
use beet_ui::prelude::style::material::geometry;
use beet_ui::prelude::style::properties::*;
use beet_ui::prelude::style::*;
use beet_ui::prelude::*;

/// The work beneath the issue whose page this is, a [card](IssueCards) each in
/// the columns its address chooses ([`BoardView`]), the choices above them as
/// links. On the page of an issue with none beneath it, where that issue
/// [stands](IssueCards::standing) instead, and on an actor's page a card for
/// each issue they hold or are to review. Renders nothing on any other page, so a layout places
/// it on every one. A `folder` holding no document at all is said instead, on
/// whichever page asks.
///
/// ```bsx
/// <IssueBoard/>
/// <IssueBoard folder="routes/contest"/>
/// ```
///
/// A card opens the page of its issue, so the board of the work inside it. No
/// link on a board changes a file: a choice is the same page at another
/// address, and changing an issue is an edit to its document. The board is
/// read off the package record as the page builds, so in a package
/// served with `--watch` such an edit shows on the next refresh.
///
/// An address choosing what is no state, actor, grouping or depth shows no
/// cards and names each such value, so a mistyped link never passes for a full
/// board.
///
/// Builds inside a route render, reading [`RequestContext`] for the page it is
/// placed on.
#[template(system)]
pub fn IssueBoard(
	/// The folder holding the project's issues, a package path, `issues` where
	/// unset.
	#[prop(default = fwd_path!("issues"))]
	folder: FwdPath,
	stack: Res<RequestContextStack>,
	linked: LinkedPackageQuery,
	pages: DocumentPages,
) -> Result<impl Bundle> {
	let cx = stack.current()?;
	let project =
		ProjectIssues::read(linked.get(cx.route())?.package(), &folder);
	if project.tree.iter().next().is_none() {
		let message = format!(
			"No document is beneath `{folder}`, where this board looks for issues"
		);
		return rsx! {
			<p {Classes::new([classes::ERROR_BOX])} role="alert">{message}</p>
		}
		.xok();
	}
	let Some(document) = pages.document(cx.route()) else {
		return rsx! {}.xok();
	};
	let cards = pages.pages(cx.router()).iter().fold(
		IssueCards::default().with_actors(project.actors.clone()),
		|cards, (path, page)| cards.with_url(path.clone(), page.url()),
	);
	let actor = project.actors.get(document);
	let shown = match (project.tree.get(document), actor) {
		(Some(issue), _) if issue.is_leaf() => {
			let label = format!("Where {} stands", issue.title());
			Some(IssueBoard::section(label, cards.standing(&issue)))
		}
		(Some(issue), _) => {
			let page = BoardPage {
				project: &project,
				issue,
				cards,
				url: cx.current_path().with_leading_slash(),
				params: cx.parts().params(),
			};
			Some(page.markup()?)
		}
		(None, Some(actor)) => {
			let work = project
				.tree
				.iter()
				.filter(|issue| issue.is_for(document))
				.collect::<Vec<_>>();
			(!work.is_empty()).then(|| {
				let label = format!("Work for {}", actor.name);
				let columns = StateColumn::group(work);
				IssueBoard::section(label, cards.columns(columns))
			})
		}
		(None, None) => None,
	};
	rsx! { {shown} }.xok()
}

impl IssueCards {
	/// `columns`, a card for each of their issues.
	fn columns(&self, columns: Vec<BoardColumn>) -> Snippet {
		columns
			.into_iter()
			.fold(CardColumns::default(), |columns, column| {
				let url = match &column.key {
					BoardColumnKey::Parent(parent) => self.url(parent.path()),
					_ => None,
				};
				let cards = column
					.issues
					.iter()
					.map(|issue| self.card(issue))
					.collect();
				columns.with_column(&column.title, url, cards)
			})
			.markup()
	}
}

/// Columns of [cards](BoardCard), each headed by how many it holds: side by
/// side where they fit, wrapping where they do not, so a phone reads one
/// beneath another.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_project::prelude::*;
/// let stove = BoardCard::new("Borrow a stove", IssueState::Ready).markup();
/// let columns = CardColumns::default()
/// 	.with_column("Errands", None, vec![stove])
/// 	.with_column("Shopping", Some("/shopping".into()), default())
/// 	.markup();
/// ```
#[derive(Default, Clone)]
pub struct CardColumns(Vec<Snippet>);

impl CardColumns {
	/// The columns.
	const COLUMNS: ClassName = ClassName::new_static("card-columns");
	/// One column, its heading above its cards.
	const COLUMN: ClassName = ClassName::new_static("card-column");

	/// Adds a column of `cards` headed `title`, linked to `url` where it has a
	/// page.
	pub fn with_column(
		mut self,
		title: &str,
		url: Option<SmolStr>,
		cards: Vec<Snippet>,
	) -> Self {
		let title = format!("{title} ({})", cards.len());
		let title = match url {
			Some(href) => rsx! { <a href=href>{title}</a> },
			None => rsx! { {title} },
		};
		self.0.push(rsx! {
			<section {Classes::new([Self::COLUMN])}>
				<h2 {Classes::new([classes::TEXT_TITLE_MEDIUM])}>{title}</h2>
				{cards}
			</section>
		});
		self
	}

	/// The columns as a page shows them.
	pub fn markup(self) -> Snippet {
		let columns = self.0;
		rsx! { <div {Classes::new([Self::COLUMNS])}>{columns}</div> }
	}

	/// How the columns are laid out.
	pub(crate) fn rules() -> Vec<Rule> {
		vec![
			IssueBoard::wrap(Self::COLUMNS)
				.with_value(AlignItemsProp, AlignItems::Start)
				.with_value(ColumnGapProp, Length::Rem(1.))
				.with_value(RowGapProp, Length::Rem(1.)),
			// five fit beside the sidebar on a laptop
			IssueBoard::stack(Self::COLUMN, 0.75)
				.with_value(FlexGrowProp, 1_f32)
				.with_value(FlexBasisProp, Length::Rem(11.5))
				.with_value(MinWidth, Length::Px(0.)),
			// a cell is far narrower than a card's letters are on a page
			IssueBoard::class(Self::COLUMN)
				.with_media(MediaQuery::Terminal)
				.with_value(FlexBasisProp, Length::Rem(28.)),
			Rule::new()
				.with_selector(Selector::descendant(
					Selector::class(Self::COLUMN),
					Selector::tag("h2"),
				))
				.with_value(MarginProp, Spacing::DEFAULT),
		]
	}
}

/// One board as its page draws it.
struct BoardPage<'a> {
	project: &'a ProjectIssues,
	/// The issue the board is of.
	issue: IssueNode<'a>,
	cards: IssueCards,
	/// The page's own url, with no params.
	url: String,
	/// The params the page was asked for with.
	params: &'a RequestParams,
}

impl BoardPage<'_> {
	fn markup(&self) -> Result<Snippet> {
		let actors = self.project.actor_names();
		let shown = BoardView::read(self.params).and_then(|view| {
			let columns = view.columns(self.issue, &actors)?;
			(view, columns).xok()
		});
		let body = match shown {
			Ok((view, columns)) => {
				let choices = self.choices(&view);
				let columns = match columns.is_empty() {
					true => rsx! { <p>"No issue is any of these"</p> },
					false => self.cards.columns(columns),
				};
				rsx! { {choices}{columns} }
			}
			Err(err) => match err.downcast_ref::<ParamError>() {
				Some(err) => self.refusal(err),
				None => return Err(err),
			},
		};
		// the one issue on no board above it, so a mistake in it shows here
		let broken = (self.issue.parent().is_none() && self.issue.is_broken())
			.then(|| self.cards.card(&self.issue));
		let label = format!("Work beneath {}", self.issue.title());
		IssueBoard::section(label, rsx! { {broken}{body} }).xok()
	}

	/// Each value of the address that is none of the board's, and the way back
	/// to the whole of it.
	fn refusal(&self, err: &ParamError) -> Snippet {
		let issues = err
			.issues()
			.iter()
			.map(|issue| rsx! { <p>{Self::issue_in_address(issue)}</p> })
			.collect::<Vec<_>>();
		let whole = self.link(&BoardView::default());
		rsx! {
			<div {Classes::new([classes::ERROR_BOX])} role="alert">{issues}</div>
			<p><a href=whole>"Show the whole board"</a></p>
		}
	}

	/// What `issue` says, its param spelled as an address writes it and not a
	/// command, ie `` `?state=dnoe`: `dnoe` is no state ``.
	fn issue_in_address(issue: &ParamIssue) -> String {
		let written = issue
			.occurrence()
			.map(|(_, written)| written.trim_start_matches("--"))
			.unwrap_or_else(|| issue.path());
		match issue.problem() {
			ParamProblem::Missing => {
				format!("`?{written}=` is missing from the address")
			}
			ParamProblem::NeedsValue { kind } => {
				format!("`?{written}` needs a value, ie `?{written}=<{kind}>`")
			}
			ParamProblem::Invalid { reason } => {
				format!("`?{written}`: {reason}")
			}
		}
	}

	/// Every choice of `view`, each a link to the page with it changed.
	fn choices(&self, view: &BoardView) -> Snippet {
		let rows = [
			self.row("State", self.states(view)),
			self.row("Assignee", self.assignees(view)),
			self.row(
				"Columns",
				[
					("State", BoardGroup::State),
					("Assignee", BoardGroup::Assignee),
					("Parent", BoardGroup::Parent),
				]
				.map(|(name, group)| {
					Choice::new(
						name,
						view.group() == group,
						view.clone().with_group(group),
					)
				}),
			),
			self.row(
				"Cards",
				[
					("Directly beneath", BoardShow::Children),
					("Every piece of work", BoardShow::Leaves),
				]
				.map(|(name, show)| {
					Choice::new(
						name,
						view.show() == show,
						view.clone().with_show(show),
					)
				}),
			),
		]
		.to_vec();
		rsx! {
			<nav {Classes::new([IssueBoard::CHOICES, classes::PRINT_HIDDEN])} aria-label="What the board shows">
				{rows}
			</nav>
		}
	}

	/// Each state in the order of its column, and any of them.
	fn states(&self, view: &BoardView) -> Vec<Choice> {
		let any = view
			.state()
			.iter()
			.fold(view.clone(), |view, state| view.toggle_state(*state));
		core::iter::once(Choice::new("Any", view.state().is_empty(), any))
			.chain(
				StateColumn::ALL
					.into_iter()
					.flat_map(|column| column.states())
					.map(|state| {
						Choice::new(
							state.to_string(),
							view.state().contains(state),
							view.clone().toggle_state(*state),
						)
					}),
			)
			.collect()
	}

	/// Each actor holding or reviewing something beneath the issue, or chosen
	/// already, by name, nobody, and anybody.
	fn assignees(&self, view: &BoardView) -> Vec<Choice> {
		// one is chosen where choosing it again shortens the list
		let choice = |name: &str, assignee: Option<&FwdPath>| {
			let toggled = view.clone().toggle_assignee(assignee);
			let chosen = toggled.assignee().len() < view.assignee().len();
			Choice::new(name, chosen, toggled)
		};
		let mut held = self
			.project
			.actors
			.iter()
			.map(|(path, actor)| (choice(&actor.name, Some(path)), path))
			.filter(|(choice, path)| {
				choice.chosen
					|| self.issue.beneath().any(|issue| issue.is_for(path))
			})
			.map(|(choice, _)| choice)
			.collect::<Vec<_>>();
		held.sort_by(|left, right| {
			str_ext::natural_cmp(
				&left.name.to_lowercase(),
				&right.name.to_lowercase(),
			)
		});
		let anybody =
			view.assignee().iter().fold(view.clone(), |view, assignee| {
				view.toggle_assignee(Some(assignee))
			});
		[
			Choice::new("Anybody", view.assignee().is_empty(), anybody),
			choice("Nobody", None),
		]
		.into_iter()
		.chain(held)
		.collect()
	}

	/// The choices of one thing, `label` naming it.
	fn row(
		&self,
		label: &str,
		choices: impl IntoIterator<Item = Choice>,
	) -> Snippet {
		let choices = choices
			.into_iter()
			.map(|choice| {
				let href = self.link(&choice.view);
				let class = match choice.chosen {
					true => IssueBoard::CHOSEN,
					false => IssueBoard::CHOICE,
				};
				let current = Attribute::bundle_option(
					"aria-current",
					choice.chosen.then_some("true"),
				);
				rsx! { <a {Classes::new([class])} {current} href=href>{choice.name}</a> }
			})
			.collect::<Vec<_>>();
		let label = label.to_string();
		rsx! {
			<div {Classes::new([IssueBoard::ROW, classes::TEXT_LABEL_LARGE])} role="group" aria-label={label.clone()}>
				<span {Classes::new([IssueBoard::LABEL])}>{label}</span>
				<div {Classes::new([IssueBoard::VALUES])}>{choices}</div>
			</div>
		}
	}

	/// The page showing `view`, whatever else its address says kept.
	fn link(&self, view: &BoardView) -> String {
		let query = view.write(self.params).to_query();
		match query.is_empty() {
			true => self.url.clone(),
			false => format!("{}?{query}", self.url),
		}
	}
}

/// One choice of what a board shows.
struct Choice {
	name: SmolStr,
	/// Whether the board shows it now.
	chosen: bool,
	/// The board once it is followed.
	view: BoardView,
}

impl Choice {
	fn new(name: impl Into<SmolStr>, chosen: bool, view: BoardView) -> Self {
		Self {
			name: name.into(),
			chosen,
			view,
		}
	}
}

impl IssueBoard {
	/// A board, its choices above its columns.
	const BOARD: ClassName = ClassName::new_static("issue-board");
	/// Every choice of what it shows.
	const CHOICES: ClassName = ClassName::new_static("issue-board-choices");
	/// The choices of one thing.
	const ROW: ClassName = ClassName::new_static("issue-board-row");
	/// What a row chooses.
	const LABEL: ClassName = ClassName::new_static("issue-board-label");
	/// The values it chooses from.
	const VALUES: ClassName = ClassName::new_static("issue-board-values");
	/// A choice the board does not show.
	const CHOICE: ClassName = ClassName::new_static("issue-board-choice");
	/// A choice the board shows.
	const CHOSEN: ClassName = ClassName::new_static("issue-board-chosen");

	/// The part of a page a board is, `label` naming it to a screen reader.
	fn section(label: String, content: Snippet) -> Snippet {
		rsx! {
			<section {Classes::new([Self::BOARD])} aria-label=label>
				{content}
			</section>
		}
	}

	/// A rule of the class `name`.
	fn class(name: ClassName) -> Rule {
		Rule::new().with_selector(Selector::class(name))
	}

	/// Lays the class `name` out one part beneath another, `gap` rem between.
	fn stack(name: ClassName, gap: f32) -> Rule {
		Self::class(name)
			.with_value(DisplayProp, Display::Flex)
			.with_value(FlexDirectionProp, Direction::Vertical)
			.with_value(AlignItemsProp, AlignItems::Stretch)
			.with_value(RowGapProp, Length::Rem(gap))
	}

	/// Lays the class `name` out side by side, wrapping.
	fn wrap(name: ClassName) -> Rule {
		Self::class(name)
			.with_value(DisplayProp, Display::Flex)
			.with_value(FlexWrapProp, FlexWrap::Wrap)
	}

	/// How a board's choices are laid out above its columns.
	pub(crate) fn rules() -> Vec<Rule> {
		let (class, stack, wrap) = (Self::class, Self::stack, Self::wrap);
		let choice = |name| {
			class(name)
				.with_token(ShapeProps, geometry::ShapeSmall)
				.unwrap()
				.with_value(Padding, Spacing {
					top: Length::Rem(0.25),
					bottom: Length::Rem(0.25),
					left: Length::Rem(0.5),
					right: Length::Rem(0.5),
				})
				.with_canonical(DecorationLine::DEFAULT)
		};
		vec![
			stack(Self::BOARD, 1.).with_value(MarginProp, Spacing {
				bottom: Length::Rem(1.),
				..Spacing::DEFAULT
			}),
			stack(Self::CHOICES, 0.25),
			class(Self::ROW)
				.with_value(DisplayProp, Display::Flex)
				.with_value(AlignItemsProp, AlignItems::Start),
			wrap(Self::VALUES)
				.with_value(FlexGrowProp, 1_f32)
				.with_value(MinWidth, Length::Px(0.))
				.with_value(ColumnGapProp, Length::Rem(0.25)),
			class(Self::LABEL)
				.with_value(Width, Length::Rem(4.75))
				.with_value(FlexShrinkProp, 0_f32)
				.with_value(Padding, Spacing {
					top: Length::Rem(0.25),
					bottom: Length::Rem(0.25),
					..Spacing::DEFAULT
				})
				.with_token(ForegroundColor, colors::OnSurfaceVariant)
				.unwrap(),
			class(Self::LABEL)
				.with_media(MediaQuery::Terminal)
				.with_value(Width, Length::Rem(10.))
				.with_value(Padding, Spacing::DEFAULT),
			choice(Self::CHOICE)
				.with_token(ForegroundColor, colors::OnSurfaceVariant)
				.unwrap(),
			choice(Self::CHOSEN)
				.with_token(BackgroundColor, colors::SecondaryContainer)
				.unwrap()
				.with_token(ForegroundColor, colors::OnSecondaryContainer)
				.unwrap(),
		]
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_net::prelude::*;
	use beet_router::prelude::*;
	use beet_scene::prelude::*;

	/// A cooking contest of issues, its board placed by the one layout every
	/// page has.
	const CONTEST: &[(&str, &str)] = &[
		(
			"main.bsx",
			r#"<Router {Layout(Document("templates/Layout.bsx"))}>
	<RoutesFolder src="." filter=GlobFilter{exclude:["templates/**"]}/>
</Router>"#,
		),
		(
			"templates/Layout.bsx",
			"<html><body><main><slot/><IssueBoard/></main></body></html>",
		),
		("about.md", "# About the contest"),
		(
			"actors/ada.md",
			"+++\ntitle = \"Ada Lovelace\"\n[Actor]\nkind = \"person\"\n+++\n",
		),
		(
			"actors/sam.md",
			"+++\ntitle = \"Sam\"\n[Actor]\nkind = \"person\"\n+++\n",
		),
		(
			"issues/index.md",
			"+++\ntitle = \"The contest\"\n[Issue]\nassignee = \"actors/ada\"\n+++\n",
		),
		(
			"issues/entries.md",
			"+++\ntitle = \"Gather the entries\"\n[Issue]\nassignee = \"actors/sam\"\n+++\n",
		),
		(
			"issues/kitchen.md",
			"+++\ntitle = \"Hire a kitchen\"\n[Issue]\n+++\n",
		),
		(
			"issues/judging/index.md",
			"+++\ntitle = \"Judge the entries\"\n[Issue]\nawaits_issues = [\"../entries.md\"]\n+++\n",
		),
		(
			"issues/judging/taste.md",
			"+++\ntitle = \"Taste each one\"\n[Issue]\n+++\n",
		),
	];

	/// A contest being served.
	struct Contest {
		world: World,
		root: Entity,
		store: BlobStore,
	}

	impl Contest {
		/// [`CONTEST`] with `edits` over it.
		async fn serve(edits: &[(&str, &str)]) -> Self {
			let store = BlobStore::temp();
			for (path, text) in CONTEST.iter().chain(edits) {
				store
					.insert(&FwdPath::new(*path).unwrap(), text.to_string())
					.await
					.unwrap();
			}
			let mut world =
				(AsyncPlugin, RouterPlugin, ProjectPlugin).into_world();
			let root = entry_build::load_entry_owned(
				&mut world,
				ResolvedEntry::source(store.clone(), fwd_path!("main.bsx")),
			)
			.await
			.unwrap();
			Self { world, root, store }
		}

		/// The html of the page at `url`, which answers.
		async fn page(&mut self, url: &str) -> String {
			self.world
				.entity_mut(self.root)
				.exchange(Request::get(url).with_accept(MediaType::Html))
				.await
				.into_result()
				.await
				.unwrap()
				.text()
				.await
				.unwrap()
		}

		/// The titles of the cards on the board at `url`.
		async fn cards(&mut self, url: &str) -> Vec<String> {
			self.page(url)
				.await
				.split("issue-card-title")
				.skip(1)
				.map(|card| {
					let link = &card[card.find("<a ").unwrap()..];
					link[link.find('>').unwrap() + 1..]
						.split('<')
						.next()
						.unwrap()
						.trim()
						.to_string()
				})
				.collect()
		}

		/// Every file kept, with what is in it.
		async fn files(&self) -> Vec<(FwdPath, Vec<u8>)> {
			let mut files = Vec::new();
			for path in self.store.list().await.unwrap() {
				let bytes = self.store.get(&path).await.unwrap();
				files.push((path, bytes.to_vec()));
			}
			files.sort();
			files
		}
	}

	/// Each url `html` links, unescaped.
	fn links(html: &str) -> Vec<String> {
		html.split("href=\"")
			.skip(1)
			.map(|link| link.split('"').next().unwrap().replace("&amp;", "&"))
			.collect()
	}

	#[beet_core::test]
	async fn shows_what_each_page_is_of() {
		let mut contest = Contest::serve(&[(
			"actors/max.md",
			"+++\ntitle = \"Max\"\n[Actor]\nkind = \"person\"\n+++\n",
		)])
		.await;
		for (url, label) in [
			("/issues", Some("Work beneath The contest")),
			("/issues/judging", Some("Work beneath Judge the entries")),
			("/issues/kitchen", Some("Where Hire a kitchen stands")),
			("/actors/sam", Some("Work for Sam")),
			// who holds nothing
			("/actors/max", None),
			("/about", None),
		] {
			let page = contest.page(url).await;
			page.contains("issue-board").xpect_eq(label.is_some());
			page.xpect_contains(label.unwrap_or_default());
		}
	}

	#[beet_core::test]
	async fn an_actors_page_shows_what_they_hold() {
		let mut contest = Contest::serve(&[]).await;
		contest
			.cards("/actors/sam")
			.await
			.xpect_eq(vec!["Gather the entries"]);
		// the contest itself among them
		contest
			.cards("/actors/ada")
			.await
			.xpect_eq(vec!["The contest"]);
	}

	#[beet_core::test]
	async fn a_finished_answer_is_a_link_away() {
		let mut contest = Contest::serve(&[
			(
				"issues/entries.md",
				"+++\ntitle = \"Gather the entries\"\n[Issue]\noutcome = \"completed\"\n+++\n",
			),
			(
				"issues/kitchen.md",
				"+++\ntitle = \"Hire a kitchen\"\n[Issue]\nawaits_issues = [\"./entries.md\"]\n+++\n",
			),
		])
		.await;
		contest
			.page("/issues/kitchen")
			.await
			.xpect_contains(
				r#"Waited on <a href="/issues/entries">Gather the entries</a>, completed"#,
			)
			.xpect_contains("Assigned to nobody")
			// its title is the page's to say
			.xnot()
			.xpect_contains("issue-card-title");
		contest.page("/issues/entries").await.xpect_contains(
			r#"<a href="/issues/kitchen">Hire a kitchen</a> waited on this"#,
		);
		// one still open is waited on yet
		Contest::serve(&[])
			.await
			.page("/issues/entries")
			.await
			.xpect_contains(
				r#"<a href="/issues/judging">Judge the entries</a> waits on this"#,
			);
	}

	/// What waits on somebody is on one page, whether they have it or are to
	/// review it.
	#[beet_core::test]
	async fn a_review_reaches_whoever_is_to_give_it() {
		let plan = |fields: &str| {
			format!("+++\ntitle = \"Plan the prize\"\n[Issue]\n{fields}\n+++\n")
		};
		let asked = plan("awaits_review = [\"actors/sam.md\"]");
		let mut contest = Contest::serve(&[("issues/prize.md", &asked)]).await;
		contest
			.cards("/actors/sam")
			.await
			.xpect_eq(vec!["Gather the entries", "Plan the prize"]);
		contest
			.cards("/issues?assignee=actors/sam")
			.await
			.xpect_eq(vec!["Gather the entries", "Plan the prize"]);
		contest
			.page("/issues/prize")
			.await
			.xpect_contains(r#"For <a href="/actors/sam">Sam</a> to review"#);
		// their yes given, anybody may take it
		let given = plan("reviewed_by = [\"actors/sam.md\"]");
		let mut contest = Contest::serve(&[("issues/prize.md", &given)]).await;
		contest
			.cards("/actors/sam")
			.await
			.xpect_eq(vec!["Gather the entries"]);
		contest
			.page("/issues/prize")
			.await
			.xpect_contains(r#"Reviewed by <a href="/actors/sam">Sam</a>"#)
			.xpect_contains("Anybody able may take it");
	}

	#[beet_core::test]
	async fn says_where_its_folder_holds_nothing() {
		let mut contest = Contest::serve(&[(
			"templates/Layout.bsx",
			r#"<html><body><slot/><IssueBoard folder="work"/></body></html>"#,
		)])
		.await;
		contest
			.page("/issues")
			.await
			.xpect_contains("No document is beneath `work`");
	}

	#[beet_core::test]
	async fn a_card_opens_the_work_inside_it() {
		let mut contest = Contest::serve(&[]).await;
		contest.cards("/issues").await.xpect_eq(vec![
			"Hire a kitchen",
			"Gather the entries",
			"Judge the entries",
		]);
		contest
			.page("/issues")
			.await
			.xpect_contains(r#"href="/issues/judging""#)
			.xpect_contains(r#"href="/issues/kitchen""#);
		contest
			.cards("/issues/judging")
			.await
			.xpect_eq(vec!["Taste each one"]);
	}

	#[beet_core::test]
	async fn its_address_chooses_what_it_shows() {
		let mut contest = Contest::serve(&[]).await;
		contest
			.cards("/issues?state=ready&state=assigned&assignee=actors/sam")
			.await
			.xpect_eq(vec!["Gather the entries"]);
		contest.cards("/issues?group=parent").await.xpect_eq(vec![
			"Gather the entries",
			"Hire a kitchen",
			"Taste each one",
		]);
		contest
			.page("/issues?state=done&group=assignee")
			.await
			.xpect_contains("No issue is any of these");
		// each choice keeps the others, and what is not the board's
		let links = links(&contest.page("/issues?state=ready&lang=en").await);
		for link in [
			"/issues?lang=en",
			"/issues?state=ready&state=done&lang=en",
			"/issues?state=ready&lang=en&assignee=actors/sam",
			"/issues?state=ready&lang=en&group=assignee",
		] {
			links.contains(&link.to_string()).xpect_true();
		}
	}

	/// A mistyped link never passes for a full board, and leads back to one.
	#[beet_core::test]
	async fn names_a_choice_it_does_not_know() {
		let mut contest = Contest::serve(&[]).await;
		for (url, named) in [
			(
				"/issues?state=blokced",
				"`?state=blokced`: `blokced` is no state, expected one of",
			),
			(
				"/issues?assignee=actors/bo",
				"`?assignee`: `actors/bo` is no actor",
			),
		] {
			contest.cards(url).await.is_empty().xpect_true();
			contest
				.page(url)
				.await
				.xpect_contains(named)
				.xpect_contains(r#"<a href="/issues">Show the whole board"#);
		}
	}

	#[beet_core::test]
	async fn no_link_it_draws_changes_a_file() {
		let mut contest = Contest::serve(&[]).await;
		let before = contest.files().await;
		// from one board outward, far enough to follow each kind of choice made
		// over another
		let mut found = vec!["/issues".to_string()];
		let mut next = 0;
		while next < found.len().min(100) {
			for link in links(&contest.page(&found[next]).await) {
				if !found.contains(&link) {
					found.push(link);
				}
			}
			next += 1;
		}
		next.xpect_eq(100);
		contest.files().await.xpect_eq(before);
	}

	#[beet_core::test]
	async fn an_edit_shows_on_a_refresh() {
		let mut contest = Contest::serve(&[]).await;
		contest
			.cards("/issues?state=ready")
			.await
			.xpect_eq(vec!["Hire a kitchen"]);
		contest
			.store
			.insert(
				&fwd_path!("issues/entries.md"),
				"+++\ntitle = \"Gather twelve entries\"\n[Issue]\noutcome = \"completed\"\n+++\n",
			)
			.await
			.unwrap();
		// what a watched folder does as a file in it changes
		let root = contest.root;
		contest
			.world
			.run_async_local_then(async move |world| {
				LinkedPackage::reload(&world, root, true).await
			})
			.await
			.unwrap();
		contest
			.cards("/issues?state=done")
			.await
			.xpect_eq(vec!["Gather twelve entries"]);
		contest
			.page("/issues/judging")
			.await
			.xpect_contains("Taste each one")
			.xnot()
			.xpect_contains("Gather the entries");
	}

	/// The topmost issue is on no board, so its own says what is wrong with
	/// it.
	#[beet_core::test]
	async fn shows_a_mistake_in_the_topmost_issue() {
		let mut contest = Contest::serve(&[(
			"issues/index.md",
			"+++\ntitle = \"The contest\"\n[Issue]\nawaits_issues = [\"./kitchen.md\"]\n+++\n",
		)])
		.await;
		contest.cards("/issues").await[0].xpect_eq("The contest");
	}

	#[beet_core::test]
	async fn each_column_says_how_many_it_holds() {
		let html = Contest::serve(&[]).await.page("/issues").await;
		html.xpect_contains("To do (1)")
			.xpect_contains("Doing (1)")
			.xpect_contains("Needs attention (1)")
			.xpect_contains("Done (0)");
	}
}
