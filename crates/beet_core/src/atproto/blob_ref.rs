use crate::prelude::*;

/// The protocol's blob reference as it appears inside a record, written
/// `$type: "blob"`, the one `$type` the PDS itself reads.
///
/// A bare [`Cid`] in a record is NOT a reference: the PDS retains a blob only
/// while a current record holds one of these, so the reference is the
/// retention.
///
/// ```json
/// {"$type":"blob","ref":{"$link":"bafkrei.."},"mimeType":"image/png","size":1234}
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash, Reflect, LexiconDef)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(
	feature = "serde",
	serde(try_from = "BlobRefWire", into = "BlobRefWire")
)]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
#[reflect(LexiconDef, @ValueSchema::reference(BlobRef::DEF))]
pub struct BlobRef {
	/// The blob's content id, under the raw codec.
	pub cid: Cid,
	/// The media type it was uploaded as.
	pub mime_type: MediaType,
	/// Its length in bytes.
	pub size: u64,
}

impl BlobRef {
	/// The `$type` a blob reference is written with.
	pub const TYPE: &'static str = "blob";
	/// How many leading bytes [`stored_type`](Self::stored_type) reads.
	pub const SNIFFED: usize = 4;

	/// The wire form a [`BlobRef`] field is described by, registered under
	/// its NSID by every [`SchemaRegistry`]: a lexicon names it `blob`.
	pub fn wire_schema() -> ValueSchema {
		ValueSchema::Struct(StructSchema {
			name: Some("BlobRef".into()),
			description: None,
			allow_additional: false,
			fields: vec![
				NamedFieldSchema::new("$type", ValueSchema::String(default())),
				NamedFieldSchema::new(
					"ref",
					ValueSchema::Struct(StructSchema {
						name: None,
						description: None,
						allow_additional: false,
						fields: vec![NamedFieldSchema::new(
							"$link",
							ValueSchema::string_format(StringFormat::Cid),
						)],
					}),
				),
				NamedFieldSchema::new(
					"mimeType",
					ValueSchema::String(default()),
				),
				NamedFieldSchema::new("size", ValueSchema::U64(default())),
			],
		})
	}

	/// The reference `uploadBlob` would answer for `bytes` uploaded as
	/// `mime_type`, computed locally, so a file compares against a record's
	/// blob without an upload. Its type is the one a PDS stores
	/// ([`stored_type`](Self::stored_type)), which a record referencing the
	/// blob must name.
	///
	/// A file too large to hold is named by [`BlobHasher`], as it passes.
	pub fn of(bytes: &[u8], mime_type: MediaType) -> Self {
		BlobHasher::default().with(bytes).blob_ref(mime_type)
	}

	/// The type a PDS stores `bytes` under when uploaded as `declared`: the
	/// name its sniffer gives the content where that differs from beet's
	/// (an icon) or no extension carries it (an executable), else
	/// `declared`. A PDS refuses a record whose blob names another type
	/// (`InvalidMimeType`). The first [`SNIFFED`](Self::SNIFFED) bytes decide
	/// it.
	pub fn stored_type(bytes: &[u8], declared: MediaType) -> MediaType {
		let sniffed = match bytes {
			[0x7F, b'E', b'L', b'F', ..] => "application/x-elf",
			[0xCF, 0xFA, 0xED, 0xFE, ..]
			| [0xCE, 0xFA, 0xED, 0xFE, ..]
			| [0xCA, 0xFE, 0xBA, 0xBE, ..] => "application/x-mach-binary",
			[b'M', b'Z', ..] => "application/x-msdownload",
			[0x00, 0x00, 0x01, 0x00, ..] => "image/x-icon",
			_ => return declared,
		};
		MediaType::Other(sniffed.into())
	}
}

#[cfg(feature = "serde")]
impl BlobRef {
	/// Every reference `value` holds in its wire form, anywhere in it, each
	/// blob once in the order first met.
	pub fn all_in(value: &Value) -> Vec<Self> {
		let mut found = Vec::new();
		Self::collect(value, &mut found);
		found
	}

	fn collect(value: &Value, found: &mut Vec<Self>) {
		match value {
			Value::Map(map) => {
				if map.get("$type").ok().and_then(|ty| ty.as_str().ok())
					== Some(Self::TYPE)
					&& let Ok(blob) = value.clone().into_serde::<Self>()
					&& !found.iter().any(|seen| seen.cid == blob.cid)
				{
					found.push(blob);
				}
				for (_, child) in map {
					Self::collect(child, found);
				}
			}
			Value::List(items) => {
				for item in items {
					Self::collect(item, found);
				}
			}
			_ => {}
		}
	}
}

/// The wire form: the cid nested as a `$link`, the media type as its string.
#[cfg(feature = "serde")]
#[derive(Serialize, Deserialize)]
struct BlobRefWire {
	#[serde(rename = "$type")]
	r#type: SmolStr,
	r#ref: Link,
	#[serde(rename = "mimeType")]
	mime_type: SmolStr,
	size: u64,
}

/// A DAG-CBOR link in its json form.
#[cfg(feature = "serde")]
#[derive(Serialize, Deserialize)]
struct Link {
	#[serde(rename = "$link")]
	link: Cid,
}

#[cfg(feature = "serde")]
impl TryFrom<BlobRefWire> for BlobRef {
	type Error = BevyError;
	fn try_from(wire: BlobRefWire) -> Result<Self> {
		if wire.r#type != Self::TYPE {
			bevybail!(
				"expected a `$type: \"blob\"` reference, found `{}`",
				wire.r#type
			);
		}
		Self {
			cid: wire.r#ref.link,
			mime_type: MediaType::from_content_type(&wire.mime_type),
			size: wire.size,
		}
		.xok()
	}
}

#[cfg(feature = "serde")]
impl From<BlobRef> for BlobRefWire {
	fn from(blob: BlobRef) -> Self {
		Self {
			r#type: SmolStr::new_static(BlobRef::TYPE),
			r#ref: Link { link: blob.cid },
			mime_type: SmolStr::new(blob.mime_type.as_str()),
			size: blob.size,
		}
	}
}

#[cfg(all(test, feature = "json"))]
mod test {
	use crate::prelude::*;

	#[crate::test]
	fn round_trips_the_wire_form() {
		let json = r#"{"$type":"blob","ref":{"$link":"bafkreievhbcfvoqgwlttfzvismqchhb3hphb6dss7lsbtqvv42x7cipzxe"},"mimeType":"image/jpeg","size":10012}"#;
		let blob = MediaType::Json
			.deserialize::<BlobRef>(json.as_bytes())
			.unwrap();
		blob.mime_type.xpect_eq(MediaType::Jpeg);
		blob.size.xpect_eq(10012);
		MediaBytes::serialize(MediaType::Json, &blob)
			.unwrap()
			.as_utf8()
			.unwrap()
			.xpect_eq(json);
	}

	/// An executable and an icon are named as a PDS stores them, whatever
	/// they were uploaded as, and any other content keeps its declared type.
	#[crate::test]
	fn names_the_type_a_pds_stores() {
		BlobRef::of(b"\x7FELF\x02\x01", MediaType::Bytes)
			.mime_type
			.xpect_eq(MediaType::Other("application/x-elf".into()));
		BlobRef::of(&[0xCF, 0xFA, 0xED, 0xFE, 0x0C], MediaType::Bytes)
			.mime_type
			.xpect_eq(MediaType::Other("application/x-mach-binary".into()));
		BlobRef::of(b"MZ\x90\0", MediaType::Bytes)
			.mime_type
			.xpect_eq(MediaType::Other("application/x-msdownload".into()));
		BlobRef::of(&[0, 0, 1, 0, 1, 0], MediaType::Ico)
			.mime_type
			.xpect_eq(MediaType::Other("image/x-icon".into()));
		BlobRef::of(b"<svg/>", MediaType::Svg)
			.mime_type
			.xpect_eq(MediaType::Svg);
	}

	#[crate::test]
	fn computes_a_local_reference() {
		BlobRef::of(b"hello world", MediaType::Text)
			.cid
			.as_str()
			.xpect_eq(
				"bafkreifzjut3te2nhyekklss27nh3k72ysco7y32koao5eei66wof36n5e",
			);
	}
}
