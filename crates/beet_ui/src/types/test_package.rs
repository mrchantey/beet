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
	/// Every file by its path in the package, a document's scene beside it.
	pub files: FileIndex,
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
		let files = FolderStore::new(space.clone())
			.read(&PackageRecord::COLLECTION, report.package_record.uri.rkey())
			.await
			.unwrap()
			.unwrap()
			.tree
			.files;
		Self { space, files }
	}

	/// The scene record of the document at `path` in the package.
	pub async fn scene(&self, path: &str) -> SceneRecord {
		let scene = self.files.scene(&FwdPath::new(path).unwrap()).unwrap();
		self.space
			.get::<SceneRecord>(&scene.record.rkey())
			.await
			.unwrap()
			.unwrap()
			.value
	}
}
