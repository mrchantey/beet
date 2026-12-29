//! [`Patch`], a unified diff or git patch read into its repositories, files
//! and hunks.
use super::view::PatchLinks;
use beet_core::prelude::*;
use core::iter::Peekable;

/// A unified diff or git patch: its files grouped by the repository each was
/// made in, each file's hunks as written.
///
/// A patch may name where its files came from in a header block above them,
/// `Key: value` lines outside any file's diff, which `git apply` passes over
/// as commentary. `Repository` starts a group, the rest describe it:
///
/// ```text
/// Repository: beet
/// Root: /runners/r1/repos/beet
/// Machine: rainbow-cat
/// Base: 5ebb72b54
///
/// diff --git a/beet/crates/x.rs b/beet/crates/x.rs
/// ```
///
/// - `Repository`: its name, and the leading folder its files' paths carry,
///   so one patch of several repositories applies from the folder holding
///   them all, a path read without it.
/// - `Root`: where it is checked out, the folder its files open from.
/// - `Machine`: the machine `Root` is on.
/// - `Base`: the revision the diff is taken from.
///
/// A patch naming none is one group with no name.
#[derive(
	Debug, Default, Clone, PartialEq, Reflect, Component, Serialize, Deserialize,
)]
#[reflect(Component, Default, Serialize, Deserialize)]
pub struct Patch {
	/// The repositories, in the order written.
	pub repositories: Vec<PatchRepository>,
}

/// The files of one repository a [`Patch`] holds, and where they came from.
#[derive(
	Debug, Default, Clone, PartialEq, Eq, Reflect, Serialize, Deserialize,
)]
pub struct PatchRepository {
	/// Its name, `None` for a patch naming none.
	pub name: Option<SmolStr>,
	/// Where it is checked out, an absolute path.
	pub root: Option<String>,
	/// The machine its root is on.
	pub machine: Option<SmolStr>,
	/// The revision the diff is taken from.
	pub base: Option<SmolStr>,
	/// Its files, in the order written.
	pub files: Vec<FilePatch>,
}

/// One file's change in a [`Patch`].
#[derive(
	Debug, Default, Clone, PartialEq, Eq, Reflect, Serialize, Deserialize,
)]
pub struct FilePatch {
	/// Its path in its repository, after the change, or before it for a
	/// removed file.
	pub path: String,
	/// What happened to it.
	pub change: FileChange,
	/// Whether its content is binary, so it has no hunks to show.
	pub binary: bool,
	/// Its hunks, in file order.
	pub hunks: Vec<Hunk>,
}

/// What a change did to a file.
#[derive(
	Debug, Default, Clone, PartialEq, Eq, Reflect, Serialize, Deserialize,
)]
pub enum FileChange {
	/// Edited in place.
	#[default]
	Modified,
	/// Created.
	Added,
	/// Deleted.
	Removed,
	/// Moved from `from`, its path before.
	Renamed {
		/// Its path before the change.
		from: String,
	},
	/// Copied from `from`.
	Copied {
		/// The path it was copied from.
		from: String,
	},
}

/// One hunk of a [`FilePatch`]: a run of lines changed, with the lines around
/// them kept as context.
#[derive(
	Debug, Default, Clone, PartialEq, Eq, Reflect, Serialize, Deserialize,
)]
pub struct Hunk {
	/// Its first line in the file before, from `1`, `0` for a file created.
	pub old_start: u32,
	/// How many lines of the file before it spans.
	pub old_len: u32,
	/// Its first line in the file after, from `1`, `0` for a file removed.
	pub new_start: u32,
	/// How many lines of the file after it spans.
	pub new_len: u32,
	/// What its header names after its ranges, ie the enclosing `fn`.
	pub section: String,
	/// Its lines as written, each led by its sign, `+`, `-`, ` ` or `\`, and
	/// ending in a newline.
	pub lines: String,
}

impl Patch {
	/// Read `text`, a unified diff or git patch (see the type docs).
	///
	/// ## Errors
	/// Errors on a hunk header that does not read.
	pub fn parse(text: &str) -> Result<Self> {
		let mut patch = Self::default();
		let mut lines = text.lines().peekable();
		while let Some(line) = lines.next() {
			if let Some(paths) = line.strip_prefix("diff --git ") {
				let file = FilePatch::read_git(paths, &mut lines)?;
				patch.push(file);
			} else if line.starts_with("--- ")
				&& lines.peek().is_some_and(|next| next.starts_with("+++ "))
			{
				// a plain unified diff, no git header above it
				let file = FilePatch::read_unified(line, &mut lines)?;
				patch.push(file);
			} else if let Some((key, value)) = Self::header(line) {
				patch.describe(key, value);
			}
		}
		patch.xok()
	}

	/// Every file, with the repository holding it.
	pub fn files(
		&self,
	) -> impl Iterator<Item = (&PatchRepository, &FilePatch)> {
		self.repositories.iter().flat_map(|repository| {
			repository.files.iter().map(move |file| (repository, file))
		})
	}

	/// The id on a drawn patch's page that `name` lands on: a file's section
	/// where `name` ends its path, ie `src/goal.rs`, else the first hunk
	/// adding a line that declares it, ie `Goal::merged` or `PatchParser`.
	/// `None` where the patch holds neither.
	pub fn anchor(&self, name: &str) -> Option<String> {
		let name = name.trim_end_matches("()");
		if name.is_empty() {
			return None;
		}
		let file = self.files().find(|(repository, file)| {
			let path = PatchLinks::file_id(repository, file);
			path.strip_suffix(name)
				.is_some_and(|rest| rest.is_empty() || rest.ends_with('/'))
		});
		if let Some((repository, file)) = file {
			return PatchLinks::file_id(repository, file).xsome();
		}
		let ident = name.rsplit("::").next().unwrap_or(name);
		self.files().find_map(|(repository, file)| {
			file.hunks
				.iter()
				.find(|hunk| hunk.declares(ident))
				.map(|hunk| PatchLinks::hunk_id(repository, file, hunk))
		})
	}

	/// The key and value of a header line, `None` for any other line.
	fn header(line: &str) -> Option<(&str, &str)> {
		let (key, value) = line.split_once(": ")?;
		matches!(key, "Repository" | "Root" | "Machine" | "Base")
			.then(|| (key, value.trim()))
			.filter(|(_, value)| !value.is_empty())
	}

	/// Apply the header `key`, a `Repository` starting a group.
	fn describe(&mut self, key: &str, value: &str) {
		if key == "Repository" {
			self.repositories.push(PatchRepository {
				name: Some(value.into()),
				..default()
			});
			return;
		}
		let repository = self.current();
		match key {
			"Root" => repository.root = Some(value.to_string()),
			"Machine" => repository.machine = Some(value.into()),
			"Base" => repository.base = Some(value.into()),
			_ => {}
		}
	}

	/// The group being written, an unnamed one where none is.
	fn current(&mut self) -> &mut PatchRepository {
		if self.repositories.is_empty() {
			self.repositories.push(default());
		}
		self.repositories.last_mut().unwrap()
	}

	/// Add `file` to the current group, its path read without the group's
	/// leading folder.
	fn push(&mut self, mut file: FilePatch) {
		let repository = self.current();
		if let Some(name) = &repository.name {
			let prefix = format!("{name}/");
			let strip = |path: &mut String| {
				if let Some(stripped) = path.strip_prefix(&prefix) {
					*path = stripped.to_string();
				}
			};
			strip(&mut file.path);
			match &mut file.change {
				FileChange::Renamed { from } | FileChange::Copied { from } => {
					strip(from)
				}
				_ => {}
			}
		}
		repository.files.push(file);
	}
}

impl FilePatch {
	/// The lines added and removed across its hunks.
	pub fn counts(&self) -> (usize, usize) {
		self.hunks.iter().fold((0, 0), |(added, removed), hunk| {
			let (hunk_added, hunk_removed) = hunk.counts();
			(added + hunk_added, removed + hunk_removed)
		})
	}

	/// The file's name, its path's last segment.
	pub fn name(&self) -> &str {
		self.path.rsplit('/').next().unwrap_or(&self.path)
	}

	/// The file a `diff --git <paths>` line opens, read through its extended
	/// header and hunks.
	fn read_git<'a>(
		paths: &str,
		lines: &mut Peekable<impl Iterator<Item = &'a str>>,
	) -> Result<Self> {
		let (mut old, mut new) = Self::git_paths(paths);
		let mut change = None;
		let mut renamed_from = None;
		let mut copied_from = None;
		let mut binary = false;
		let mut hunks = Vec::new();
		while let Some(line) = lines.peek().copied() {
			if line.starts_with("diff --git ") || Patch::header(line).is_some()
			{
				break;
			}
			lines.next();
			if line.starts_with("new file mode") {
				change = Some(FileChange::Added);
			} else if line.starts_with("deleted file mode") {
				change = Some(FileChange::Removed);
			} else if let Some(path) = line.strip_prefix("rename from ") {
				renamed_from = Some(Self::unquote(path));
			} else if let Some(path) = line.strip_prefix("rename to ") {
				new = Some(Self::unquote(path));
			} else if let Some(path) = line.strip_prefix("copy from ") {
				copied_from = Some(Self::unquote(path));
			} else if let Some(path) = line.strip_prefix("copy to ") {
				new = Some(Self::unquote(path));
			} else if let Some(path) = line.strip_prefix("--- ") {
				old = Self::side(path);
			} else if let Some(path) = line.strip_prefix("+++ ") {
				new = Self::side(path);
			} else if line.starts_with("Binary files ")
				|| line == "GIT binary patch"
			{
				binary = true;
			} else if line.starts_with("@@ ") {
				hunks.push(Hunk::read(line, lines)?);
			}
		}
		let change = match (change, renamed_from, copied_from) {
			(Some(change), ..) => change,
			(None, Some(from), _) => FileChange::Renamed { from },
			(None, None, Some(from)) => FileChange::Copied { from },
			(None, None, None) => FileChange::Modified,
		};
		Self::new(old, new, change, binary, hunks).xok()
	}

	/// The file a plain unified diff's `--- <old>` line opens.
	fn read_unified<'a>(
		old_line: &str,
		lines: &mut Peekable<impl Iterator<Item = &'a str>>,
	) -> Result<Self> {
		let old = Self::side(&old_line["--- ".len()..]);
		let new = lines
			.next()
			.and_then(|line| line.strip_prefix("+++ "))
			.and_then(Self::side);
		let mut hunks = Vec::new();
		while let Some(line) = lines.peek().copied() {
			if !line.starts_with("@@ ") {
				break;
			}
			lines.next();
			hunks.push(Hunk::read(line, lines)?);
		}
		Self::new(old, new, FileChange::Modified, false, hunks).xok()
	}

	/// A file from its paths either side, a missing side making it added or
	/// removed.
	fn new(
		old: Option<String>,
		new: Option<String>,
		change: FileChange,
		binary: bool,
		hunks: Vec<Hunk>,
	) -> Self {
		let (path, change) = match (old, new) {
			(None, Some(new)) => (new, FileChange::Added),
			(Some(old), None) => (old, FileChange::Removed),
			(Some(old), Some(new)) => {
				let change = match change {
					FileChange::Modified if old != new => {
						FileChange::Renamed { from: old }
					}
					change => change,
				};
				(new, change)
			}
			(None, None) => (String::new(), change),
		};
		// a mode change alone names the same path either side
		let change = match change {
			FileChange::Renamed { from } | FileChange::Copied { from }
				if from == path =>
			{
				FileChange::Modified
			}
			change => change,
		};
		Self {
			path,
			change,
			binary,
			hunks,
		}
	}

	/// The two paths of a `diff --git a/<old> b/<new>` line, its sides'
	/// prefixes removed. An unquoted path may hold a space, so the line is
	/// read as two equal halves where it can be.
	fn git_paths(paths: &str) -> (Option<String>, Option<String>) {
		if paths.starts_with('"') {
			let (old, rest) = Self::quoted(paths);
			let new = rest.trim_start();
			let new = match new.starts_with('"') {
				true => Self::quoted(new).0,
				false => new.to_string(),
			};
			return (Self::side(&old), Self::side(&new));
		}
		// `a/<path> b/<path>`, the same path either side
		let half = paths.len().saturating_sub(1) / 2;
		if paths.len() % 2 == 1
			&& paths.is_char_boundary(half)
			&& paths.as_bytes().get(half) == Some(&b' ')
			&& Self::strip_side(&paths[..half])
				== Self::strip_side(&paths[half + 1..])
		{
			return (
				Self::side(&paths[..half]),
				Self::side(&paths[half + 1..]),
			);
		}
		match paths.split_once(" b/") {
			Some((old, new)) => {
				(Self::side(old), Self::side(&format!("b/{new}")))
			}
			None => (None, None),
		}
	}

	/// The path a `---`, `+++` or `diff --git` side names, its `a/` or `b/`
	/// removed, `None` for `/dev/null`. A timestamp after a tab is dropped.
	fn side(path: &str) -> Option<String> {
		let path = path.split('\t').next().unwrap_or(path);
		let path = Self::unquote(path);
		(path != "/dev/null").then(|| Self::strip_side(&path).to_string())
	}

	/// `path` without the side prefix git writes, `a/` and `b/`, or a
	/// mnemonic one, `i/`, `w/`, `c/` and `o/`.
	fn strip_side(path: &str) -> &str {
		match path.as_bytes() {
			[b'a' | b'b' | b'i' | b'w' | b'c' | b'o', b'/', ..] => &path[2..],
			_ => path,
		}
	}

	/// `path` as written, read out of the C-style quotes git puts around a
	/// path holding an unusual character.
	fn unquote(path: &str) -> String {
		match path.starts_with('"') {
			true => Self::quoted(path).0,
			false => path.to_string(),
		}
	}

	/// The quoted string `text` opens with, unescaped, and what follows it.
	fn quoted(text: &str) -> (String, &str) {
		let mut bytes = Vec::new();
		let mut chars = text[1..].char_indices();
		while let Some((index, char)) = chars.next() {
			match char {
				'"' => {
					let rest = &text[index + 2..];
					return (
						String::from_utf8_lossy(&bytes).into_owned(),
						rest,
					);
				}
				'\\' => match chars.next().map(|(_, escaped)| escaped) {
					Some('n') => bytes.push(b'\n'),
					Some('t') => bytes.push(b'\t'),
					Some(digit @ '0'..='7') => {
						// three octal digits, one byte of a utf-8 sequence
						let mut value = digit as u32 - '0' as u32;
						for _ in 0..2 {
							if let Some((_, digit @ '0'..='7')) = chars.next() {
								value = value * 8 + (digit as u32 - '0' as u32);
							}
						}
						bytes.push(value as u8);
					}
					Some(other) => {
						let mut buffer = [0u8; 4];
						bytes.extend(other.encode_utf8(&mut buffer).as_bytes());
					}
					None => {}
				},
				other => {
					let mut buffer = [0u8; 4];
					bytes.extend(other.encode_utf8(&mut buffer).as_bytes());
				}
			}
		}
		(String::from_utf8_lossy(&bytes).into_owned(), "")
	}
}

impl Hunk {
	/// Whether it adds a line declaring `ident`: a keyword before it, ie
	/// `fn ident`, or a type after it, ie a field `ident: u32`.
	fn declares(&self, ident: &str) -> bool {
		const KEYWORDS: [&str; 11] = [
			"fn",
			"struct",
			"enum",
			"trait",
			"type",
			"const",
			"static",
			"mod",
			"def",
			"class",
			"macro_rules!",
		];
		self.lines
			.lines()
			.filter_map(|line| line.strip_prefix('+'))
			.any(|line| {
				let words = line
					.split(|char: char| {
						!(char.is_alphanumeric()
							|| matches!(char, '_' | ':' | '!'))
					})
					.filter(|word| !word.is_empty())
					.collect::<Vec<_>>();
				let field = line
					.trim_start()
					.trim_start_matches("pub ")
					.strip_prefix(ident)
					.is_some_and(|rest| rest.starts_with(": "));
				field
					|| words.windows(2).any(|pair| {
						KEYWORDS.contains(&pair[0])
							&& pair[1].trim_end_matches(':') == ident
					})
			})
	}

	/// The lines it adds and removes.
	pub fn counts(&self) -> (usize, usize) {
		self.lines.lines().fold((0, 0), |(added, removed), line| {
			match line.as_bytes().first() {
				Some(b'+') => (added + 1, removed),
				Some(b'-') => (added, removed + 1),
				_ => (added, removed),
			}
		})
	}

	/// Its line in the file after, or before for a file removed: where an
	/// editor opens it.
	pub fn line(&self) -> u32 {
		match self.new_start {
			0 => self.old_start.max(1),
			start => start,
		}
	}

	/// Whether `line` of the file after falls within it.
	pub fn holds(&self, line: u32) -> bool {
		line >= self.new_start && line < self.new_start + self.new_len.max(1)
	}

	/// Its header as written, ie `@@ -10,5 +12,7 @@ fn foo()`.
	pub fn header(&self) -> String {
		let range = |start: u32, len: u32| match len {
			1 => format!("{start}"),
			len => format!("{start},{len}"),
		};
		let header = format!(
			"@@ -{} +{} @@",
			range(self.old_start, self.old_len),
			range(self.new_start, self.new_len)
		);
		match self.section.is_empty() {
			true => header,
			false => format!("{header} {}", self.section),
		}
	}

	/// The hunk `header` opens, its lines read from `lines` by the counts the
	/// header gives.
	fn read<'a>(
		header: &str,
		lines: &mut Peekable<impl Iterator<Item = &'a str>>,
	) -> Result<Self> {
		let (ranges, section) =
			header["@@ ".len()..].split_once(" @@").ok_or_else(|| {
				bevyhow!("a hunk header does not read: `{header}`")
			})?;
		let (old, new) = ranges.split_once(' ').ok_or_else(|| {
			bevyhow!("a hunk header does not read: `{header}`")
		})?;
		let range = |range: &str, sign: char| -> Result<(u32, u32)> {
			let range = range.strip_prefix(sign).ok_or_else(|| {
				bevyhow!("a hunk header does not read: `{header}`")
			})?;
			match range.split_once(',') {
				Some((start, len)) => (start.parse()?, len.parse()?),
				None => (range.parse()?, 1),
			}
			.xok()
		};
		let (old_start, old_len) = range(old, '-')?;
		let (new_start, new_len) = range(new, '+')?;
		let (mut old_left, mut new_left) = (old_len, new_len);
		let mut body = String::new();
		while old_left > 0 || new_left > 0 {
			let Some(line) = lines.peek().copied() else {
				break;
			};
			match line.as_bytes().first() {
				Some(b' ') | None => {
					old_left = old_left.saturating_sub(1);
					new_left = new_left.saturating_sub(1);
				}
				Some(b'-') => old_left = old_left.saturating_sub(1),
				Some(b'+') => new_left = new_left.saturating_sub(1),
				Some(b'\\') => {}
				// a line no hunk holds: it ended short
				Some(_) => break,
			}
			lines.next();
			// a blank context line some tools write without its space
			match line.is_empty() {
				true => body.push(' '),
				false => body.push_str(line),
			}
			body.push('\n');
		}
		// `\ No newline at end of file` after the last line
		while let Some(line) =
			lines.peek().filter(|line| line.starts_with('\\'))
		{
			body.push_str(line);
			body.push('\n');
			lines.next();
		}
		Self {
			old_start,
			old_len,
			new_start,
			new_len,
			section: section.trim().to_string(),
			lines: body,
		}
		.xok()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	const TWO_REPOSITORIES: &str = "\
Repository: beet
Root: /runners/r1/repos/beet
Machine: rainbow-cat
Base: 5ebb72b54

diff --git a/beet/src/lib.rs b/beet/src/lib.rs
index 1111111..2222222 100644
--- a/beet/src/lib.rs
+++ b/beet/src/lib.rs
@@ -1,3 +1,4 @@ mod a;
 mod a;
+mod b;
 mod c;
 mod d;
@@ -20,2 +21,2 @@ fn main() {
-	old();
+	new();
 }
diff --git a/beet/src/old name.rs b/beet/src/new name.rs
similarity index 90%
rename from src/old name.rs
rename to src/new name.rs
Repository: beet_linux
Root: /runners/r1/repos/beet_linux

diff --git a/beet_linux/README.md b/beet_linux/README.md
new file mode 100644
--- /dev/null
+++ b/beet_linux/README.md
@@ -0,0 +1,2 @@
+# Linux
+
diff --git a/beet_linux/logo.png b/beet_linux/logo.png
deleted file mode 100644
Binary files a/beet_linux/logo.png and /dev/null differ
";

	#[beet_core::test]
	fn reads_repositories() {
		let patch = Patch::parse(TWO_REPOSITORIES).unwrap();
		patch.repositories.len().xpect_eq(2);
		let beet = &patch.repositories[0];
		beet.name.as_deref().xpect_eq(Some("beet"));
		beet.root
			.as_deref()
			.xpect_eq(Some("/runners/r1/repos/beet"));
		beet.machine.as_deref().xpect_eq(Some("rainbow-cat"));
		beet.base.as_deref().xpect_eq(Some("5ebb72b54"));
		let linux = &patch.repositories[1];
		linux.machine.xpect_none();
		patch
			.files()
			.map(|(_, file)| (file.path.as_str(), file.change.clone()))
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				("src/lib.rs", FileChange::Modified),
				("src/new name.rs", FileChange::Renamed {
					from: "src/old name.rs".into(),
				}),
				("README.md", FileChange::Added),
				("logo.png", FileChange::Removed),
			]);
		linux.files[1].binary.xpect_true();
	}

	#[beet_core::test]
	fn reads_hunks() {
		let patch = Patch::parse(TWO_REPOSITORIES).unwrap();
		let lib = &patch.repositories[0].files[0];
		lib.hunks.len().xpect_eq(2);
		lib.counts().xpect_eq((2, 1));
		let hunk = &lib.hunks[1];
		(hunk.old_start, hunk.old_len, hunk.new_start, hunk.new_len)
			.xpect_eq((20, 2, 21, 2));
		hunk.section.as_str().xpect_eq("fn main() {");
		hunk.lines.as_str().xpect_eq("-\told();\n+\tnew();\n }\n");
		hunk.header().xpect_eq("@@ -20,2 +21,2 @@ fn main() {");
		hunk.holds(22).xpect_true();
		hunk.holds(23).xpect_false();
		let readme = &patch.repositories[1].files[0];
		readme.hunks[0].line().xpect_eq(1);
		readme.counts().xpect_eq((2, 0));
	}

	/// A patch naming no repository is one unnamed group, its paths as
	/// written.
	#[beet_core::test]
	fn reads_a_plain_diff() {
		let patch = Patch::parse(
			"--- a/notes.txt\n+++ b/notes.txt\n@@ -1 +1 @@\n-beets\n+red beets\n\\ No newline at end of file\n",
		)
		.unwrap();
		patch.repositories.len().xpect_eq(1);
		patch.repositories[0].name.xpect_none();
		let file = &patch.repositories[0].files[0];
		file.path.as_str().xpect_eq("notes.txt");
		file.counts().xpect_eq((1, 1));
		file.hunks[0].lines.as_str().xpect_contains("\\ No newline");
	}

	#[beet_core::test]
	fn reads_quoted_paths() {
		FilePatch::git_paths(r#""a/caf\303\251.md" "b/caf\303\251.md""#)
			.xpect_eq((Some("café.md".into()), Some("café.md".into())));
		FilePatch::git_paths("a/x y.md b/x y.md")
			.xpect_eq((Some("x y.md".into()), Some("x y.md".into())));
	}

	#[beet_core::test]
	fn refuses_a_broken_hunk_header() {
		Patch::parse("--- a/x\n+++ b/x\n@@ -1 @@\n")
			.unwrap_err()
			.to_string()
			.xpect_contains("does not read");
	}

	/// A name lands on the file whose path it ends, else on the hunk
	/// declaring it, a mention alone landing nowhere.
	#[beet_core::test]
	fn anchors_a_name() {
		let patch = Patch::parse("Repository: beet\n\ndiff --git a/src/rows.rs b/src/rows.rs\n--- a/src/rows.rs\n+++ b/src/rows.rs\n@@ -1,1 +1,2 @@\n one\n+use Other;\n@@ -9,1 +10,3 @@\n two\n+\tpub fn read() {}\n+\tpub kept: u32,\n").unwrap();
		let anchor = |name: &str| patch.anchor(name);
		anchor("rows.rs").unwrap().xpect_eq("beet/src/rows.rs");
		let hunk = anchor("Rows::read").unwrap();
		hunk.as_str().xpect_starts_with("beet/src/rows.rs:");
		anchor("Rows::kept").unwrap().xpect_eq(hunk);
		for name in ["ows.rs", "Other", "", "one"] {
			anchor(name).xpect_none();
		}
	}
}
