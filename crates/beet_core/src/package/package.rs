//! [`Package`] and the children declaring what it exports, depends on and
//! imports, each hoisted by its [`SceneMeta`] onto the entry's scene, its
//! branch record, its package record and its releases. What it ships is
//! [`Runtime`]'s.
use crate::prelude::*;
use alloc::collections::BTreeMap;

/// `org.beet.core#package`, authored on the entry document's root: a folder
/// holding one is a package, named whatever this says. The identity of a
/// release, and hoisted beside `Branch` on a branch record and a package
/// record: one component, every level.
///
/// ```html
/// <Package name="todos" version="0.1.0">
/// 	<Export name="." path="widgets/"/>
/// 	<Dependency package="@beetmania.beet.org/widgets@0.1"/>
/// 	<Import name="." from="widgets"/>
/// </Package>
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Component, Reflect, LexiconDef)]
#[reflect(Component, LexiconDef, SceneMeta, Serialize, Deserialize)]
#[derive(Serialize, Deserialize)]
pub struct Package {
	/// The package's name, its space's key and every record's rkey prefix.
	pub name: PackageName,
	/// The version of a release, and on a branch the least its next release
	/// may take, [`Version::IMPLICIT`] where the declaration names none. A
	/// release takes the version its changes require, or this one where it is
	/// higher, so an author writes it only to go higher, ie to declare 1.0.
	#[serde(default)]
	#[reflect(@OnMissing::Zero)]
	#[reflect(default)]
	pub version: Version,
	/// The dependencies whose exports appear unprefixed, hoisted from the
	/// [`Import`] children.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	#[reflect(@OnMissing::Zero)]
	#[reflect(default)]
	pub imports: Vec<Import>,
}

impl Package {
	/// A package named `name` at `version`.
	pub fn new(name: PackageName, version: Version) -> Self {
		Self {
			name,
			version,
			imports: default(),
		}
	}

	/// The package a folder with no declaration compiles as, named for the
	/// folder at [`Version::IMPLICIT`].
	pub fn implicit(folder_name: &str) -> Self {
		Self::new(
			PackageName::from_folder_name(folder_name),
			Version::IMPLICIT,
		)
	}

	/// The meta entity's `Package`, cloned from the declaration at `entity`
	/// where none was hoisted yet, so the declaration and its children hoist
	/// in any order.
	fn hoisted<'a>(
		cx: &'a mut SceneMetaContext,
		declaration: Entity,
	) -> Result<Mut<'a, Package>> {
		let meta = cx.meta;
		if !cx.world.entity(meta).contains::<Package>() {
			let Some(package) = cx.world.entity(declaration).get::<Package>()
			else {
				return Err(cx.error("expected a `Package` declaration"));
			};
			let package =
				Package::new(package.name.clone(), package.version.clone());
			cx.world.entity_mut(meta).insert(package);
		}
		cx.world
			.get_mut::<Package>(meta)
			.expect("inserted just above")
			.xok()
	}

	/// The `Package` a child declaration sits under, an error naming the
	/// child when it sits elsewhere.
	pub(super) fn parent_of(
		cx: &SceneMetaContext,
		child: &str,
	) -> Result<Entity> {
		cx.parent()
			.filter(|parent| cx.world.entity(*parent).contains::<Package>())
			.ok_or_else(|| {
				cx.error(format!("`{child}` is a child of `Package`"))
			})
	}
}

impl SceneMeta for Package {
	fn apply(cx: &mut SceneMetaContext) -> Result {
		let entity = cx.entity;
		let declared = cx.get::<Self>()?.clone();
		let mut package = Self::hoisted(cx, entity)?;
		package.name = declared.name;
		package.version = declared.version;
		Ok(())
	}
}

/// One export, a child of [`Package`]: package.json's `exports` in shape, a
/// name a dependent writes after the dependency's prefix, mapping to a file of
/// this package. A document is private unless exported, and a name is
/// independent of the file behind it, so a file moved behind an unchanged name
/// breaks no dependent.
///
/// - `name` is `.` for the top of the namespace, the dependency's prefix
///   alone, or a path below it, extension kept: `Card.bsx`, `icons/*`.
/// - `path` is one file of the package, or a pattern holding one `*`, which
///   matches one or more characters, `/` among them. A `path` ending in `/`
///   is a folder, every file beneath it, the same as `<folder>/*`.
/// - A pattern's `name` holds the `*` its match fills, or is a prefix the
///   match is written under, `.` writing it at the top.
/// - An unwritten `name` is the path's last segment: a file's name, a
///   folder's name, or for a pattern, the segment holding its `*` and
///   those after, so `foo/*` writes each match at the top
///   ([`exported_name`](Self::exported_name)).
///
/// ```html
/// <Package name="layouts" version="1.2.3">
/// 	<!-- foo/Article.bsx as layouts/Article.bsx -->
/// 	<Export path="foo/*"/>
/// 	<!-- assets/icons/star.svg as layouts/icons/star.svg -->
/// 	<Export path="assets/icons/"/>
/// 	<!-- bazz/boo/Bing.bsx as layouts/Bing.bsx -->
/// 	<Export path="bazz/boo/Bing.bsx"/>
/// 	<!-- bazz/boo/Bing.bsx as layouts/widgets/Bong.bsx too -->
/// 	<Export name="widgets/Bong.bsx" path="bazz/boo/Bing.bsx"/>
/// </Package>
/// ```
#[derive(Debug, Default, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default, SceneMeta)]
pub struct Export {
	/// What a dependent names after the dependency's prefix, `.` for the
	/// prefix alone, `None` for the path's last segment.
	#[reflect(default)]
	pub name: Option<SmolStr>,
	/// The file it names in this package, or a pattern over its files.
	pub path: SmolStr,
}

impl Export {
	/// The name of the top of the namespace.
	pub const TOP: &'static str = ".";

	/// An export of `path` as `name`.
	pub fn new(name: impl Into<SmolStr>, path: impl Into<SmolStr>) -> Self {
		Self {
			name: Some(name.into()),
			path: path.into(),
		}
	}

	/// The name this export gives, `name` where written, else the path's
	/// last segment, or a pattern's from the segment holding its `*`.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// let unnamed = |path: &str| Export { name: None, path: path.into() };
	/// unnamed("bazz/boo/Bing.bsx").exported_name().xpect_eq("Bing.bsx");
	/// unnamed("assets/icons/").exported_name().xpect_eq("icons");
	/// unnamed("foo/*").exported_name().xpect_eq("*");
	/// unnamed("pages/*/index.bsx").exported_name().xpect_eq("*/index.bsx");
	/// ```
	pub fn exported_name(&self) -> SmolStr {
		if let Some(name) = &self.name {
			return name.clone();
		}
		let path = self.path.trim_end_matches('/');
		let start = match path.find('*') {
			Some(star) => path[..star].rfind('/'),
			None => path.rfind('/'),
		};
		path[start.map_or(0, |slash| slash + 1)..].into()
	}

	/// Each name this export gives a file of `files`, and the file, none
	/// where it matches nothing, which only the exporting package's compile
	/// refuses ([`check`](Self::check)): a dependent reads what a compile
	/// let through.
	///
	/// ## Errors
	/// Errors on a name or path holding more than one `*`, and a name holding
	/// a `*` its path does not.
	pub fn names(&self, files: &FileIndex) -> Result<Vec<(FwdPath, FwdPath)>> {
		let name = self.exported_name();
		let path = self.pattern();
		let stars = |text: &str| text.matches('*').count();
		if stars(&path) > 1 || stars(&name) > 1 {
			bevybail!(
				"the export `{name}` of `{}` holds more than one `*`",
				self.path
			);
		}
		let Some((before, after)) = path.split_once('*') else {
			if stars(&name) == 1 {
				bevybail!(
					"the export `{name}` holds a `*` its path `{}` does not",
					self.path
				);
			}
			let file = FwdPath::new(&path)?;
			return match files.0.contains_key(&file) {
				true => vec![(Self::name_path(&name, None)?, file)],
				false => Vec::new(),
			}
			.xok();
		};
		let mut names = Vec::new();
		for file in files.0.keys() {
			let Some(capture) = file
				.as_str()
				.strip_prefix(before)
				.and_then(|rest| rest.strip_suffix(after))
				.filter(|capture| !capture.is_empty())
			else {
				continue;
			};
			names.push((Self::name_path(&name, Some(capture))?, file.clone()));
		}
		names.xok()
	}

	/// Refuse this export where it names no file of `files`, unless what it
	/// names lies in an output folder of one of the package's derivations
	/// (`derived`), which a fresh checkout has not derived yet.
	///
	/// ## Errors
	/// Errors as [`names`](Self::names) does, and on an export naming no
	/// file outside every output folder.
	pub fn check(&self, files: &FileIndex, derived: &DerivedFolders) -> Result {
		if !self.names(files)?.is_empty() {
			return Ok(());
		}
		let literal = self.literal()?;
		if derived.holding(&literal).next().is_some() {
			return Ok(());
		}
		let name = self.exported_name();
		match self.pattern().contains('*') {
			true => bevybail!(
				"the export `{name}` names no file: none matches `{}`",
				self.path
			),
			false => bevybail!(
				"the export `{name}` names `{literal}`, no file of the package"
			),
		}
	}

	/// The file of the package this export gives `name`, whether or not it
	/// exists: the inverse of [`names`](Self::names), so a dependent names a
	/// file its dependency has not derived yet.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// let export = |name: Option<&str>, path: &str| Export {
	/// 	name: name.map(Into::into),
	/// 	path: path.into(),
	/// };
	/// export(None, "assets/icons/")
	/// 	.path_of(&fwd_path!("icons/star.svg"))
	/// 	.xpect_eq(Some(fwd_path!("assets/icons/star.svg")));
	/// export(Some("."), "foo/*")
	/// 	.path_of(&fwd_path!("Card.bsx"))
	/// 	.xpect_eq(Some(fwd_path!("foo/Card.bsx")));
	/// export(Some("widgets/*.bsx"), "ui/*.bsx")
	/// 	.path_of(&fwd_path!("widgets/Card.bsx"))
	/// 	.xpect_eq(Some(fwd_path!("ui/Card.bsx")));
	/// export(None, "bazz/Bing.bsx")
	/// 	.path_of(&fwd_path!("Bing.bsx"))
	/// 	.xpect_eq(Some(fwd_path!("bazz/Bing.bsx")));
	/// export(None, "bazz/Bing.bsx").path_of(&fwd_path!("Bong.bsx")).xpect_none();
	/// ```
	pub fn path_of(&self, name: &FwdPath) -> Option<FwdPath> {
		let exported = self.exported_name();
		let path = self.pattern();
		let name = name.as_str();
		let Some((before, after)) = path.split_once('*') else {
			let named = match exported == Self::TOP {
				true => name.is_empty(),
				false => name == exported,
			};
			return named.then(|| FwdPath::new(&path).ok()).flatten();
		};
		let capture = match exported.split_once('*') {
			Some((prefix, suffix)) => name
				.strip_prefix(prefix)
				.and_then(|rest| rest.strip_suffix(suffix)),
			None if exported == Self::TOP => Some(name),
			None => name
				.strip_prefix(exported.as_str())
				.and_then(|rest| rest.strip_prefix('/')),
		}
		.filter(|capture| !capture.is_empty())?;
		FwdPath::new(format!("{before}{capture}{after}")).ok()
	}

	/// The path, a folder written as every file beneath it.
	fn pattern(&self) -> String {
		match self.path.ends_with('/') {
			true => format!("{}*", self.path),
			false => self.path.to_string(),
		}
	}

	/// What the path names before any `*`: its one file, or the folder a
	/// pattern matches beneath.
	fn literal(&self) -> Result<FwdPath> {
		match self.pattern().split_once('*') {
			Some((before, _)) => FwdPath::new(
				before.rsplit_once('/').map_or("", |(folder, _)| folder),
			),
			None => FwdPath::new(self.path.as_str()),
		}
	}

	/// The name `name` gives the file its pattern matched `capture` of, or
	/// its one file where `capture` is `None`.
	fn name_path(name: &str, capture: Option<&str>) -> Result<FwdPath> {
		let top = name == Self::TOP;
		match capture {
			None if top => FwdPath::default().xok(),
			None => FwdPath::new(name),
			Some(capture) if name.contains('*') => {
				FwdPath::new(name.replacen('*', capture, 1))
			}
			Some(capture) if top => FwdPath::new(capture),
			Some(capture) => FwdPath::new(format!("{name}/{capture}")),
		}
	}
}

impl SceneMeta for Export {
	fn apply(cx: &mut SceneMetaContext) -> Result {
		Package::parent_of(cx, "Export")?;
		let export = cx.get::<Self>()?.clone();
		let name = export.exported_name();
		let error = cx.error(format!("`{name}` is exported twice"));
		match cx.meta_mut::<Exports>().0.insert(name, export.path) {
			Some(_) => Err(error),
			None => Ok(()),
		}
	}
}

/// `org.beet.core#exports`, hoisted from the [`Export`] children of
/// [`Package`], each name to its path or pattern. What they give a dependent
/// over the package's files is [`names`](Self::names).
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
pub struct Exports(pub BTreeMap<SmolStr, SmolStr>);

impl Exports {
	/// Every name these exports give over `files`, the namespace a dependent
	/// reads, an export matching nothing giving nothing.
	///
	/// ## Errors
	/// Errors as [`Export::names`] does, and on two exports giving one name to
	/// two files, an ambiguity.
	pub fn names(&self, files: &FileIndex) -> Result<ExportedNames> {
		let mut names = ExportedNames::default();
		for (name, path) in &self.0 {
			names.insert(&Export::new(name.clone(), path.clone()), files)?;
		}
		names.xok()
	}
}

/// What a package's [`Exports`] give over its files: each exported name
/// to the file behind it, the namespace a dependent names it by. Names are
/// exact after mapping, an extension left off completing as a file's does.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ExportedNames(BTreeMap<FwdPath, FwdPath>);

impl ExportedNames {
	/// Add each name `export` gives over `files`.
	///
	/// ## Errors
	/// Errors as [`Export::names`] does, and when a name is already another
	/// file's.
	pub fn insert(&mut self, export: &Export, files: &FileIndex) -> Result {
		for (name, file) in export.names(files)? {
			match self.0.get(&name) {
				Some(other) if other != &file => bevybail!(
					"`{name}` is exported as both `{other}` and `{file}`: a \
					 name answers to one file"
				),
				_ => {
					self.0.insert(name, file);
				}
			}
		}
		Ok(())
	}

	/// The file the exact name `name` exports.
	pub fn get(&self, name: &FwdPath) -> Option<&FwdPath> { self.0.get(name) }

	/// Whether the exact name `name` is exported.
	pub fn contains(&self, name: &FwdPath) -> bool { self.0.contains_key(name) }

	/// Every name `name` may mean with its extension left off.
	pub fn completions(&self, name: &FwdPath) -> Vec<FwdPath> {
		FileIndex::completions_among(
			self.0.range(name.clone()..).map(|(name, _)| name),
			name,
		)
	}

	/// Every name, in order.
	pub fn names(&self) -> impl Iterator<Item = &FwdPath> { self.0.keys() }

	/// Each name and the file behind it, in name order.
	pub fn iter(&self) -> impl Iterator<Item = (&FwdPath, &FwdPath)> {
		self.0.iter()
	}

	/// Whether no name is exported.
	pub fn is_empty(&self) -> bool { self.0.is_empty() }
}

/// One dependency, a child of [`Package`]: by address, by path, or both, the
/// path while developing and the address for everyone else, Cargo's
/// `[patch]` in one line. Keyed in [`Dependencies`] by the prefix documents
/// name it by ([`key`](Self::key)), never by its location, and every name
/// through that prefix is one the dependency exports ([`Exports`]).
///
/// An address resolves when the package compiles, and the compile pins it in
/// [`resolved`](Self::resolved): a version requirement to a release, the
/// public repo's first and then the package's space where the compile holds
/// a credential for it, `#branch` to that branch's package record in the
/// space. A pinned release whose cid no longer matches refuses the next
/// compile naming both cids, and nothing re-pins silently: re-resolving is
/// an explicit act (`beet compile --update`). A release refuses a `#branch`
/// dependency and a publish a dependency on an unpublished release.
///
/// ```html
/// <Dependency package="@beetmania.beet.org/widgets@0.1"/>
/// <Dependency alias="ui" path="../widgets"/>
/// <Dependency package="@beetmania.beet.org/widgets@0.1" path="../widgets"/>
/// <Dependency package="@beetmania.beet.org/runtimes@0.1" runtime_priority=true/>
/// ```
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Component,
	Reflect,
	Serialize,
	Deserialize,
)]
#[reflect(Component, Default, SceneMeta, Serialize, Deserialize)]
pub struct Dependency {
	/// The prefix documents name it by, where it is not the package's name.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub alias: Option<PackageName>,
	/// Where it is published.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub package: Option<PackageAddress>,
	/// A local directory relative to this package, for development, ie
	/// `../widgets` beside it, or another checkout's (`../../beet_linux`), a
	/// source directory of its own.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub path: Option<SmolPath>,
	/// Its runtimes are matched before every other dependency's when the
	/// compile chooses the entry's ([`EntryRuntimes`]), the package's own
	/// still first.
	#[serde(default, skip_serializing_if = "core::ops::Not::not")]
	#[reflect(@OnMissing::Zero)]
	#[reflect(default)]
	pub runtime_priority: bool,
	/// What it resolved to, written by the compiler.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub resolved: Option<ResolvedDependency>,
}

impl Dependency {
	/// The prefix documents name it by: its alias, else the package its
	/// address names, else its path's directory.
	///
	/// ## Errors
	/// Errors when none of those is a package name, ie a home package by
	/// handle, which takes an alias.
	pub fn key(&self) -> Result<PackageName> {
		if let Some(alias) = &self.alias {
			return alias.clone().xok();
		}
		if let Some(address) = &self.package {
			return address.parts().name.ok_or_else(|| {
				bevyhow!(
					"the dependency `{address}` names a home package, so it \
					 takes an alias: `<Dependency alias=\"..\" ..>`"
				)
			});
		}
		match &self.path {
			Some(path) => {
				PackageName::parse(path.file_name().unwrap_or_default())
					.map_err(|_| {
						bevyhow!(
							"the dependency at `{path}` takes an alias, its directory \
					 being no package name: `<Dependency alias=\"..\" ..>`"
						)
					})
			}
			None => {
				bevybail!("a dependency names a `package`, a `path` or both")
			}
		}
	}
}

impl SceneMeta for Dependency {
	fn apply(cx: &mut SceneMetaContext) -> Result {
		Package::parent_of(cx, "Dependency")?;
		let dependency = cx.get::<Self>()?.clone();
		let key = dependency.key().map_err(|err| cx.error(err))?;
		let error = cx.error(format!(
			"`{key}` names two dependencies: give one an `alias`"
		));
		match cx.meta_mut::<Dependencies>().0.insert(key, dependency) {
			Some(_) => Err(error),
			None => Ok(()),
		}
	}
}

/// `org.beet.core#dependencies`, hoisted from the [`Dependency`] children of
/// [`Package`], keyed by the prefix documents use.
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
pub struct Dependencies(pub BTreeMap<PackageName, Dependency>);

/// What a [`Dependency`] resolved to, its pin: a release for a version
/// requirement, a branch's package record for `#branch`, or for a path within
/// one source directory that package's package record, which a release
/// replaces with the path's own release.
#[derive(Debug, Clone, PartialEq, Eq, Reflect, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
pub struct ResolvedDependency {
	/// The account it lives in.
	pub did: Did,
	/// The version it was at.
	pub version: Version,
	/// The record as it was: its uri says by its form whether it names a
	/// space, and a cid that no longer matches refuses the resolve.
	pub record: StrongRef,
}

/// A prelude, a child of [`Package`]: what a dependency exports appears
/// unprefixed, every name for `.`, else the one name or prefix named. A name
/// a prelude gives must be no file of this package and no other prelude's,
/// an ambiguity refused when the package compiles, and a reference through
/// one is stored through its prefix (`widgets/Card.bsx`).
///
/// ```html
/// <Import name="." from="widgets"/>
/// <Import name="icons" from="layouts"/>
/// ```
#[derive(
	Debug, Clone, PartialEq, Eq, Component, Reflect, Serialize, Deserialize,
)]
#[reflect(Component, SceneMeta, Serialize, Deserialize)]
pub struct Import {
	/// The exported name or prefix imported, `.` for every name.
	pub name: SmolStr,
	/// The dependency's key.
	pub from: PackageName,
}

impl Import {
	/// Whether this import gives `name` unprefixed: every name for `.`,
	/// else its own name and every name beneath it.
	pub fn gives(&self, name: &FwdPath) -> bool {
		self.name == Export::TOP
			|| name.as_str() == self.name
			|| name
				.as_str()
				.strip_prefix(self.name.as_str())
				.is_some_and(|rest| rest.starts_with('/'))
	}
}

impl SceneMeta for Import {
	fn apply(cx: &mut SceneMetaContext) -> Result {
		let parent = Package::parent_of(cx, "Import")?;
		let import = cx.get::<Self>()?.clone();
		Package::hoisted(cx, parent)?.imports.push(import);
		Ok(())
	}
}
