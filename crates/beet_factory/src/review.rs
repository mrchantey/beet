//! A phase's review: a folder of turns in its plan, the agent's summaries and
//! questions and the operator's replies numbered in order beside its concept
//! diff, ie `plans/started/folders/reviews/4-the-folder-index/1-summary.md`.
use crate::prelude::*;

/// One turn of a review, read off its path, ie `<plan>/reviews/<review>/3-summary.md`
/// under a plan's state folder ([`PlanState`]).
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

	/// Whether the agent wrote it, so the review waits on the operator.
	pub fn awaits_reply(&self) -> bool {
		matches!(self, Self::Summary | Self::Stop | Self::Question)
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
	/// plan's review.
	pub fn parse(document: &FwdPath) -> Option<Self> {
		let segments = document.segments();
		let [.., plans, state, _plan, reviews, _review, _file] =
			segments.as_slice()
		else {
			return None;
		};
		(*plans == "plans"
			&& PlanState::parse(state).is_some()
			&& *reviews == "reviews")
			.then_some(())?;
		(document.extension()? == "md").then_some(())?;
		let (number, word) = document.file_stem()?.split_once('-')?;
		Self {
			document: document.clone(),
			number: number.parse().ok()?,
			kind: TurnKind::parse(word)?,
		}
		.xsome()
	}

	/// The review's folder, ie
	/// `plans/started/folders/reviews/4-the-folder-index`.
	pub fn folder(&self) -> FwdPath {
		self.document.parent().unwrap_or_default()
	}

	/// The review's name, its folder's, ie `4-the-folder-index`.
	pub fn review(&self) -> &str {
		let segments = self.document.segments();
		segments[segments.len() - 2]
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
	}
}
