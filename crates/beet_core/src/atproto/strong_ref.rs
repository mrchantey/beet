use crate::prelude::*;

/// The protocol's strong reference, `com.atproto.repo.strongRef`: one exact
/// version of a record, where the [`AtUri`] alone names whatever sits at that
/// address now. Goes stale the moment the record is written again.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Reflect, LexiconDef)]
#[lexicon_def(nsid = "com.atproto.repo.strongRef")]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
#[reflect(LexiconDef, @ValueSchema::reference(StrongRef::NSID))]
pub struct StrongRef {
	/// The record's address.
	pub uri: AtUri,
	/// The record's content id at that version.
	pub cid: Cid,
}

impl StrongRef {
	/// The reference to `uri` at `cid`.
	pub fn new(uri: AtUri, cid: Cid) -> Self { Self { uri, cid } }

	/// The wire form a [`StrongRef`] field is described by, registered under
	/// its NSID by every [`SchemaRegistry`], the protocol's own def.
	pub fn wire_schema() -> ValueSchema {
		ValueSchema::Struct(StructSchema {
			name: Some("StrongRef".into()),
			description: None,
			allow_additional: false,
			fields: vec![
				NamedFieldSchema::new(
					"uri",
					ValueSchema::string_format(StringFormat::AtUri),
				),
				NamedFieldSchema::new(
					"cid",
					ValueSchema::string_format(StringFormat::Cid),
				),
			],
		})
	}
}

impl core::fmt::Display for StrongRef {
	fn fmt(&self, formatter: &mut core::fmt::Formatter) -> core::fmt::Result {
		write!(formatter, "{} ({})", self.uri, self.cid)
	}
}
