use crate::commands::CompileRun;
use beet::prelude::*;

/// Lists the members of a package's space, each with what they may do
/// ([`Pds::list_members`]): a package keeps the one owner, its authority,
/// until a member is invited.
///
/// ```sh
/// beet members/list site
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn MembersList(
	/// The package, a path in the package store: its entry document, or the
	/// folder holding one.
	#[param(path, rest)]
	package: FwdPath,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let space = package_space(&cx, &package).await?;
	let members = match space.get_space().await? {
		Some(policy) if policy.r#type()? == SpacePolicy::MEMBER => {
			space.list_members().await?
		}
		_ => Vec::new(),
	};
	members
		.iter()
		.map(|member| {
			let access = match (member.read, member.write) {
				(_, true) => "writes",
				(true, false) => "reads",
				(false, false) => "listed",
			};
			format!("{} {access}\n", member.did)
		})
		.collect::<String>()
		.xok()
}

/// Lets an account write its own branches of a package
/// ([`Pds::put_members`]), migrating the package's space to a memberspace
/// first: each member's branches are their repo's within the space, so two
/// members' `main` are two branches, merged by `beet merge`.
///
/// ```sh
/// beet members/invite site --did=did:plc:bbbbbbbbbbbbbbbbbbbbbbbb
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn MembersInvite(
	/// The package, a path in the package store: its entry document, or the
	/// folder holding one.
	#[param(path, rest)]
	package: FwdPath,
	/// The account invited.
	#[param]
	did: Did,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let space = package_space(&cx, &package).await?;
	match space.get_space().await? {
		Some(policy) if policy.r#type()? == SpacePolicy::MEMBER => {}
		Some(_) => space.update_space(SpacePolicy::member(false)).await?,
		None => bevybail!(
			"{} has no space yet: compile the package first",
			space.describe()
		),
	}
	space
		.put_members(vec![SpaceMember::writer(did.clone())])
		.await?;
	format!("invited {did}\n").xok()
}

/// Stops taking an account's writes into a package's space
/// ([`Pds::remove_members`]); their branches stay where they are.
///
/// ```sh
/// beet members/remove site --did=did:plc:bbbbbbbbbbbbbbbbbbbbbbbb
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn MembersRemove(
	/// The package, a path in the package store: its entry document, or the
	/// folder holding one.
	#[param(path, rest)]
	package: FwdPath,
	/// The account removed.
	#[param]
	did: Did,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	package_space(&cx, &package)
		.await?
		.remove_members(vec![did.clone()])
		.await?;
	format!("removed {did}\n").xok()
}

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
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let run = CompileRun::new(&cx, &package, None, false).await?;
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
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let run = CompileRun::new(&cx, &package, branch, false).await?;
	let (sync, own) = run.compiler.sync(&run.root, &run.entry).await?;
	let merged = sync.merge(&own, &own.member(author)?).await?;
	format!("merged {} written\n", merged.written.len()).xok()
}

/// The package space of `package`, this account's own repo within it.
async fn package_space(
	cx: &ActionContext<RequestParts>,
	package: &FwdPath,
) -> Result<Pds> {
	let run = CompileRun::new(cx, package, None, false).await?;
	run.compiler.sync(&run.root, &run.entry).await?.1.xok()
}

#[cfg(test)]
mod test {
	use crate::commands::compile::test::*;
	use beet::prelude::*;

	/// An invite migrates the space and lists the member, a removal unlists
	/// them, and the branch listing names the owner's `main`.
	#[beet::test]
	async fn invites_and_removes_a_member() {
		let (mut world, host, _site) = site_world();
		run(&mut world, host, "compile .").await;
		run(&mut world, host, "members/list .").await.xpect_eq("");
		let did = "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb";
		run(&mut world, host, &format!("members/invite . --did={did}"))
			.await
			.xpect_contains("invited");
		run(&mut world, host, "members/list .")
			.await
			.xpect_eq(format!("{did} writes\n"));
		run(&mut world, host, &format!("members/remove . --did={did}"))
			.await
			.xpect_contains("removed");
		run(&mut world, host, "members/list .").await.xpect_eq("");
		run(&mut world, host, "branches .")
			.await
			.xpect_contains(" main");
	}
}
