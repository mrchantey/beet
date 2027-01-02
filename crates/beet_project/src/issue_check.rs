//! The check of a package's issues, by which `beet check` names each mistake
//! in them.
use crate::prelude::*;
use beet_scene::prelude::*;
use std::collections::BTreeSet;

/// A folder of this name holds a project whatever its own page declares, so
/// one whose top is mistyped is still checked.
const ISSUES_FOLDER: &str = "issues";

/// Every mistake in the issues of `package`, each naming its file, none where
/// it holds no issue. A document that failed to compile is left out, and an
/// issue naming one, since the package's own warnings say so.
pub(crate) fn check_issues(package: &LoadedPackage) -> Vec<String> {
	let Projects { folders, strays } = Projects::find(package.files());
	folders
		.iter()
		.flat_map(|folder| {
			ProjectIssues::read(package, folder)
				.tree
				.iter()
				.flat_map(|issue| {
					issue
						.faults()
						.iter()
						.filter(|fault| !fault.is_compile_failure())
						.map(move |fault| format!("{} {fault}", issue.path()))
				})
				.collect::<Vec<_>>()
		})
		.chain(
			strays
				.into_iter()
				.map(|(path, fault)| format!("{path} {fault}")),
		)
		.collect()
}

/// Where the issues of a package are.
#[derive(Debug, Default)]
struct Projects {
	/// The top folder of each project, none beneath another.
	folders: BTreeSet<FwdPath>,
	/// Each issue in no project, and what is wrong with it. The files beside
	/// it are left alone, as one issue does not make a folder a project.
	strays: Vec<(FwdPath, IssueFault)>,
}

impl Projects {
	fn find(files: &FileIndex) -> Self {
		let issues = files
			.scenes()
			.filter(|(_, scene)| scene.meta.contains_key(Issue::DEF.as_str()))
			.map(|(path, _)| path)
			.collect::<Vec<_>>();
		// the folders an issue is the page of
		let held = issues
			.iter()
			.filter(|path| path.file_stem() == Some("index"))
			.filter_map(|path| path.parent())
			.collect::<BTreeSet<_>>();
		let mut projects = Self::default();
		for path in issues {
			let folder = path.parent().unwrap_or_default();
			let top = core::iter::successors(Some(folder.clone()), |folder| {
				folder.parent()
			})
			.filter(|folder| {
				folder.file_name() == Some(ISSUES_FOLDER)
					|| held.contains(folder)
			})
			.last();
			match top {
				Some(top) => {
					projects.folders.insert(top);
				}
				None => {
					projects
						.strays
						.push((path.clone(), Self::no_parent(files, folder)));
				}
			}
		}
		projects
	}

	/// What is wrong with an issue in `folder`, which is in no project.
	fn no_parent(files: &FileIndex, folder: FwdPath) -> IssueFault {
		let index = files
			.scenes()
			.map(|(path, _)| path)
			.find(|path| {
				path.file_stem() == Some("index")
					&& path.parent().unwrap_or_default() == folder
			})
			.cloned();
		match index {
			Some(index) => IssueFault::ParentNoIssue { index },
			None => IssueFault::NoParent { folder },
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use beet_net::prelude::*;
	use beet_router::prelude::*;

	const ISSUE: &str = "+++\n[Issue]\n+++\n";

	/// The page of an issue declaring `fields`.
	fn issue(fields: &str) -> String {
		format!("+++\n[Issue]\n{fields}\n+++\n")
	}

	/// Each error `beet check` reports of a package of `files`.
	async fn errors(files: &[(&str, &str)]) -> Vec<(DiagnosticKind, String)> {
		let store = BlobStore::temp();
		for (path, text) in [("main.bsx", "<Router/>")].iter().chain(files) {
			store
				.insert(&FwdPath::new(path).unwrap(), text.to_string())
				.await
				.unwrap();
		}
		let mut world = (AsyncPlugin, RouterPlugin, ProjectPlugin).into_world();
		let root = entry_build::load_entry_owned(
			&mut world,
			ResolvedEntry::source(store, fwd_path!("main.bsx")),
		)
		.await
		.unwrap();
		world
			.run_async_then(async move |world| {
				CheckReport::check_routes(&world, root).await
			})
			.await
			.unwrap()
			.diagnostics
			.into_iter()
			.filter(Diagnostic::is_error)
			.map(|diagnostic| (diagnostic.kind, diagnostic.message))
			.collect()
	}

	/// What the tree's own check says of `files`, beneath a sound top, where
	/// nothing else is wrong with them.
	async fn mistakes(files: &[(&str, &str)]) -> Vec<String> {
		let files = [("issues/index.md", ISSUE)]
			.iter()
			.chain(files)
			.copied()
			.collect::<Vec<_>>();
		errors(&files)
			.await
			.into_iter()
			.map(|(kind, message)| {
				kind.xpect_eq(DiagnosticKind::PackageCheck);
				message
			})
			.collect()
	}

	/// The one thing wrong with `files`, beneath a sound top, which their
	/// compile refuses and the tree does not repeat.
	async fn refusal(files: &[(&str, &str)]) -> String {
		let files = [("issues/index.md", ISSUE)]
			.iter()
			.chain(files)
			.copied()
			.collect::<Vec<_>>();
		let mut errors = errors(&files).await;
		errors.len().xpect_eq(1);
		let (kind, message) = errors.remove(0);
		kind.xpect_eq(DiagnosticKind::FailedDocument);
		message
	}

	/// REGRESSION: a wait naming no file was said at line 1, a misspelled key at
	/// the block's first, and a header left open was an issue declaring none.
	#[beet_core::test]
	async fn a_mistake_is_said_where_it_is() {
		refusal(&[(
			"issues/entries.md",
			"+++\ntitle = \"Entries\"\n\n[Issue]\nwaits = [\n  \"./index.md\",\n  \"./gone.md\",\n]\n+++\n\nDone.",
		)])
		.await
		.xpect_contains(
			"issues/entries.md:7:3: `Issue`: `./gone.md` names no file",
		);
		refusal(&[(
			"issues/entries.md",
			"+++\ntitle = \"Entries\"\n\n[Issue]\nasignee = \"ada.md\"\n+++\n\nDone.",
		)])
		.await
		.xpect_contains(
			"issues/entries.md:5:1: `Issue` has no field `asignee`",
		);
		mistakes(&[(
			"issues/entries.md",
			"+++\ntitle = \"Entries\"\n\n[Issue]\n\nDone.",
		)])
		.await
		.xpect_eq(vec![
			"issues/entries.md declares no `[Issue]`, or declares one in a header with no closing `+++`".to_string(),
		]);
	}

	#[beet_core::test]
	async fn a_sound_project_passes() {
		mistakes(&[
			("actors/ada.md", "+++\n[Actor]\nkind = \"person\"\n+++\n"),
			(
				"issues/entries.md",
				&issue("assignee = \"actors/ada.md\"\noutcome = \"completed\""),
			),
			(
				"issues/judging/index.md",
				&issue("waits = [\"../entries.md\"]"),
			),
			("issues/judging/taste.md", ISSUE),
			// and what is beside the issues is anything at all
			("notes.md", "Chat."),
		])
		.await
		.xpect_empty();
	}

	/// Nor is a folder that happens to be named as a project's.
	#[beet_core::test]
	async fn a_package_with_no_issues_is_not_checked() {
		errors(&[("notes.md", "Chat."), ("issues/first.md", "Of the paper.")])
			.await
			.xpect_empty();
	}

	#[beet_core::test]
	async fn refuses_a_missing_path() {
		refusal(&[("issues/judging.md", &issue("waits = [\"./entries.md\"]"))])
			.await
			.as_str()
			.xpect_contains("issues/judging.md")
			.xpect_contains("entries.md");
	}

	/// Which takes two files at one route, a mistake of theirs besides.
	#[beet_core::test]
	async fn refuses_an_ambiguous_path() {
		let errors = errors(&[
			("issues/index.md", ISSUE),
			("issues/entries.md", ISSUE),
			("issues/entries.bsx", "<p/>"),
			("issues/judging.md", &issue("waits = [\"./entries\"]")),
		])
		.await;
		let (refused, claims) =
			errors.into_iter().partition::<Vec<_>, _>(|(kind, _)| {
				*kind == DiagnosticKind::FailedDocument
			});
		refused.len().xpect_eq(1);
		refused[0]
			.1
			.as_str()
			.xpect_contains("issues/judging.md")
			.xpect_contains("ambiguous");
		claims
			.into_iter()
			.map(|(_, message)| message)
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				"issues/entries.bsx claims the route `issues/entries`, as issues/entries.md does".to_string(),
				"issues/entries.md claims the route `issues/entries`, as issues/entries.bsx does".to_string(),
			]);
	}

	#[beet_core::test]
	async fn refuses_an_unknown_field() {
		refusal(&[("issues/judging.md", &issue("asignee = \"ada\""))])
			.await
			.as_str()
			.xpect_contains("issues/judging.md")
			.xpect_contains("asignee");
	}

	#[beet_core::test]
	async fn refuses_a_circle_of_waits() {
		mistakes(&[
			("issues/entries.md", &issue("waits = [\"./judging.md\"]")),
			("issues/judging.md", &issue("waits = [\"./entries.md\"]")),
		])
		.await
		.xpect_eq(vec![
			"issues/entries.md waits on issues/judging.md, which waits back on it through issues/judging.md".to_string(),
			"issues/judging.md waits on issues/entries.md, which waits back on it through issues/entries.md".to_string(),
		]);
	}

	#[beet_core::test]
	async fn refuses_a_wait_above_or_beneath() {
		mistakes(&[
			("issues/judging/index.md", &issue("waits = [\"./taste.md\"]")),
			("issues/judging/taste.md", ISSUE),
			("issues/prize/index.md", ISSUE),
			("issues/prize/cup.md", &issue("waits = [\"./index.md\"]")),
		])
		.await
		.xpect_eq(vec![
			"issues/judging/index.md waits on issues/judging/taste.md, which is beneath it and so waits too".to_string(),
			"issues/prize/cup.md waits on issues/prize/index.md, which it is beneath".to_string(),
		]);
	}

	#[beet_core::test]
	async fn refuses_two_files_at_one_route() {
		mistakes(&[
			("issues/judging.md", ISSUE),
			("issues/judging/index.md", ISSUE),
		])
		.await
		.xpect_eq(vec![
			"issues/judging.md claims the route `issues/judging`, as issues/judging/index.md does".to_string(),
			"issues/judging/index.md claims the route `issues/judging`, as issues/judging.md does".to_string(),
		]);
	}

	#[beet_core::test]
	async fn refuses_a_folder_with_no_issue() {
		mistakes(&[("issues/judging/taste.md", ISSUE)])
			.await
			.xpect_eq(vec![
				"issues/judging/taste.md has no parent, its folder holding no `issues/judging/index.md`".to_string(),
			]);
	}

	#[beet_core::test]
	async fn refuses_a_file_that_is_no_issue() {
		mistakes(&[
			("issues/chat.md", "Chat."),
			("issues/mistyped.md", "+++\n[Isue]\n+++\n"),
		])
		.await
		.xpect_eq(vec![
			"issues/chat.md declares no `[Issue]`, or declares one in a header with no closing `+++`".to_string(),
			"issues/mistyped.md declares no `[Issue]`, or declares one in a header with no closing `+++`".to_string(),
		]);
	}

	#[beet_core::test]
	async fn refuses_an_ended_issue_over_an_open_one() {
		mistakes(&[
			("issues/judging/index.md", &issue("outcome = \"completed\"")),
			("issues/judging/taste.md", ISSUE),
		])
		.await
		.xpect_eq(vec![
			"issues/judging/index.md is completed while issues/judging/taste.md beneath it is open".to_string(),
		]);
	}

	#[beet_core::test]
	async fn refuses_an_assignee_who_is_no_actor() {
		mistakes(&[
			("notes.md", "Chat."),
			("issues/judging.md", &issue("assignee = \"notes.md\"")),
		])
		.await
		.xpect_eq(vec![
			"issues/judging.md `assignee` names notes.md, which is no actor"
				.to_string(),
		]);
	}

	/// However many issues name it.
	#[beet_core::test]
	async fn a_failed_actor_is_reported_once() {
		refusal(&[
			("actors/ada.md", "+++\n[Actor]\nkin = \"person\"\n+++\n"),
			("issues/entries.md", &issue("assignee = \"actors/ada.md\"")),
			("issues/judging.md", &issue("assignee = \"actors/ada.md\"")),
		])
		.await
		.xpect_contains("actors/ada.md");
	}

	/// The name of its folder says a project is there where its own page,
	/// mistyped, does not.
	#[beet_core::test]
	async fn a_mistyped_top_is_found() {
		errors(&[
			("issues/index.md", "+++\n[Isue]\n+++\n"),
			("issues/judging/index.md", ISSUE),
		])
		.await
		.xpect_eq(vec![(
			DiagnosticKind::PackageCheck,
			"issues/index.md declares no `[Issue]`, or declares one in a header with no closing `+++`".to_string(),
		)]);
	}

	/// A project may be in any folder, and a page beside it is no part of it.
	#[beet_core::test]
	async fn finds_a_project_in_any_folder() {
		errors(&[
			("routes/index.md", "Welcome."),
			("routes/contest/index.md", ISSUE),
			("routes/contest/chat.md", "Chat."),
			("routes/contest/judging/index.md", ISSUE),
			("routes/contest/judging/taste.md", ISSUE),
		])
		.await
		.xpect_eq(vec![(
			DiagnosticKind::PackageCheck,
			"routes/contest/chat.md declares no `[Issue]`, or declares one in a header with no closing `+++`".to_string(),
		)]);
	}

	/// An issue in no project is the one mistake, not every page beside it.
	#[beet_core::test]
	async fn an_issue_in_no_project_has_no_parent() {
		errors(&[
			("todo.md", ISSUE),
			("notes.md", "Chat."),
			("routes/index.md", "Welcome."),
			("routes/about.md", "Us."),
			("routes/mend.md", ISSUE),
		])
		.await
		.into_iter()
		.map(|(_, message)| message)
		.collect::<Vec<_>>()
		.xpect_eq(vec![
			"routes/mend.md has no parent, routes/index.md declaring no `[Issue]`".to_string(),
			"todo.md has no parent, its folder holding no `index.md`"
				.to_string(),
		]);
	}
}
