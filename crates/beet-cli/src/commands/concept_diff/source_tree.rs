use beet::prelude::*;
use std::collections::BTreeSet;
use std::path::PathBuf;

/// A folder of sources on disk, each file by its path within it.
pub(super) struct SourceTree {
	/// Where it is, absolute.
	pub root: PathBuf,
}

impl SourceTree {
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
					.filter_map(|path| {
						path.file_name()?
							.to_string_lossy()
							.xmap(|name| within(&name))
							.xsome()
					})
					.collect::<Vec<_>>()
			};
			let path = self.root.join(&folder);
			let read = |files: bool| {
				ReadDir {
					files,
					dirs: !files,
					follow_symlinks: false,
					..default()
				}
				.read(&path)
			};
			files.extend(
				names(read(true)?)
					.into_iter()
					.filter(|file| *file != ".git" && !is_ignored(file, false)),
			);
			let beneath = names(read(false)?)
				.into_iter()
				.filter(|inner| {
					SmolPath::new(inner).file_name() != Some(".git")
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
	before: &'a SourceTree,
	after: &'a SourceTree,
	/// The crate at or above each folder asked: its own folder and its name.
	crates: HashMap<String, Option<(String, SmolStr)>>,
}

impl<'a> SourceCrates<'a> {
	pub fn new(before: &'a SourceTree, after: &'a SourceTree) -> Self {
		Self {
			before,
			after,
			crates: default(),
		}
	}

	/// The module the file at `path` is, ie `beet_core::utils::diff_ext`, a
	/// file outside its crate's `src` the crate's name and its own path.
	pub fn module(&mut self, path: &str) -> SmolStr {
		let Some((folder, name)) = self.crate_of(parent(path).as_str()) else {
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

	/// The conditions the file at `path` of `side` is built under, outermost
	/// first, by what declares it a module and each module above it, and
	/// whether it is built for tests alone, as a target of its crate's `tests`
	/// or `benches` is too.
	pub fn conditions(
		&mut self,
		side: &SourceTree,
		path: &str,
	) -> (Vec<SmolStr>, bool) {
		let folder = self
			.crate_of(parent(path).as_str())
			.map(|(folder, _)| folder)
			.unwrap_or_default();
		let inner = beneath(path, &folder);
		let mut among_tests =
			matches!(inner.split('/').next(), Some("tests" | "benches"));
		let mut conditions = Vec::new();
		let mut module = path.trim_end_matches(".rs").to_string();
		while module != folder {
			let above = parent(&module).to_string();
			if above.is_empty() {
				break;
			}
			let name = SmolPath::new(&module);
			let name = name.file_name().unwrap_or_default();
			if name != "mod" {
				let declared = Self::declarations(side, &above, name);
				among_tests |= !declared.is_empty()
					&& declared.iter().all(|symbol| symbol.among_tests);
				// declared twice, it is under neither's condition alone
				if let [symbol] = declared.as_slice() {
					conditions.splice(0..0, symbol.cfg.iter().cloned());
				}
			}
			module = above;
		}
		(conditions, among_tests)
	}

	/// Each `mod <name>;` in the files that may declare a module of the folder
	/// `above`, none where no one of them holds a condition.
	fn declarations(side: &SourceTree, above: &str, name: &str) -> Vec<Symbol> {
		let holders = [
			format!("{above}.rs"),
			format!("{above}/mod.rs"),
			format!("{above}/lib.rs"),
			format!("{above}/main.rs"),
		]
		.iter()
		.filter_map(|holder| side.read_text(holder))
		.filter(|text| text.contains(&format!("mod {name};")))
		.collect::<Vec<_>>();
		// parsed only where one may hold a condition
		if !holders.iter().any(|text| text.contains("cfg")) {
			return default();
		}
		holders
			.iter()
			.flat_map(|text| RustParser::outline(text).root.members)
			.filter(|item| {
				item.symbol.kind == SymbolKind::Module
					&& item.symbol.name == name
					&& item.body.is_none()
			})
			.map(|item| item.symbol)
			.collect()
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
			None => self.crate_of(parent(folder).as_str()),
		};
		self.crates.insert(folder.to_string(), found.clone());
		found
	}
}

/// The name in the `[package]` table of a `Cargo.toml`, as source writes it.
fn package_name(manifest: &str) -> Option<SmolStr> {
	MediaType::Toml
		.deserialize::<Value>(manifest.as_bytes())
		.ok()?
		.get("package")?
		.get("name")?
		.as_str()
		.ok()?
		.replace('-', "_")
		.xmap(SmolStr::from)
		.xsome()
}

/// The folder holding `path`, empty for the root.
fn parent(path: &str) -> SmolPath {
	SmolPath::new(path).parent().unwrap_or_default()
}

/// `path` from within `folder`, which holds it.
fn beneath<'a>(path: &'a str, folder: &str) -> &'a str {
	path.strip_prefix(folder)
		.unwrap_or(path)
		.trim_start_matches('/')
}

#[cfg(test)]
mod test {
	use super::*;

	/// A file is built under what declares it and each module above it, and
	/// one declared twice under neither's condition.
	#[beet::test]
	fn a_file_is_built_under_what_declares_it() {
		let temp = TempDir::new().unwrap();
		for (path, text) in [
			("Cargo.toml", "[package]\nname = \"shop\"\n"),
			(
				"src/lib.rs",
				"#[cfg(unix)]\npub mod till;\n#[cfg(test)]\nmod fixtures;\nmod cart;",
			),
			// says nothing of a condition
			("src/main.rs", "mod fixtures;"),
			("src/till/mod.rs", "#[cfg(feature = \"bell\")]\nmod bell;"),
			("src/till/bell.rs", ""),
			("src/fixtures.rs", ""),
			("src/cart.rs", ""),
			("tests/shop.rs", ""),
		] {
			fs_ext::write(format!("{}/{path}", temp.path()), text).unwrap();
		}
		let side =
			SourceTree::open(&SmolPath::new(temp.path().to_string())).unwrap();
		let mut crates = SourceCrates::new(&side, &side);
		let mut conditions = |path: &str| {
			let (conditions, among_tests) = crates.conditions(&side, path);
			(conditions.join(" "), among_tests)
		};
		conditions("src/till/bell.rs")
			.xpect_eq(("unix feature = \"bell\"".to_string(), false));
		conditions("src/fixtures.rs").xpect_eq((String::new(), false));
		conditions("src/cart.rs").xpect_eq((String::new(), false));
		conditions("tests/shop.rs").xpect_eq((String::new(), true));
	}
}
