//! [`StoreBatch`]: several objects written in one request, the body of a
//! directory `PUT` on the store protocol.
use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;

/// Several objects of one directory, keyed by their path relative to it: the
/// body a directory `PUT` on the store protocol carries (`ServeBlobs` with
/// `write`, read through [`HttpStore`]), and what
/// [`BlobProvider::insert_many`] writes.
///
/// Its format is the request's content type, chosen at the edge: postcard
/// between beet runtimes, json for a body read by eye, each object's bytes
/// `{"$bytes": "<base64>"}` as atproto's data model spells them, and a
/// multipart body for a browser's form, each part's filename its path.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// let batch = StoreBatch::default()
/// 	.with(fwd_path!("docs/a.md"), "# a")
/// 	.with(fwd_path!("b.txt"), "b");
/// let json = batch.encode(MediaType::Json).unwrap();
/// json.as_utf8().unwrap().xpect_contains("\"$bytes\":\"IyBh\"");
/// StoreBatch::decode(&json.media_type().to_string(), json.bytes())
/// 	.unwrap()
/// 	.xpect_eq(batch);
/// ```
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct StoreBatch(Vec<(FwdPath, Bytes)>);

impl StoreBatch {
	/// The query flag marking a request as a directory's rather than one
	/// object's, `PUT /package/docs?dir` writing a batch beneath `docs` and
	/// `DELETE /package/docs?dir` removing everything there.
	pub const DIR_PARAM: &'static str = "dir";

	/// A batch of `entries`.
	pub fn new(entries: Vec<(FwdPath, Bytes)>) -> Self { Self(entries) }

	/// This batch with `body` at `path`.
	pub fn with(mut self, path: FwdPath, body: impl Into<Bytes>) -> Self {
		self.0.push((path, body.into()));
		self
	}

	/// The objects, in order.
	pub fn entries(&self) -> &[(FwdPath, Bytes)] { &self.0 }

	/// The objects, owned.
	pub fn into_entries(self) -> Vec<(FwdPath, Bytes)> { self.0 }

	/// The batch as a body of `media_type`: postcard, json, or a multipart
	/// one ([`MediaType::MultipartMixed`]), whose content type names its
	/// boundary.
	///
	/// ## Errors
	/// Errors on a media type that is none of the three.
	pub fn encode(&self, media_type: MediaType) -> Result<MediaBody> {
		match media_type {
			MediaType::MultipartMixed | MediaType::FormData => {
				let multipart = self.0.iter().fold(
					Multipart::default(),
					|multipart, (path, body)| {
						multipart.with_part(
							MultipartPart::new(MediaBytes::new(
								MediaType::from_path(path.as_str()),
								body.clone(),
							))
							.with_filename(path.as_str()),
						)
					},
				);
				let (content_type, body) = match media_type {
					MediaType::FormData => multipart.encode_form(),
					_ => multipart.encode(),
				};
				MediaBody::new(content_type, body).xok()
			}
			MediaType::Json | MediaType::Postcard => MediaBody::new(
				media_type.to_string(),
				media_type.serialize(self)?,
			)
			.xok(),
			other => bevybail!(
				"a directory body is postcard, json or multipart, not `{other}`"
			),
		}
	}

	/// The batch a body of `content_type` holds, the raw header so a
	/// multipart body's boundary is read.
	///
	/// ## Errors
	/// Errors on a body that does not parse as its content type, a part with
	/// no filename, or a path climbing out of the directory.
	pub fn decode(content_type: &str, body: &[u8]) -> Result<Self> {
		match MediaType::from_content_type(content_type) {
			MediaType::MultipartMixed | MediaType::FormData => {
				Multipart::parse(content_type, body)?
					.into_parts()
					.into_iter()
					.map(|part| {
						let path = part.filename().ok_or_else(|| {
							bevyhow!(
								"a part of a directory body has no filename"
							)
						})?;
						(FwdPath::new(path)?, part.media().bytes().clone())
							.xok()
					})
					.collect::<Result<Vec<_>>>()?
					.xmap(Self)
					.xok()
			}
			media_type => media_type.deserialize(body),
		}
	}
}

/// A body and the content type naming it, which a multipart body's boundary
/// rides in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaBody {
	/// The `Content-Type` header.
	pub content_type: String,
	/// The bytes.
	pub body: Vec<u8>,
}

impl MediaBody {
	/// `body` of `content_type`.
	pub fn new(content_type: impl Into<String>, body: Vec<u8>) -> Self {
		Self {
			content_type: content_type.into(),
			body,
		}
	}

	/// The media type the content type names, its parameters dropped.
	pub fn media_type(&self) -> MediaType {
		MediaType::from_content_type(&self.content_type)
	}

	/// The body as text.
	///
	/// ## Errors
	/// Errors when the body is not utf-8.
	pub fn as_utf8(&self) -> Result<&str> {
		core::str::from_utf8(&self.body)?.xok()
	}

	/// The bytes.
	pub fn bytes(&self) -> &[u8] { &self.body }
}

/// An object's bytes, a byte string to a binary format and `{"$bytes":
/// "<base64>"}` to a human readable one.
struct BatchBytes<'a>(&'a [u8]);

impl serde::Serialize for BatchBytes<'_> {
	fn serialize<S: serde::Serializer>(
		&self,
		serializer: S,
	) -> core::result::Result<S::Ok, S::Error> {
		use base64::Engine;
		use serde::ser::SerializeMap;
		if !serializer.is_human_readable() {
			return serializer.serialize_bytes(self.0);
		}
		let mut map = serializer.serialize_map(Some(1))?;
		map.serialize_entry(
			"$bytes",
			&base64::engine::general_purpose::STANDARD.encode(self.0),
		)?;
		map.end()
	}
}

impl serde::Serialize for StoreBatch {
	fn serialize<S: serde::Serializer>(
		&self,
		serializer: S,
	) -> core::result::Result<S::Ok, S::Error> {
		use serde::ser::SerializeMap;
		let mut map = serializer.serialize_map(Some(self.0.len()))?;
		for (path, body) in &self.0 {
			map.serialize_entry(path.as_str(), &BatchBytes(body))?;
		}
		map.end()
	}
}

/// An object's bytes read back from either form [`BatchBytes`] writes.
struct OwnedBatchBytes(Vec<u8>);

impl<'de> serde::Deserialize<'de> for OwnedBatchBytes {
	fn deserialize<D: serde::Deserializer<'de>>(
		deserializer: D,
	) -> core::result::Result<Self, D::Error> {
		struct Visitor;
		impl<'de> serde::de::Visitor<'de> for Visitor {
			type Value = OwnedBatchBytes;
			fn expecting(
				&self,
				formatter: &mut core::fmt::Formatter,
			) -> core::fmt::Result {
				formatter.write_str("bytes, or {\"$bytes\": \"<base64>\"}")
			}
			fn visit_bytes<E: serde::de::Error>(
				self,
				bytes: &[u8],
			) -> core::result::Result<Self::Value, E> {
				Ok(OwnedBatchBytes(bytes.to_vec()))
			}
			fn visit_byte_buf<E: serde::de::Error>(
				self,
				bytes: Vec<u8>,
			) -> core::result::Result<Self::Value, E> {
				Ok(OwnedBatchBytes(bytes))
			}
			fn visit_map<A: serde::de::MapAccess<'de>>(
				self,
				mut map: A,
			) -> core::result::Result<Self::Value, A::Error> {
				use base64::Engine;
				let (key, encoded) = map
					.next_entry::<SmolStr, SmolStr>()?
					.ok_or_else(|| serde::de::Error::missing_field("$bytes"))?;
				if key != "$bytes" {
					return Err(serde::de::Error::unknown_field(&key, &[
						"$bytes",
					]));
				}
				base64::engine::general_purpose::STANDARD
					.decode(encoded.as_bytes())
					.map(OwnedBatchBytes)
					.map_err(serde::de::Error::custom)
			}
		}
		match deserializer.is_human_readable() {
			true => deserializer.deserialize_map(Visitor),
			false => deserializer.deserialize_bytes(Visitor),
		}
	}
}

impl<'de> serde::Deserialize<'de> for StoreBatch {
	fn deserialize<D: serde::Deserializer<'de>>(
		deserializer: D,
	) -> core::result::Result<Self, D::Error> {
		struct Visitor;
		impl<'de> serde::de::Visitor<'de> for Visitor {
			type Value = StoreBatch;
			fn expecting(
				&self,
				formatter: &mut core::fmt::Formatter,
			) -> core::fmt::Result {
				formatter.write_str("a map of relative paths to bytes")
			}
			fn visit_map<A: serde::de::MapAccess<'de>>(
				self,
				mut map: A,
			) -> core::result::Result<Self::Value, A::Error> {
				let mut entries = Vec::new();
				while let Some((path, body)) =
					map.next_entry::<SmolStr, OwnedBatchBytes>()?
				{
					let path = FwdPath::new(path.as_str())
						.map_err(serde::de::Error::custom)?;
					entries.push((path, Bytes::from(body.0)));
				}
				Ok(StoreBatch(entries))
			}
		}
		deserializer.deserialize_map(Visitor)
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	fn batch() -> StoreBatch {
		StoreBatch::default()
			.with(fwd_path!("docs/a.md"), "# a")
			.with(fwd_path!("img.bin"), vec![0u8, 255, 7])
	}

	/// Every format reads back the batch it wrote.
	#[beet_core::test]
	fn round_trips_each_format() {
		for media_type in [
			MediaType::Json,
			#[cfg(feature = "postcard")]
			MediaType::Postcard,
			MediaType::MultipartMixed,
			MediaType::FormData,
		] {
			let body = batch().encode(media_type.clone()).unwrap();
			StoreBatch::decode(&body.content_type, body.bytes())
				.unwrap()
				.xpect_eq(batch());
		}
	}

	/// A path climbing out of the directory is refused as it is read.
	#[beet_core::test]
	fn refuses_a_path_climbing_out() {
		StoreBatch::decode(
			"application/json",
			br#"{"../a": {"$bytes": "YQ=="}}"#,
		)
		.unwrap_err();
	}
}
