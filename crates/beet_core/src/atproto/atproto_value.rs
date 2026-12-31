use crate::prelude::*;
use base64::Engine;

/// A [`Value`] in the protocol's data model: json's shape with two additions
/// and two omissions, sealed so it can only hold what a repo accepts, which is
/// what lets every consumer (the DAG-CBOR encoder, a cid) be infallible.
///
/// Bytes are `{"$bytes": "<base64>"}`, a link is `{"$link": "<cid>"}`,
/// integers are signed 64 bit, and there are no floats at all, since a float
/// has no canonical encoding to hash. A beet component holds floats freely, so a float crosses into the
/// data model as a self-describing object:
///
/// ```json
/// {"$type": "org.beet.core#float", "value": "0.5"}
/// ```
///
/// `value` is the shortest decimal that reads back to the same `f64`, so the
/// encoding is exact (NaN, the infinities and `-0` included), deterministic (a
/// record's cid does not move between writes) and legible to a reader that
/// knows nothing of beet, which is why it is a string rather than the float's
/// eight bytes. The `$type` makes it a value any reader resolves against
/// beet's lexicon, the protocol's own way for a value to say what it is, so it
/// survives a store or a stranger's tool that keeps what it does not know.
///
/// Two ways in, both through the one validator, and one way out:
/// - [`TryFrom<Value>`]: a beet value encoded, every float a
///   [`FLOAT`](Self::FLOAT) object and every byte string `$bytes`, refused
///   when it still breaks a rule (an integer past `i64`, a `$link` that is not
///   a cid);
/// - [`from_wire`](Self::from_wire): a value read off the network, already in
///   the data model, refused when it is not;
/// - [`decode`](Self::decode) (and [`From<AtprotoValue>`] for [`Value`]): back
///   to a beet value, infallible because construction refused anything it
///   could not decode.
///
/// [`Deref`] reads the data model form itself, what a package stores and a cid
/// hashes; there is no mutable access, which is what keeps it valid.
///
/// ```
/// # use beet_core::prelude::*;
/// let value = value!({ "scale": 0.5, "name": "cube" });
/// let record = AtprotoValue::try_from(value.clone()).unwrap();
/// record
/// 	.as_map()
/// 	.unwrap()
/// 	.get("scale")
/// 	.unwrap()
/// 	.as_map()
/// 	.unwrap()
/// 	.contains("$type")
/// 	.xpect_true();
/// record.decode().xpect_eq(value);
/// ```
#[derive(Debug, Default, Clone, PartialEq, Deref)]
pub struct AtprotoValue(Value);

impl AtprotoValue {
	/// The def a float crosses into the data model as.
	pub const FLOAT: DefId = def_id!("org.beet.core#float");

	/// A value read off the network, already in the data model, refused when
	/// it breaks a rule: a float or a raw byte string anywhere (no wire form
	/// carries either), an integer past `i64`, a `$link` that is not a cid,
	/// `$bytes` that are not base64, or a [`FLOAT`](Self::FLOAT) object that
	/// does not hold a float.
	pub fn from_wire(value: Value) -> Result<Self> {
		Self::validate(&value)?;
		Self(value).xok()
	}

	/// A serializable type in the data model.
	#[cfg(feature = "serde")]
	pub fn from_serde<T: Serialize>(value: &T) -> Result<Self> {
		Value::from_serde(value)?.try_into()
	}

	/// The data model form read as a `T`, its floats and bytes decoded first.
	#[cfg(feature = "serde")]
	pub fn into_serde<T: DeserializeOwned>(self) -> Result<T> {
		self.decode().into_serde()
	}

	/// A value read off the network as json text.
	pub fn parse_json(text: &str) -> Result<Self> {
		Value::parse_json(text)?.xmap(Self::from_wire)
	}

	/// The data model form as json text, exactly what a package stores.
	pub fn to_json_string(&self) -> String { self.0.to_json_string() }

	/// The data model form itself, what a package stores and a cid hashes, its
	/// floats still [`FLOAT`](Self::FLOAT) objects: the counterpart of
	/// [`from_wire`](Self::from_wire).
	pub fn into_wire(self) -> Value { self.0 }

	/// Back to a beet value: every [`FLOAT`](Self::FLOAT) object a float and
	/// every `$bytes` a byte string again.
	pub fn decode(self) -> Value {
		let mut value = self.0;
		Self::decode_value(&mut value);
		value
	}

	/// A record in `collection` holding `components`, in the data model since
	/// each of them is and its `$type` makes it no float, bytes or link.
	pub(super) fn of_components(
		collection: &Nsid,
		components: impl IntoIterator<Item = (DefId, Self)>,
	) -> Self {
		core::iter::once((
			SmolStr::from("$type"),
			Value::Str(collection.as_str().into()),
		))
		.chain(
			components
				.into_iter()
				.map(|(def, value)| (def.as_str().into(), value.0)),
		)
		.collect::<Map>()
		.xmap(Value::Map)
		.xmap(Self)
	}

	/// The members of an object, each in the data model since the whole is.
	///
	/// ## Errors
	/// Errors where it is no object.
	pub fn into_members(self) -> Result<impl Iterator<Item = (SmolStr, Self)>> {
		match self.0 {
			Value::Map(map) => map
				.0
				.into_iter()
				.map(|(key, value)| (key, Self(value)))
				.xok(),
			other => bevybail!("expected an object, found {}", other.kind()),
		}
	}

	/// This value as the body of a record in `collection`: an object, its
	/// `$type` written as the collection when absent. A body that is not an
	/// object, or names another collection, is refused.
	pub fn into_record(self, collection: &Nsid) -> Result<Self> {
		let Value::Map(mut map) = self.0 else {
			bevybail!(
				"a `{collection}` record must be an object, found {}",
				self.0.kind()
			);
		};
		match map.get("$type").ok() {
			None => {
				map.insert("$type", collection.as_str());
			}
			Some(Value::Str(r#type))
				if r#type.as_str() == collection.as_str() => {}
			Some(other) => bevybail!(
				"a record written to `{collection}` declares `$type: {other}`"
			),
		}
		Self(Value::Map(map)).xok()
	}

	/// Every blob this value references, anywhere in it, each once in the
	/// order first met. A PDS retains a blob by structure, so a reference
	/// nested in any field counts, and this is the set a writer uploads before
	/// the record that holds it.
	#[cfg(feature = "serde")]
	pub fn blob_refs(&self) -> Vec<BlobRef> { BlobRef::all_in(&self.0) }

	/// Write every float and byte string as its object, in place: few values
	/// hold either, and a map rebuilt hashes every key again.
	fn encode(value: &mut Value) {
		match value {
			Value::Float(float) => {
				*value = value!({
					"$type": (Self::FLOAT.as_str()),
					"value": (float.to_string())
				});
			}
			Value::Bytes(bytes) => {
				*value = value!({
					"$bytes": (base64::engine::general_purpose::STANDARD_NO_PAD
						.encode(bytes))
				});
			}
			Value::List(items) => {
				for item in items {
					Self::encode(item);
				}
			}
			Value::Map(map) => {
				for value in map.0.values_mut() {
					Self::encode(value);
				}
			}
			_ => {}
		}
	}

	/// Read every float and byte string back from its object, in place.
	fn decode_value(value: &mut Value) {
		match value {
			Value::List(items) => {
				for item in items {
					Self::decode_value(item);
				}
			}
			Value::Map(map) => {
				if let Some(float) = Self::as_float(map) {
					*value = Value::Float(float);
				} else if let Some(bytes) = Self::as_bytes(map) {
					*value = Value::Bytes(bytes);
				} else {
					for value in map.0.values_mut() {
						Self::decode_value(value);
					}
				}
			}
			_ => {}
		}
	}

	/// Refuse anything [`decode`](Self::decode) could not read back, naming
	/// what was found.
	fn validate(value: &Value) -> Result {
		match value {
			Value::Float(float) => bevybail!(
				"`{float}` is not in the atproto data model, which has no \
				 floats: a float is written as an `{}` object",
				Self::FLOAT
			),
			Value::Bytes(_) => bevybail!(
				"raw bytes are not in the atproto data model: bytes are \
				 written `{{\"$bytes\": \"<base64>\"}}`"
			),
			Value::Uint(uint) if *uint > i64::MAX as u64 => bevybail!(
				"`{uint}` is past the atproto data model's signed 64 bit \
				 integers: write it as a string"
			),
			Value::List(items) => {
				for item in items {
					Self::validate(item)?;
				}
			}
			Value::Map(map) => {
				if Self::is_float(map) && Self::as_float(map).is_none() {
					bevybail!(
						"an `{}` must hold one `value` string reading as a float, \
						 found {map}",
						Self::FLOAT
					);
				}
				let is_bytes = map.contains("$bytes") && map.len() == 1;
				if is_bytes && Self::as_bytes(map).is_none() {
					bevybail!("`$bytes` must be base64, found {map}");
				}
				if map.len() == 1
					&& let Some(link) = map.0.get("$link")
				{
					let Ok(link) = link.as_str() else {
						bevybail!("`$link` must be a cid string, found {link}");
					};
					Cid::parse(link)?;
				}
				for (_, child) in map {
					Self::validate(child)?;
				}
			}
			_ => {}
		}
		Ok(())
	}

	/// Whether `map` declares itself a [`FLOAT`](Self::FLOAT) object.
	fn is_float(map: &Map) -> bool {
		// absent from nearly every map, so nothing that words an error
		matches!(
			map.0.get("$type"),
			Some(Value::Str(r#type)) if r#type.as_str() == Self::FLOAT.as_str()
		)
	}

	/// The float a [`FLOAT`](Self::FLOAT) object holds, `None` for any other
	/// map.
	fn as_float(map: &Map) -> Option<f64> {
		(map.len() == 2 && Self::is_float(map))
			.then(|| map.0.get("value")?.as_str().ok()?.parse::<f64>().ok())
			.flatten()
	}

	/// The bytes a `$bytes` object holds, `None` for any other map.
	pub fn as_bytes(map: &Map) -> Option<Vec<u8>> {
		if map.len() != 1 {
			return None;
		}
		match map.0.first()? {
			(key, Value::Str(base64)) if key.as_str() == "$bytes" => {
				base64::engine::general_purpose::STANDARD_NO_PAD
					.decode(base64.trim_end_matches('='))
					.ok()
			}
			_ => None,
		}
	}
}

impl TryFrom<Value> for AtprotoValue {
	type Error = BevyError;
	fn try_from(value: Value) -> Result<Self> {
		let mut value = value;
		Self::encode(&mut value);
		Self::from_wire(value)
	}
}

impl From<AtprotoValue> for Value {
	fn from(value: AtprotoValue) -> Self { value.decode() }
}

/// Serialized as the data model form itself.
#[cfg(feature = "serde")]
impl Serialize for AtprotoValue {
	fn serialize<S: serde::Serializer>(
		&self,
		serializer: S,
	) -> Result<S::Ok, S::Error> {
		self.0.serialize(serializer)
	}
}

/// Deserialized from either form through [`TryFrom<Value>`]: the data model
/// form reads as itself, since encoding it changes nothing, and a decoded
/// value (what [`into_serde`](AtprotoValue::into_serde) hands a `T`) is encoded
/// back. So an `AtprotoValue` reads back through `into_serde` and through
/// every [`MediaType`], [`MediaType::DagCbor`] included, which decodes before
/// it hands over. [`from_wire`](AtprotoValue::from_wire) is the strict reader,
/// for a value that must already be in the data model.
#[cfg(feature = "serde")]
impl<'de> Deserialize<'de> for AtprotoValue {
	fn deserialize<D: serde::Deserializer<'de>>(
		deserializer: D,
	) -> Result<Self, D::Error> {
		Self::try_from(Value::deserialize(deserializer)?)
			.map_err(serde::de::Error::custom)
	}
}

/// Serde for a field holding a plain [`Value`] that crosses a wire as its
/// [`AtprotoValue`], so its floats and bytes arrive as they left whatever the
/// format: `#[serde(with = "beet_core::prelude::atproto_value_serde")]`.
/// Reads either form, as an [`AtprotoValue`] does.
#[cfg(feature = "serde")]
pub mod atproto_value_serde {
	use super::*;
	use serde::Deserializer;
	use serde::Serializer;

	/// Writes `value` in the data model.
	pub fn serialize<S: Serializer>(
		value: &Value,
		serializer: S,
	) -> Result<S::Ok, S::Error> {
		AtprotoValue::try_from(value.clone())
			.map_err(serde::ser::Error::custom)?
			.serialize(serializer)
	}

	/// Reads a value in either form.
	pub fn deserialize<'de, D: Deserializer<'de>>(
		deserializer: D,
	) -> Result<Value, D::Error> {
		AtprotoValue::deserialize(deserializer).map(AtprotoValue::decode)
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// A record equals what a repo answers for it, though the repo reads a
	/// signed integer back unsigned.
	#[crate::test]
	fn a_record_equals_its_round_trip() {
		let record = AtprotoValue::try_from(value!({
			"signed": 3i64,
			"negative": (-3i64)
		}))
		.unwrap();
		AtprotoValue::parse_json(&record.to_json_string())
			.unwrap()
			.xpect_eq(record);
	}

	/// Every float survives exactly, the ones a decimal string most often
	/// loses included.
	#[crate::test]
	fn floats_round_trip_exactly() {
		for float in [
			0.1,
			-0.0,
			1e-300,
			f64::MAX,
			f64::MIN_POSITIVE,
			f64::INFINITY,
			f64::NEG_INFINITY,
		] {
			let Value::Float(back) =
				AtprotoValue::try_from(Value::Float(float))
					.unwrap()
					.decode()
			else {
				panic!("{float} did not decode to a float");
			};
			back.to_bits().xpect_eq(float.to_bits());
		}
		AtprotoValue::try_from(Value::Float(f64::NAN))
			.unwrap()
			.decode()
			.xmap(
				|value| matches!(value, Value::Float(float) if float.is_nan()),
			)
			.xpect_true();
	}

	/// The written form is the documented one, and reads back off the wire.
	#[crate::test]
	fn writes_the_documented_form() {
		let value = value!({ "x": 0.5, "b": (Value::Bytes(b"hi".to_vec())) });
		let record = AtprotoValue::try_from(value.clone()).unwrap();
		let json = record.to_json_string();
		json.as_str()
			.xpect_contains(
				r#""x":{"$type":"org.beet.core#float","value":"0.5"}"#,
			)
			.xpect_contains(r#""b":{"$bytes":"aGk"}"#);
		AtprotoValue::parse_json(&json)
			.unwrap()
			.decode()
			.xpect_eq(value);
	}

	/// What no repo accepts is refused off the wire, naming it.
	#[crate::test]
	fn refuses_what_the_wire_cannot_carry() {
		AtprotoValue::from_wire(value!({ "x": 0.5 }))
			.unwrap_err()
			.to_string()
			.xpect_contains("no floats");
		AtprotoValue::from_wire(value!({
			"x": { "$type": "org.beet.core#float", "value": "half" }
		}))
		.unwrap_err()
		.to_string()
		.xpect_contains("reading as a float");
		AtprotoValue::from_wire(value!({ "b": { "$bytes": "!!" } }))
			.unwrap_err()
			.to_string()
			.xpect_contains("base64");
		AtprotoValue::from_wire(value!({ "l": { "$link": "bafy" } }))
			.unwrap_err()
			.to_string()
			.xpect_contains("cid");
	}

	/// An encode refuses what no float or bytes rule can fix.
	#[crate::test]
	fn refuses_what_no_encoding_fixes() {
		AtprotoValue::try_from(value!({ "n": (u64::MAX) }))
			.unwrap_err()
			.to_string()
			.xpect_contains("signed 64 bit");
		AtprotoValue::try_from(value!({ "l": { "$link": "not a cid" } }))
			.unwrap_err()
			.to_string()
			.xpect_contains("cid");
		AtprotoValue::try_from(value!({ "n": (i64::MAX as u64) })).unwrap();
	}

	/// A blob nested anywhere is found, once.
	#[cfg(feature = "serde")]
	#[crate::test]
	fn finds_blob_refs() {
		let first = BlobRef::of(b"one", MediaType::Png);
		let second = BlobRef::of(b"two", MediaType::Jpeg);
		let blob = |blob: &BlobRef| Value::from_serde(blob).unwrap();
		AtprotoValue::try_from(value!({
			"cover": (blob(&first)),
			"pages": [{ "blocks": [{ "image": (blob(&second)) }, { "image": (blob(&first)) }] }]
		}))
		.unwrap()
		.blob_refs()
		.xpect_eq(vec![first, second]);
	}

	#[crate::test]
	fn types_a_record_body() {
		let collection = nsid!("com.example.note");
		AtprotoValue::try_from(value!({ "text": "hi" }))
			.unwrap()
			.into_record(&collection)
			.unwrap()
			.as_map()
			.unwrap()
			.get("$type")
			.unwrap()
			.clone()
			.xpect_eq(Value::from("com.example.note"));
		AtprotoValue::try_from(value!({ "$type": "com.example.other" }))
			.unwrap()
			.into_record(&collection)
			.unwrap_err()
			.to_string()
			.xpect_contains("declares `$type");
	}
}
