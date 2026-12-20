//! Which of a page's frontmatter fields its body opens with, so a page states
//! its title, description, video and image once, in its frontmatter, rather
//! than again in its prose.
//!
//! Declared by a page's markdown frontmatter `[FrontmatterBody]` table or a BSX
//! root spread, or on an ancestor route for every page beneath it:
//!
//! ```toml
//! title = "Experience"
//! description = "A career spanning robots, games and the web."
//!
//! [FrontmatterBody]
//! title = true
//! description = true
//! ```

use beet_core::prelude::*;
#[cfg(feature = "scene")]
use beet_scene::prelude::ReflectFrontmatter;

/// The [`DocMeta`](crate::prelude::DocMeta) fields a page's body opens with, in
/// this order, each rendered only where the page declares the field.
///
/// A layout places them with `<FrontmatterHeader/>`. A page's own declaration
/// replaces its route's whole, and a folder's index takes only its own, since
/// an index is a listing rather than an article. Every field defaults to
/// false, so a page declaring none renders nothing.
#[derive(
	Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect, LexiconDef,
)]
#[reflect(Component, Default, LexiconDef)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
// read field by field, as authored: no `ReflectDeserialize`
#[cfg_attr(feature = "scene", reflect(Frontmatter))]
pub struct FrontmatterBody {
	/// The `title`, as the page's `<h1>`.
	pub title: bool,
	/// The `AUTHOR · DATE` line, from the `authors` and `created`.
	pub byline: bool,
	/// The `description`, as the opening paragraph.
	pub description: bool,
	/// The `video_url`, as its player.
	pub video: bool,
	/// The `image_url`, as an image titled by the `title`.
	pub image: bool,
}

impl FrontmatterBody {
	/// An article's opening: its title, byline and companion video.
	pub const ARTICLE: Self = Self {
		title: true,
		byline: true,
		description: false,
		video: true,
		image: false,
	};
}
