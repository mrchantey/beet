//! Folder metadata: how a folder of documents is announced, declared by a
//! markdown frontmatter `[FolderMeta]` table on the folder's index document,
//! or a BSX root spread, beside its [`DocMeta`](crate::prelude::DocMeta).
//!
//! ```toml
//! title = "Presentations"
//! description = "Talks on beet, bevy and person-centered tech"
//!
//! [FolderMeta]
//! threaded_announce = true
//! ```

use beet_core::prelude::*;
#[cfg(feature = "scene")]
use beet_scene::prelude::ReflectFrontmatter;

/// The metadata of a folder, declared by its index document, ie the
/// `index.md` beside the documents it groups.
///
/// A folder groups documents by path, as a collection groups records by type
/// (the glossary's Folder).
#[derive(
	Debug, Default, Clone, PartialEq, Eq, Component, Reflect, LexiconDef,
)]
#[reflect(Component, Default, LexiconDef)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
// read field by field, as authored: no `ReflectDeserialize`
#[cfg_attr(feature = "scene", reflect(Frontmatter))]
pub struct FolderMeta {
	/// Whether the announcement of each item in the folder replies to the
	/// announcement of its index, threading the folder under one post,
	/// rather than posting on its own. Default false.
	pub threaded_announce: bool,
}

#[cfg(all(test, feature = "markdown"))]
mod test {
	use super::*;
	use crate::prelude::*;

	/// A folder index's `[FolderMeta]` table reaches its package record's
	/// listing of the document, so a lister reads it with no scene fetched.
	#[beet_core::test]
	async fn folder_meta_reaches_the_package_record() {
		let package = TestPackage::compile(&[
			("site/main.bsx", "<main/>"),
			(
				"site/presentations/index.md",
				"+++\ntitle = \"Presentations\"\n\n[FolderMeta]\nthreaded_announce = true\n+++\n\n# Presentations",
			),
		])
		.await;
		package.scenes.0[&fwd_path!("presentations/index.md")]
			.meta
			.get(FolderMeta::DEF.as_str())
			.unwrap()
			.clone()
			.into_serde::<FolderMeta>()
			.unwrap()
			.threaded_announce
			.xpect_true();
		package
			.scene("presentations/index.md")
			.await
			.body()
			.get::<FolderMeta>()
			.unwrap()
			.xpect_eq(FolderMeta {
				threaded_announce: true,
			});
	}
}
