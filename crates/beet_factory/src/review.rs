//! A phase's review: a folder of turns in its plan, the agent's summaries and
//! questions and the operator's replies numbered in order beside its concept
//! diff, ie `plans/started/folders/reviews/4-the-folder-index/1-summary.md`,
//! and [`OpenReviews`], the inbox's list of those awaiting a reply.
use crate::prelude::*;
use beet_router::prelude::*;
use beet_scene::prelude::*;

/// The reviews whose last turn is the agent's, a summary or a question, each
/// linked to its page: the gathered review folder's where a
/// [`RoutesFolder`] serves one, else the turn's own.
///
/// ```bsx
/// <OpenReviews/>
/// ```
///
/// Builds inside a route render, reading [`RequestContext`] for the page it
/// is placed on.
#[template(system)]
pub fn OpenReviews(
	stack: Res<RequestContextStack>,
	linked: LinkedPackageQuery,
	pages: DocumentPages,
	routes: RouteQuery,
) -> Result<impl Bundle> {
	let cx = stack.current()?;
	let linked = linked.get(cx.route())?;
	let awaiting = ReviewTurn::awaiting(
		linked.package().files().scenes().map(|(path, _)| path),
	);
	if awaiting.is_empty() {
		return rsx! { <p>"No summary awaits a reply."</p> }.xok();
	}
	let served = pages.pages(cx.router());
	let (_, tree) = routes.resolve_tree(cx.router())?;
	let items = awaiting
		.iter()
		.map(|turn| {
			let page = served.get(&turn.document).map(|page| page.path.clone());
			// the folder's own page, one page of its turns, where it is served
			let href = page
				.as_ref()
				.and_then(FwdPath::parent)
				.filter(|folder| tree.find(&folder.segments()).is_some())
				.or(page)
				.map(|path| path.with_leading_slash());
			let label = turn.label();
			let kind = turn.kind.as_str();
			let link = match href {
				Some(href) => rsx! { <a href=href>{label}</a> },
				None => rsx! { <span>{label}</span> },
			};
			rsx! { <li>{link}" "{kind}</li> }
		})
		.collect::<Vec<_>>();
	rsx! { <ul>{items}</ul> }.xok()
}

/// One turn of a review, read off its path, ie `<plan>/reviews/<review>/3-summary.md`
/// under a started plan's state folder ([`PlanState::Started`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewTurn {
	/// The turn's document, a path in the package.
	pub document: FwdPath,
	/// The turn's place in its review, from `1`.
	pub number: u32,
	/// Who wrote it, and why.
	pub kind: TurnKind,
}

/// Who wrote a turn of a review, and why, its file name's word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnKind {
	/// The agent's, at a phase's review: `<n>-summary.md`.
	Summary,
	/// The agent's, at a phase's review, as a review written before the word
	/// summary named it: `<n>-stop.md`.
	Stop,
	/// The agent's, mid-phase: `<n>-question.md`.
	Question,
	/// The operator's: `<n>-reply.md`.
	Reply,
}

impl TurnKind {
	/// The word its file name holds, ie `summary`.
	pub fn as_str(&self) -> &'static str {
		match self {
			Self::Summary => "summary",
			Self::Stop => "stop",
			Self::Question => "question",
			Self::Reply => "reply",
		}
	}

	/// The word of a reply being written, no turn until it is submitted.
	pub(crate) const DRAFT: &'static str = "draft";

	/// Whether the agent wrote it, so the next turn is the operator's.
	pub fn is_agents(&self) -> bool {
		matches!(self, Self::Summary | Self::Stop | Self::Question)
	}

	/// The name of a review's file, the turn `number` and its `word`, ie
	/// `3-summary.md`.
	pub(crate) fn file(number: u32, word: &str) -> String {
		format!("{number}-{word}.md")
	}

	/// The number and word of a review's file named `name`, `None` for a file
	/// that is neither a turn nor a draft of one.
	pub(crate) fn split_file(name: &str) -> Option<(u32, &str)> {
		let (number, word) = name.strip_suffix(".md")?.split_once('-')?;
		(number.parse().ok()?, word).xsome()
	}

	/// The kind its file name's `word` names.
	pub fn parse(word: &str) -> Option<Self> {
		match word {
			"summary" => Some(Self::Summary),
			"stop" => Some(Self::Stop),
			"question" => Some(Self::Question),
			"reply" => Some(Self::Reply),
			_ => None,
		}
	}
}

impl ReviewTurn {
	/// The turn `document` is, `None` for a document that is no turn of a
	/// started plan's review.
	pub fn parse(document: &FwdPath) -> Option<Self> {
		Self::review_of(document.parent()?.segments().as_slice())?;
		let (number, word) = TurnKind::split_file(document.file_name()?)?;
		Self {
			document: document.clone(),
			number,
			kind: TurnKind::parse(word)?,
		}
		.xsome()
	}

	/// The plan and the review of a review's folder, by its path's segments,
	/// `None` for any folder but one of a started plan's.
	pub(crate) fn review_of<'a>(
		segments: &[&'a str],
	) -> Option<(&'a str, &'a str)> {
		let [.., "plans", state, plan, "reviews", review] = segments else {
			return None;
		};
		(PlanState::parse(state) == Some(PlanState::Started))
			.then_some((*plan, *review))
	}

	/// The last turn of each review among `documents` that awaits a reply,
	/// in path order.
	pub fn awaiting<'a>(
		documents: impl IntoIterator<Item = &'a FwdPath>,
	) -> Vec<Self> {
		let mut last = BTreeMap::<FwdPath, Self>::new();
		for turn in documents.into_iter().filter_map(Self::parse) {
			let folder = turn.folder();
			if last
				.get(&folder)
				.is_none_or(|held| held.number < turn.number)
			{
				last.insert(folder, turn);
			}
		}
		last.into_values()
			.filter(|turn| turn.kind.is_agents())
			.collect()
	}

	/// The review's folder, ie
	/// `plans/started/folders/reviews/4-the-folder-index`.
	pub fn folder(&self) -> FwdPath {
		self.document.parent().unwrap_or_default()
	}

	/// The review as a reader names it, its plan and review, ie
	/// `folders 4-the-folder-index`, led by any folder holding `plans`.
	pub fn label(&self) -> String {
		let segments = self.document.segments();
		let count = segments.len();
		let repository = segments[..count - 6].join("/");
		let (plan, review) = (segments[count - 4], segments[count - 2]);
		match repository.is_empty() {
			true => format!("{plan} {review}"),
			false => format!("{repository} {plan} {review}"),
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	fn paths(paths: &[&str]) -> Vec<FwdPath> {
		paths
			.iter()
			.map(|path| FwdPath::new(path).unwrap())
			.collect()
	}

	#[beet_core::test]
	fn parses_a_turn() {
		let turn = ReviewTurn::parse(&fwd_path!(
			"plans/started/folders/reviews/4-index/3-summary.md"
		))
		.unwrap();
		turn.number.xpect_eq(3);
		turn.kind.xpect_eq(TurnKind::Summary);
		turn.label().xpect_eq("folders 4-index");
		turn.folder()
			.xpect_eq(fwd_path!("plans/started/folders/reviews/4-index"));
		for path in [
			"plans/started/folders/reviews/4-index/concept-diff.md",
			"plans/started/folders/index.md",
			"plans/completed/folders/reviews/4-index/1-summary.md",
			"plans/started/folders/reviews/4-index/1-summary.txt",
		] {
			ReviewTurn::parse(&FwdPath::new(path).unwrap()).xpect_none();
		}
	}

	/// A review written before the words changed reads as one written after:
	/// a stop as a summary, a plan under `running` as one under `started`.
	#[beet_core::test]
	fn reads_the_old_words_beside_the_new() {
		let old = ReviewTurn::parse(&fwd_path!(
			"plans/running/folders/reviews/4-index/1-stop.md"
		))
		.unwrap();
		old.kind.xpect_eq(TurnKind::Stop);
		old.label().xpect_eq("folders 4-index");
		ReviewTurn::awaiting(&paths(&[
			"plans/running/folders/reviews/4-index/1-stop.md",
			"plans/started/tools/reviews/2-verbs/1-summary.md",
		]))
		.iter()
		.map(ReviewTurn::label)
		.collect::<Vec<_>>()
		.xpect_eq(vec!["folders 4-index".to_string(), "tools 2-verbs".into()]);
	}

	#[beet_core::test]
	fn awaits_the_agents_last_turn() {
		let documents = paths(&[
			// answered
			"plans/started/folders/reviews/4-index/1-summary.md",
			"plans/started/folders/reviews/4-index/2-reply.md",
			// a question after a reply, the tenth turn after the second
			"plans/started/tools/reviews/2-verbs/2-reply.md",
			"plans/started/tools/reviews/2-verbs/10-question.md",
			"plans/started/tools/reviews/2-verbs/concept-diff.md",
			// led by the folder holding the factory
			"factory/plans/started/kiosk/reviews/1-proxy/1-summary.md",
		]);
		ReviewTurn::awaiting(&documents)
			.iter()
			.map(ReviewTurn::label)
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				"factory kiosk 1-proxy".to_string(),
				"tools 2-verbs".into(),
			]);
	}
}
