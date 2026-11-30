//! [`GitIgnore`]: the paths a package root's `.gitignore` and `.beetignore`
//! leave out of its listing.
use beet_core::prelude::*;

/// The patterns of a package root's `.gitignore` and `.beetignore`: a path
/// git ignores is a download, a build output or the machine's own, and one
/// beet ignores is kept but no part of this package (another package's
/// directory, a crate's tests), so the compiler lists none of them.
///
/// The grammar is git's, for one file at the root: blank lines and `#`
/// comments skipped, `!` re-including, a trailing `/` matching a directory
/// alone, a pattern with a `/` before its end anchored to the root and any
/// other matching a name at any depth, `*` and `?` within a segment and `**`
/// across them. The last pattern matching a path decides it, and a directory
/// ignored is never walked, so nothing beneath it is re-included, as in git.
#[derive(Debug, Default, Clone)]
pub(super) struct GitIgnore {
	patterns: Vec<Pattern>,
}

#[derive(Debug, Clone)]
struct Pattern {
	/// The glob, its leading `/` and trailing `/` removed.
	glob: SmolStr,
	/// Whether it re-includes what an earlier pattern ignored.
	negated: bool,
	/// Whether it matches a directory alone.
	dir_only: bool,
	/// Whether it matches from the root rather than a name at any depth.
	anchored: bool,
}

impl GitIgnore {
	/// The files the patterns are read from, at a package's root, in order:
	/// git's own, then beet's, which says what a package leaves out that git
	/// keeps, ie the directories of other packages a root holds.
	pub const FILES: [&'static str; 2] = [".gitignore", ".beetignore"];

	/// Every pattern of `other` after this one's, so `other` decides a path
	/// both match.
	pub fn chain(mut self, other: Self) -> Self {
		self.patterns.extend(other.patterns);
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
				let (dir_only, line) = match line.strip_suffix('/') {
					Some(rest) => (true, rest),
					None => (false, line),
				};
				let anchored = line.contains('/');
				Pattern {
					glob: line.trim_start_matches('/').into(),
					negated,
					dir_only,
					anchored,
				}
			})
			.collect();
		Self { patterns }
	}

	/// Whether `path`, relative to the root, is ignored, `is_dir` saying
	/// whether it names a directory.
	pub fn ignores(&self, path: &str, is_dir: bool) -> bool {
		let name = path.rsplit('/').next().unwrap_or(path);
		self.patterns
			.iter()
			.filter(|pattern| is_dir || !pattern.dir_only)
			.filter(|pattern| match pattern.anchored {
				true => glob_match(&pattern.glob, path),
				false => glob_match(&pattern.glob, name),
			})
			.last()
			.is_some_and(|pattern| !pattern.negated)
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
	}
}
