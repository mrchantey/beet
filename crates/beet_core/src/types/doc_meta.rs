//! Document metadata, declared by markdown frontmatter, a BSX root spread or
//! an Office file's core properties.
//!
//! [`DocMeta`] sits on a document's root entity, whoever reads the document: a
//! page's head, a listing's card, a thread, a board. Where a document serves
//! and how it is listed is `beet_ui`'s `RouteMeta`.
//!
//! # Metadata rules
//!
//! The limits below are not a house style, they are the smallest envelope every
//! consumer of a page's metadata accepts, so one set of frontmatter serves the
//! document head, the feed and a syndicated record with no second pass and no
//! truncation anywhere.
//!
//! - [`description`](DocMeta::description): at most 300 graphemes and 3000
//!   bytes. The tightest limit of the set, and it comes from the furthest
//!   consumer: a post's description becomes the text of the Bluesky post
//!   announcing it, and `app.bsky.feed.post.text` caps at 300 graphemes and
//!   3000 bytes. The same string is the page's meta description, its feed entry
//!   summary and its link card description. Graphemes rather than chars because
//!   an emoji with a skin-tone modifier is one thing a reader sees and should
//!   cost one unit of the budget.
//! - [`title`](DocMeta::title): at most 500 graphemes and 5000 bytes, the
//!   `site.standard.document` limit, which nothing downstream undercuts.
//! - [`tags`](DocMeta::tags): each matching `^[a-z0-9]+(-[a-z0-9]+)*$` and drawn from the
//!   vocabulary its site declares. Lowercase kebab because a tag is a url
//!   segment of its own listing page and a plain string in a syndicated record,
//!   and a closed vocabulary because an open one drifts into synonyms that
//!   split one topic across two names nobody browses. At most 128 graphemes
//!   each, the `site.standard.document` tag limit; a site declaring no
//!   vocabulary checks the shape and length alone.
//!
//! [`DocMetaRules`] carries these limits and the site's vocabulary, and
//! [`DocMeta::validate`] checks a page against them; `beet check` raises each
//! [`DocMetaViolation`] as a diagnostic on the page that authored it.

use crate::prelude::*;

/// Registers what a document declares of itself, its [`DocMeta`], its
/// [`DateRange`] and the [`Actor`] it describes, and the [`DocMetaRules`] a
/// check holds it to.
#[derive(Default)]
pub struct DocMetaPlugin;

impl Plugin for DocMetaPlugin {
	fn build(&self, app: &mut App) {
		app.register_type::<DocMeta>()
			.register_type::<DateRange>()
			.register_type::<Actor>()
			.register_type::<AtprotoIdentity>()
			.register_type::<DocMetaRules>()
			.register_type::<DraftPolicy>()
			.register_type::<TextLimit>();
		LiteralParser::register::<DateRange>(DateRange::literal_parser());
	}
}

/// General document metadata: a blog post's, a docs page's, a Word file's.
///
/// Flat by design: every field is a frontmatter key by the same name, so a
/// document's authored surface maps onto the component 1:1 through reflection
/// with no hand-written mapping. It is what a document's unsectioned keys
/// declare (`DocParsers::metadata_type`), any other component a table of its
/// own, ie `[RouteMeta]`.
#[derive(
	Debug, Default, Clone, PartialEq, Eq, Component, Reflect, LexiconDef,
)]
#[reflect(Component, Default, LexiconDef)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
// read field by field, as authored: no `ReflectDeserialize`, and naming an
// author never loads their document
#[cfg_attr(feature = "serde", reflect(Frontmatter, LazyReferences))]
pub struct DocMeta {
	/// Document title; overrides the package title in a page's head.
	#[cfg_attr(
		feature = "serde",
		serde(default, skip_serializing_if = "Option::is_none")
	)]
	pub title: Option<String>,
	/// Document description; overrides the package description in a page's head.
	#[cfg_attr(
		feature = "serde",
		serde(default, skip_serializing_if = "Option::is_none")
	)]
	pub description: Option<String>,
	/// When the page was published, at the precision its author knows it.
	///
	/// Authored as a string in either surface, markdown frontmatter
	/// (`created = "2026-08-28"`, `created = "2016"`) or a BSX spread
	/// (`{DocMeta{created:".."}}`), through [`PrecisionDate`]'s literal parser,
	/// so it sorts and formats as a date rather than as text.
	#[cfg_attr(
		feature = "serde",
		serde(default, skip_serializing_if = "Option::is_none")
	)]
	pub created: Option<PrecisionDate>,
	/// The day of the last substantive edit, the one a reader judges the
	/// page's freshness by. Authored exactly like [`created`](Self::created),
	/// and unset on a page that has not changed since publication.
	#[cfg_attr(
		feature = "serde",
		serde(default, skip_serializing_if = "Option::is_none")
	)]
	pub updated: Option<PrecisionDate>,
	/// Who wrote the document, in credit order, each the document of an
	/// [`Actor`] rather than a name (`beet_ui`'s `Credits` reads theirs).
	///
	/// Authored as a list, ie `authors = ["actors/ada.md"]`.
	#[cfg_attr(
		feature = "serde",
		serde(default, skip_serializing_if = "Vec::is_empty")
	)]
	pub authors: Vec<DocPath>,
	/// Whoever is credited by name alone, having no document of their own, as
	/// a Word file credits its creator: `byline = "Ada Lovelace"`.
	#[cfg_attr(
		feature = "serde",
		serde(default, skip_serializing_if = "Option::is_none")
	)]
	pub byline: Option<SmolStr>,
	/// The topics the page belongs to, lowercase kebab and drawn from the
	/// vocabulary its site declares (see the module docs' metadata rules).
	///
	/// Authored as a list, ie `tags = ["ecs", "web"]`.
	#[cfg_attr(
		feature = "serde",
		serde(default, skip_serializing_if = "Vec::is_empty")
	)]
	pub tags: Vec<SmolStr>,
	/// The self labels a syndicated record of the page carries, effectively
	/// content warnings, normally none.
	///
	/// Authored as a list, ie `labels = ["graphic-media"]`.
	#[cfg_attr(
		feature = "serde",
		serde(default, skip_serializing_if = "Vec::is_empty")
	)]
	pub labels: Vec<SmolStr>,
	/// Whether the document is unfinished. A production process hides it
	/// wherever a router serves or lists pages, its package's mount withholds
	/// it and a release leaves it out, unless its package asks for drafts
	/// ([`DraftPolicy`]), and no syndicated listing names it anywhere. A
	/// `DocStore` answers it as any other, and whatever else shows its file,
	/// ie a public repository, still does.
	#[cfg_attr(
		feature = "serde",
		serde(default, skip_serializing_if = "core::ops::Not::not")
	)]
	pub draft: bool,
	/// The page's thumbnail / social card image.
	#[cfg_attr(
		feature = "serde",
		serde(default, skip_serializing_if = "Option::is_none")
	)]
	pub image_url: Option<Url>,
	/// The page's companion video, eg the YouTube watch url a post embeds.
	#[cfg_attr(
		feature = "serde",
		serde(default, skip_serializing_if = "Option::is_none")
	)]
	pub video_url: Option<Url>,
	/// Where the document points elsewhere, ie a talk's event page: what a
	/// listing links a document with no page of its own to, before its
	/// [`video_url`](Self::video_url) and [`image_url`](Self::image_url).
	#[cfg_attr(
		feature = "serde",
		serde(default, skip_serializing_if = "Option::is_none")
	)]
	pub link_url: Option<Url>,
}

/// Whether a production process shows [`draft`](DocMeta::draft) documents,
/// which it hides and a release leaves out by default. A package whose readers
/// are its writers, ie a board of what is being worked on, asks for them in
/// its entry:
///
/// ```bsx
/// <DraftPolicy in_production=true/>
/// ```
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Resource, Reflect)]
#[reflect(Resource, Default)]
#[cfg_attr(feature = "serde", reflect(SceneMeta))]
pub struct DraftPolicy {
	/// Whether drafts are served, and listed where a reader browses.
	pub in_production: bool,
}

/// The limits and the tag vocabulary every [`DocMeta`] is checked against,
/// whose reasons are the module docs' metadata rules.
///
/// A reflected resource, so a site declares its vocabulary in markup like
/// [`RuntimeConfig`], ie
/// `<DocMetaRules tags=["ecs", "web"]/>`.
#[derive(Debug, Clone, PartialEq, Eq, Resource, Reflect)]
#[reflect(Resource, Default)]
pub struct DocMetaRules {
	/// The [`title`](DocMeta::title) limit, default 500 graphemes and 5000 bytes.
	pub title: TextLimit,
	/// The [`description`](DocMeta::description) limit, default 300
	/// graphemes and 3000 bytes.
	pub description: TextLimit,
	/// The limit on each of the [`tags`](DocMeta::tags), default 128
	/// graphemes and 1280 bytes.
	pub tag: TextLimit,
	/// The vocabulary every tag is drawn from; empty declares none, so any
	/// well-formed tag passes.
	pub tags: Vec<SmolStr>,
}

impl Default for DocMetaRules {
	fn default() -> Self {
		Self {
			title: TextLimit::new(500, 5000),
			description: TextLimit::BSKY_POST_TEXT,
			tag: TextLimit::new(128, 1280),
			tags: Vec::new(),
		}
	}
}

/// One way a [`DocMeta`] breaks its [`DocMetaRules`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DocMetaViolation {
	/// A field longer than its limit.
	#[error("`{field}` is {}, over the limit of {limit}", limit.describe(length))]
	TooLong {
		/// The frontmatter key, ie `description`, or `tags` for a single tag.
		field: &'static str,
		/// The limit it breaks.
		limit: TextLimit,
		/// Its actual length.
		length: TextLength,
	},
	/// A tag that is not lowercase kebab.
	#[error("tag `{0}` is not lowercase kebab, ie `local-first`")]
	MalformedTag(SmolStr),
	/// A tag outside the site's vocabulary.
	#[error("tag `{0}` is not in the site's vocabulary")]
	UnknownTag(SmolStr),
}

impl DocMeta {
	/// A document saying only what it is called.
	pub fn titled(title: impl Into<String>) -> Self {
		Self {
			title: Some(title.into()),
			..default()
		}
	}

	/// Every way this page breaks `rules`, empty when it satisfies them.
	pub fn validate(&self, rules: &DocMetaRules) -> Vec<DocMetaViolation> {
		let too_long = |field: &'static str, limit: TextLimit, text: &str| {
			limit
				.exceeded_by(text)
				.map(|length| DocMetaViolation::TooLong {
					field,
					limit,
					length,
				})
		};
		let mut violations = Vec::new();
		violations.extend(
			self.title
				.as_deref()
				.and_then(|title| too_long("title", rules.title, title)),
		);
		violations.extend(self.description.as_deref().and_then(
			|description| {
				too_long("description", rules.description, description)
			},
		));
		for tag in &self.tags {
			if !Self::is_kebab(tag) {
				violations.push(DocMetaViolation::MalformedTag(tag.clone()));
			} else if !rules.tags.is_empty() && !rules.tags.contains(tag) {
				violations.push(DocMetaViolation::UnknownTag(tag.clone()));
			}
			violations.extend(too_long("tags", rules.tag, tag));
		}
		violations
	}

	/// Whether `tag` matches `^[a-z0-9]+(-[a-z0-9]+)*$`.
	fn is_kebab(tag: &str) -> bool {
		tag.split('-').all(|segment| {
			!segment.is_empty()
				&& segment.bytes().all(|byte| {
					byte.is_ascii_lowercase() || byte.is_ascii_digit()
				})
		})
	}

	/// The date a reader judges the page by: its
	/// [`updated`](Self::updated), else its [`created`](Self::created).
	pub fn last_modified(&self) -> Option<PrecisionDate> {
		self.updated.or(self.created)
	}

	/// The page's social card image: its own [`image_url`](Self::image_url),
	/// else the thumbnail of the YouTube video it companions.
	///
	/// The derivation is what gets a video post a real link preview with no
	/// frontmatter at all: the poster frame IS the card. `hqdefault` rather
	/// than `maxresdefault`, which 404s for anything uploaded before high-res
	/// thumbnails and so previews as a broken image.
	pub fn social_image_url(&self) -> Option<Url> {
		self.image_url.clone().or_else(|| {
			Self::youtube_id(self.video_url.as_ref()?).map(|id| {
				Url::coerce(format!(
					"https://i.ytimg.com/vi/{id}/hqdefault.jpg"
				))
			})
		})
	}

	/// The host of [`youtube_player`](Self::youtube_player).
	pub const YOUTUBE_PLAYER_HOST: &'static str = "www.youtube.com";

	/// YouTube's own page playing the video at `url`, `None` where
	/// [`youtube_id`](Self::youtube_id) reads none.
	pub fn youtube_player(url: &Url) -> Option<Url> {
		Self::youtube_id(url).map(|id| {
			Url::coerce(format!(
				"https://{}/embed/{id}",
				Self::YOUTUBE_PLAYER_HOST
			))
		})
	}

	/// The video id in a YouTube url: the `7koepBSRoUI` in
	/// `https://youtu.be/..`, `https://www.youtube.com/watch?v=..` or an
	/// already-embed url. `None` for any other url, so a video hosted elsewhere
	/// yields neither an embed nor a derived card.
	///
	/// Read off the url's parts rather than its text, so a share link's `?t=42`
	/// and a watch link's `&list=..` are query params that were never in the
	/// path to begin with.
	pub fn youtube_id(url: &Url) -> Option<&str> {
		let host = url.host()?.trim_start_matches("www.");
		match (host, url.path().as_slice()) {
			("youtu.be", [id]) => Some(id.as_str()),
			("youtube.com", [segment, id]) if segment == "embed" => {
				Some(id.as_str())
			}
			("youtube.com", [segment]) if segment == "watch" => {
				url.get_param("v")
			}
			_ => None,
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// The social card falls back to the companion video's poster frame, so a
	/// video post previews without any `image_url` frontmatter, and a video
	/// hosted elsewhere derives nothing.
	#[crate::test]
	fn derives_the_social_card_from_a_video() {
		let card = |video_url: &str| {
			DocMeta {
				video_url: Some(video_url.into()),
				..default()
			}
			.social_image_url()
		};
		let thumbnail = "https://i.ytimg.com/vi/7koepBSRoUI/hqdefault.jpg";
		card("https://youtu.be/7koepBSRoUI")
			.unwrap()
			.to_string()
			.xpect_eq(thumbnail);
		// a share url carries a timestamp, the watch url a playlist
		card("https://youtu.be/7koepBSRoUI?t=42")
			.unwrap()
			.to_string()
			.xpect_eq(thumbnail);
		card("https://www.youtube.com/watch?v=7koepBSRoUI&list=PL")
			.unwrap()
			.to_string()
			.xpect_eq(thumbnail);
		DocMeta::youtube_id(&Url::coerce(
			"https://www.youtube.com/embed/7koepBSRoUI",
		))
		.unwrap()
		.xpect_eq("7koepBSRoUI");
		card("https://example.com/video.mp4").xpect_none();
		// a bare path is no video at all
		card("/assets/clip.mp4").xpect_none();
		// an explicit image always wins over the derived one
		DocMeta {
			image_url: Some("/assets/card.png".into()),
			video_url: Some("https://youtu.be/7koepBSRoUI".into()),
			..default()
		}
		.social_image_url()
		.unwrap()
		.to_string()
		.xpect_eq("/assets/card.png");
	}

	#[crate::test]
	fn validates_against_rules() {
		let rules = DocMetaRules {
			tags: vec!["ecs".into(), "local-first".into()],
			..default()
		};
		DocMeta {
			title: Some("Title".into()),
			// a skin-toned emoji is one grapheme of two chars, so 300 fit the
			// description budget where a char count would refuse them
			description: Some("👍🏽".repeat(300)),
			tags: vec!["ecs".into(), "local-first".into()],
			..default()
		}
		.validate(&rules)
		.xpect_empty();
		let violations = DocMeta {
			description: Some("a".repeat(301)),
			tags: vec!["Ecs".into(), "web".into(), "a--b".into()],
			..default()
		}
		.validate(&rules);
		violations.len().xpect_eq(4);
		violations[0]
			.to_string()
			.xpect_contains("`description` is 301");
		violations[1].xpect_eq(DocMetaViolation::MalformedTag("Ecs".into()));
		violations[2].xpect_eq(DocMetaViolation::UnknownTag("web".into()));
		violations[3].xpect_eq(DocMetaViolation::MalformedTag("a--b".into()));
		// the byte cap binds where graphemes do not: a family emoji is one
		// grapheme of 25 bytes
		DocMeta {
			description: Some("👨‍👩‍👧‍👦".repeat(150)),
			..default()
		}
		.validate(&rules)
		.len()
		.xpect_eq(1);
		// no declared vocabulary checks the shape alone
		DocMeta {
			tags: vec!["anything-1".into()],
			..default()
		}
		.validate(&DocMetaRules::default())
		.xpect_empty();
	}
}
