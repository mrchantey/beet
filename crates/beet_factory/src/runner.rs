//! A runner, `/runners/r1`, `r2`, ..: a folder holding its own clone of each
//! repository an agent's work reaches, under `repos/`, and [`Runners`], the
//! inbox's view of this machine's.
use crate::prelude::*;
use std::path::Path;
use std::path::PathBuf;

/// This machine's runners, each with what its clones hold against their
/// upstream's main and whether a process is working in it: a runner with a
/// claim and no open stop is working, one with an open stop waits on the
/// operator.
///
/// ```bsx
/// <Runners/>
/// <Runners root="/srv/runners"/>
/// ```
///
/// Read as the page builds, so a refresh is enough. Whether a process runs
/// in a runner is known to its own machine alone, so a server shows its own.
#[template(system)]
pub fn Runners(
	/// The folder holding the runners, [`Runner::ROOT`] where unset.
	#[prop(default)]
	root: Option<SmolStr>,
) -> impl Bundle {
	let root =
		PathBuf::from(root.as_deref().unwrap_or(Runner::ROOT).to_string());
	OnSpawn::new(move |entity: &mut EntityWorldMut| -> Result {
		TemplatePending::park_task(
			entity,
			PendingKind::Structural,
			"<Runners/>",
			move |entity, guard| Runner::load_all(root, entity, guard),
		)
	})
}

/// One runner, read from its folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Runner {
	/// The runner's name, its folder's, ie `r1`.
	pub name: String,
	/// Whether a process's working directory is in it.
	pub in_use: bool,
	/// Each clone under its `repos/`, by name.
	pub clones: Vec<RunnerClone>,
}

/// What a runner's clone holds against its upstream's main.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunnerClone {
	/// The clone's name, its repository's, ie `beet`.
	pub name: String,
	/// What it holds, ie `at main` or `2 ahead, uncommitted changes`, or why
	/// it does not read.
	pub state: String,
}

impl Runner {
	/// Where a machine's runners live.
	pub const ROOT: &'static str = "/runners";

	/// Every runner under `root`, a folder holding `repos/`, in number order.
	///
	/// ## Errors
	/// Errors when `root` does not read.
	pub async fn read_all(root: &Path) -> Result<Vec<Self>> {
		let cwds = Self::process_cwds();
		let mut folders = std::fs::read_dir(root)
			.map_err(|err| {
				bevyhow!("no runners at `{}`: {err}", root.display())
			})?
			.filter_map(|entry| entry.ok().map(|entry| entry.path()))
			.filter(|path| path.join("repos").is_dir())
			.collect::<Vec<_>>();
		folders.sort_by_key(|path| Self::number(path));
		let mut runners = Vec::with_capacity(folders.len());
		for folder in folders {
			runners.push(Self::read(&folder, &cwds).await);
		}
		runners.xok()
	}

	/// The runner at `folder`, in use when any of `cwds` is within it.
	async fn read(folder: &Path, cwds: &[PathBuf]) -> Self {
		let mut paths = std::fs::read_dir(folder.join("repos"))
			.map(|entries| {
				entries
					.filter_map(|entry| entry.ok().map(|entry| entry.path()))
					// a clone, never a link to one beside it
					.filter(|path| {
						!path.is_symlink() && path.join(".git").exists()
					})
					.collect::<Vec<_>>()
			})
			.unwrap_or_default();
		paths.sort();
		let mut clones = Vec::with_capacity(paths.len());
		for path in paths {
			clones.push(RunnerClone::read(&path).await);
		}
		Self {
			name: Self::file_name(folder),
			in_use: cwds.iter().any(|cwd| cwd.starts_with(folder)),
			clones,
		}
	}

	/// Whether the runner is used, as `runner.sh status` words it.
	pub fn use_word(&self) -> &'static str {
		match self.in_use {
			true => "in use",
			false => "idle",
		}
	}

	/// Each running process's working directory, none where `/proc` does not
	/// read.
	fn process_cwds() -> Vec<PathBuf> {
		std::fs::read_dir("/proc")
			.map(|entries| {
				entries
					.filter_map(|entry| entry.ok())
					.filter(|entry| {
						entry
							.file_name()
							.to_string_lossy()
							.parse::<u32>()
							.is_ok()
					})
					.filter_map(|entry| {
						std::fs::read_link(entry.path().join("cwd")).ok()
					})
					.collect()
			})
			.unwrap_or_default()
	}

	/// The number ending a runner's name, so `r10` sorts after `r2`.
	pub(crate) fn number(path: &Path) -> (u64, String) {
		let name = Self::file_name(path);
		let digits = name.trim_start_matches(|ch: char| !ch.is_ascii_digit());
		(digits.parse().unwrap_or(u64::MAX), name)
	}

	fn file_name(path: &Path) -> String {
		path.file_name()
			.map(|name| name.to_string_lossy().to_string())
			.unwrap_or_default()
	}

	/// Read every runner under `root`, spawn their table under `entity`,
	/// then resolve the dependency.
	async fn load_all(root: PathBuf, entity: AsyncEntity, guard: PendingGuard) {
		let runners = Self::read_all(&root).await;
		let id = entity.id();
		entity
			.world()
			.with(move |world: &mut World| {
				// a failure rides `TemplateError` like any build failure
				match (runners, world.get_entity_mut(id)) {
					(Ok(runners), Ok(mut entity)) => {
						entity.with_child(Self::table(&runners));
					}
					(Err(err), Ok(mut entity)) => {
						entity.insert(TemplateError::new(err));
					}
					// the page was released before the read landed
					(_, Err(_)) => {}
				}
				guard.resolve(world);
			})
			.await;
	}

	/// The runners as a table, a row each.
	fn table(runners: &[Self]) -> impl Bundle {
		let rows = runners
			.iter()
			.map(|runner| {
				let name = runner.name.clone();
				let use_word = runner.use_word();
				let clones = runner
					.clones
					.iter()
					.map(|clone| format!("{} {}", clone.name, clone.state))
					.collect::<Vec<_>>()
					.join(", ");
				rsx! { <tr><td>{name}</td><td>{use_word}</td><td>{clones}</td></tr> }
			})
			.collect::<Vec<_>>();
		rsx! {
			<table>
				<thead><tr><th>"runner"</th><th>"use"</th><th>"clones"</th></tr></thead>
				<tbody>{rows}</tbody>
			</table>
		}
	}
}

impl RunnerClone {
	/// The clone at `path`, its state the reason where git does not read it.
	async fn read(path: &Path) -> Self {
		Self {
			name: Runner::file_name(path),
			state: Self::state(path)
				.await
				.unwrap_or_else(|err| format!("unread: {err}")),
		}
	}

	/// What the clone at `path` holds against its upstream's default branch,
	/// as `runner.sh status` words it.
	async fn state(path: &Path) -> Result<String> {
		let branch = Self::git(path, &[
			"symbolic-ref",
			"--quiet",
			"--short",
			"refs/remotes/origin/HEAD",
		])
		.await?;
		let branch = branch.trim_start_matches("origin/").to_string();
		let ahead = Self::git(path, &[
			"rev-list",
			"--count",
			&format!("{branch}..HEAD"),
		])
		.await?;
		let mut state = match ahead.as_str() {
			"0" => format!("at {branch}"),
			ahead => format!("{ahead} ahead"),
		};
		let changes =
			Self::git(path, &["status", "--porcelain", "--untracked-files=no"])
				.await?;
		if !changes.is_empty() {
			state.push_str(", uncommitted changes");
		}
		state.xok()
	}

	/// `git -C <path> <args>`, its stdout trimmed.
	async fn git(path: &Path, args: &[&str]) -> Result<String> {
		ChildProcess::new("git")
			.with_args(
				["-C", &path.to_string_lossy()]
					.into_iter()
					.chain(args.iter().copied())
					.map(SmolStr::from),
			)
			.run_async_stdout()
			.await
			.map(|stdout| stdout.trim().to_string())
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// A runner folder of two clones, one at main and one a commit ahead with
	/// a change, beside a folder that is no runner.
	#[beet_core::test]
	async fn reads_each_runner() {
		let temp = TempDir::new().unwrap();
		let root = Path::new(temp.path().as_ref() as &str).to_path_buf();
		let upstream = root.join("upstream");
		let git = async |dir: &Path, args: &[&str]| {
			RunnerClone::git(dir, args).await.unwrap()
		};
		std::fs::create_dir_all(&upstream).unwrap();
		git(&upstream, &["init", "--quiet", "--initial-branch=main"]).await;
		std::fs::write(upstream.join("file"), "one").unwrap();
		git(&upstream, &["add", "file"]).await;
		git(&upstream, &[
			"-c",
			"user.name=a",
			"-c",
			"user.email=a@b",
			"commit",
			"--quiet",
			"-m",
			"one",
		])
		.await;
		let runners = root.join("runners");
		for name in ["r2", "r10"] {
			let repos = runners.join(name).join("repos");
			std::fs::create_dir_all(&repos).unwrap();
			git(&repos, &[
				"clone",
				"--quiet",
				&upstream.to_string_lossy(),
				"beet",
			])
			.await;
		}
		std::fs::create_dir_all(runners.join("cache")).unwrap();
		// work runs on a detached HEAD, as a runner's clone holds it
		let ahead = runners.join("r10/repos/beet");
		git(&ahead, &["checkout", "--quiet", "--detach"]).await;
		std::fs::write(ahead.join("file"), "two").unwrap();
		git(&ahead, &[
			"-c",
			"user.name=a",
			"-c",
			"user.email=a@b",
			"commit",
			"--quiet",
			"-am",
			"two",
		])
		.await;
		std::fs::write(ahead.join("file"), "three").unwrap();

		let read = Runner::read_all(&runners).await.unwrap();
		read.iter()
			.map(|runner| {
				let clones = runner
					.clones
					.iter()
					.map(|clone| format!("{} {}", clone.name, clone.state))
					.collect::<Vec<_>>();
				(runner.name.clone(), clones)
			})
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				("r2".to_string(), vec!["beet at main".to_string()]),
				("r10".to_string(), vec![
					"beet 1 ahead, uncommitted changes".to_string(),
				]),
			]);
	}
}
