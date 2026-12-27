use beet::prelude::*;
use std::collections::BTreeSet;
use std::path::PathBuf;

/// A folder of sources on disk, each file by its path within it.
pub(super) struct SourceFolder {
	/// Where it is, absolute.
	pub root: PathBuf,
}

impl SourceFolder {
	/// ## Errors
	/// Errors with a `400` where `path` is no folder.
	pub fn open(path: &SmolPath) -> Result<Self> {
		// an empty path is the working directory
		let root = AbsPath::new(path.as_str())?.to_path_buf();
		match fs_ext::is_dir(&root) {
			true => Self { root }.xok(),
			false => Err(HttpError::bad_request(format!(
				"`{}` is not a folder",
				root.display()
			))
			.into()),
		}
	}

	/// The bytes of the file at `path`, `None` where it holds none.
	pub fn read(&self, path: &str) -> Option<Vec<u8>> {
		let path = self.root.join(path);
		match path.is_file() {
			true => fs_ext::read(path).ok(),
			false => None,
		}
	}

	/// The text of the file at `path`, what is no text in it replaced.
	pub fn read_text(&self, path: &str) -> Option<String> {
		self.read(path)
			.map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
	}

	/// Every file in it but git's own, the links and what the `.gitignore` of
	/// any folder above it leaves out.
	pub fn files(&self) -> Result<BTreeSet<String>> {
		let mut files = BTreeSet::new();
		// each folder to read, with the ignore files above it and where each is
		let mut folders =
			vec![(String::new(), Vec::<(String, GitIgnore)>::new())];
		while let Some((folder, mut ignores)) = folders.pop() {
			let within = |name: &str| match folder.is_empty() {
				true => name.to_string(),
				false => format!("{folder}/{name}"),
			};
			if let Some(text) = self.read_text(&within(".gitignore")) {
				ignores.push((folder.clone(), GitIgnore::parse(&text)));
			}
			// the nearest ignore file naming a path decides it
			let is_ignored = |path: &str, is_folder: bool| {
				ignores
					.iter()
					.rev()
					.find_map(|(above, ignore)| {
						let path = path
							.strip_prefix(above.as_str())?
							.trim_start_matches('/');
						ignore.decide(path, is_folder)
					})
					.unwrap_or(false)
			};
			let names = |paths: Vec<PathBuf>| {
				paths
					.into_iter()
					.filter(|path| !fs_ext::is_symlink(path))
					.filter_map(|path| {
						path.file_name()?
							.to_string_lossy()
							.xmap(|name| within(&name))
							.xsome()
					})
					.collect::<Vec<_>>()
			};
			let path = self.root.join(&folder);
			files.extend(
				names(ReadDir::files(&path)?)
					.into_iter()
					.filter(|file| *file != ".git" && !is_ignored(file, false)),
			);
			let beneath = names(ReadDir::dirs(&path)?)
				.into_iter()
				.filter(|inner| {
					inner.rsplit('/').next() != Some(".git")
						&& !is_ignored(inner, true)
				})
				.collect::<Vec<_>>();
			folders.extend(
				beneath.into_iter().map(|inner| (inner, ignores.clone())),
			);
		}
		files.xok()
	}
}

/// The crate and module each file belongs to, by the manifests of both sides,
/// a file gone from one still in the crate it was in.
pub(super) struct SourceCrates<'a> {
	before: &'a SourceFolder,
	after: &'a SourceFolder,
	/// The crate at or above each folder asked: its own folder and its name.
	crates: HashMap<String, Option<(String, SmolStr)>>,
}

impl<'a> SourceCrates<'a> {
	pub fn new(before: &'a SourceFolder, after: &'a SourceFolder) -> Self {
		Self {
			before,
			after,
			crates: default(),
		}
	}

	/// The module the file at `path` is, ie `beet_core::utils::diff_ext`, a
	/// file outside its crate's `src` the crate's name and its own path.
	pub fn module(&mut self, path: &str) -> SmolStr {
		let Some((folder, name)) = self.crate_of(parent(path)) else {
			return path.into();
		};
		let inner = beneath(path, &folder);
		let Some(inner_module) = inner
			.strip_prefix("src/")
			.and_then(|path| path.strip_suffix(".rs"))
		else {
			return format!("{name} {inner}").into();
		};
		let mut parts = inner_module.split('/').collect::<Vec<_>>();
		parts.pop_if(|last| matches!(*last, "lib" | "main" | "mod"));
		[name.as_str()]
			.into_iter()
			.chain(parts)
			.collect::<Vec<_>>()
			.join("::")
			.into()
	}

	/// The module a snapshot is of, by the source file its folder is named
	/// for, `None` where none is.
	pub fn snapshot_module(&mut self, path: &str) -> Option<SmolStr> {
		let (_, snapshot) = path.split_once("snapshots/")?;
		let end = snapshot.find(".rs/")? + ".rs".len();
		let source = &snapshot[..end];
		// named from the workspace's root, or from beside the folder
		let beside = format!("{}{source}", path.split_once("snapshots/")?.0);
		match self.after.read(source).is_some()
			|| self.before.read(source).is_some()
		{
			true => self.module(source),
			false => self.module(&beside),
		}
		.xsome()
	}

	/// Whether the file at `path` of `side` is built for tests alone: a target
	/// of its crate's `tests` or `benches`, or a module declared for them, at
	/// any depth.
	pub fn is_among_tests(&mut self, side: &SourceFolder, path: &str) -> bool {
		let folder = self
			.crate_of(parent(path))
			.map(|(folder, _)| folder)
			.unwrap_or_default();
		let inner = beneath(path, &folder);
		if matches!(inner.split('/').next(), Some("tests" | "benches")) {
			return true;
		}
		let mut module = path.trim_end_matches(".rs").to_string();
		loop {
			let above = parent(&module).to_string();
			if above.is_empty() {
				return false;
			}
			let name = module.rsplit('/').next().unwrap_or(&module);
			if name != "mod" {
				let is_declared = [
					format!("{above}.rs"),
					format!("{above}/mod.rs"),
					format!("{above}/lib.rs"),
					format!("{above}/main.rs"),
				]
				.iter()
				.filter_map(|holder| side.read_text(holder))
				// parsed only where it could declare it
				.filter(|text| text.contains("test"))
				.any(|text| {
					RustParser::outline(&text).root.members.iter().any(|item| {
						item.symbol.kind == SymbolKind::Module
							&& item.symbol.name == name
							&& item.symbol.among_tests
							&& item.body.is_none()
					})
				});
				if is_declared {
					return true;
				}
			}
			if above == folder {
				return false;
			}
			module = above;
		}
	}

	/// The nearest crate at or above `folder`: its own folder and its name.
	fn crate_of(&mut self, folder: &str) -> Option<(String, SmolStr)> {
		if let Some(known) = self.crates.get(folder) {
			return known.clone();
		}
		let manifest = match folder.is_empty() {
			true => "Cargo.toml".to_string(),
			false => format!("{folder}/Cargo.toml"),
		};
		let name = [self.after, self.before]
			.into_iter()
			.find_map(|side| side.read_text(&manifest))
			.and_then(|text| package_name(&text));
		let found = match name {
			Some(name) => Some((folder.to_string(), name)),
			None if folder.is_empty() => None,
			None => self.crate_of(parent(folder)),
		};
		self.crates.insert(folder.to_string(), found.clone());
		found
	}
}

/// The name in the `[package]` table of a `Cargo.toml`, as source writes it.
fn package_name(manifest: &str) -> Option<SmolStr> {
	manifest
		.lines()
		.map(str::trim)
		.skip_while(|line| *line != "[package]")
		.skip(1)
		.take_while(|line| !line.starts_with('['))
		.find_map(|line| {
			line.strip_prefix("name")?
				.trim_start()
				.strip_prefix('=')?
				.trim()
				.split('"')
				.nth(1)
		})
		.map(|name| name.replace('-', "_").into())
}

/// The folder holding `path`, empty for the root.
fn parent(path: &str) -> &str {
	path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

/// `path` from within `folder`, which holds it.
fn beneath<'a>(path: &'a str, folder: &str) -> &'a str {
	path.strip_prefix(folder)
		.unwrap_or(path)
		.trim_start_matches('/')
}
