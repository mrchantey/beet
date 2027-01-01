//! [`BoardView`]: what a person chose to see of a board, kept in its page's
//! address, and the [`BoardColumn`]s it shows of an [`IssueTree`].
use crate::prelude::*;
use std::collections::BTreeMap;

/// What a board shows, read from its page's address and written back to the
/// links that change it, so a view can be linked and none changes a file.
///
/// | In the address | Chooses | Where it is left out |
/// | --- | --- | --- |
/// | `state=blocked&state=to-verify` | the states shown, any of them | every state |
/// | `assignee=actors/pete` | whose issues are shown, any of them, those they are to review among them, `nobody` being those nobody holds | everybody's |
/// | `group=state` | what a column is: `state`, `assignee` or `parent` | `state` |
/// | `show=leaves` | the leaves beneath the issue, however deep, in place of its own children | `children` |
///
/// Different filters narrow together. Its spellings are registered by the
/// [`ProjectPlugin`].
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_project::prelude::*;
/// # App::new().add_plugins(ProjectPlugin);
/// let address = RequestParams::parse_query("state=ready&lang=en");
/// BoardView::read(&address)
/// 	.unwrap()
/// 	.toggle_state(IssueState::ToVerify)
/// 	.write(&address)
/// 	.to_query()
/// 	.xpect_eq("state=ready&state=to-verify&lang=en");
/// ```
#[derive(Debug, Default, Clone, PartialEq, Eq, Get, Reflect)]
pub struct BoardView {
	/// The states shown, every one where empty.
	state: Vec<IssueState>,
	/// The actors whose issues are shown, everybody's where empty: each by
	/// its document, the extension written or not, or [`NOBODY`](Self::NOBODY).
	assignee: Vec<FwdPath>,
	/// What a column is, where the address says.
	#[get(skip)]
	group: Option<BoardGroup>,
	/// Which issues are shown, where the address says.
	#[get(skip)]
	show: Option<BoardShow>,
}

/// What each column of a board holds the issues of.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Reflect)]
pub enum BoardGroup {
	/// A few states, see [`StateColumn`].
	#[default]
	State,
	/// One actor, or nobody.
	Assignee,
	/// One issue, those directly beneath it. It shows
	/// [leaves](BoardShow::Leaves), since an issue's own children all have one
	/// parent.
	Parent,
}

/// Which of the issues beneath a board's own it shows.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Reflect)]
pub enum BoardShow {
	/// Those directly beneath it.
	#[default]
	Children,
	/// Those with no children of their own, however deep.
	Leaves,
}

/// One column of a board. How many cards it holds is how many `issues`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardColumn<'a> {
	/// What it holds the issues of.
	pub key: BoardColumnKey<'a>,
	/// Its heading.
	pub title: SmolStr,
	/// Its cards, in order.
	pub issues: Vec<IssueNode<'a>>,
}

/// What one [`BoardColumn`] holds the issues of, by the board's
/// [`BoardGroup`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoardColumnKey<'a> {
	/// Those in any of a few states.
	State(StateColumn),
	/// Those of the actor whose document this is, `None` for nobody's.
	Assignee(Option<FwdPath>),
	/// Those directly beneath an issue.
	Parent(IssueNode<'a>),
}

/// A column of a board grouped by state, always shown, empty or not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StateColumn {
	/// Not started.
	ToDo,
	/// Somebody is on it.
	Doing,
	/// Somebody has to do something before it can go on.
	NeedsAttention,
	/// Ended.
	Done,
}

impl StateColumn {
	/// Every column, in order.
	pub const ALL: [Self; 4] =
		[Self::ToDo, Self::Doing, Self::NeedsAttention, Self::Done];

	/// The states it holds, in the order it shows them.
	pub fn states(self) -> &'static [IssueState] {
		match self {
			Self::ToDo => &[IssueState::Ready, IssueState::Draft],
			Self::Doing => &[IssueState::InProgress, IssueState::Assigned],
			Self::NeedsAttention => &[
				IssueState::Broken,
				IssueState::ToReview,
				IssueState::ToVerify,
				IssueState::Blocked,
			],
			Self::Done => &[IssueState::Done],
		}
	}

	/// Every column holding those of `issues` in its states, by its order of
	/// states and then theirs.
	pub fn group<'a>(
		issues: impl IntoIterator<Item = IssueNode<'a>>,
	) -> Vec<BoardColumn<'a>> {
		let issues = issues
			.into_iter()
			.map(|issue| (issue.state(), issue))
			.collect::<Vec<_>>();
		Self::ALL
			.into_iter()
			.map(|column| BoardColumn {
				key: BoardColumnKey::State(column),
				title: column.to_string().into(),
				issues: column
					.states()
					.iter()
					.flat_map(|state| {
						issues.iter().filter(move |(held, _)| held == state)
					})
					.map(|(_, issue)| *issue)
					.collect(),
			})
			.collect()
	}
}

impl core::fmt::Display for StateColumn {
	fn fmt(&self, fmt: &mut core::fmt::Formatter) -> core::fmt::Result {
		fmt.write_str(match self {
			Self::ToDo => "To do",
			Self::Doing => "Doing",
			Self::NeedsAttention => "Needs attention",
			Self::Done => "Done",
		})
	}
}

impl BoardView {
	/// The `assignee` standing for the issues nobody holds.
	pub const NOBODY: &'static str = "nobody";

	/// What an address chooses.
	const CHOICES: [&'static str; 4] = ["state", "assignee", "group", "show"];

	/// The view an address asks for, any param not a board's left alone.
	///
	/// ## Errors
	///
	/// Errors with a [`ParamError`] naming each value that is none of its
	/// param's, or each param that is none of a board's and close to one, ie
	/// `sate=ready`, which would otherwise pass for a full board.
	pub fn read(params: &RequestParams) -> Result<Self> {
		let misspelled = params
			.keys()
			.into_iter()
			.filter_map(|key| {
				let near = Self::misspells(key)?;
				ParamIssue::new(key, ParamProblem::Invalid {
					reason: format!(
						"a board has no such choice, did you mean `{near}`?"
					),
				})
				.xsome()
			})
			.collect::<Vec<_>>();
		match ParamError::from_issues(misspelled) {
			Some(err) => Err(err.into()),
			None => params.parse(),
		}
	}

	/// The choice `key` misspells, `None` for a choice itself and for another
	/// param, ie the `utm_source` of a link shared elsewhere.
	fn misspells(key: &str) -> Option<&'static str> {
		match Self::CHOICES.contains(&key) {
			true => None,
			false => str_ext::closest(key, Self::CHOICES),
		}
	}

	/// `params` with this view in place of the one they ask for, each choice
	/// written where it stood and every other param kept, ie for a link to the
	/// same page, but for one misspelling a choice. A choice that is what leaving it out means is left out.
	pub fn write(&self, params: &RequestParams) -> RequestParams {
		let states = self.state.iter().map(|state| state.spelling()).collect();
		let assignees = self
			.assignee
			.iter()
			.map(|assignee| assignee.as_str().into())
			.collect();
		let group = (self.group() != default())
			.then(|| self.group().spelling())
			.into_iter()
			.collect();
		let show = (self.show() != default())
			.then(|| self.show().spelling())
			.into_iter()
			.collect();
		let mut params = params.clone();
		params.retain(|entry| Self::misspells(&entry.key).is_none());
		[
			("state", states),
			("assignee", assignees),
			("group", group),
			("show", show),
		]
		.into_iter()
		.fold(params, |params, (key, values): (_, Vec<SmolStr>)| {
			params.replacing(
				|entry| entry.key == key,
				values
					.into_iter()
					.map(|value| ParamEntry::new(key, ParamInput::Text(value)))
					.collect(),
			)
		})
	}

	/// What a column is.
	pub fn group(&self) -> BoardGroup { self.group.unwrap_or_default() }

	/// Which issues are shown, always the leaves by parent.
	pub fn show(&self) -> BoardShow {
		match self.group() {
			BoardGroup::Parent => BoardShow::Leaves,
			_ => self.show.unwrap_or_default(),
		}
	}

	/// This view with `state` shown where it was not, else no longer chosen.
	pub fn toggle_state(mut self, state: IssueState) -> Self {
		let len = self.state.len();
		self.state.retain(|chosen| *chosen != state);
		if self.state.len() == len {
			self.state.push(state);
		}
		self
	}

	/// This view with the issues of the actor at `assignee`, nobody's for
	/// `None`, shown where they were not, else no longer chosen.
	pub fn toggle_assignee(mut self, assignee: Option<&FwdPath>) -> Self {
		let len = self.assignee.len();
		self.assignee
			.retain(|chosen| !Self::names(chosen, assignee));
		if self.assignee.len() == len {
			self.assignee.push(match assignee {
				Some(assignee) => assignee.clone().with_extension(""),
				None => fwd_path!("nobody"),
			});
		}
		self
	}

	/// This view in columns by `group`. By parent it shows leaves, and goes on
	/// showing them once grouped by something else.
	pub fn with_group(mut self, group: BoardGroup) -> Self {
		self.show = Some(self.show());
		self.group = Some(group);
		self.show = Some(self.show());
		self
	}

	/// This view showing `show`, by state again where it was by parent and no
	/// longer shows leaves.
	pub fn with_show(mut self, show: BoardShow) -> Self {
		if self.group() == BoardGroup::Parent && show != BoardShow::Leaves {
			self.group = None;
		}
		self.show = Some(show);
		self
	}

	/// The columns of the board of `issue`, `actors` holding each actor's name
	/// by its document.
	///
	/// ## Errors
	///
	/// Errors naming each chosen assignee who is no actor.
	pub fn columns<'a>(
		&self,
		issue: IssueNode<'a>,
		actors: &BTreeMap<FwdPath, SmolStr>,
	) -> Result<Vec<BoardColumn<'a>>, ParamError> {
		self.check_assignees(actors)?;
		let shown: Vec<_> = match self.show() {
			BoardShow::Children => issue.children().collect(),
			BoardShow::Leaves => {
				issue.beneath().filter(IssueNode::is_leaf).collect()
			}
		};
		let cards = shown
			.into_iter()
			.map(|issue| Card {
				issue,
				state: issue.state(),
				assignee: issue
					.assignee()
					.map(|assignee| Self::actor(actors, assignee)),
				reviewers: match issue.state() {
					IssueState::ToReview => issue
						.awaits_review()
						.iter()
						.map(|reviewer| Self::actor(actors, reviewer))
						.collect(),
					_ => default(),
				},
			})
			.filter(|card| {
				self.state.is_empty() || self.state.contains(&card.state)
			})
			.filter(|card| {
				self.assignee.is_empty()
					|| self.assignee.iter().any(|chosen| {
						Self::names(chosen, card.assignee.as_ref())
							|| card.reviewers.iter().any(|reviewer| {
								Self::names(chosen, Some(reviewer))
							})
					})
			})
			.collect::<Vec<_>>();
		match self.group() {
			BoardGroup::State => {
				StateColumn::group(cards.iter().map(|card| card.issue))
			}
			BoardGroup::Assignee => Self::by_assignee(cards, actors),
			BoardGroup::Parent => Self::by_parent(issue, &cards),
		}
		.xok()
	}

	/// Refuse each chosen assignee who is none of `actors`.
	fn check_assignees(
		&self,
		actors: &BTreeMap<FwdPath, SmolStr>,
	) -> Result<(), ParamError> {
		self.assignee
			.iter()
			.filter(|chosen| {
				!Self::names(chosen, None)
					&& !actors
						.keys()
						.any(|path| Self::names(chosen, Some(path)))
			})
			.map(|chosen| {
				ParamIssue::new("assignee", ParamProblem::Invalid {
					reason: format!("`{chosen}` is no actor"),
				})
			})
			.collect::<Vec<_>>()
			.xmap(ParamError::from_issues)
			.map_or(Ok(()), Err)
	}

	/// Whether `chosen`, an `assignee` of the address, is the actor at `path`,
	/// or nobody for `None`.
	fn names(chosen: &FwdPath, path: Option<&FwdPath>) -> bool {
		match path {
			Some(path) => {
				chosen == path || *chosen == path.clone().with_extension("")
			}
			None => chosen.as_str() == Self::NOBODY,
		}
	}

	/// The document of the actor `reference` names, its extension written or
	/// not, or `reference` itself where it names none.
	fn actor(
		actors: &BTreeMap<FwdPath, SmolStr>,
		reference: &FwdPath,
	) -> FwdPath {
		actors
			.keys()
			.find(|path| Self::names(reference, Some(path)))
			.unwrap_or(reference)
			.clone()
	}

	/// A column for each assignee holding a card, nobody's first and the rest
	/// by name.
	fn by_assignee<'a>(
		cards: Vec<Card<'a>>,
		actors: &BTreeMap<FwdPath, SmolStr>,
	) -> Vec<BoardColumn<'a>> {
		let mut held = BTreeMap::<Option<FwdPath>, Vec<IssueNode>>::new();
		for card in cards {
			held.entry(card.assignee).or_default().push(card.issue);
		}
		let mut columns = held
			.into_iter()
			.map(|(assignee, issues)| BoardColumn {
				title: match &assignee {
					Some(path) => actors
						.get(path)
						.cloned()
						.unwrap_or_else(|| path.as_str().into()),
					None => "Nobody".into(),
				},
				key: BoardColumnKey::Assignee(assignee),
				issues,
			})
			.collect::<Vec<_>>();
		// stable, so two of one name stay in the order of their documents
		columns.sort_by(|left, right| {
			let is_held = |column: &BoardColumn| {
				column.key != BoardColumnKey::Assignee(None)
			};
			is_held(left).cmp(&is_held(right)).then_with(|| {
				str_ext::natural_cmp(
					&left.title.to_lowercase(),
					&right.title.to_lowercase(),
				)
			})
		});
		columns
	}

	/// A column for each parent of a card, in the order of the tree beneath
	/// `issue`.
	fn by_parent<'a>(
		issue: IssueNode<'a>,
		cards: &[Card<'a>],
	) -> Vec<BoardColumn<'a>> {
		core::iter::once(issue)
			.chain(issue.beneath())
			.map(|parent| BoardColumn {
				key: BoardColumnKey::Parent(parent),
				title: parent.title().into(),
				issues: cards
					.iter()
					.map(|card| card.issue)
					.filter(|card| card.parent() == Some(parent))
					.collect(),
			})
			.filter(|column| !column.issues.is_empty())
			.collect()
	}
}

/// An issue shown, with what it is filtered and grouped by.
struct Card<'a> {
	issue: IssueNode<'a>,
	state: IssueState,
	/// The document of the actor holding it.
	assignee: Option<FwdPath>,
	/// Those of the actors who are to review it.
	reviewers: Vec<FwdPath>,
}

/// One of a few values an address names by its variant in kebab case, ie
/// `to-verify`.
pub(crate) trait AddressValue:
	'static + Send + Sync + Copy + core::fmt::Debug + Reflect
{
	/// Every value.
	const ALL: &'static [Self];
	/// What one is, for a refusal, ie `state`.
	const KIND: &'static str;
	/// How one is written, which also has a param read it as text rather than
	/// as a variant's exact name.
	const HINT: &'static str;

	/// How an address writes it.
	fn spelling(self) -> SmolStr {
		field_name_ext::nearest(&format!("{self:?}"))
			.xmap(|name| field_name_ext::flag(&name))
	}

	/// Reads a value by its spelling or its variant, in any case.
	fn literal_parser() -> LiteralParser {
		LiteralParser::new(|value: &Value| {
			let Value::Str(text) = value else {
				return Ok(None);
			};
			let found = Self::ALL.iter().copied().find(|known| {
				known.spelling().eq_ignore_ascii_case(text)
					|| format!("{known:?}").eq_ignore_ascii_case(text)
			});
			match found {
				Some(found) => Ok(Some(found)),
				None => bevybail!(
					"`{text}` is no {}, expected one of: {}",
					Self::KIND,
					Self::ALL
						.iter()
						.map(|known| known.spelling())
						.collect::<Vec<_>>()
						.join(", ")
				),
			}
		})
		.with_hint(Self::HINT)
	}
}

impl AddressValue for IssueState {
	const ALL: &'static [Self] = &IssueState::ALL;
	const KIND: &'static str = "state";
	const HINT: &'static str = "an issue's state, ie `to-verify`";
}

impl AddressValue for BoardGroup {
	const ALL: &'static [Self] = &[Self::State, Self::Assignee, Self::Parent];
	const KIND: &'static str = "grouping";
	const HINT: &'static str = "`state`, `assignee` or `parent`";
}

impl AddressValue for BoardShow {
	const ALL: &'static [Self] = &[Self::Children, Self::Leaves];
	const KIND: &'static str = "choice of issues";
	const HINT: &'static str = "`children` or `leaves`";
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use std::collections::BTreeMap;

	fn read(query: &str) -> Result<BoardView> {
		ProjectPlugin.into_world();
		BoardView::read(&RequestParams::parse_query(query))
	}

	/// The query `change` makes of `query`.
	fn link(
		query: &str,
		change: impl FnOnce(BoardView) -> BoardView,
	) -> String {
		change(read(query).unwrap())
			.write(&RequestParams::parse_query(query))
			.to_query()
	}

	fn actors() -> BTreeMap<FwdPath, SmolStr> {
		[("bo", "ada"), ("cy", "Cy"), ("di", "Bo")]
			.into_iter()
			.map(|(file, name)| {
				(
					FwdPath::new(format!("actors/{file}.md")).unwrap(),
					name.into(),
				)
			})
			.collect()
	}

	/// An issue in every state, some of them deeper.
	fn tree() -> IssueTree {
		let issue = |assignee: &str, waits: &str, ended: bool| Issue {
			assignee: DocPath::parse(assignee).ok(),
			awaits_issues: DocPath::parse(waits).ok().into_iter().collect(),
			outcome: ended.then_some(IssueOutcome::Completed),
			..default()
		};
		let document = |name: &str, issue| {
			IssueDocument::new(
				FwdPath::new(format!("issues/{name}.md")).unwrap(),
				issue,
			)
		};
		IssueTree::new(&fwd_path!("issues"), [
			document("index", issue("", "", false)),
			document("assigned", issue("actors/bo.md", "", false)),
			document("blocked", issue("actors/cy", "./ready.md", false)),
			IssueDocument::unread(fwd_path!("issues/broken.md"), "bad toml"),
			document("done", issue("actors/bo.md", "", true)),
			document("draft", issue("", "", false)).with_draft(true),
			document("progress/index", issue("actors/di.md", "", false))
				.with_title("In hand"),
			document("progress/one", issue("", "", false)),
			document("progress/two", issue("actors/cy.md", "", true)),
			document("ready", issue("", "", false)),
			document("review", Issue {
				awaits_review: vec![DocPath::parse("actors/cy").unwrap()],
				..issue("actors/bo.md", "", false)
			}),
			document("verify/index", issue("", "", false)),
			document("verify/only", issue("actors/di.md", "", true)),
		])
	}

	/// Each column `query` shows, as `title: issue issue`.
	fn board(query: &str) -> Vec<String> {
		let tree = tree();
		read(query)
			.unwrap()
			.columns(
				tree.get(&fwd_path!("issues/index.md")).unwrap(),
				&actors(),
			)
			.unwrap()
			.into_iter()
			.map(|column| {
				let issues = column
					.issues
					.iter()
					.map(|issue| {
						issue.route().as_str().trim_start_matches("issues/")
					})
					.collect::<Vec<_>>()
					.join(" ");
				format!("{}: {issues}", column.title)
			})
			.collect()
	}

	// -- the address --

	#[beet_core::test]
	fn reads_each_choice() {
		read("").unwrap().xpect_eq(BoardView::default());
		let view = read(
			"state=blocked&lang=en&state=to-verify&assignee=actors/bo\
			 &assignee=nobody&group=assignee&show=leaves",
		)
		.unwrap();
		view.state()
			.to_vec()
			.xpect_eq(vec![IssueState::Blocked, IssueState::ToVerify]);
		view.assignee()
			.to_vec()
			.xpect_eq(vec![fwd_path!("actors/bo"), fwd_path!("nobody")]);
		view.group().xpect_eq(BoardGroup::Assignee);
		view.show().xpect_eq(BoardShow::Leaves);
		// every state is one an address can name
		for state in IssueState::ALL {
			read(&link("", |view| view.toggle_state(state)))
				.unwrap()
				.state()
				.to_vec()
				.xpect_eq(vec![state]);
		}
	}

	#[beet_core::test]
	fn changing_one_choice_keeps_the_rest() {
		let query = "lang=en&state=blocked&assignee=actors/bo&page=2";
		link(query, |view| view).xpect_eq(query);
		link(query, |view| view.toggle_state(IssueState::ToVerify)).xpect_eq(
			"lang=en&state=blocked&state=to-verify&assignee=actors/bo&page=2",
		);
		link(query, |view| view.toggle_state(IssueState::Blocked))
			.xpect_eq("lang=en&assignee=actors/bo&page=2");
		link(query, |view| view.toggle_assignee(None)).xpect_eq(
			"lang=en&state=blocked&assignee=actors/bo&assignee=nobody&page=2",
		);
		link(query, |view| {
			view.toggle_assignee(Some(&fwd_path!("actors/bo.md")))
		})
		.xpect_eq("lang=en&state=blocked&page=2");
		link(query, |view| {
			view.toggle_assignee(Some(&fwd_path!("actors/cy.md")))
		})
		.xpect_contains("assignee=actors/bo&assignee=actors/cy&page=2");
		link(query, |view| view.with_group(BoardGroup::Assignee))
			.xpect_eq(format!("{query}&group=assignee"));
		link(query, |view| view.with_show(BoardShow::Leaves))
			.xpect_eq(format!("{query}&show=leaves"));
	}

	#[beet_core::test]
	fn by_parent_shows_leaves() {
		read("group=parent")
			.unwrap()
			.show()
			.xpect_eq(BoardShow::Leaves);
		link("", |view| view.with_group(BoardGroup::Parent))
			.xpect_eq("group=parent&show=leaves");
		// leaving it keeps what is shown
		link("group=parent", |view| view.with_group(BoardGroup::State))
			.xpect_eq("show=leaves");
		// and children cannot be by parent
		link("group=parent&show=leaves", |view| {
			view.with_show(BoardShow::Children)
		})
		.xpect_eq("");
	}

	#[beet_core::test]
	fn names_each_value_it_does_not_know() {
		for (query, unknown) in [
			("state=blokced", "blokced"),
			("state=needs-attention", "needs-attention"),
			("state=", "``"),
			("group=folder", "folder"),
			("show=all", "all"),
			("assignee=/actors/bo", "/actors/bo"),
		] {
			read(query).unwrap_err().to_string().xpect_contains(unknown);
		}
		// each of several
		read("state=one&state=ready&group=two")
			.unwrap_err()
			.downcast_ref::<ParamError>()
			.unwrap()
			.issues()
			.len()
			.xpect_eq(2);
		// an actor is known only beside the actors
		let tree = tree();
		let error = read("assignee=actors/bo&assignee=actors/zed")
			.unwrap()
			.columns(
				tree.get(&fwd_path!("issues/index.md")).unwrap(),
				&actors(),
			)
			.unwrap_err();
		error.key().xpect_eq("assignee");
		error.to_string().xpect_contains("`actors/zed` is no actor");
	}

	/// One letter out never passes for the whole board, and the way back
	/// leaves it behind. A param of somebody else's is let through.
	#[beet_core::test]
	fn names_a_choice_misspelled() {
		for (query, near) in [
			("sate=ready", "`state`"),
			("asignee=actors/ada", "`assignee`"),
			("shows=leaves", "`show`"),
			("groups=state", "`group`"),
		] {
			read(query)
				.unwrap_err()
				.to_string()
				.xpect_contains("did you mean")
				.xpect_contains(near);
		}
		BoardView::default()
			.write(&RequestParams::parse_query("sate=ready&lang=en"))
			.to_query()
			.xpect_eq("lang=en");
		read("utm_source=post&lang=en&root=main&cols=80&time=1s")
			.unwrap()
			.xpect_eq(BoardView::default());
	}

	// -- the columns --

	#[beet_core::test]
	fn by_state_there_are_always_four() {
		board("").xpect_eq(vec![
			"To do: ready draft".to_string(),
			"Doing: progress assigned".into(),
			"Needs attention: broken review verify blocked".into(),
			"Done: done".into(),
		]);
		board("state=done&show=leaves").xpect_eq(vec![
			"To do: ".to_string(),
			"Doing: ".into(),
			"Needs attention: ".into(),
			"Done: done progress/two verify/only".into(),
		]);
	}

	/// Every state is in one column, so no card is left off a board.
	#[beet_core::test]
	fn each_state_is_in_one_column() {
		for state in IssueState::ALL {
			StateColumn::ALL
				.into_iter()
				.filter(|column| column.states().contains(&state))
				.count()
				.xpect_eq(1);
		}
	}

	#[beet_core::test]
	fn filters_narrow_together() {
		board("group=assignee&state=blocked&state=done&assignee=actors/cy.md")
			.xpect_eq(vec!["Cy: blocked".to_string()]);
		board("group=assignee&state=ready&assignee=actors/cy")
			.xpect_eq(Vec::<String>::new());
		board("group=assignee&state=ready&state=draft&assignee=nobody")
			.xpect_eq(vec!["Nobody: draft ready".to_string()]);
		// what awaits an actor's review is shown with what they hold, and is
		// still in its holder's column
		board("group=assignee&assignee=actors/cy")
			.xpect_eq(vec!["ada: review".to_string(), "Cy: blocked".into()]);
	}

	/// Nobody first, then by name whatever its case, an actor written with and
	/// without the extension being one.
	#[beet_core::test]
	fn by_assignee_only_those_holding_something() {
		board("group=assignee&show=leaves").xpect_eq(vec![
			"Nobody: broken draft progress/one ready".to_string(),
			"ada: assigned done review".into(),
			"Bo: verify/only".into(),
			"Cy: blocked progress/two".into(),
		]);
	}

	#[beet_core::test]
	fn by_parent_in_the_order_of_the_tree() {
		board("group=parent").xpect_eq(vec![
			"issues: assigned blocked broken done draft ready review"
				.to_string(),
			"In hand: progress/one progress/two".into(),
			"issues/verify: verify/only".into(),
		]);
		board("group=parent&state=ready").xpect_eq(vec![
			"issues: ready".to_string(),
			"In hand: progress/one".into(),
		]);
	}
}
