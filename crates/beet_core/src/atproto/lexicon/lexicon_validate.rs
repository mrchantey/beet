//! A value checked against the lexicon a [`LexiconSet`] declares for it.
use crate::prelude::*;

impl LexiconSet {
	/// Check `value`, in the protocol's json form (a blob `$type: blob`, a
	/// float [`AtprotoValue::FLOAT`]), against the def `nsid` names, a record
	/// collection's body included: the rules a PDS and a stranger's reader
	/// apply, each property's schema, required and nullable, every format and
	/// every reference resolved. A known value is never a restriction and an
	/// object keeps any key it does not declare.
	///
	/// # Errors
	/// Errors naming the path to the first value its schema refuses.
	pub fn validate(&self, nsid: &str, value: &Value) -> Result {
		self.validate_ref(nsid, value, &mut vec![SmolStr::from(nsid)])
	}

	/// Check `value` against the def `nsid` names, at `path`.
	fn validate_ref(
		&self,
		nsid: &str,
		value: &Value,
		path: &mut Vec<SmolStr>,
	) -> Result {
		if nsid == StrongRef::DEF.as_str() {
			let mut strong_ref = LexiconSet::default();
			strong_ref.insert_value_schema(
				&StrongRef::DEF,
				&StrongRef::wire_schema(),
			)?;
			return strong_ref.validate_ref(nsid, value, path);
		}
		let schema = self.def(nsid).ok_or_else(|| {
			bevyhow!("{}: `{nsid}` names no def", Self::location(path))
		})?;
		self.validate_schema(schema, value, path)
	}

	fn validate_schema(
		&self,
		schema: &LexiconSchema,
		value: &Value,
		path: &mut Vec<SmolStr>,
	) -> Result {
		let refuse = |path: &Vec<SmolStr>, expected: &str| -> Result {
			bevybail!(
				"{}: expected {expected}, found {}",
				Self::location(path),
				value.kind()
			)
		};
		match (schema, value) {
			(LexiconSchema::Record { record, .. }, _) => {
				self.validate_schema(record, value, path)
			}
			(LexiconSchema::Object(object), Value::Map(map)) => {
				self.validate_object(object, map, path)
			}
			(LexiconSchema::Object(_), _) => refuse(path, "an object"),
			(LexiconSchema::Null, Value::Null) => Ok(()),
			(LexiconSchema::Null, _) => refuse(path, "null"),
			(LexiconSchema::Boolean, Value::Bool(_)) => Ok(()),
			(LexiconSchema::Boolean, _) => refuse(path, "a boolean"),
			(LexiconSchema::Integer { minimum, maximum }, value) => {
				let Some(number) = Self::integer(value) else {
					return refuse(path, "an integer");
				};
				if minimum.is_some_and(|minimum| number < minimum as i128)
					|| maximum.is_some_and(|maximum| number > maximum as i128)
				{
					bevybail!(
						"{}: {number} is outside {minimum:?} to {maximum:?}",
						Self::location(path)
					);
				}
				Ok(())
			}
			(LexiconSchema::String { format, .. }, Value::Str(text)) => {
				match format.as_deref().and_then(StringFormat::from_name) {
					Some(format) => format.check(text).map_err(|err| {
						bevyhow!(
							"{}: `{text}` is no `{format}`: {err}",
							Self::location(path)
						)
					}),
					None => Ok(()),
				}
			}
			(LexiconSchema::String { .. }, _) => refuse(path, "a string"),
			(LexiconSchema::Bytes, Value::Map(map))
				if map.contains("$bytes") =>
			{
				Ok(())
			}
			(LexiconSchema::Bytes, _) => refuse(path, "`$bytes`"),
			(LexiconSchema::CidLink, Value::Map(map)) => {
				Self::link(map, path).map(|_| ())
			}
			(LexiconSchema::CidLink, _) => refuse(path, "a `$link`"),
			(LexiconSchema::Blob, Value::Map(map)) => {
				Self::validate_blob(map, path)
			}
			(LexiconSchema::Blob, _) => refuse(path, "a blob"),
			(LexiconSchema::Array { items }, Value::List(list)) => {
				for (index, item) in list.iter().enumerate() {
					path.push(index.to_string().into());
					self.validate_schema(items, item, path)?;
					path.pop();
				}
				Ok(())
			}
			(LexiconSchema::Array { .. }, _) => refuse(path, "an array"),
			(LexiconSchema::Ref { r#ref }, value) => {
				self.validate_ref(r#ref, value, path)
			}
			(LexiconSchema::Union { refs, closed }, Value::Map(map)) => {
				let Some(member) = map
					.get("$type")
					.ok()
					.and_then(|member| member.as_str().ok())
				else {
					return refuse(path, "a union member naming its `$type`");
				};
				if refs.iter().any(|known| known.as_str() == member) {
					self.validate_ref(member, value, path)
				} else if *closed {
					bevybail!(
						"{}: `{member}` is no member of the closed union",
						Self::location(path)
					)
				} else {
					Ok(())
				}
			}
			(LexiconSchema::Union { .. }, _) => refuse(path, "a union member"),
			(LexiconSchema::Unknown { .. }, Value::Map(_)) => Ok(()),
			(LexiconSchema::Unknown { .. }, _) => refuse(path, "an object"),
			(LexiconSchema::Space { .. } | LexiconSchema::Token { .. }, _) => {
				bevybail!(
					"{}: a `{}` describes no value",
					Self::location(path),
					schema.kind()
				)
			}
		}
	}

	/// Each required property present and not null unless nullable, and each
	/// declared one present checked.
	fn validate_object(
		&self,
		object: &LexiconObject,
		map: &Map,
		path: &mut Vec<SmolStr>,
	) -> Result {
		if let Some(missing) =
			object.required.iter().find(|key| !map.contains(key))
		{
			bevybail!(
				"{}: missing the required `{missing}`",
				Self::location(path)
			);
		}
		for (key, schema) in &object.properties {
			let Ok(value) = map.get(key.as_str()) else {
				continue;
			};
			path.push(key.clone());
			if *value == Value::Null {
				if !object.nullable.contains(key) {
					bevybail!(
						"{}: null, which is not nullable",
						Self::location(path)
					);
				}
			} else {
				self.validate_schema(schema, value, path)?;
			}
			path.pop();
		}
		Ok(())
	}

	/// A blob's `$type`, its `ref` a `$link` and its media type and size.
	fn validate_blob(map: &Map, path: &mut Vec<SmolStr>) -> Result {
		if map.get("$type").ok().and_then(|kind| kind.as_str().ok())
			!= Some(BlobRef::TYPE)
		{
			bevybail!("{}: a blob writes `$type: blob`", Self::location(path));
		}
		match map.get("ref") {
			Ok(Value::Map(link)) => {
				Self::link(link, path)?;
			}
			_ => bevybail!(
				"{}: a blob's `ref` is a `$link`",
				Self::location(path)
			),
		}
		if map
			.get("mimeType")
			.ok()
			.and_then(|kind| kind.as_str().ok())
			.is_none()
			|| map.get("size").ok().and_then(Self::integer).is_none()
		{
			bevybail!(
				"{}: a blob carries its `mimeType` and `size`",
				Self::location(path)
			);
		}
		Ok(())
	}

	/// The cid a `$link` object holds.
	fn link(map: &Map, path: &[SmolStr]) -> Result<Cid> {
		map.get("$link")
			.ok()
			.and_then(|link| link.as_str().ok())
			.ok_or_else(|| bevyhow!("{}: no `$link`", Self::location(path)))
			.and_then(Cid::parse)
	}

	/// An integer of either storage form, wide enough for both.
	fn integer(value: &Value) -> Option<i128> {
		match value {
			Value::Int(number) => Some(*number as i128),
			Value::Uint(number) => Some(*number as i128),
			_ => None,
		}
	}

	/// Where a refusal is, ie `at org.beet.package / org.beet.core#rootFolder`.
	fn location(path: &[SmolStr]) -> String {
		format!("at {}", path.join(" / "))
	}
}
