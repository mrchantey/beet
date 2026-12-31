//! [`ProjectIssues`]: a package's issues and actors, read off its record.
use crate::prelude::*;
use beet_scene::prelude::*;
use std::collections::BTreeMap;

/// A package's issues beneath one folder, and every actor of the package who
/// could hold one.
///
/// Read from what the package record lists of each document, its frontmatter
/// and why it failed to compile, so no scene is fetched. Nothing it finds
/// wrong stops it: a file that is no issue, or whose frontmatter does not
/// read, is a [broken](IssueState::Broken) one in its place in the tree.
///
/// ```no_run
/// # use beet_core::prelude::*;
/// # use beet_project::prelude::*;
/// # use beet_scene::prelude::*;
/// # fn board(linked: &LinkedPackage) {
/// let project = ProjectIssues::read(linked.package(), &fwd_path!("issues"));
/// for issue in project.tree.iter() {
/// 	let holder = project.assignee(issue).map(|actor| &actor.name);
/// 	info!("{}: {}, {holder:?}", issue.title(), issue.state());
/// }
/// # }
/// ```
#[derive(Debug, Default, Clone)]
pub struct ProjectIssues {
	/// The issues, the folder's own at the top.
	pub tree: IssueTree,
	/// Each actor by their document, wherever in the package it is.
	pub actors: BTreeMap<FwdPath, ProjectActor>,
}

/// Somebody who can hold an issue, as their own document describes them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectActor {
	/// The title of their document, its route where it declares none.
	pub name: SmolStr,
	/// The image of their document.
	pub picture: Option<Url>,
}

impl ProjectIssues {
	/// The issues of `package` beneath `folder`.
	pub fn read(package: &LoadedPackage, folder: &FwdPath) -> Self {
		Self::read_files(
			package.files(),
			package.body().try_get::<CompileWarnings>(),
			folder,
		)
	}

	/// The issues of `files` beneath `folder`, `warnings` saying which failed
	/// to compile.
	fn read_files(
		files: &FileIndex,
		warnings: Result<Option<CompileWarnings>>,
		folder: &FwdPath,
	) -> Self {
		let actors = files
			.scenes()
			.filter(|(_, scene)| scene.meta.contains_key(Actor::DEF.as_str()))
			.map(|(path, scene)| (path.clone(), ProjectActor::new(path, scene)))
			.collect::<BTreeMap<_, _>>();
		let failures = Failures::new(warnings);
		let documents = files
			.beneath(folder)
			.map(|(path, _, file)| {
				Self::document(path, file.scene.as_ref(), &failures, &actors)
			})
			.collect::<Vec<_>>();
		Self {
			tree: IssueTree::new(folder, documents),
			actors,
		}
	}

	/// The actor holding `issue`, `None` where nobody does or its assignee is
	/// no actor.
	pub fn assignee(&self, issue: IssueNode) -> Option<&ProjectActor> {
		self.actors.get(issue.assignee()?)
	}

	/// Each actor's name by their document, as [`BoardView::columns`] takes
	/// them.
	pub fn actor_names(&self) -> BTreeMap<FwdPath, SmolStr> {
		self.actors
			.iter()
			.map(|(path, actor)| (path.clone(), actor.name.clone()))
			.collect()
	}

	/// The file at `path` as the tree takes it, `scene` being what its
	/// document compiled to, `None` for one that is no document.
	fn document(
		path: &FwdPath,
		scene: Option<&SceneRef>,
		failures: &Failures,
		actors: &BTreeMap<FwdPath, ProjectActor>,
	) -> IssueDocument {
		let mut document = IssueDocument::empty(path.clone());
		document.faults = failures.of(path);
		let Some(scene) = scene else {
			return document;
		};
		// each component is read whatever is wrong with the other
		match component::<DocMeta>(scene) {
			Ok(Some(meta)) => {
				document.title = meta.title.map(SmolStr::from);
				document.description = meta.description.map(SmolStr::from);
				document.draft = meta.draft;
			}
			Ok(None) => {}
			Err(fault) => document.faults.push(fault),
		}
		match component::<Issue>(scene) {
			Ok(Some(issue)) => {
				let named = |field, references: &[DocPath]| {
					references
						.iter()
						// one climbing out of the package is the tree's to refuse
						.filter_map(|reference| reference.resolve(path).ok())
						.filter(|actor| !actors.contains_key(actor))
						.map(|actor| failures.no_actor(field, actor))
						.collect::<Vec<_>>()
				};
				for faults in [
					named("assignee", issue.assignee.as_slice()),
					named("awaits_review", &issue.awaits_review),
					named("reviewed_by", &issue.reviewed_by),
				] {
					document.faults.extend(faults);
				}
				document.issue = Some(issue);
			}
			Ok(None) => document.faults.extend(failures.unknown()),
			Err(fault) => document.faults.push(fault),
		}
		document
	}
}

impl ProjectActor {
	/// The actor whose document, at `path`, compiled to `scene`. Metadata
	/// that does not read says nothing of them, the actor being one still.
	fn new(path: &FwdPath, scene: &SceneRef) -> Self {
		let meta = component::<DocMeta>(scene)
			.ok()
			.flatten()
			.unwrap_or_default();
		Self {
			name: meta
				.title
				.or_else(|| path.file_title())
				.map(SmolStr::from)
				.unwrap_or_else(|| path.as_str().into()),
			picture: meta.image_url,
		}
	}
}

/// The `T` a document declares, off its entry in the package record, `None`
/// where it declares none.
fn component<T: LexiconDef + serde::de::DeserializeOwned>(
	scene: &SceneRef,
) -> Result<Option<T>, IssueFault> {
	scene
		.meta
		.0
		.get(T::DEF.as_str())
		.map(|value| value.clone().into_registered::<T>())
		.transpose()
		.map_err(|err| IssueFault::Unread {
			reason: format!("`{}`: {err}", T::DEF.type_name()).into(),
		})
}

/// Why each document that failed to compile did.
struct Failures {
	/// Each reason by the document's path.
	reasons: BTreeMap<FwdPath, Vec<SmolStr>>,
	/// Why the record's warnings themselves do not read, so which documents
	/// failed is not known.
	unread: Option<SmolStr>,
}

impl Failures {
	fn new(warnings: Result<Option<CompileWarnings>>) -> Self {
		let (warnings, unread) = match warnings {
			Ok(warnings) => (warnings.unwrap_or_default(), None),
			Err(err) => (default(), Some(err.to_string().into())),
		};
		let mut reasons = BTreeMap::<FwdPath, Vec<SmolStr>>::new();
		for (document, reason) in warnings.failed_documents() {
			reasons
				.entry(document.clone())
				.or_default()
				.push(reason.clone());
		}
		Self { reasons, unread }
	}

	/// What is wrong with the document at `path`.
	fn of(&self, path: &FwdPath) -> Vec<IssueFault> {
		self.reasons
			.get(path)
			.into_iter()
			.flatten()
			.map(|reason| IssueFault::NotCompiled {
				reason: reason.clone(),
			})
			.collect()
	}

	/// What is wrong with `field` naming the document at `actor`, which
	/// declares none: a failed one that never compiled is a page naming the
	/// refusal, which declares nothing.
	fn no_actor(&self, field: &'static str, actor: FwdPath) -> IssueFault {
		match self.reasons.contains_key(&actor) {
			true => IssueFault::ActorNotCompiled { field, actor },
			false => IssueFault::NoActor { field, actor },
		}
	}

	/// What is wrong with a document declaring no issue where which failed is
	/// not known: one that never compiled is a page naming the refusal, which
	/// declares nothing.
	fn unknown(&self) -> Option<IssueFault> {
		self.unread.as_ref().map(|reason| IssueFault::Unread {
			reason: format!(
				"it declares no `[Issue]`, or failed to compile: {reason}"
			)
			.into(),
		})
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use beet_net::prelude::*;

	const ADA: &str = "+++\ntitle = \"Ada Lovelace\"\nimage_url = \"/media/ada.png\"\n[Actor]\nkind = \"person\"\n+++\n";
	const ISSUE: &str = "+++\n[Issue]\n+++\n";

	/// The package `files` compile to, its store with it.
	async fn compile(files: &[(&str, &str)]) -> (LoadedPackage, Pds) {
		let source = BlobStore::temp();
		for (path, text) in
			[("contest/main.bsx", "<main/>")].iter().chain(files)
		{
			source
				.insert(&FwdPath::new(path).unwrap(), text.to_string())
				.await
				.unwrap();
		}
		let world = (ScenePlugin, RecordPlugin, ProjectPlugin).into_world();
		let pds = PackageLoader::local_pds(&source);
		let report = PackageCompiler::new(DocParsers::of(&world), pds.clone())
			.compile(&source, &fwd_path!("contest/main.bsx"))
			.await
			.unwrap();
		let space = pds.package_space("contest").unwrap();
		let package = PackageLoader::new(space.clone())
			.read(&report.package.name, &PackageVariant::Branch(report.branch))
			.await
			.unwrap();
		(package, space)
	}

	async fn read(files: &[(&str, &str)]) -> ProjectIssues {
		ProjectIssues::read(&compile(files).await.0, &fwd_path!("issues"))
	}

	/// Each issue's route, state and faults, in the order of the tree.
	fn states(project: &ProjectIssues) -> Vec<(String, IssueState, String)> {
		project
			.tree
			.iter()
			.map(|issue| {
				(
					issue.route().to_string(),
					issue.state(),
					issue
						.faults()
						.iter()
						.map(ToString::to_string)
						.collect::<Vec<_>>()
						.join("\n"),
				)
			})
			.collect()
	}

	impl ProjectIssues {
		fn named(&self, path: &str) -> IssueNode<'_> {
			self.tree.get(&FwdPath::new(path).unwrap()).unwrap()
		}

		/// What is wrong with the issue at `path`, which is broken.
		fn faults(&self, path: &str) -> String {
			let issue = self.named(path);
			issue.state().xpect_eq(IssueState::Broken);
			issue
				.faults()
				.iter()
				.map(ToString::to_string)
				.collect::<Vec<_>>()
				.join("\n")
		}
	}

	/// The record alone answers, every scene record of the package gone.
	#[beet_core::test]
	async fn reads_a_package_with_no_scene() {
		let (package, space) = compile(&[
			("contest/actors/ada.md", ADA),
			("contest/issues/index.md", "+++\ntitle = \"Contest\"\n[Issue]\n+++\n"),
			(
				"contest/issues/entries.md",
				"+++\ntitle = \"Take entries\"\ndescription = \"By post.\"\n[Issue]\nassignee = \"actors/ada\"\n+++\n",
			),
			(
				"contest/issues/judging.md",
				"+++\n[Issue]\nawaits_issues = [\"./entries.md\"]\n+++\n",
			),
			("contest/issues/later.md", "+++\ndraft = true\n[Issue]\n+++\n"),
			// beneath another folder, so none of these
			("contest/issues-old/index.md", ISSUE),
			("contest/notes.md", "Chat."),
		])
		.await;
		let scenes = package
			.files()
			.scenes()
			.map(|(_, scene)| scene.record.rkey())
			.collect::<Vec<_>>();
		for rkey in &scenes {
			space
				.delete_record(&SceneRecord::COLLECTION, rkey)
				.await
				.unwrap();
			space.get::<SceneRecord>(rkey).await.unwrap().xpect_none();
		}
		let package = PackageLoader::new(space.clone())
			.read(&package.package().name, package.variant())
			.await
			.unwrap();
		let project = ProjectIssues::read(&package, &fwd_path!("issues"));
		states(&project).xpect_eq(vec![
			("issues".into(), IssueState::InProgress, "".into()),
			("issues/entries".into(), IssueState::Assigned, "".into()),
			("issues/judging".into(), IssueState::Blocked, "".into()),
			("issues/later".into(), IssueState::Draft, "".into()),
		]);
		let entries = project.named("issues/entries.md");
		entries.title().xpect_eq("Take entries");
		entries.description().xpect_eq(Some("By post."));
	}

	#[beet_core::test]
	async fn an_assignee_is_an_actor() {
		let project = read(&[
			("contest/actors/ada.md", ADA),
			(
				"contest/actors/bo.md",
				"+++\n[Actor]\nkind = \"agent\"\n+++\n",
			),
			("contest/notes.md", "Chat."),
			("contest/issues/index.md", ISSUE),
			(
				"contest/issues/held.md",
				"+++\n[Issue]\nassignee = \"actors/ada\"\n+++\n",
			),
			(
				"contest/issues/untitled.md",
				"+++\n[Issue]\nassignee = \"../actors/bo.md\"\n+++\n",
			),
			(
				"contest/issues/mistaken.md",
				"+++\n[Issue]\nassignee = \"notes.md\"\n+++\n",
			),
		])
		.await;
		project
			.assignee(project.named("issues/held.md"))
			.xpect_eq(Some(&ProjectActor {
				name: "Ada Lovelace".into(),
				picture: Url::parse("/media/ada.png").ok(),
			}));
		project
			.assignee(project.named("issues/untitled.md"))
			.unwrap()
			.name
			.xpect_eq("Bo");
		project
			.faults("issues/mistaken.md")
			.xpect_eq("`assignee` names notes.md, which is no actor");
		project
			.assignee(project.named("issues/mistaken.md"))
			.xpect_none();
		project.actor_names().len().xpect_eq(2);
	}

	#[beet_core::test]
	async fn a_reviewer_is_an_actor() {
		let project = read(&[
			("contest/actors/ada.md", ADA),
			("contest/notes.md", "Chat."),
			("contest/issues/index.md", ISSUE),
			(
				"contest/issues/asked.md",
				"+++\n[Issue]\nawaits_review = [\"actors/ada\"]\n+++\n",
			),
			(
				"contest/issues/mistaken.md",
				"+++\n[Issue]\nawaits_review = [\"notes.md\"]\nreviewed_by = [\"actors/ada.md\", \"notes.md\"]\n+++\n",
			),
		])
		.await;
		project
			.named("issues/asked.md")
			.awaits_review()
			.xpect_eq([fwd_path!("actors/ada.md")]);
		project
			.faults("issues/mistaken.md")
			.xpect_contains("`awaits_review` names notes.md, which is no actor")
			.xpect_contains("`reviewed_by` names notes.md, which is no actor");
	}

	/// An actor whose own page failed is no mistake of the issue's, so it is
	/// told which page to mend.
	#[beet_core::test]
	async fn an_assignee_that_failed_to_compile_says_so() {
		let project = read(&[
			(
				"contest/actors/ada.md",
				"+++\n[Actor]\nkin = \"person\"\n+++\n",
			),
			("contest/issues/index.md", ISSUE),
			(
				"contest/issues/held.md",
				"+++\n[Issue]\nassignee = \"actors/ada.md\"\n+++\n",
			),
		])
		.await;
		project
			.faults("issues/held.md")
			.xpect_eq("`assignee` names actors/ada.md, which does not compile");
	}

	/// In its place in the tree, what is beneath it and beside it still read.
	#[beet_core::test]
	async fn a_failed_document_is_broken_where_it_is() {
		let project = read(&[
			("contest/issues/index.md", ISSUE),
			(
				"contest/issues/judging/index.md",
				"+++\n[Issue]\nasignee = \"actors/ada.md\"\n+++\n",
			),
			("contest/issues/judging/taste.md", ISSUE),
			("contest/issues/entries.md", ISSUE),
		])
		.await;
		project
			.faults("issues/judging/index.md")
			.xpect_contains("does not compile")
			.xpect_contains("asignee");
		project
			.named("issues/judging/taste.md")
			.state()
			.xpect_eq(IssueState::Blocked);
		project
			.named("issues/entries.md")
			.state()
			.xpect_eq(IssueState::Ready);
	}

	/// A record another version of beet wrote, holding what this one does not
	/// read, breaks the issues it is of and no other.
	#[beet_core::test]
	async fn frontmatter_it_cannot_read_breaks_one_issue() {
		let (package, _) = compile(&[
			("contest/issues/index.md", ISSUE),
			("contest/issues/renamed.md", ISSUE),
			("contest/issues/outcome.md", ISSUE),
			(
				"contest/issues/meta.md",
				"+++\ntitle = \"Meta\"\n[Issue]\n+++\n",
			),
			("contest/issues/sound.md", ISSUE),
			("contest/issues/chat.md", "Chat."),
		])
		.await;
		let mut files = package.files().clone();
		for (path, def, value) in [
			("renamed", Issue::DEF, value!({ "holder": "actors/ada.md" })),
			("outcome", Issue::DEF, value!({ "outcome": "Paused" })),
			("meta", DocMeta::DEF, value!({ "title": 5 })),
		] {
			files
				.0
				.get_mut(&FwdPath::new(format!("issues/{path}.md")).unwrap())
				.unwrap()
				.scene
				.as_mut()
				.unwrap()
				.meta
				.insert(def.as_str(), value);
		}
		let project =
			ProjectIssues::read_files(&files, Ok(None), &fwd_path!("issues"));
		project
			.faults("issues/renamed.md")
			.xpect_contains("`Issue`")
			.xpect_contains("holder");
		project.faults("issues/outcome.md").xpect_contains("Paused");
		project.faults("issues/meta.md").xpect_contains("`DocMeta`");
		project
			.named("issues/sound.md")
			.state()
			.xpect_eq(IssueState::Ready);
		// nor do warnings that do not read stop it, and what they may have
		// said of a file is said to be missing
		let project = ProjectIssues::read_files(
			package.files(),
			Err(bevyhow!("an unknown warning")),
			&fwd_path!("issues"),
		);
		project
			.named("issues/sound.md")
			.state()
			.xpect_eq(IssueState::Ready);
		project
			.faults("issues/chat.md")
			.xpect_contains("an unknown warning");
	}

	#[beet_core::test]
	async fn a_file_that_is_no_issue_is_broken() {
		let project = read(&[
			("contest/issues/index.md", ISSUE),
			("contest/issues/chat.md", "+++\ntitle = \"Chat\"\n+++\n"),
			// a mistyped table compiles in silence
			("contest/issues/mistyped.md", "+++\n[Isue]\n+++\n"),
			// and a picture is no document at all
			("contest/issues/cake.png", "png"),
		])
		.await;
		for path in ["chat.md", "mistyped.md", "cake.png"] {
			project
				.faults(&format!("issues/{path}"))
				.xpect_eq("declares no `[Issue]`");
		}
		project.named("issues/chat.md").title().xpect_eq("Chat");
	}

	/// An issue given its first child keeps its place, and whoever names its
	/// old file is told.
	#[beet_core::test]
	async fn a_promoted_leaf_keeps_its_route() {
		let project = read(&[
			("contest/issues/index.md", ISSUE),
			("contest/issues/judging/index.md", ISSUE),
			("contest/issues/judging/taste.md", ISSUE),
			(
				"contest/issues/stale.md",
				"+++\n[Issue]\nawaits_issues = [\"./judging.md\"]\n+++\n",
			),
			(
				"contest/issues/mended.md",
				"+++\n[Issue]\nawaits_issues = [\"./judging/index.md\"]\n+++\n",
			),
		])
		.await;
		project
			.named("issues/judging/index.md")
			.route()
			.xpect_eq(fwd_path!("issues/judging"));
		project
			.faults("issues/stale.md")
			.xpect_contains("judging.md");
		project
			.named("issues/mended.md")
			.state()
			.xpect_eq(IssueState::Blocked);
	}
}
