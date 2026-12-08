//! [`DerivedDir`]: the directory of its package a derivation writes into,
//! declared so a compile sees it before anything is derived.
use crate::prelude::*;
use alloc::collections::BTreeMap;
use alloc::collections::BTreeSet;
use bevy::reflect::CreateTypeData;

/// A directory of its package a derivation writes into, and its manifest,
/// the derived document listing what it made there (`DerivationOutputs`).
/// Declaring one is no lock: several derivations may write into one
/// directory, or one beneath another's, each with its own manifest.
///
/// A document's reference into an output dir is valid at compile whether or
/// not the file exists yet, since whether it exists is a freshness question:
/// a file not made yet is a warning, as a stale one is, which is what lets a
/// fresh checkout compile before its first derive. Once every manifest of an
/// output dir holding it exists, a reference none of them lists is refused,
/// so a typo there is caught only after the derivation has run.
///
/// What a manifest lists is a file of the package like any other, however
/// the workspace's `.gitignore` leaves it out, since that says what is
/// committed, never what the package holds: exports reach it, a dependent
/// names it through the dependency's prefix, and a release publishes it. The
/// entry's own [`PackageIgnore::paths`] say what the package holds, so an
/// output they leave out (one computed from a secret, an intermediate, a
/// local preview) is no file of the package, and a reference to it is
/// refused.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	PartialOrd,
	Ord,
	Reflect,
	Serialize,
	Deserialize,
)]
#[reflect(Default, Serialize, Deserialize)]
pub struct DerivedDir {
	/// The directory, every file the derivation writes beneath it.
	pub dir: FwdPath,
	/// The manifest within it.
	pub manifest: FwdPath,
}

impl DerivedDir {
	/// The output dir `dir`, its manifest at `manifest`.
	///
	/// ## Errors
	/// Errors when the manifest is outside the directory.
	pub fn new(dir: FwdPath, manifest: FwdPath) -> Result<Self> {
		let output = Self { dir, manifest };
		if !output.holds(&output.manifest) {
			bevybail!(
				"the manifest `{}` is outside its output dir `{}`",
				output.manifest,
				output.dir
			);
		}
		output.xok()
	}

	/// Whether `path` is beneath the directory.
	pub fn holds(&self, path: &FwdPath) -> bool {
		path.strip_prefix(&self.dir).is_some()
	}
}

/// A derivation's declaration whose outputs a compile sees: registered as
/// type data (`#[reflect(DerivedOutput)]`), its [`DerivedDir`] is read off
/// the value as written in the entry, with no hook run, and hoisted into
/// [`DerivedDirs`].
///
/// A derivation reads its sources from the store it is ensured in, when it
/// derives, never as its document loads, so the references it holds are lazy
/// edges, out of every load set.
pub trait DerivedOutput: FromReflect {
	/// The directory this declaration writes into.
	///
	/// ## Errors
	/// Errors when the declaration names no directory.
	fn derived_dir(&self) -> Result<DerivedDir>;
}

/// The type data of [`DerivedOutput`], read by the compiler's hoist.
#[derive(Debug, Clone, Copy)]
pub struct ReflectDerivedOutput {
	derived_dir: fn(&dyn PartialReflect) -> Result<DerivedDir>,
}

impl ReflectDerivedOutput {
	/// The output dir `value`, one of the type, declares.
	///
	/// ## Errors
	/// Errors when it does not read as one, or names no directory.
	pub fn derived_dir(
		&self,
		value: &dyn PartialReflect,
	) -> Result<DerivedDir> {
		(self.derived_dir)(value)
	}
}

impl<T: DerivedOutput> CreateTypeData<T> for ReflectDerivedOutput {
	fn create_type_data(_input: ()) -> Self {
		Self {
			derived_dir: |value| {
				T::from_reflect(value)
					.ok_or_else(|| {
						bevyhow!(
							"a `{}` declaration does not read as one",
							ShortName::of::<T>()
						)
					})?
					.derived_dir()
			},
		}
	}
}

/// `org.beet.core#derivedDirs`, hoisted from the declarations an entry holds
/// that declare an output dir ([`DerivedOutput`]), each by its manifest, and
/// copied onto the branch and package records so a dependent sees what its
/// dependency derives.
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
pub struct DerivedDirs(pub BTreeSet<DerivedDir>);

impl DerivedDirs {
	/// Add `output`.
	///
	/// ## Errors
	/// Errors when another output dir already keeps its manifest there.
	pub fn insert(&mut self, output: DerivedDir) -> Result {
		if let Some(other) = self
			.0
			.iter()
			.find(|other| other.manifest == output.manifest)
		{
			bevybail!(
				"`{}` is the manifest of two derivations, into `{}` and `{}`: \
				 give each its own directory",
				output.manifest,
				other.dir,
				output.dir
			);
		}
		self.0.insert(output);
		Ok(())
	}

	/// Every output dir holding `path`.
	pub fn holding<'a>(
		&'a self,
		path: &'a FwdPath,
	) -> impl Iterator<Item = &'a DerivedDir> {
		self.0.iter().filter(move |output| output.holds(path))
	}
}

/// `org.beet.core#missingDerivedFiles`, on a package record: each document
/// naming a file of an output dir ([`DerivedDir`]) that is not made
/// yet, by its path, with the files it names. A warning, as a stale derived
/// file is, which `beet check` reports and the next derive clears.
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
pub struct MissingDerivedFiles(pub BTreeMap<FwdPath, BTreeSet<FwdPath>>);

impl MissingDerivedFiles {
	/// The warning for each file a document names that is not made yet.
	pub fn messages(&self) -> impl Iterator<Item = String> + '_ {
		self.0.iter().flat_map(|(document, files)| {
			files.iter().map(move |file| {
				format!(
					"`{document}` names `{file}`, a derived file not made \
					 yet: `<Derive/>` makes it"
				)
			})
		})
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[crate::test]
	fn refuses_a_manifest_outside_its_dir() {
		DerivedDir::new(fwd_path!("assets/logo"), fwd_path!("logo.json"))
			.unwrap_err()
			.to_string()
			.xpect_contains("outside its output dir");
		DerivedDir::new(
			fwd_path!("assets/logo"),
			fwd_path!("assets/logo/a.json"),
		)
		.unwrap()
		.holds(&fwd_path!("assets/logo/page/a.svg"))
		.xpect_true();
	}

	#[crate::test]
	fn refuses_one_manifest_declared_twice() {
		let output = |dir: &str| {
			DerivedDir::new(
				FwdPath::new(dir).unwrap(),
				fwd_path!("out/manifest.json"),
			)
			.unwrap()
		};
		let mut dirs = DerivedDirs::default();
		dirs.insert(output("out")).unwrap();
		dirs.insert(output(""))
			.unwrap_err()
			.to_string()
			.xpect_contains("the manifest of two derivations");
	}
}
