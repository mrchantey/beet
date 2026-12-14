//! [`GitIgnore`]: the patterns a package's listing leaves out, in
//! `.gitignore`'s grammar.
use beet_core::prelude::*;

/// Patterns in `.gitignore`'s grammar, the workspace's file or an entry's
/// [`PackageIgnore::paths`], matched against a package's paths beneath
/// [`with_prefix`](Self::with_prefix): a path git ignores is a download, a
/// build output or the machine's own, and one an entry names is kept but no
/// part of its package, so the compiler lists none of them.
///
/// The grammar is git's, for one file: blank lines and `#`
/// comments skipped, `!` re-including, a trailing `/` matching a folder
/// alone, a pattern with a `/` before its end anchored to the root and any
/// other matching a name at any depth, `*` and `?` within a segment and `**`
/// across them. The last pattern matching a path decides it, and a folder
/// ignored is never walked, so nothing beneath it is re-included, as in git.
#[derive(Debug, Default, Clone)]
pub(super) struct GitIgnore {
	patterns: Vec<Pattern>,
	/// What a package path is joined beneath before it is matched.
	prefix: FwdPath,
}

#[derive(Debug, Clone)]
struct Pattern {
	/// The glob, its leading `/` and trailing `/` removed.
	glob: SmolStr,
	/// Whether it re-includes what an earlier pattern ignored.
	negated: bool,
	/// Whether it matches a folder alone.
	folder_only: bool,
	/// Whether it matches from the root rather than a name at any depth.
	anchored: bool,
}

impl GitIgnore {
	/// These patterns matched against a package's paths beneath `prefix`,
	/// the package's place relative to the file's directory.
	#[cfg(any(test, feature = "std"))]
	pub fn with_prefix(mut self, prefix: FwdPath) -> Self {
		self.prefix = prefix;
		self
	}

	/// Read `text`, a `.gitignore`.
	pub fn parse(text: &str) -> Self {
		let patterns = text
			.lines()
			.map(str::trim_end)
			.filter(|line| !line.is_empty() && !line.starts_with('#'))
			.map(|line| {
				let (negated, line) = match line.strip_prefix('!') {
					Some(rest) => (true, rest),
					None => (false, line.strip_prefix('\\').unwrap_or(line)),
				};
				let (folder_only, line) = match line.strip_suffix('/') {
					Some(rest) => (true, rest),
					None => (false, line),
				};
				let anchored = line.contains('/');
				Pattern {
					glob: line.trim_start_matches('/').into(),
					negated,
					folder_only,
					anchored,
				}
			})
			.collect();
		Self {
			patterns,
			prefix: default(),
		}
	}

	/// Whether `path`, a package path, is ignored, `is_folder` saying whether
	/// it names a folder: `None` where no pattern matches it.
	pub fn decide(&self, path: &str, is_folder: bool) -> Option<bool> {
		let path = match self.prefix.is_empty() {
			true => path.to_string(),
			false => format!("{}/{path}", self.prefix),
		};
		let name = path.rsplit('/').next().unwrap_or(&path);
		self.patterns
			.iter()
			.filter(|pattern| is_folder || !pattern.folder_only)
			.filter(|pattern| match pattern.anchored {
				true => glob_match(&pattern.glob, &path),
				false => glob_match(&pattern.glob, name),
			})
			.last()
			.map(|pattern| !pattern.negated)
	}

	/// Whether `path`, a package path naming a file, is left out: a folder
	/// above it ignored, which a listing never walks, or the file itself.
	pub fn excludes(&self, path: &FwdPath) -> bool {
		let segments = path.as_str().split('/').collect::<Vec<_>>();
		(1..segments.len()).any(|depth| {
			self.decide(&segments[..depth].join("/"), true) == Some(true)
		}) || self.decide(path.as_str(), false) == Some(true)
	}

	/// Whether `path` is ignored, as [`decide`](Self::decide) answers.
	#[cfg(test)]
	fn ignores(&self, path: &str, is_folder: bool) -> bool {
		self.decide(path, is_folder).unwrap_or(false)
	}
}

/// Whether `text` matches `glob`: `*` and `?` within a segment, `**` across
/// them.
fn glob_match(glob: &str, text: &str) -> bool {
	fn walk(glob: &[u8], text: &[u8]) -> bool {
		match glob {
			[] => text.is_empty(),
			[b'*', b'*', b'/', rest @ ..] => {
				walk(rest, text)
					|| text
						.iter()
						.enumerate()
						.filter(|(_, byte)| **byte == b'/')
						.any(|(index, _)| walk(rest, &text[index + 1..]))
			}
			[b'*', b'*', rest @ ..] => {
				(0..=text.len()).any(|index| walk(rest, &text[index..]))
			}
			[b'*', rest @ ..] => (0..=text.len())
				.take_while(|index| *index == 0 || text[index - 1] != b'/')
				.any(|index| walk(rest, &text[index..])),
			[b'?', rest @ ..] => {
				text.first().is_some_and(|byte| *byte != b'/')
					&& walk(rest, &text[1..])
			}
			[byte, rest @ ..] => {
				text.first() == Some(byte) && walk(rest, &text[1..])
			}
		}
	}
	walk(glob.as_bytes(), text.as_bytes())
}

#[cfg(test)]
mod test {
	use super::*;

	#[beet_core::test]
	fn reads_the_patterns_git_does() {
		let ignore = GitIgnore::parse(
			"# downloads\nassets\n!examples/beetmania/assets\nexamples/beetmania/assets/*\n!examples/beetmania/assets/logo\n/target/\n**/.beet/pds\n*.log\nsite/dist\n",
		);
		ignore.ignores("assets", true).xpect_true();
		ignore.ignores("site/assets", true).xpect_true();
		ignore
			.ignores("examples/beetmania/assets", true)
			.xpect_false();
		ignore
			.ignores("examples/beetmania/assets/fonts", true)
			.xpect_true();
		ignore
			.ignores("examples/beetmania/assets/logo", true)
			.xpect_false();
		ignore.ignores("target", true).xpect_true();
		ignore.ignores("target", false).xpect_false();
		ignore.ignores("crates/x/target", true).xpect_false();
		ignore
			.ignores("examples/hello/.beet/pds", true)
			.xpect_true();
		ignore.ignores("logs/run.log", false).xpect_true();
		ignore.ignores("site/dist", true).xpect_true();
		ignore.ignores("site/routes/index.md", false).xpect_false();
		// a package beneath the file matches as the file sees it
		let beneath = ignore.with_prefix(fwd_path!("examples/beetmania"));
		beneath.ignores("assets/fonts", true).xpect_true();
		beneath.ignores("assets/logo", true).xpect_false();
	}
}
