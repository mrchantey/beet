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
	/// rather than posting on its own. Default false. A thread syndicates
	/// less than a top-level post, a tool either way (the publishing docs,
	/// `site/routes/docs/publishing.md`, "Threads").
	pub threaded_announce: bool,
	/// What dates the announcement of each item in the folder, by variant
	/// name, ie `announce_date = "posted"`. The folder's own announcement
	/// is dated by the folder listing it.
	pub announce_date: AnnounceDate,
}

/// What an announcement is dated, which is where an AppView places it in a
/// feed: a catalog's items are history, dated when they were written, a
/// blog's are news, dated when they go out (the publishing docs,
/// `site/routes/docs/publishing.md`, "What dates an announcement").
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Reflect)]
#[reflect(Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum AnnounceDate {
	/// When the item was written, its `created`: an older one reaches no
	/// follower's timeline, and is never reposted.
	#[default]
	Created,
	/// When it was posted, however long ago the item was written.
	Posted,
}

impl FolderMeta {
	/// Whether `document`, a package path, is its folder's index, ie
	/// `routes/blog/index.bsx`: the document the folder collapses into, which
	/// lists the folder rather than being an article in it, whatever its
	/// `created`.
	pub fn is_index(document: &FwdPath) -> bool {
		document.file_stem() == Some("index")
	}

	/// The folder whose listing holds `document`: its own, or for an index
	/// the folder above the one it collapses into. `None` for a root index.
	pub fn listing_folder(document: &FwdPath) -> Option<FwdPath> {
		let parent = document.parent().unwrap_or_default();
		match Self::is_index(document) {
			true if parent.is_empty() => None,
			true => parent.parent().unwrap_or_default().xsome(),
			false => parent.xsome(),
		}
	}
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
				"+++\ntitle = \"Presentations\"\n\n[FolderMeta]\nthreaded_announce = true\nannounce_date = \"posted\"\n+++\n\n# Presentations",
			),
		])
		.await;
		package
			.files
			.scene(&fwd_path!("presentations/index.md"))
			.unwrap()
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
				announce_date: AnnounceDate::Posted,
			});
	}
}
