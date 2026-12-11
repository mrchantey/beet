//! The identity of a branch and what a branch holds: [`Branch`],
//! [`SourceBranch`], [`SourceCommit`], [`EntryDocument`] and [`Files`].
use crate::prelude::*;
use alloc::collections::BTreeMap;

/// `org.beet.core#branch`, the identity of a branch record and of the package
/// record compiled from it, rkey `<package>:<branch>`, ie `todos:main`.
#[derive(
	Debug,
	Clone,
	PartialEq,
	Eq,
	Component,
	Reflect,
	LexiconDef,
	Serialize,
	Deserialize,
)]
#[reflect(Component, LexiconDef, Serialize, Deserialize)]
pub struct Branch {
	/// The package.
	pub package: PackageName,
	/// The branch.
	pub name: BranchName,
}

impl Branch {
	/// The branch `name` of `package`.
	pub fn new(package: PackageName, name: BranchName) -> Self {
		Self { package, name }
	}

	/// The rkey a branch record and its package record live at.
	pub fn rkey(&self) -> Rkey {
		Rkey::parse(&format!("{}:{}", self.package, self.name))
			.expect("a package and branch name are rkey safe")
	}
}

/// `org.beet.core#sourceBranch`, on a package record and kept by its releases:
/// the branch record it was compiled from, as it was. A staleness check, never
/// a hop a reader follows: the package record is stale exactly when the
/// branch's current cid is no longer this one.
#[derive(
	Debug,
	Clone,
	PartialEq,
	Eq,
	Component,
	Reflect,
	LexiconDef,
	Serialize,
	Deserialize,
)]
#[reflect(Component, LexiconDef, Serialize, Deserialize)]
pub struct SourceBranch(pub StrongRef);

impl SourceBranch {
	/// Whether the branch record at `current` is not the one compiled.
	pub fn is_stale(&self, current: &Cid) -> bool { &self.0.cid != current }
}

/// `org.beet.core#sourceCommit`, on a package record and kept by its
/// releases: the git commit its sources were compiled from, where git
/// answered. Absent where it did not (a browser's compile, a directory in no
/// repository), since a package works with no version control present.
/// `dirty` says the working tree held changes the commit does not, so the
/// commit alone does not reproduce the record.
#[derive(
	Debug,
	Clone,
	PartialEq,
	Eq,
	Component,
	Reflect,
	LexiconDef,
	Serialize,
	Deserialize,
)]
#[reflect(Component, LexiconDef, Serialize, Deserialize)]
pub struct SourceCommit {
	/// The checked out commit, `git rev-parse HEAD`.
	pub commit: SmolStr,
	/// Whether the tree held uncommitted changes, tracked or untracked and
	/// not ignored.
	pub dirty: bool,
}

/// `<commit>`, `-dirty` appended for a dirty tree, as `git describe` writes
/// it.
impl core::fmt::Display for SourceCommit {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self.dirty {
			true => write!(f, "{}-dirty", self.commit),
			false => write!(f, "{}", self.commit),
		}
	}
}

/// `org.beet.core#entryDocument`, on a branch record, a package record and a
/// release: the document a runtime activates, its path in [`Files`], ie
/// `main.bsx`. Named because a runtime given a scope and a package name has
/// nothing else to find it by, and because one directory may hold several
/// entries (`main-v1.bsx`, `main-v2.bsx`), the one compiled being the one
/// named.
#[derive(
	Debug,
	Clone,
	PartialEq,
	Eq,
	Component,
	Reflect,
	LexiconDef,
	Serialize,
	Deserialize,
)]
#[reflect(Component, LexiconDef, Serialize, Deserialize)]
pub struct EntryDocument(pub FwdPath);

/// `org.beet.core#files`, on a branch record, a package record and a release:
/// every file of the package by its path, extension kept, so `Card.bsx` and
/// `Card.md` are two files, each naming its blob. A file whose media type has
/// a parser is a document and compiles into a scene; any other is loaded as
/// its blob. Holding a [`BlobRef`] is what keeps each retained.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Component,
	Reflect,
	LexiconDef,
	Serialize,
	Deserialize,
)]
#[reflect(Component, Default, LexiconDef, Serialize, Deserialize)]
pub struct Files(pub BTreeMap<FwdPath, BlobRef>);

impl Files {
	/// Every path that names `path` with its extension left off, ie
	/// `layouts/Article.bsx` for `layouts/Article`: the file itself where it
	/// exists, else every file of that stem.
	pub fn completions(&self, path: &FwdPath) -> Vec<FwdPath> {
		Self::completions_among(self.0.keys(), path)
	}

	/// [`completions`](Self::completions) of `path` among `paths`, any set
	/// of names a reference may take, ie a dependency's exported names.
	pub fn completions_among<'a>(
		paths: impl IntoIterator<Item = &'a FwdPath>,
		path: &FwdPath,
	) -> Vec<FwdPath> {
		let prefix = format!("{path}.");
		let mut found = Vec::new();
		for candidate in paths {
			if candidate == path {
				return vec![path.clone()];
			}
			if candidate
				.as_str()
				.strip_prefix(prefix.as_str())
				.is_some_and(|extension| !extension.contains('/'))
			{
				found.push(candidate.clone());
			}
		}
		found
	}
}
