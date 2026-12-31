//! [`AgentSession`]: which agent's session is at work on a document.
use crate::prelude::*;

/// The agent's session at work on a document, or that did its work, declared
/// by the `[AgentSession]` table of its frontmatter:
///
/// ```toml
/// [AgentSession]
/// session = "session_1234"
/// machine = "rainbow-cat"
/// clone = "/runners/r7/repos/beet"
/// branch = "main"
/// ```
///
/// Whoever starts a session writes the table first, without
/// [`session`](Self::session), which the session then adds itself. A field
/// may be left out, and one it does not have stops its page compiling.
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
#[reflect(Component, Default, LexiconDef, Frontmatter)]
pub struct AgentSession {
	/// The session's own name, ie `session_1234`, `None` until it is at work.
	pub session: Option<SmolStr>,
	/// The machine the session is on, ie `rainbow-cat`.
	pub machine: Option<SmolStr>,
	/// The folder on that machine the session works in, ie
	/// `/runners/r7/repos/beet`.
	pub clone: Option<SmolStr>,
	/// The branch the session works on, ie `main`.
	pub branch: Option<SmolStr>,
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_net::prelude::*;
	use beet_router::prelude::*;
	use beet_scene::prelude::*;
	use beet_ui::prelude::*;

	/// An issue as the project's own repository holds it, its
	/// `issues/beet-project/board/address.md`.
	const ISSUE: &str = r#"+++
title = "Can a page read its filters from its address today?"
description = "One question about Beet, which decides whether the board needs new routing."

[Issue]
assignee = "actors/surveyor.md"
outcome = "completed"

[AgentSession]
session = "subagent surveyor-address"
machine = "silver-fox"
clone = "/tmp/claude-1000/s/203049400957/scratchpad/surveyor-address/beet-project"
branch = "main"
+++

The board keeps its filter and grouping in the page's address.
"#;

	/// The [`AgentSession`] a package's `issue.md`, holding `text`, declares,
	/// read off the package compiled from it.
	///
	/// ## Errors
	/// Errors with why the compile failed the page, where it did.
	async fn compile(text: &str) -> Result<Option<AgentSession>> {
		let mut world = (AsyncPlugin, RouterPlugin, FactoryPlugin).into_world();
		let source = BlobStore::temp();
		let page = fwd_path!("issue.md");
		source.insert(&fwd_path!("main.bsx"), "<Entity/>").await?;
		source.insert(&page, text.to_string()).await?;
		// whom the issue's own table names
		source
			.insert(
				&fwd_path!("actors/surveyor.md"),
				"+++\n[Actor]\nkind = \"agent\"\n+++\n",
			)
			.await?;
		let pds = PackageLoader::local_pds(&source);
		let report =
			PackageCompiler::new(DocParsers::of(&mut world), pds.clone())
				.compile(&source, &fwd_path!("main.bsx"))
				.await?;
		let package = PackageLoader::new(
			pds.package_space(report.package.name.as_str())?,
		)
		.read(&report.package.name, &PackageVariant::Branch(report.branch))
		.await?;
		for warning in package
			.body()
			.try_get::<CompileWarnings>()?
			.map(|warnings| warnings.0)
			.unwrap_or_default()
		{
			if let CompileWarning::FailedDocument {
				document, reason, ..
			} = warning
			{
				bevybail!("{document}: {reason}");
			}
		}
		let (path, scene) = package
			.files()
			.scenes()
			.find(|(path, _)| *path == &page)
			.unwrap();
		FrontmatterMirror::new(
			path.clone(),
			&scene.meta,
			&world.resource::<AppTypeRegistry>().read(),
		)?
		.get::<AgentSession>()
		.cloned()
		.xok()
	}

	#[beet_core::test]
	async fn reads_an_issues_table() {
		compile(ISSUE).await.unwrap().unwrap().xpect_eq(AgentSession {
			session: Some("subagent surveyor-address".into()),
			machine: Some("silver-fox".into()),
			clone: Some(
				"/tmp/claude-1000/s/203049400957/scratchpad/surveyor-address/beet-project"
					.into(),
			),
			branch: Some("main".into()),
		});
	}

	/// The table as whoever starts a session writes it.
	#[beet_core::test]
	async fn every_field_may_be_left_out() {
		compile("+++\n[AgentSession]\nmachine = \"cat\"\n+++\n\nChat.\n")
			.await
			.unwrap()
			.unwrap()
			.xpect_eq(AgentSession {
				machine: Some("cat".into()),
				..default()
			});
		compile("Chat.\n").await.unwrap().xpect_none();
	}

	#[beet_core::test]
	async fn a_mistyped_field_fails_its_page() {
		compile(&ISSUE.replace("machine =", "machin ="))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("issue.md")
			.xpect_contains("machin");
	}
}
