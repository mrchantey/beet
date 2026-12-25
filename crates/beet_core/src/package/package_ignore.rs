//! [`PackageIgnore`]: what a package's file listing leaves out.
use crate::prelude::*;

/// `org.beet.core#packageIgnore`, authored in an entry document: what its
/// package's file listing leaves out beyond what a listing never holds (a
/// hidden path, a cargo build, a folder holding a manifest of its own,
/// another entry or a `Cargo.toml`). An entry declaring none reads the
/// defaults, the workspace's `.gitignore` and nothing more.
///
/// Read off the entry before anything else of its package, so it decides
/// what the compile reads at all: a workspace root holding the beet cli's
/// entry beside every example and suite names the ones that are no part of
/// that package.
///
/// ```html
/// <PackageIgnore paths=["examples/", "tests/"]/>
/// <PackageIgnore gitignore="site/.gitignore"/>
/// ```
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
#[reflect(Component, Default, LexiconDef, Serialize, Deserialize, SceneMeta)]
pub struct PackageIgnore {
	/// The ignore file read first, a path in the workspace, its patterns
	/// relative to its own directory so they reach a package beneath it:
	/// [`DEFAULT_GITIGNORE`](Self::DEFAULT_GITIGNORE) by default. Where the
	/// workspace holds none above the package, ie a path dependency in
	/// another checkout, it is a path in the package's own checkout. Read
	/// where the package's source has a directory, and missing is none.
	#[serde(default = "PackageIgnore::default_gitignore")]
	pub gitignore: WsPath,
	/// More patterns in `.gitignore`'s grammar, relative to the package's
	/// root, which win over the file's.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	#[reflect(default)]
	pub paths: Vec<SmolStr>,
}

impl Default for PackageIgnore {
	fn default() -> Self {
		Self {
			gitignore: Self::default_gitignore(),
			paths: default(),
		}
	}
}

impl PackageIgnore {
	/// The ignore file a declaration naming none reads, at the workspace's
	/// root.
	pub const DEFAULT_GITIGNORE: &'static str = ".gitignore";

	fn default_gitignore() -> WsPath {
		WsPath::new(Self::DEFAULT_GITIGNORE).expect("a valid workspace path")
	}
}

/// One declaration per entry, hoisted whole onto its scene.
impl SceneMeta for PackageIgnore {
	fn apply(cx: &mut SceneMetaContext) -> Result {
		let declared = cx.get::<Self>()?.clone();
		if cx.world.entity(cx.meta).contains::<Self>() {
			return Err(cx.error("`PackageIgnore` is declared twice"));
		}
		cx.insert_meta(declared);
		Ok(())
	}
}
