//! The git checkout a source directory is in, read natively and best effort:
//! a package works with no version control present, so every answer git
//! cannot give is a reason, never a failure of the caller.
use beet_core::prelude::*;

/// The commit the checkout holding `dir` is at, and whether the sources
/// under `dir` hold changes it does not: tracked files changed, staged or
/// not, or an untracked file git does not ignore. The reason git gave where
/// it could not answer, ie `not a git repository (or any of the parent
/// directories): .git`, `the repository has no commit` or `git is not
/// installed`. A detached or shallow checkout still names its commit.
///
/// ```no_run
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async fn run() {
/// match git_ext::source_commit(&AbsPath::workspace_root()).await {
/// 	Ok(commit) => info!("compiled from {commit}"),
/// 	Err(reason) => info!("no commit: {reason}"),
/// }
/// # }
/// ```
pub async fn source_commit(dir: &AbsPath) -> Result<SourceCommit, SmolStr> {
	let commit = git(dir, &["rev-parse", "--verify", "-q", "HEAD"])
		.await
		.map_err(|reason| match reason.contains("not a git repository") {
			true => reason,
			false => SmolStr::new("the repository has no commit"),
		})?
		.xmap(line);
	// porcelain lists every change below `dir` alone, untracked files
	// listed whatever the user's config says
	let status = git(dir, &[
		"status",
		"--porcelain",
		"--untracked-files=all",
		"--",
		".",
	])
	.await?;
	SourceCommit {
		commit: commit.into(),
		dirty: !status.is_empty(),
	}
	.xok()
}

/// Run git in `dir`: its stdout, else the reason it gave.
async fn git(dir: &AbsPath, args: &[&str]) -> Result<Vec<u8>, SmolStr> {
	let output = ChildProcess::new("git")
		.with_args(args.iter().copied())
		.with_cwd(dir.clone())
		.into_command_async()
		.output()
		.await
		.map_err(|err| match err.kind() {
			std::io::ErrorKind::NotFound => {
				SmolStr::new("git is not installed")
			}
			_ => format!("cannot run git: {err}").into(),
		})?;
	if output.status.success() {
		return Ok(output.stdout);
	}
	String::from_utf8_lossy(&output.stderr)
		.lines()
		.map(str::trim)
		.find(|line| !line.is_empty())
		.map(|line| line.trim_start_matches("fatal: "))
		.unwrap_or("git failed")
		.xmap(SmolStr::from)
		.xmap(Err)
}

/// A one-line answer, trimmed of its newline.
fn line(stdout: Vec<u8>) -> String {
	String::from_utf8_lossy(&stdout).trim().to_string()
}

#[cfg(test)]
pub(crate) mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// Run git in `dir`, failing the test on a non-zero exit. Commits name
	/// their author and skip signing, so the user's own config cannot fail
	/// one.
	pub fn git(dir: &AbsPath, args: &[&str]) -> String {
		ChildProcess::new("git")
			.with_args(
				[
					"-c",
					"user.name=beet",
					"-c",
					"user.email=beet@example.com",
					"-c",
					"commit.gpgsign=false",
				]
				.into_iter()
				.chain(args.iter().copied()),
			)
			.with_cwd(dir.clone())
			.run_stdout()
			.unwrap()
			.trim()
			.to_string()
	}

	/// A repository in the system temp dir, outside every other checkout,
	/// with one commit.
	fn committed_repo() -> TempDir {
		let dir = TempDir::new().unwrap();
		git(&dir, &["init", "-q"]);
		fs_ext::write(dir.join(".gitignore"), "ignored.txt\n").unwrap();
		fs_ext::write(dir.join("main.md"), "# Beets\n").unwrap();
		git(&dir, &["add", "."]);
		git(&dir, &["commit", "-q", "--no-verify", "-m", "initial"]);
		dir
	}

	/// A clean checkout names its commit, from a subdirectory, on a
	/// detached head and beside an ignored file alike.
	#[beet_core::test]
	async fn names_a_clean_commit() {
		let dir = committed_repo();
		let expected = SourceCommit {
			commit: git(&dir, &["rev-parse", "HEAD"]).into(),
			dirty: false,
		};
		git_ext::source_commit(&dir)
			.await
			.unwrap()
			.xpect_eq(expected.clone());
		git(&dir, &["checkout", "-q", "--detach"]);
		fs_ext::create_dir_all(dir.join("docs")).unwrap();
		fs_ext::write(dir.join("ignored.txt"), "scratch").unwrap();
		git_ext::source_commit(&dir.join("docs"))
			.await
			.unwrap()
			.xpect_eq(expected);
	}

	/// A tracked change, staged or not, and an untracked file mark the tree
	/// dirty, and only below the directory asked about.
	#[beet_core::test]
	async fn marks_a_dirty_tree() {
		let dir = committed_repo();
		fs_ext::create_dir_all(dir.join("docs")).unwrap();
		fs_ext::write(dir.join("docs/notes.md"), "draft").unwrap();
		git_ext::source_commit(&dir)
			.await
			.unwrap()
			.dirty
			.xpect_true();
		fs_ext::remove(dir.join("docs/notes.md")).unwrap();
		fs_ext::write(dir.join("main.md"), "# Rutabagas\n").unwrap();
		git(&dir, &["add", "main.md"]);
		git_ext::source_commit(&dir)
			.await
			.unwrap()
			.dirty
			.xpect_true();
		// a change outside the directory asked about is another package's
		git_ext::source_commit(&dir.join("docs"))
			.await
			.unwrap()
			.dirty
			.xpect_false();
	}

	/// Outside a checkout, and in a repository with no commit, git's reason.
	#[beet_core::test]
	async fn outside_a_repository_is_a_reason() {
		let dir = TempDir::new().unwrap();
		git_ext::source_commit(&dir)
			.await
			.unwrap_err()
			.as_str()
			.xpect_contains("not a git repository");
		git(&dir, &["init", "-q"]);
		git_ext::source_commit(&dir)
			.await
			.unwrap_err()
			.xpect_eq("the repository has no commit");
	}
}
