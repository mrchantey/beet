//! `branches` and `merge`: the branches of a package across its members.
use crate::commands::AccountParams;
use crate::commands::CompileRun;
use beet::prelude::*;

/// Lists a package's branches across every member of its space
/// ([`PackageCompiler::branches`]), each by its author:
///
/// ```sh
/// beet branches site
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn Branches(
	/// The package, a path in the package store: its entry document, or the
	/// folder holding one.
	#[param(path, rest)]
	package: FwdPath,
	/// Whose package it is.
	account: Params<AccountParams>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let run =
		CompileRun::of_account(&cx, &package, &account, None, false).await?;
	let (sync, _) = run.compiler.sync(&run.root, &run.entry).await?;
	run.compiler
		.branches(sync.branch().package.as_str())
		.await?
		.iter()
		.map(|branch| format!("{} {}\n", branch.author, branch.branch.name))
		.collect::<String>()
		.xok()
}

/// Brings another member's branch of a package into its source directory
/// ([`SourceSync::merge`]): a document both hold as Automerge merges, every
/// other file of theirs replaces this directory's whole, refused over a file
/// changed since the last sync. The next `beet compile` pushes the merge:
///
/// ```sh
/// beet merge site --author=did:plc:bbbbbbbbbbbbbbbbbbbbbbbb
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn MergeBranch(
	/// The package, a path in the package store: its entry document, or the
	/// folder holding one.
	#[param(path, rest)]
	package: FwdPath,
	/// The member whose branch is merged.
	#[param]
	author: Did,
	/// The branch merged, of both members, `main` when absent.
	#[param]
	branch: Option<BranchName>,
	/// Whose package it is.
	account: Params<AccountParams>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let run =
		CompileRun::of_account(&cx, &package, &account, branch, false).await?;
	let (sync, own) = run.compiler.sync(&run.root, &run.entry).await?;
	let merged = sync.merge(&own, &own.member(author)?).await?;
	format!("merged {} written\n", merged.written.len()).xok()
}
