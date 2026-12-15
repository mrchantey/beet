//! A package compiled from inline files, the records the metadata tests read
//! a hoisted component off.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

/// The package some files compile into, its entry `site/main.bsx`, against
/// every type [`ParsePlugin`] registers.
pub(crate) struct TestPackage {
	/// The package space holding its records.
	space: Pds,
	/// Each document's scene, by its path in the package.
	pub scenes: Scenes,
}

impl TestPackage {
	/// Compile `files`, each a path and its content.
	pub async fn compile(files: &[(&str, &str)]) -> Self {
		let source = BlobStore::temp();
		for (path, content) in files {
			source
				.insert(&FwdPath::new(*path).unwrap(), content.to_string())
				.await
				.unwrap();
		}
		let world = ParsePlugin::world();
		let pds = PackageLoader::local_pds(&source);
		let report = PackageCompiler::new(DocParsers::of(&world), pds.clone())
			.compile(&source, &fwd_path!("site/main.bsx"))
			.await
			.unwrap();
		let space = pds.package_space("site").unwrap();
		let scenes = space
			.get::<PackageRecord>(report.package_record.uri.rkey())
			.await
			.unwrap()
			.unwrap()
			.value
			.body()
			.get::<Scenes>()
			.unwrap();
		Self { space, scenes }
	}

	/// The scene record of the document at `path` in the package.
	pub async fn scene(&self, path: &str) -> SceneRecord {
		let scene_ref = &self.scenes.0[&FwdPath::new(path).unwrap()];
		self.space
			.get::<SceneRecord>(scene_ref.record.uri.rkey())
			.await
			.unwrap()
			.unwrap()
			.value
	}
}
