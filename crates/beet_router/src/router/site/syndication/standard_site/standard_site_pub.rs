//! `[StandardSitePub]`: a folder declaring itself a standard.site publication.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
#[cfg(feature = "scene")]
use beet_scene::prelude::ReflectFrontmatter;
use beet_ui::prelude::*;

/// A folder published as a standard.site publication, declared by its index
/// document's frontmatter beside the [`DocMeta`] naming and describing it, or
/// by a BSX index's root spread, so the declaration travels with the folder:
///
/// ```toml
/// title = "The Beetmania Almanac"
/// description = "News, harvests and the odd experiment from the patch"
///
/// [StandardSitePub]
/// account = "beetmania.beet.org"
/// ```
///
/// The publication roots at the folder's route, its url the site's homepage
/// joined with it, and its `name` and `description` are the index's own
/// `title` and `description`, never written twice ([`FolderPublication`]). A
/// dated page belongs to the publication of its nearest folder that is one,
/// so publications nest. The site serves and indexes its publications through
/// one [`StandardSite`] declaration at its router's root.
///
/// The compile copies the table onto the package record's listing of the
/// index, which a [`RoutesFolder`] lands on the index's route, so the site
/// knows its publications without fetching a page.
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
#[reflect(Component, Default, LexiconDef)]
// read field by field, as authored: no `ReflectDeserialize`
#[cfg_attr(feature = "scene", reflect(Frontmatter))]
#[serde(default)]
pub struct StandardSitePub {
	/// The handle (or did) of the `<AtprotoAccount/>` whose public repo holds
	/// the publication, ie `beet.org`.
	pub account: SmolStr,
	/// The self labels the publication carries, normally none.
	pub labels: Vec<SmolStr>,
	/// Whether the publication may appear in discovery feeds, the lexicon's
	/// own default.
	pub show_in_discover: bool,
	/// Whether each document carries the post as plain text, its
	/// `textContent`.
	pub text_content: bool,
	/// The lexicon def each document's `content` carries the post as:
	/// `org.beet.scene#body` by default, the post itself as a beet scene, else
	/// ie `pub.leaflet.content` with the `standard_site_extra` feature.
	/// Rendered through the [`LexiconRenderers`] where the publish step
	/// renders, never resolved at build, so a build without the def's
	/// renderer (a served binary lacks Leaflet's) still serves the folder.
	pub content: Option<DefId>,
	/// The standard site media ingest policy the `content` def's embedded
	/// media is resolved under.
	pub media_ingest: MediaIngestPolicy,
}

impl Default for StandardSitePub {
	fn default() -> Self {
		Self {
			account: default(),
			labels: default(),
			show_in_discover: true,
			text_content: true,
			content: Some(SceneBody::DEF),
			media_ingest: default(),
		}
	}
}

impl StandardSitePub {
	/// This declaration published from `account`, ie `beet.org`.
	pub fn new(account: impl Into<SmolStr>) -> Self {
		Self {
			account: account.into(),
			..default()
		}
	}
}

/// A publication as its folder declares it: the folder's route path, the
/// index's [`StandardSitePub`], and the name and description its record
/// carries, read off the index's [`DocMeta`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderPublication {
	/// The folder's route path, ie `blog`, empty for a whole site.
	pub path: FwdPath,
	/// The declaration.
	pub declaration: StandardSitePub,
	/// The publication's name, its index's `title`.
	pub name: SmolStr,
	/// What the publication is about, its index's `description`.
	pub description: Option<String>,
}

impl FolderPublication {
	/// The publication `declaration` makes of the folder at route `path`,
	/// named and described by its index's `meta`.
	///
	/// # Errors
	/// Errors when the index has no `title`, which a publication's `name` is.
	pub fn new(
		path: FwdPath,
		declaration: StandardSitePub,
		meta: &DocMeta,
	) -> Result<Self> {
		let name = meta.title.as_deref().ok_or_else(|| {
			bevyhow!(
				"the index of '{path}' declares a publication but has no \
				 `title`, which names it"
			)
		})?;
		Self {
			name: name.into(),
			description: meta.description.clone(),
			path,
			declaration,
		}
		.xok()
	}

	/// The publication's url: [`RuntimeConfig::homepage`] joined with its
	/// folder's path, its trailing slash trimmed as the lexicon asks.
	///
	/// # Errors
	/// Errors when the homepage is unset or names no origin, see
	/// [`RuntimeConfig::absolute_url`].
	pub fn url(&self, package: &RuntimeConfig) -> Result<Uri> {
		package
			.absolute_url(self.path.as_str())?
			.to_string()
			.trim_end_matches('/')
			.xmap(Uri::parse)
	}

	/// The `path` a standard site document of the page at route `page`
	/// carries, see [`StandardSite::document_path`].
	pub fn document_path(&self, page: &FwdPath) -> Option<SmolStr> {
		StandardSite::document_path(&self.path, page)
	}

	/// The request a document of this publication renders the page at `path`
	/// with: the route's own content, nothing a layout contributed, its images
	/// resolved under the publication's standard site media ingest policy,
	/// named explicitly since a request naming none fetches nothing.
	pub fn request(&self, path: &FwdPath) -> Request {
		Request::get(path.with_leading_slash())
			.with_param("root", "content")
			.with_param("media-ingest", self.declaration.media_ingest.as_str())
	}
}

#[cfg(all(test, feature = "compile", feature = "markdown"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_ui::prelude::*;

	/// A folder index's `[StandardSitePub]` table lands on the route a
	/// `<RoutesFolder/>` serves the index at, beside the `DocMeta` naming the
	/// publication, read off the package record with no page fetched.
	#[beet_core::test]
	async fn a_folder_index_declares_its_publication() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = test_package::load_files(&mut world, &[
			("main.bsx", r#"<Router><RoutesFolder src="routes"/></Router>"#),
			(
				"routes/blog/index.md",
				"+++\ntitle = \"The Almanac\"\ndescription = \"News from the patch\"\n\n[StandardSitePub]\naccount = \"beetmania.beet.org\"\nshow_in_discover = false\n+++\n\n# The Almanac",
			),
		])
		.await;
		let blog = RouteTree::of(&world, root)
			.unwrap()
			.find(&["blog"])
			.unwrap()
			.entity;
		let declaration = world.get::<StandardSitePub>(blog).unwrap().clone();
		declaration.clone().xpect_eq(StandardSitePub {
			show_in_discover: false,
			..StandardSitePub::new("beetmania.beet.org")
		});
		let publication = FolderPublication::new(
			fwd_path!("blog"),
			declaration,
			world.get::<DocMeta>(blog).unwrap(),
		)
		.unwrap();
		publication.name.xpect_eq("The Almanac");
		publication
			.description
			.as_deref()
			.xpect_eq(Some("News from the patch"));
		publication
			.url(&RuntimeConfig {
				homepage: Some(Url::coerce("https://beetmania.beet.org/")),
				..default()
			})
			.unwrap()
			.to_string()
			.xpect_eq("https://beetmania.beet.org/blog");
	}

	#[beet_core::test]
	fn a_publication_needs_a_title() {
		FolderPublication::new(
			fwd_path!("blog"),
			StandardSitePub::new("beetmania.beet.org"),
			&DocMeta::default(),
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("title");
	}
}
