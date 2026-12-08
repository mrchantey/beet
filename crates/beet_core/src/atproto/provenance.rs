//! A file computed from declared sources and stored beside the provenance
//! naming them: an index, a generated icon, a compiled scene.
//!
//! There is no `DerivedFile` type. A derived file is an ordinary entity-body
//! document that carries [`Provenance`], which is the same component every beet
//! record carries, so a reader needs one concept and a writer one component.
//!
//! # Fresh
//!
//! Fresh means every source's digest is unchanged and the `ttl` has not expired.
//! A source is a file by path and cid, a record by strong ref, a url by the
//! cid of what it answered when fetched, or a value the declaration computes
//! (a title a page declares in code) by name and cid; the `ttl` covers only
//! what cannot be seen from here, an upstream nothing local hashes.
//! `ensure()` regenerates a stale or missing file and does nothing otherwise, so
//! running it twice costs one comparison.
//!
//! # Where one is stored, and why
//!
//! The store is resolved by ancestry like any other, and the choice is about who
//! reviews the file rather than about how it was made:
//!
//! - Git, under the package's `derived/` directory, for a file that CANNOT be
//!   reproduced from its sources alone and whose change a human should read in a
//!   diff. The standard site index is the case: it remembers which rkey each
//!   record was minted at, and nothing but a listing of the PDS could recover
//!   that. The `derived/` directory is what keeps it from being mistaken for a
//!   source, and the router maps it explicitly.
//! - A bucket, for a file that is reproducible but binary, where a diff reads as
//!   noise. The icon set is the case: every size falls out of the one source
//!   image, so the bucket holds the current answer and the source image's digest
//!   is the whole of its provenance.
//!
//! A reproducible non-binary file is a cache: ignored locally and published
//! under a derived prefix, never committed.
//!
//! Where it is stored never decides how it is named. A derivation declared in
//! its package's entry names the output dir it writes into, its document the
//! manifest of what it made there (`DerivedDir`), so a document names a
//! derived file by the same reference as any file of its package, checked at
//! compile, and what the manifest lists is a file of the package wherever it
//! is stored: exported, named by a dependent and published like any other.
//! One not made yet is a warning, as a stale one is, which is what lets a
//! fresh checkout compile before its first derive.
//!
//! # A stale file still serves
//!
//! A consumer reads a derived file and never asks how it was made, so a stale
//! one is served with a warning naming the verb that refreshes it. Refusing to
//! serve would turn a missed regeneration into an outage, and the file is by
//! definition a copy of something that still exists.
use crate::prelude::*;

/// `org.beet.core#provenance`, required on every beet record: when it was
/// first written and, for a derived document, what it was computed from.
///
/// A compiled record names its inputs elsewhere (a package its source branch,
/// a scene its content key), so its `sources` are empty. A derived file lists
/// each input with the digest it had, and its freshness is the module docs'.
/// `created` is written as ISO 8601, the form an atproto `datetime` takes and
/// the one a reviewer reads in a committed file's diff.
#[derive(
	Debug, Default, Clone, PartialEq, Eq, Component, Reflect, LexiconDef,
)]
#[reflect(Component, Default, LexiconDef)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub struct Provenance {
	/// When this was first written; on a scene record the first compile that
	/// produced this content, on a derived file the derivation that wrote it.
	#[cfg_attr(feature = "serde", serde(with = "timestamp_iso8601"))]
	#[reflect(@ValueSchema::string_format(StringFormat::Datetime))]
	pub created: Timestamp,
	/// The inputs a derived document was computed from, each with the digest
	/// it had.
	#[cfg_attr(feature = "serde", serde(default))]
	#[reflect(@OnMissing::Zero)]
	pub sources: Vec<ProvenanceSource>,
	/// How long the derivation holds for an input nothing local can hash.
	#[cfg_attr(feature = "serde", serde(default))]
	#[reflect(@Provenance::ttl_schema())]
	pub ttl: Option<Duration>,
}

impl Provenance {
	/// A provenance created now from `sources`, with no ttl.
	pub fn new(sources: impl IntoIterator<Item = ProvenanceSource>) -> Self {
		Self {
			created: Timestamp::now(),
			sources: sources.into_iter().collect(),
			ttl: None,
		}
	}

	/// This provenance holding for `ttl`, or for ever when `None`.
	pub fn with_ttl(mut self, ttl: Option<Duration>) -> Self {
		self.ttl = ttl;
		self
	}

	/// The schema of a stored `ttl`, a [`Duration`]'s serde form, where an
	/// authored one is a unit-suffixed string.
	fn ttl_schema() -> ValueSchema {
		ValueSchema::Optional(Box::new(ValueSchema::Struct(StructSchema {
			name: Some("Duration".into()),
			description: None,
			allow_additional: false,
			fields: vec![
				NamedFieldSchema::new("secs", ValueSchema::U64(default())),
				NamedFieldSchema::new("nanos", ValueSchema::U64(default())),
			],
		})))
	}

	/// Whether the ttl has run out at `now`; never without one.
	pub fn expired(&self, now: Timestamp) -> bool {
		self.ttl.is_some_and(|ttl| self.created + ttl <= now)
	}
}

/// One input of a derived document, and the digest it had.
#[derive(Debug, Clone, PartialEq, Eq, Reflect)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub enum ProvenanceSource {
	/// A file by its path in the store it was read from, and its content id.
	File {
		/// The file's path.
		path: FwdPath,
		/// Its content id when the derivation read it.
		cid: Cid,
	},
	/// A record at the version the derivation read.
	Record(StrongRef),
	/// A remote resource as fetched, ie a video's poster frame. Nothing local
	/// can hash it without fetching it again, so it counts as unchanged like a
	/// record no repo here holds.
	Url {
		/// Where it was fetched from.
		url: Url,
		/// The content id of what it answered.
		cid: Cid,
	},
	/// A value the declaration computes rather than a file it names, ie the
	/// title of a page declared in code, which only the declaring world can
	/// read again.
	Value(ProvenanceValue),
}

impl ProvenanceSource {
	/// The file at `path` as read, its digest the raw cid of `bytes`.
	pub fn file(path: impl Into<FwdPath>, bytes: &[u8]) -> Self {
		Self::File {
			path: path.into(),
			cid: Cid::raw(bytes),
		}
	}

	/// The resource at `url` as fetched, its digest the raw cid of `bytes`.
	pub fn url(url: Url, bytes: &[u8]) -> Self {
		Self::Url {
			url,
			cid: Cid::raw(bytes),
		}
	}

	/// The digest this source had when the derivation read it.
	pub fn cid(&self) -> &Cid {
		match self {
			Self::File { cid, .. } | Self::Url { cid, .. } => cid,
			Self::Record(strong_ref) => &strong_ref.cid,
			Self::Value(value) => &value.cid,
		}
	}
}

/// A named value a derivation's declaration computes, and its digest: see
/// [`ProvenanceSource::Value`].
#[derive(Debug, Clone, PartialEq, Eq, Reflect)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub struct ProvenanceValue {
	/// What the value is, unique within its declaration, ie a route path.
	pub name: SmolStr,
	/// The content id of the value's bytes.
	pub cid: Cid,
}

impl ProvenanceValue {
	/// The value `name`, its digest the raw cid of `bytes`.
	pub fn new(name: impl Into<SmolStr>, bytes: &[u8]) -> Self {
		Self {
			name: name.into(),
			cid: Cid::raw(bytes),
		}
	}
}

impl core::fmt::Display for ProvenanceSource {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Self::File { path, .. } => write!(f, "file `{path}`"),
			Self::Record(strong_ref) => {
				write!(f, "record `{}`", strong_ref.uri)
			}
			Self::Url { url, .. } => write!(f, "url `{url}`"),
			Self::Value(value) => write!(f, "value `{}`", value.name),
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[crate::test]
	fn expires_after_its_ttl() {
		let provenance = Provenance {
			created: Timestamp::from_secs(100),
			sources: default(),
			ttl: Some(Duration::from_secs(10)),
		};
		provenance.expired(Timestamp::from_secs(109)).xpect_false();
		provenance.expired(Timestamp::from_secs(110)).xpect_true();
		// no ttl holds for ever
		provenance
			.with_ttl(None)
			.expired(Timestamp::from_secs(i64::MAX / 1_000))
			.xpect_false();
	}

	#[cfg(feature = "json")]
	#[crate::test]
	fn created_reads_as_iso8601() {
		let provenance = Provenance {
			created: Timestamp::from_secs(0),
			sources: vec![ProvenanceSource::file(
				fwd_path!("logo.png"),
				b"logo",
			)],
			ttl: None,
		};
		let json = MediaType::Json.serialize(&provenance).unwrap();
		str::from_utf8(&json)
			.unwrap()
			.xpect_contains("\"created\":\"1970-01-01T00:00:00.000Z\"");
		MediaType::Json
			.deserialize::<Provenance>(&json)
			.unwrap()
			.xpect_eq(provenance);
	}
}
