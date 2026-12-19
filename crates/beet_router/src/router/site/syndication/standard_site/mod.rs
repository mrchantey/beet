//! A site's posts as [standard.site](https://standard.site) records: the
//! publication describing the site, and one standard site document per post.
//!
//! Standard.site is the community lexicon set for long-form publishing on
//! atproto. Bluesky renders an enhanced link card for a url whose standard site
//! document verifies, and Leaflet and the other standard.site readers list,
//! subscribe to and render the records. The words (publication, standard site
//! document, announcement, derived file) are the glossary's; the protocol's
//! own (rkey, TID, strong ref, blob) are `beet_core::atproto`'s.
//!
//! Each record type is its lexicon and nothing else, named for its def and
//! serialized with the lexicon's exact wire names: the rkey a record lives at
//! travels beside it in an [`Rkeyed`], never in the body.
//!
//! - [`StandardSitePub`], a folder index's `[StandardSitePub]` frontmatter,
//!   declaring the folder a publication from an account, named and described
//!   by the index itself ([`FolderPublication`]), the nearest such folder
//!   claiming each dated page beneath it
//! - [`StandardSite`], `<StandardSite/>`, the site's one declaration: the
//!   derived [`StandardSiteIndex`] remembering where each record of each
//!   publication went, whose module docs say what the served site makes of
//!   it (the well-known routes, the head's `<link>`s)
//! - [`StandardSitePublication`], `site.standard.publication`, built from a
//!   folder's publication by
//!   [`from_declaration`](StandardSitePublication::from_declaration), with its
//!   [`ThemeBasic`] resolved from the theme its index is served under
//! - [`StandardSiteDocument`], `site.standard.document`, built from a listed
//!   page's metadata and rendered off its live page (the `publish` module:
//!   the body forms, the cover, the blob upload)
//! - [`StandardSiteComments`], an article's comments, the replies to its
//!   announcement read live from the AppView with the `atproto` feature, and
//!   [`StandardSiteReplyLink`], the link to reply
//! - with the `atproto` feature, the publish sequence, each step reaching the
//!   site through a [`StandardSiteRef`] and acting on every publication:
//!   `StandardSitePublish` (the publications and the documents a run names,
//!   a moved publication adopted in place), `StandardSiteAnnounce` (the
//!   announcements of its folders, dated pages and documents with no page,
//!   threaded where a folder asks, and the reposts), `StandardSiteIndexWrite` (the index,
//!   rewritten from the public repos), and `StandardSiteProbe`, the live site
//!   checked against the public repos and each announcement against its
//!   account's author feed on the AppView. The repos are their memory,
//!   [`StandardSiteRecords`] read by listing, so a run interrupted anywhere
//!   resumes
//! - a document's `content`, the post rendered as a member of the lexicon def
//!   its publication names, through `beet_ui`'s `LexiconRenderers`: by default
//!   `org.beet.scene#body`, the post itself as a beet scene, and with the
//!   `standard_site_extra` feature the optional formats, Leaflet's
//!   `pub.leaflet.content` today (the `leaflet` module), which also reads a
//!   Leaflet document back through `LexiconParsers`. The whole document is
//!   held to one budget, `StandardSiteDocument::BUDGET`
//! - a document's `links`, for a page a package document serves, the
//!   `SceneLink` (`org.beet.scene#link`) to the scene record its post
//!   compiled into, as the copy a publish of the package puts in the same
//!   public repo
//!
//! # Limits
//!
//! The lexicons cap a `title` at 500 graphemes and 5000 bytes, a
//! `description` at 3000 graphemes and 30000 bytes, each tag at 128
//! graphemes, a contributor's `role` and `displayName` at 100 graphemes, and
//! `icon` and `coverImage` at 1MB each. A builder clamps nothing: a value over
//! a limit is a `check` failure on the page that authored it, since silently
//! truncating a title is worse than refusing to publish it. The tighter rules
//! a page's metadata keeps are `DocMeta`'s.
//!
//! [`Rkeyed`]: beet_core::prelude::Rkeyed
mod comments;
mod document;
#[cfg(feature = "standard_site_extra")]
mod leaflet;
mod publication;
#[cfg(feature = "json")]
mod publish;
#[cfg(feature = "atproto")]
mod publishing;
#[allow(clippy::module_inception)]
mod standard_site;
#[cfg(feature = "atproto")]
mod standard_site_announce;
mod standard_site_index;
#[cfg(feature = "atproto")]
mod standard_site_index_write;
#[cfg(feature = "atproto")]
mod standard_site_probe;
mod standard_site_pub;
#[cfg(feature = "atproto")]
mod standard_site_publish;
mod theme;
pub use comments::*;
pub use document::*;
#[cfg(feature = "standard_site_extra")]
pub use leaflet::*;
pub use publication::*;
pub use standard_site::*;
#[cfg(feature = "atproto")]
pub use standard_site_announce::*;
pub use standard_site_index::*;
#[cfg(feature = "atproto")]
pub use standard_site_index_write::*;
#[cfg(feature = "atproto")]
pub use standard_site_probe::*;
pub use standard_site_pub::*;
#[cfg(feature = "atproto")]
pub use standard_site_publish::*;
pub use theme::*;

/// What every standard site test serializes against: the fixture
/// declaration, the address its publication was written at, and the wire
/// form a record is stored in.
#[cfg(test)]
pub(crate) mod test_fixtures {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// The blog of the syndication fixture site as a publication, named as
	/// its own index would name it.
	pub fn harvest() -> FolderPublication {
		FolderPublication {
			path: fwd_path!("blog"),
			declaration: StandardSitePub::new(ALMANAC_ACCOUNT),
			name: "The Beetmania Almanac".into(),
			description: Some("Monthly news from the beet garden".into()),
		}
	}

	/// The fixture publication as `declaration` declares it.
	pub fn declared(declaration: StandardSitePub) -> FolderPublication {
		FolderPublication {
			declaration,
			..harvest()
		}
	}

	/// The handle of the account the fixture publication is published from.
	pub const ALMANAC_ACCOUNT: &str = "beetmania.beet.org";

	/// The address the fixture publication was written at.
	pub fn harvest_uri() -> AtUri {
		AtUri::parse(
			"at://did:plc:7bxw2ljdoqcny4rio7oiqsru/site.standard.publication/3mw72aaeuj22n",
		)
		.unwrap()
	}

	/// The fixture site's index: its one publication, the blog, and the one
	/// post published, `blog/full-stack-bevy`.
	pub fn harvest_index() -> StandardSiteIndex {
		let cid = || {
			Cid::parse(
				"bafyreihzukpzbnzrlnlrg4bweuercgc3r5tz6f37e6qr3n34rneslivaza",
			)
			.unwrap()
		};
		StandardSiteIndex {
			publications: vec![StandardSiteIndexPublication {
				path: fwd_path!("blog"),
				publication: StrongRef::new(harvest_uri(), cid()),
				folders: Vec::new(),
				documents: vec![StandardSiteIndexDocument {
					path: "/full-stack-bevy".into(),
					uri: AtUri::parse(
						"at://did:plc:7bxw2ljdoqcny4rio7oiqsru/site.standard.document/3mw72aaeuj22o",
					)
					.unwrap(),
					cid: cid(),
					bsky_post: None,
					former_routes: Vec::new(),
				}],
			}],
		}
	}

	/// Write `index` to `store` at the default index path, as `publish`
	/// writes it.
	pub async fn write_index(store: &BlobStore, index: &StandardSiteIndex) {
		let body = EntityBody::default()
			.with_typed(index)
			.unwrap()
			.with_typed(&Provenance::new([]))
			.unwrap();
		store
			.insert(
				&StandardSite::INDEX,
				MediaType::Json.serialize(&body).unwrap(),
			)
			.await
			.unwrap();
	}

	/// Upload `blobs`, then write `record` twice through the converge: one
	/// create, then nothing, so the record reads back through its own type
	/// unchanged.
	pub async fn converges_once<T: AtprotoRecord + Clone>(
		blobs: &[(&'static [u8], MediaType)],
		record: T,
	) {
		let pds = Pds::temp();
		for (bytes, media_type) in blobs {
			pds.upload_blob(*bytes, media_type.clone()).await.unwrap();
		}
		let rkey = Rkey::from(Tid::from(Timestamp::from_millis(1)));
		pds.converge([Rkeyed::new(rkey.clone(), record.clone())], &default())
			.await
			.unwrap()
			.created
			.len()
			.xpect_eq(1);
		pds.converge([Rkeyed::new(rkey, record)], &default())
			.await
			.unwrap()
			.is_noop()
			.xpect_true();
	}

	/// `record` exactly as a package stores it: in the data model, its `$type`
	/// written as its collection, as indented json with its keys sorted.
	pub fn wire<T: AtprotoRecord>(record: &T) -> String {
		let record = AtprotoValue::from_serde(record)
			.unwrap()
			.into_record(&T::COLLECTION)
			.unwrap();
		let mut sorted = Value::clone(&record);
		sorted.sort_maps();
		sorted.to_json_pretty()
	}
}
