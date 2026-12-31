//! [`IssueFault`]: what is wrong with one issue.
use crate::prelude::*;

/// One mistake in an issue's file, or in where it sits in the
/// [tree](IssueTree), each read after the issue's path, ie `issues/judging.md
/// waits on itself`. An issue with any is [`IssueState::Broken`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum IssueFault {
	/// Its document failed to compile, ie its frontmatter names an unknown
	/// field, so what is read of it is its last version that did, or nothing.
	#[error("does not compile: {reason}")]
	NotCompiled {
		/// What refused it.
		reason: SmolStr,
	},
	/// What the package record holds of it does not read, ie another version
	/// of beet wrote it.
	#[error("does not read: {reason}")]
	Unread {
		/// What refused it.
		reason: SmolStr,
	},
	/// It is no issue, though every document in the tree is one.
	#[error("declares no `[Issue]`")]
	NoIssue,
	/// A document it names as an actor is none.
	#[error("`{field}` names {actor}, which is no actor")]
	NoActor {
		/// The field holding it.
		field: &'static str,
		/// The document named.
		actor: FwdPath,
	},
	/// A document it names as an actor failed to compile, so whether it is one
	/// is not known.
	#[error("`{field}` names {actor}, which does not compile")]
	ActorNotCompiled {
		/// The field holding it.
		field: &'static str,
		/// The document named.
		actor: FwdPath,
	},
	/// Other files are served at the same place, ie `judging.md` beside
	/// `judging/index.md`.
	#[error("claims the route `{route}`, as {} does", paths_text(.others))]
	SharedRoute {
		/// The place they claim.
		route: FwdPath,
		/// The other files.
		others: Vec<FwdPath>,
	},
	/// Its folder has no issue of its own to be its parent.
	#[error("has no parent, its folder holding no `{}`", folder_index(.folder))]
	NoParent {
		/// The folder.
		folder: FwdPath,
	},
	/// The page of its folder is no issue, so it has no parent.
	#[error("has no parent, {index} declaring no `[Issue]`")]
	ParentNoIssue {
		/// The folder's page.
		index: FwdPath,
	},
	/// A path climbs out of the package.
	#[error("`{field}` names `{reference}`, which climbs out of the project")]
	OutsidePackage {
		/// The field holding it.
		field: &'static str,
		/// The path as written.
		reference: DocPath,
	},
	/// A path names no issue.
	#[error(
		"`{field}` names `{reference}`, and there is no issue {named}{}",
		.moved.as_ref().map(|moved| format!(", though {moved} is there")).unwrap_or_default()
	)]
	NoSuchIssue {
		/// The field holding it.
		field: &'static str,
		/// The path as written.
		reference: DocPath,
		/// The path it comes to.
		named: FwdPath,
		/// The issue now at that place, ie `judging/index.md` for a
		/// `judging.md` given its first child.
		moved: Option<FwdPath>,
	},
	/// A path with no extension names more than one issue.
	#[error(
		"`{field}` names `{reference}`, which is ambiguous between {}",
		paths_text(.found)
	)]
	AmbiguousPath {
		/// The field holding it.
		field: &'static str,
		/// The path as written.
		reference: DocPath,
		/// The issues it names.
		found: Vec<FwdPath>,
	},
	/// It waits on itself.
	#[error("waits on itself")]
	WaitsOnItself,
	/// It waits on an issue it is beneath, which is done only after it.
	#[error("waits on {wait}, which it is beneath")]
	WaitsAbove {
		/// The issue above it.
		wait: FwdPath,
	},
	/// It waits on an issue beneath it, which waits as it does.
	#[error("waits on {wait}, which is beneath it and so waits too")]
	WaitsBeneath {
		/// The issue beneath it.
		wait: FwdPath,
	},
	/// It waits on an issue that cannot be done before this one starts.
	#[error(
		"waits on {wait}, which waits back on it through {}",
		paths_text(.through)
	)]
	WaitsInCircle {
		/// The issue it waits on.
		wait: FwdPath,
		/// The issues whose waits lead back, in order.
		through: Vec<FwdPath>,
	},
	/// It awaits the review of an actor who gave it.
	#[error(
		"names {reviewer} in both `awaits_review` and `reviewed_by`, and a review given is in `reviewed_by` alone"
	)]
	ReviewedAndAwaited {
		/// The actor.
		reviewer: FwdPath,
	},
	/// It was completed without a yes it asked for.
	#[error("is completed while it awaits the review of {reviewer}")]
	CompletedUnreviewed {
		/// The actor whose review it awaits.
		reviewer: FwdPath,
	},
	/// It ended while an issue beneath it is open.
	#[error("is {outcome} while {child} beneath it is open")]
	EndedOverOpen {
		/// How it ended.
		outcome: IssueOutcome,
		/// The open issue.
		child: FwdPath,
	},
	/// The issues that took over lead back to it.
	#[error("is superseded by itself{}", through_text(.through))]
	SupersededByItself {
		/// Those between, in order.
		through: Vec<FwdPath>,
	},
}

impl IssueFault {
	/// Whether it only repeats that a document failed to compile, which the
	/// package's own warnings say already.
	pub fn is_compile_failure(&self) -> bool {
		matches!(
			self,
			Self::NotCompiled { .. } | Self::ActorNotCompiled { .. }
		)
	}
}

/// The paths as a phrase, ie `one.md and two.md`.
fn paths_text(paths: &[FwdPath]) -> String {
	paths
		.iter()
		.map(|path| path.as_str())
		.collect::<Vec<_>>()
		.join(" and ")
}

/// The issues between two of a circle, nothing where there are none.
fn through_text(through: &[FwdPath]) -> String {
	match through.is_empty() {
		true => default(),
		false => format!(", through {}", paths_text(through)),
	}
}

/// The file that would be the issue of `folder`.
fn folder_index(folder: &FwdPath) -> FwdPath {
	folder.join(&fwd_path!("index.md"))
}
