//! [`Package`] and the children declaring what it exports, depends on, imports
//! and ships, each hoisted by its [`SceneMeta`] onto the entry's scene, its
//! branch record, its package record and its releases.
use crate::prelude::*;
use alloc::collections::BTreeMap;

/// `org.beet.core#package`, authored on the entry document's root: a directory
/// holding one is a package, named whatever this says. The identity of a
/// release, and hoisted beside `Branch` on a branch record and a package
/// record: one component, every level.
///
/// ```html
/// <Package name="todos" version="0.1.0">
/// 	<Export key="." path="widgets/"/>
/// 	<Dependency package="@beet.org/widgets@0.1"/>
/// 	<Import name="." from="widgets"/>
/// </Package>
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Component, Reflect, LexiconDef)]
#[reflect(Component, LexiconDef, SceneMeta, Serialize, Deserialize)]
#[derive(Serialize, Deserialize)]
pub struct Package {
	/// The package's name, its space's key and every record's rkey prefix.
	pub name: PackageName,
	/// The version a release freezes it at.
	pub version: Version,
	/// The dependencies whose exports appear unprefixed, hoisted from the
	/// [`Import`] children.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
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

	/// The package a directory with no declaration compiles as, named for the
	/// directory at [`Version::IMPLICIT`].
	pub fn implicit(dir_name: &str) -> Self {
		Self::new(PackageName::from_dir_name(dir_name), Version::IMPLICIT)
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
	fn parent_of(cx: &SceneMetaContext, child: &str) -> Result<Entity> {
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

/// One export, a child of [`Package`]: package.json's `exports` in shape, a key
/// (`.` for the top of the namespace, a prefix, `*` patterns allowed) mapping
/// to a path, any file. A document is private unless exported.
#[derive(Debug, Default, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default, SceneMeta)]
pub struct Export {
	/// What a dependent names, ie `.` or `widgets/*`.
	pub key: SmolStr,
	/// The file it names in this package.
	pub path: FwdPath,
}

impl SceneMeta for Export {
	fn apply(cx: &mut SceneMetaContext) -> Result {
		Package::parent_of(cx, "Export")?;
		let export = cx.get::<Self>()?.clone();
		let error = cx.error(format!("`{}` is exported twice", export.key));
		match cx.meta_mut::<Exports>().0.insert(export.key, export.path) {
			Some(_) => Err(error),
			None => Ok(()),
		}
	}
}

/// `org.beet.core#exports`, hoisted from the [`Export`] children of
/// [`Package`].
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
pub struct Exports(pub BTreeMap<SmolStr, FwdPath>);

/// One dependency, a child of [`Package`]: by address, by path, or both, the
/// path while developing and the address for everyone else. Keyed in
/// [`Dependencies`] by the prefix documents use ([`key`](Self::key)).
///
/// ```html
/// <Dependency package="@beet.org/widgets@0.1"/>
/// <Dependency alias="ui" path="../widgets"/>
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
	/// `../widgets`, within the same source directory.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub path: Option<SmolPath>,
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
		let error = cx.error(format!("`{key}` is a dependency twice"));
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

/// What a [`Dependency`] resolved to: a release for a version requirement, a
/// branch's package record for `#branch`, or for a path within one source
/// directory that package's package record.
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

/// A prelude, a child of [`Package`]: a dependency's `.` export appears
/// unprefixed.
///
/// ```html
/// <Import name="." from="widgets"/>
/// ```
#[derive(
	Debug, Clone, PartialEq, Eq, Component, Reflect, Serialize, Deserialize,
)]
#[reflect(Component, SceneMeta, Serialize, Deserialize)]
pub struct Import {
	/// The export imported, `.` for the whole namespace.
	pub name: SmolStr,
	/// The dependency's key.
	pub from: PackageName,
}

impl SceneMeta for Import {
	fn apply(cx: &mut SceneMetaContext) -> Result {
		let parent = Package::parent_of(cx, "Import")?;
		let import = cx.get::<Self>()?.clone();
		Package::hoisted(cx, parent)?.imports.push(import);
		Ok(())
	}
}

/// One binary the package ships, a child of [`Package`], hoisted into
/// [`ExportRuntimes`], the manifest of what the package runs as.
///
/// Its build lives at a fixed place in the package, [`dir`](Self::dir),
/// `runtime/<name>/<platform>/`, holding the files its platform names
/// ([`Platform::files`]), and a package serving its runtimes serves that
/// directory at the same url path, so a runtime's name and platform are all
/// a page or a loader needs to find it:
///
/// ```text
/// runtime/beet-ui/browser/main.wasm   the module
/// runtime/beet-ui/browser/main.js     its wasm-bindgen glue
/// runtime/beet/linux-x64/main         a native binary
/// runtime/beet-esp/esp32/main.bin     firmware
/// ```
///
/// ```html
/// <Package name="ui" version="0.1.0">
/// 	<Runtime name="beet-ui" platform="browser"/>
/// </Package>
/// ```
#[derive(
	Debug, Clone, PartialEq, Eq, Component, Reflect, Serialize, Deserialize,
)]
#[reflect(Component, SceneMeta, Serialize, Deserialize)]
pub struct Runtime {
	/// The runtime's name, unique with its platform.
	pub name: RuntimeName,
	/// What it runs on, which fixes its files.
	pub platform: Platform,
	/// The crates a document may verify against, the shape
	/// [`CrateRegistration`] carries.
	#[serde(default)]
	#[reflect(default)]
	pub crates: BTreeMap<SmolStr, RuntimeCrate>,
}

impl Runtime {
	/// The directory a package keeps its built runtimes in, one
	/// `<name>/<platform>/` each, and the url path they are served at.
	pub const DIR: &'static str = "runtime";

	/// The directory this runtime's build lives in, `runtime/<name>/<platform>`,
	/// relative to the package root and as a url path.
	pub fn dir(&self) -> FwdPath { Self::dir_of(&self.name, self.platform) }

	/// The [`dir`](Self::dir) of runtime `name` for `platform`.
	pub fn dir_of(name: &RuntimeName, platform: Platform) -> FwdPath {
		FwdPath::new(format!("{}/{name}/{platform}", Self::DIR))
			// a runtime name is one segment by its parse
			.unwrap_or_default()
	}

	/// The files of this runtime's build, in its [`dir`](Self::dir).
	pub fn files(&self) -> Vec<FwdPath> {
		let dir = self.dir();
		self.platform
			.files()
			.iter()
			.map(|file| dir.join(&FwdPath::from_canonical(file)))
			.collect()
	}
}

impl SceneMeta for Runtime {
	fn apply(cx: &mut SceneMetaContext) -> Result {
		Package::parent_of(cx, "Runtime")?;
		let runtime = cx.get::<Self>()?.clone();
		let error = cx.error(format!(
			"the runtime `{}` is declared twice for `{}`",
			runtime.name, runtime.platform
		));
		let mut runtimes = cx.meta_mut::<ExportRuntimes>();
		match runtimes.0.iter().any(|other| {
			other.name == runtime.name && other.platform == runtime.platform
		}) {
			true => Err(error),
			false => {
				runtimes.0.push(runtime);
				Ok(())
			}
		}
	}
}

/// One crate of a [`Runtime`].
#[derive(
	Debug, Default, Clone, PartialEq, Eq, Reflect, Serialize, Deserialize,
)]
#[reflect(Default, Serialize, Deserialize)]
pub struct RuntimeCrate {
	/// The crate's version.
	pub version: Version,
	/// Its enabled features.
	#[serde(default)]
	pub features: Vec<SmolStr>,
}

/// What a [`Runtime`] runs on: one variant per target, so an arm64 and an
/// x64 linux are two runtimes, as they are two binaries. Written as its
/// directory is named, `browser`, `linux-x64`, `linux-arm64`, `macos-arm64`
/// or `esp32`.
#[derive(
	Debug, Clone, Copy, PartialEq, Eq, Hash, Reflect, Serialize, Deserialize,
)]
#[reflect(Serialize, Deserialize)]
#[serde(try_from = "SmolStr", into = "SmolStr")]
pub enum Platform {
	/// A browser: a wasm module and its js glue.
	Browser,
	/// `x86_64-unknown-linux-gnu`.
	LinuxX64,
	/// `aarch64-unknown-linux-gnu`.
	LinuxArm64,
	/// `aarch64-apple-darwin`.
	MacosArm64,
	/// `xtensa-esp32-none-elf`.
	Esp32,
}

impl Platform {
	/// Every platform.
	pub const ALL: [Self; 5] = [
		Self::Browser,
		Self::LinuxX64,
		Self::LinuxArm64,
		Self::MacosArm64,
		Self::Esp32,
	];
	/// A browser runtime's wasm module.
	pub const WASM: &'static str = "main.wasm";
	/// A browser runtime's wasm-bindgen glue.
	pub const JS: &'static str = "main.js";

	/// The target triple the variant builds for.
	pub fn triple(&self) -> &'static str {
		match self {
			Self::Browser => "wasm32-unknown-unknown",
			Self::LinuxX64 => "x86_64-unknown-linux-gnu",
			Self::LinuxArm64 => "aarch64-unknown-linux-gnu",
			Self::MacosArm64 => "aarch64-apple-darwin",
			Self::Esp32 => "xtensa-esp32-none-elf",
		}
	}

	/// How it is written, the name of its directory under a runtime's.
	pub fn as_str(&self) -> &'static str {
		match self {
			Self::Browser => "browser",
			Self::LinuxX64 => "linux-x64",
			Self::LinuxArm64 => "linux-arm64",
			Self::MacosArm64 => "macos-arm64",
			Self::Esp32 => "esp32",
		}
	}

	/// The files a build for this platform holds, by name in its runtime's
	/// directory: a browser's module and glue, else the one binary.
	pub fn files(&self) -> &'static [&'static str] {
		match self {
			Self::Browser => &[Self::WASM, Self::JS],
			Self::Esp32 => &["main.bin"],
			Self::LinuxX64 | Self::LinuxArm64 | Self::MacosArm64 => &["main"],
		}
	}
}

impl core::fmt::Display for Platform {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.write_str(self.as_str())
	}
}

impl core::str::FromStr for Platform {
	type Err = BevyError;
	fn from_str(text: &str) -> Result<Self> {
		Self::ALL
			.into_iter()
			.find(|platform| platform.as_str() == text)
			.ok_or_else(|| {
				bevyhow!(
					"`{text}` is no platform, one of {}",
					Self::ALL.map(|platform| platform.as_str()).join(", ")
				)
			})
	}
}

impl TryFrom<SmolStr> for Platform {
	type Error = BevyError;
	fn try_from(text: SmolStr) -> Result<Self> { text.parse() }
}

impl From<Platform> for SmolStr {
	fn from(platform: Platform) -> Self { platform.as_str().into() }
}

/// `org.beet.core#exportRuntimes`, hoisted from the [`Runtime`] children of
/// [`Package`]: every binary the package ships, unique by name and platform.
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
pub struct ExportRuntimes(pub Vec<Runtime>);
