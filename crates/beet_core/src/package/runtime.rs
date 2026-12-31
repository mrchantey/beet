//! What a package runs as: the [`Runtime`]s it ships ([`ExportRuntimes`]),
//! the one its entry runs on per platform, chosen at compile
//! ([`EntryRuntimes`]), and whether a page needs one in the tab at all
//! ([`BootPolicy`], hoisted from the [`NeedsRuntime`] its types declare).
//!
//! A runtime is a name, a [`Platform`] and the cargo features of the binary
//! crate it is built with. Its build lives in the package at
//! `runtime/<name>/<platform>/`, a file like any other: the compile lists it
//! in its [`FileIndex`] by content, so whatever serves or runs it reads
//! bytes that hash to the cid the record names, or refuses.
//!
//! A package may ship a second runtime for a tab,
//! [`Platform::ThinWebRuntime`], a script serving what its pages claim it can
//! ([`RuntimeNeed::thin`]) in place of a wasm module. It is no build of a
//! crate, so it lists none, and it is an entry's own alone.
//!
//! ```mermaid
//! flowchart TD
//! 	declared["&lt;Runtime name platform features/&gt;"] --> hoist[ExportRuntimes, crates from the compiler's registration]
//! 	dependency[a dependency's ExportRuntimes] --> matched
//! 	hoist --> matched{the entry's requirement met?}
//! 	matched --> entry[EntryRuntimes, one per platform]
//! 	entry --> loader["a page's &lt;Wasm&gt; boots the browser's"]
//! ```
use crate::prelude::*;
use alloc::collections::BTreeMap;
use alloc::collections::BTreeSet;
use bevy::reflect::CreateTypeData;

/// One binary the package ships, a child of [`Package`], hoisted into
/// [`ExportRuntimes`], the manifest of what the package runs as.
///
/// Its build lives at a fixed place in the package, [`folder`](Self::folder),
/// `runtime/<name>/<platform>/`, holding the files its platform names
/// ([`Platform::files`]), and a package serving its runtimes serves that
/// folder at the same url path, so a runtime's name and platform are all
/// a page or a loader needs to find it:
///
/// ```text
/// runtime/beet-ui/browser/main.wasm   the module
/// runtime/beet-ui/browser/main.js     its wasm-bindgen glue
/// runtime/beet-thin/thin-web/main.js  the thin runtime's script
/// runtime/beet/linux-x64/main         a native binary
/// runtime/beet/linux-x64/main.tar.gz  the same, packed to download
/// runtime/m5-stick-s3/esp32-s3/main.bin  firmware
/// ```
///
/// `features` are the cargo features of the binary crate the runtime is
/// built from, default features off, those written being exactly what it holds.
/// Left out, they are derived: the platform's [floor](Platform::floor) and
/// what the types in the package's documents need ([`ReflectCargoFeature`]).
/// They are what its build passes cargo, and what
/// the compiler expands into its [`crates`](Self::crates) through the
/// compiling binary's own registration, so a requirement is checked against
/// a runtime before it is ever built.
///
/// ```html
/// <Package name="ui" version="0.1.0">
/// 	<Runtime name="beet-ui" platform="browser" features=["web_ui"]/>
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
	/// The binary crate's cargo features it is built with, derived from the
	/// package's documents by the compile where none are written.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	#[reflect(@OnMissing::Zero)]
	#[reflect(default)]
	pub features: Vec<SmolStr>,
	/// The most KiB its build may be, past which the build is refused: a
	/// browser's module as the wire carries it, brotli compressed, any other
	/// platform's binary as it is.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	#[reflect(@OnMissing::Zero)]
	#[reflect(default)]
	pub size_budget_kib: Option<u32>,
	/// The crates a document may verify against, the shape
	/// [`CrateRegistration`] carries, written by the compiler.
	#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
	#[reflect(@OnMissing::Zero)]
	#[reflect(default)]
	pub crates: BTreeMap<SmolStr, RuntimeCrate>,
}

impl Runtime {
	/// The folder a package keeps its built runtimes in, one
	/// `<name>/<platform>/` each, and the url path they are served at.
	pub const FOLDER: &'static str = "runtime";

	/// The folder this runtime's build lives in, `runtime/<name>/<platform>`,
	/// relative to the package root and as a url path.
	pub fn folder(&self) -> FwdPath {
		Self::folder_of(&self.name, self.platform)
	}

	/// The [`folder`](Self::folder) of runtime `name` for `platform`.
	pub fn folder_of(name: &RuntimeName, platform: Platform) -> FwdPath {
		FwdPath::new(format!("{}/{name}/{platform}", Self::FOLDER))
			// a runtime name is one segment by its parse
			.unwrap_or_default()
	}

	/// The files of this runtime's build, in its [`folder`](Self::folder).
	pub fn files(&self) -> Vec<FwdPath> {
		let folder = self.folder();
		self.platform
			.files()
			.iter()
			.map(|file| folder.join(&FwdPath::from_canonical(file)))
			.collect()
	}

	/// Refuse a build of `size` bytes over the
	/// [`size_budget_kib`](Self::size_budget_kib), naming both.
	pub fn check_budget(&self, size: usize) -> Result {
		match self.size_budget_kib {
			Some(budget) if size > budget as usize * 1024 => bevybail!(
				"the runtime `{}` for `{}` is {} KiB, over its {budget} KiB \
				 budget (`size_budget_kib`): cut what it holds, or raise the \
				 budget",
				self.name,
				self.platform,
				size.div_ceil(1024)
			),
			_ => OK,
		}
	}

	/// This runtime with its [`crates`](Self::crates) written: `binary`, the
	/// compiling binary's own registration, built at this runtime's
	/// [`features`](Self::features) ([`CrateRegistration::built_with`]), or as
	/// it is where it is no build of a crate ([`Platform::is_crate`]).
	///
	/// ## Errors
	/// Errors naming the runtime when a feature is none of `binary`'s.
	pub fn with_crates(mut self, binary: &CrateRegistration) -> Result<Self> {
		if !self.platform.is_crate() {
			return self.xok();
		}
		let built = binary.built_with(&self.features).map_err(|err| {
			bevyhow!(
				"the runtime `{}` for `{}`: {err}",
				self.name,
				self.platform
			)
		})?;
		self.crates = BTreeMap::from([(
			SmolStr::new(built.crate_name()),
			RuntimeCrate::of(&built),
		)]);
		self.xok()
	}

	/// This runtime with the features it leaves out derived, its platform's
	/// [floor](Platform::floor) and each of `needs`: unchanged where it
	/// writes its own, or its platform has no floor.
	pub fn with_derived_features(mut self, needs: &BTreeSet<SmolStr>) -> Self {
		if self.features.is_empty()
			&& let Some(floor) = self.platform.floor()
		{
			self.features = core::iter::once(SmolStr::new_static(floor))
				.chain(needs.iter().cloned())
				.collect();
		}
		self
	}

	/// The registrations a binary of this runtime spawns, read off its
	/// [`crates`](Self::crates).
	pub fn registrations(&self) -> Vec<CrateRegistration> {
		self.crates
			.iter()
			.map(|(name, runtime_crate)| runtime_crate.registration(name))
			.collect()
	}

	/// What this runtime leaves unmet of `requirement`, empty when it meets
	/// it or there is none.
	pub fn unmet(
		&self,
		requirement: Option<&RequireCfg>,
	) -> Result<Vec<String>> {
		match requirement {
			Some(requirement) => requirement.unmet(&self.registrations()),
			None => Vec::new().xok(),
		}
	}
}

impl SceneMeta for Runtime {
	fn apply(cx: &mut SceneMetaContext) -> Result {
		Package::parent_of(cx, "Runtime")?;
		let runtime = cx.get::<Self>()?.clone();
		if !runtime.platform.is_crate() && !runtime.features.is_empty() {
			return Err(cx.error(format!(
				"the runtime `{}` for `{}` is built from no crate, so it takes \
				 no `features`",
				runtime.name, runtime.platform
			)));
		}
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
	#[reflect(@OnMissing::Zero)]
	pub features: Vec<SmolStr>,
	/// Whether it is the binary crate, which an unprefixed requirement
	/// (`feature:web`) resolves to.
	#[serde(default, skip_serializing_if = "core::ops::Not::not")]
	#[reflect(@OnMissing::Zero)]
	#[reflect(default)]
	pub primary: bool,
}

impl RuntimeCrate {
	/// The crate `registration` describes.
	pub fn of(registration: &CrateRegistration) -> Self {
		Self {
			version: registration.version().clone(),
			features: registration.features(),
			primary: registration.skip_prefix(),
		}
	}

	/// The registration of this crate, named `name`.
	pub fn registration(&self, name: &str) -> CrateRegistration {
		let registration = self.features.iter().fold(
			CrateRegistration::new(name, self.version.clone()),
			|registration, feature| registration.with_feature(feature.clone()),
		);
		match self.primary {
			true => registration.with_skip_prefix(),
			false => registration,
		}
	}
}

/// What a [`Runtime`] runs on: one variant per target, so an arm64 and an
/// x64 linux are two runtimes, as they are two binaries. Written as its
/// folder is named, `browser`, `thin-web`, `linux-x64`, `linux-arm64`,
/// `macos-arm64` or `esp32-s3`.
#[derive(
	Debug,
	Clone,
	Copy,
	PartialEq,
	Eq,
	PartialOrd,
	Ord,
	Hash,
	Reflect,
	Serialize,
	Deserialize,
)]
#[reflect(Serialize, Deserialize, @Platform::wire_schema())]
#[serde(try_from = "SmolStr", into = "SmolStr")]
pub enum Platform {
	/// A browser: a wasm module and its js glue.
	Browser,
	/// A browser, by a script in place of a wasm module: it serves the
	/// bindings and event scripts of a page that need no world
	/// ([`RuntimeNeed::thin`]).
	ThinWebRuntime,
	/// `x86_64-unknown-linux-gnu`.
	LinuxX64,
	/// `aarch64-unknown-linux-gnu`.
	LinuxArm64,
	/// `aarch64-apple-darwin`.
	MacosArm64,
	/// `xtensa-esp32s3-none-elf`.
	Esp32S3,
}

impl Platform {
	/// Every platform.
	pub const ALL: [Self; 6] = [
		Self::Browser,
		Self::ThinWebRuntime,
		Self::LinuxX64,
		Self::LinuxArm64,
		Self::MacosArm64,
		Self::Esp32S3,
	];
	/// A browser runtime's wasm module.
	pub const WASM: &'static str = "main.wasm";
	/// A browser runtime's wasm-bindgen glue, or the whole of a thin one.
	pub const JS: &'static str = "main.js";
	/// A native runtime's binary, what a machine booting the package runs.
	pub const MAIN: &'static str = "main";
	/// A native runtime's binary packed to download, a tarball holding it
	/// executable and by its own name, so unpacking it is installing it.
	pub const ARCHIVE: &'static str = "main.tar.gz";

	/// The feature of the least binary that runs a document on this
	/// platform, what a [`Runtime`] writing no features starts from: a
	/// browser's alone, a native binary and firmware naming their own.
	pub fn floor(&self) -> Option<&'static str> {
		matches!(self, Self::Browser).then_some("web")
	}

	/// Whether a build for this platform is an operating system's binary,
	/// built by cargo for its triple rather than for a browser or bare
	/// metal.
	pub fn is_native(&self) -> bool {
		matches!(self, Self::LinuxX64 | Self::LinuxArm64 | Self::MacosArm64)
	}

	/// Whether a build for this platform is firmware, a crate built by its own
	/// toolchain and flashed to a board, never by a compile or a deploy.
	pub fn is_bare_metal(&self) -> bool { matches!(self, Self::Esp32S3) }

	/// Whether a runtime for this platform is a build of a crate, with cargo
	/// features and a registration to check a requirement against.
	pub fn is_crate(&self) -> bool { self.triple().is_some() }

	/// Whether a runtime for this platform runs in a tab.
	pub fn is_web(&self) -> bool {
		matches!(self, Self::Browser | Self::ThinWebRuntime)
	}

	/// The platform of the machine this binary was built for, `None` for
	/// one no variant names.
	pub fn host() -> Option<Self> {
		cfg_if! {
			if #[cfg(all(target_os = "linux", target_arch = "x86_64"))] {
				Some(Self::LinuxX64)
			} else if #[cfg(all(target_os = "linux", target_arch = "aarch64"))] {
				Some(Self::LinuxArm64)
			} else if #[cfg(all(target_os = "macos", target_arch = "aarch64"))] {
				Some(Self::MacosArm64)
			} else if #[cfg(target_arch = "wasm32")] {
				Some(Self::Browser)
			} else {
				None
			}
		}
	}

	/// The platform of a machine by how it describes itself, `None` where it
	/// is none a native runtime is built for: what `uname` answers, ie
	/// `Linux-x86_64` or `Darwin-arm64`, or a browser's `User-Agent`. A
	/// browser never tells which processor a mac has, so one is taken for the
	/// kind still made.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// assert_eq!(Platform::of_machine("Linux-aarch64"), Some(Platform::LinuxArm64));
	/// assert_eq!(
	/// 	Platform::of_machine("Mozilla/5.0 (X11; Linux x86_64) Gecko/20100101"),
	/// 	Some(Platform::LinuxX64),
	/// );
	/// assert_eq!(Platform::of_machine("curl/8.5.0"), None);
	/// ```
	pub fn of_machine(machine: &str) -> Option<Self> {
		let machine = machine.to_ascii_lowercase();
		let is = |words: &[&str]| words.iter().any(|word| machine.contains(word));
		let arm = is(&["aarch64", "arm64"]);
		let x64 = is(&["x86_64", "amd64", "x64"]);
		// a phone's browser says linux too, and runs none of its binaries
		if is(&["android"]) {
			None
		} else if is(&["linux"]) {
			match (arm, x64) {
				(true, _) => Some(Self::LinuxArm64),
				(_, true) => Some(Self::LinuxX64),
				_ => None,
			}
		} else if is(&["darwin"]) {
			arm.then_some(Self::MacosArm64)
		} else {
			is(&["macintosh"]).then_some(Self::MacosArm64)
		}
	}

	/// The target triple the variant builds for, `None` for one that is no
	/// build of a crate.
	pub fn triple(&self) -> Option<&'static str> {
		match self {
			Self::Browser => Some("wasm32-unknown-unknown"),
			Self::ThinWebRuntime => None,
			Self::LinuxX64 => Some("x86_64-unknown-linux-gnu"),
			Self::LinuxArm64 => Some("aarch64-unknown-linux-gnu"),
			Self::MacosArm64 => Some("aarch64-apple-darwin"),
			Self::Esp32S3 => Some("xtensa-esp32s3-none-elf"),
		}
	}

	/// The schema of how it is written, one name per variant, which its
	/// reflected variant names are not.
	fn wire_schema() -> ValueSchema {
		ValueSchema::unit_enum(
			"Platform",
			Self::ALL.iter().map(|platform| platform.as_str()),
		)
	}

	/// How it is written, the name of its folder under a runtime's.
	pub fn as_str(&self) -> &'static str {
		match self {
			Self::Browser => "browser",
			Self::ThinWebRuntime => "thin-web",
			Self::LinuxX64 => "linux-x64",
			Self::LinuxArm64 => "linux-arm64",
			Self::MacosArm64 => "macos-arm64",
			Self::Esp32S3 => "esp32-s3",
		}
	}

	/// The files a build for this platform holds, by name in its runtime's
	/// folder: a browser's module and glue, a thin runtime's script,
	/// firmware's one image, else the binary and its archive.
	pub fn files(&self) -> &'static [&'static str] {
		match self {
			Self::Browser => &[Self::WASM, Self::JS],
			Self::ThinWebRuntime => &[Self::JS],
			Self::Esp32S3 => &["main.bin"],
			Self::LinuxX64 | Self::LinuxArm64 | Self::MacosArm64 => {
				&[Self::MAIN, Self::ARCHIVE]
			}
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

impl ExportRuntimes {
	/// The runtime named `name` for `platform`.
	pub fn get(
		&self,
		name: &RuntimeName,
		platform: Platform,
	) -> Option<&Runtime> {
		self.0.iter().find(|runtime| {
			&runtime.name == name && runtime.platform == platform
		})
	}
}

/// `org.beet.core#entryRuntimes`, package meta: the runtime the entry runs on
/// per platform, chosen at compile by matching the entry's requirement (its
/// load set's [`LoadSet::requires`]) against the package's own runtimes in
/// declaration order, then each direct dependency's in declaration order, a
/// dependency with [`runtime_priority`](Dependency::runtime_priority) ahead
/// of the rest, never further. A thin web runtime is the package's own alone,
/// so a package is served thin only where it says so. A default rather than a demand: a page loads
/// the browser's, and a launch on a platform names its binary itself.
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
pub struct EntryRuntimes(pub BTreeMap<Platform, RuntimeRef>);

impl EntryRuntimes {
	/// The entry's runtime for `platform`.
	pub fn get(&self, platform: Platform) -> Option<&RuntimeRef> {
		self.0.get(&platform)
	}
}

/// A runtime of [`EntryRuntimes`]: its name, in the package itself or in the
/// dependency documents name by `dependency`, whose pin in
/// [`Dependencies`] says which release ships it.
#[derive(Debug, Clone, PartialEq, Eq, Reflect, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
pub struct RuntimeRef {
	/// The dependency shipping it by its prefix, `None` for the package's own.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub dependency: Option<PackageName>,
	/// Its name there.
	pub name: RuntimeName,
}

/// When a served page loads its runtime: never, on intent, or at once,
/// ordered so the eagerest need wins a union.
///
/// A page's policy is the eagerest its load set's members need
/// ([`LoadSet::need`]), each type saying what it needs through
/// [`NeedsRuntime`], unless the page, its route or an ancestor route places
/// one itself, which wins: a page needing none ships no loader at all.
#[derive(
	Debug,
	Default,
	Clone,
	Copy,
	PartialEq,
	Eq,
	PartialOrd,
	Ord,
	Hash,
	Component,
	Reflect,
	Serialize,
	Deserialize,
)]
#[reflect(Component, Default, Serialize, Deserialize)]
pub enum BootPolicy {
	/// No runtime: the page is what the server rendered.
	#[default]
	Never,
	/// The loader is injected on the first click or toggle of an element
	/// marked for it: a page static until someone reaches for edit mode.
	Intent,
	/// The loader is in the page and runs as it parses: a page that is a
	/// runtime from the first paint.
	Immediate,
}

impl BootPolicy {
	/// Whether the page boots no runtime.
	pub fn is_never(&self) -> bool { *self == Self::Never }
}

/// A type whose behavior needs a runtime in the tab, a binding, an event
/// script, a stored document: registered as type data
/// (`#[reflect(NeedsRuntime)]`), it raises the [`RuntimeNeed`] of every scene
/// holding it, so a page holding none ships no loader. Asked of the value, so
/// one type may need a runtime in one instance and none in another, a binding to
/// a document's props needing none.
///
/// A type saying nothing more needs a full runtime at once: what a thin
/// runtime may serve is claimed, never assumed ([`RuntimeNeed::thin`]).
pub trait NeedsRuntime: FromReflect {
	/// Which runtime this value needs, and how soon.
	fn need(&self) -> RuntimeNeed { RuntimeNeed::full(BootPolicy::Immediate) }
	/// Whether this value does more with what is bound to it than show the text
	/// of a node or an attribute, ie a control writing it back. A binding on
	/// the same entity is then a full runtime's to serve, whatever the binding
	/// claims.
	fn follows(&self) -> bool { false }
}

/// The type data of [`NeedsRuntime`], read by the compiler's hoist.
#[derive(Debug, Clone, Copy)]
pub struct ReflectNeedsRuntime {
	need: fn(&dyn PartialReflect) -> RuntimeNeed,
	follows: fn(&dyn PartialReflect) -> bool,
}

impl ReflectNeedsRuntime {
	/// What `value`, one of the type, needs ([`NeedsRuntime::need`]): a full
	/// runtime at once where it does not read as one.
	pub fn need(&self, value: &dyn PartialReflect) -> RuntimeNeed {
		(self.need)(value)
	}
	/// Whether `value`, one of the type, follows the binding beside it
	/// ([`NeedsRuntime::follows`]), as one that does not read as its type is
	/// taken to.
	pub fn follows(&self, value: &dyn PartialReflect) -> bool {
		(self.follows)(value)
	}
}

impl<T: NeedsRuntime> CreateTypeData<T> for ReflectNeedsRuntime {
	fn create_type_data(_input: ()) -> Self {
		Self {
			need: |value| {
				T::from_reflect(value)
					.map(|value| value.need())
					.unwrap_or(RuntimeNeed::full(BootPolicy::Immediate))
			},
			follows: |value| {
				T::from_reflect(value).is_none_or(|value| value.follows())
			},
		}
	}
}

/// `org.beet.core#runtimeNeed`, scene meta: the eagerest runtime any type the
/// scene holds needs ([`NeedsRuntime`]), absent for none, unioned over a load
/// set into [`LoadSet::need`].
///
/// Two policies, since one page may hold both a binding a thin runtime serves
/// at once and a control only a full one serves, on intent.
#[derive(
	Debug,
	Default,
	Clone,
	Copy,
	PartialEq,
	Eq,
	Component,
	Reflect,
	LexiconDef,
	Serialize,
	Deserialize,
)]
#[reflect(Component, Default, LexiconDef, Serialize, Deserialize)]
pub struct RuntimeNeed {
	/// How soon a full runtime boots for what only it can serve.
	#[serde(default, skip_serializing_if = "BootPolicy::is_never")]
	#[reflect(default)]
	pub full: BootPolicy,
	/// How soon one boots for what a thin runtime can serve, where the
	/// package ships none.
	#[serde(default, skip_serializing_if = "BootPolicy::is_never")]
	#[reflect(default)]
	pub thin: BootPolicy,
}

impl RuntimeNeed {
	/// The need of nothing.
	pub const NEVER: Self = Self {
		full: BootPolicy::Never,
		thin: BootPolicy::Never,
	};

	/// The need of a full runtime, as soon as `boot`.
	pub const fn full(boot: BootPolicy) -> Self {
		Self {
			full: boot,
			..Self::NEVER
		}
	}

	/// The need of a runtime a thin one satisfies, as soon as `boot`.
	pub const fn thin(boot: BootPolicy) -> Self {
		Self {
			thin: boot,
			..Self::NEVER
		}
	}

	/// Whether nothing is needed.
	pub fn is_never(&self) -> bool { *self == Self::NEVER }

	/// The eagerest of this and `other`, policy by policy.
	pub fn union(self, other: Self) -> Self {
		Self {
			full: self.full.max(other.full),
			thin: self.thin.max(other.thin),
		}
	}

	/// When a full runtime boots where no thin one is shipped, so it serves
	/// both.
	pub fn boot(&self) -> BootPolicy { self.full.max(self.thin) }

	/// This need with no thin runtime able to serve any of it.
	pub fn into_full(self) -> Self { Self::full(self.boot()) }
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// A build over its budget is refused naming both sizes, one within it or
	/// with none passes.
	#[crate::test]
	fn refuses_a_build_over_its_budget() {
		let mut runtime = Runtime {
			name: RuntimeName::parse("counter").unwrap(),
			platform: Platform::Browser,
			features: default(),
			size_budget_kib: Some(2),
			crates: default(),
		};
		runtime.check_budget(2048).xpect_ok();
		runtime
			.check_budget(2049)
			.unwrap_err()
			.to_string()
			.xpect_contains("`counter` for `browser` is 3 KiB, over its 2 KiB");
		runtime.size_budget_kib = None;
		runtime.check_budget(usize::MAX).xpect_ok();
	}
}
