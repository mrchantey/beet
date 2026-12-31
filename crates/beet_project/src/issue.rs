//! [`Issue`]: a piece of work somebody can take, declared by its document's
//! frontmatter, and [`IssueOutcome`], how one ended.
use crate::prelude::*;

/// A piece of work somebody can take, declared by the `[Issue]` table of its
/// document's frontmatter:
///
/// ```toml
/// title = "Judge the entries"
///
/// [Issue]
/// assignee = "actors/ada.md"
/// awaits_issues = ["./entries.md"]
/// awaits_review = ["actors/bo.md"]
/// ```
///
/// Its parent is its folder's own issue, whether it is still being written its
/// document's `draft`, and its [state](IssueState) worked out from the
/// [tree](IssueTree), so none of them is a field that could disagree.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Component,
	Reflect,
	LexiconDef,
	serde::Serialize,
	serde::Deserialize,
)]
// naming a document is no reason to load it with this one
#[reflect(Component, Default, LexiconDef, Frontmatter, LazyReferences)]
// a record another version wrote says what this one cannot read, never drops it
#[serde(deny_unknown_fields)]
pub struct Issue {
	/// The actor holding it, by its document, at most one at a time.
	pub assignee: Option<DocPath>,
	/// The issues to be completed before it can go on. One beneath an issue
	/// that waits waits with it.
	#[serde(default)]
	pub awaits_issues: Vec<DocPath>,
	/// The actors whose yes it needs before it, or anything beneath it, is
	/// started. Each moves their own name to
	/// [`reviewed_by`](Self::reviewed_by), leaves it where they ask for a
	/// change, or ends the issue as [`Rejected`](IssueOutcome::Rejected).
	#[serde(default)]
	pub awaits_review: Vec<DocPath>,
	/// The actors who reviewed it and said yes.
	#[serde(default)]
	pub reviewed_by: Vec<DocPath>,
	/// How it ended, `None` while it is open.
	pub outcome: Option<IssueOutcome>,
}

/// How an [`Issue`] ended, written `"completed"`, `"canceled"`, `"rejected"`
/// or `{ superseded = "./other.md" }`.
#[derive(
	Debug, Clone, PartialEq, Eq, Reflect, serde::Serialize, serde::Deserialize,
)]
pub enum IssueOutcome {
	/// What it asked for was done.
	Completed,
	/// It was dropped.
	Canceled,
	/// A reviewer said no to it.
	Rejected,
	/// Another issue took it over, by its document.
	Superseded(DocPath),
}

impl core::fmt::Display for IssueOutcome {
	fn fmt(&self, fmt: &mut core::fmt::Formatter) -> core::fmt::Result {
		fmt.write_str(match self {
			Self::Completed => "completed",
			Self::Canceled => "canceled",
			Self::Rejected => "rejected",
			Self::Superseded(_) => "superseded",
		})
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_net::prelude::*;
	use beet_scene::prelude::*;

	/// The issue the frontmatter `block` declares.
	fn read(block: &str) -> Result<Option<Issue>> {
		let world = (ScenePlugin, ProjectPlugin).into_world();
		FrontmatterBlock::parse(block, MediaType::Toml)?
			.get::<Issue>(&DocParsers::of(&world))
	}

	#[beet_core::test]
	fn reads_an_issue() {
		read(
			"[Issue]\nassignee = \"actors/ada.md\"\n\
			 awaits_issues = [\"./entries.md\"]\n\
			 awaits_review = [\"actors/bo.md\"]\n\
			 reviewed_by = [\"actors/cy.md\"]",
		)
		.unwrap()
		.xpect_eq(Some(Issue {
			assignee: DocPath::parse("actors/ada.md").ok(),
			awaits_issues: vec![DocPath::parse("./entries.md").unwrap()],
			awaits_review: vec![DocPath::parse("actors/bo.md").unwrap()],
			reviewed_by: vec![DocPath::parse("actors/cy.md").unwrap()],
			outcome: None,
		}));
		// one nobody has anything to say of yet is an issue all the same
		read("[Issue]").unwrap().xpect_eq(Some(Issue::default()));
		read("").unwrap().xpect_eq(None);
	}

	#[beet_core::test]
	fn reads_each_outcome() {
		for (outcome, expected) in [
			("\"completed\"", IssueOutcome::Completed),
			("\"canceled\"", IssueOutcome::Canceled),
			("\"rejected\"", IssueOutcome::Rejected),
			(
				"{ superseded = \"./other.md\" }",
				IssueOutcome::Superseded(DocPath::parse("./other.md").unwrap()),
			),
		] {
			read(&format!("[Issue]\noutcome = {outcome}"))
				.unwrap()
				.unwrap()
				.outcome
				.xpect_eq(Some(expected));
		}
	}

	#[beet_core::test]
	fn refuses_what_is_no_issue() {
		for (field, reason) in [
			(
				"asignee = \"actors/ada.md\"",
				"`Issue` has no field `asignee`: its fields are assignee, awaits_issues, awaits_review, reviewed_by, outcome",
			),
			(
				"outcome = \"finished\"",
				"unit variant of `IssueOutcome`; expected one of: Completed, Canceled, Rejected",
			),
			// superseded says by what
			(
				"outcome = \"superseded\"",
				"holds a value, so it is written with one, ie `{ superseded = .. }`",
			),
			("outcome = { superseded = \"\" }", "never empty"),
			(
				"outcome = { completed = \"./other.md\" }",
				"`Completed` of `IssueOutcome` holds nothing",
			),
			("awaits_issues = [\"https://example.com\"]", "is a uri"),
			// one wait is a list too, or it would wait on nothing
			(
				"awaits_issues = \"./other.md\"",
				r#"a list goes here, so "./other.md" is written `["./other.md"]`"#,
			),
		] {
			read(&format!("[Issue]\n{field}"))
				.unwrap_err()
				.to_string()
				.xpect_contains(reason);
		}
	}

	/// A package's record holds each issue, its paths the package's whole, and
	/// what an issue names is never loaded with it.
	#[beet_core::test]
	async fn compiles_onto_the_package_record() {
		let source = BlobStore::temp();
		for (path, text) in [
			("contest/main.bsx", "<main/>"),
			("contest/actors/ada.md", "Ada."),
			("contest/issues/entries.md", "+++\n[Issue]\n+++\n"),
			("contest/issues/other.md", "+++\n[Issue]\n+++\n"),
			(
				"contest/issues/judging.md",
				"+++\n[Issue]\nassignee = \"actors/ada\"\nawaits_issues = [\"./entries.md\"]\n\
				 outcome = { superseded = \"./other.md\" }\n+++\n",
			),
		] {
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
		let files = FolderStore::new(space.clone())
			.read(&PackageRecord::COLLECTION, report.package_record.uri.rkey())
			.await
			.unwrap()
			.unwrap()
			.tree
			.files;
		let scene = files.scene(&fwd_path!("issues/judging.md")).unwrap();
		scene.meta[Issue::DEF.as_str()].clone().xpect_eq(value!({
			"assignee": "actors/ada.md",
			"awaits_issues": ["issues/entries.md"],
			"awaits_review": [],
			"reviewed_by": [],
			"outcome": { "Superseded": "issues/other.md" }
		}));
		// one saying nothing is on the record all the same
		files
			.scene(&fwd_path!("issues/entries.md"))
			.unwrap()
			.meta
			.contains_key(Issue::DEF.as_str())
			.xpect_true();
		space
			.get::<SceneRecord>(&scene.record.rkey())
			.await
			.unwrap()
			.unwrap()
			.value
			.body()
			.get::<Imports>()
			.unwrap()
			.0
			.iter()
			.map(|(path, import)| (path.as_str().to_string(), import.kind))
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				("actors/ada.md".to_string(), ImportKind::Lazy),
				("issues/entries.md".to_string(), ImportKind::Lazy),
				("issues/other.md".to_string(), ImportKind::Lazy),
			]);
	}
}
