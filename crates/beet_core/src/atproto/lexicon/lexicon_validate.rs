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
		match (&schema.kind, value) {
			(LexiconKind::Record { record, .. }, _) => {
				self.validate_schema(record, value, path)
			}
			(LexiconKind::Object(object), Value::Map(map)) => {
				self.validate_object(object, map, path)
			}
			(LexiconKind::Object(_), _) => refuse(path, "an object"),
			(LexiconKind::Null, Value::Null) => Ok(()),
			(LexiconKind::Null, _) => refuse(path, "null"),
			(LexiconKind::Boolean { r#const, .. }, Value::Bool(value)) => {
				Self::validate_allowed(
					value,
					r#const.as_ref(),
					Default::default(),
					path,
				)
			}
			(LexiconKind::Boolean { .. }, _) => refuse(path, "a boolean"),
			(LexiconKind::Integer(integer), value) => {
				let Some(number) = Self::integer(value) else {
					return refuse(path, "an integer");
				};
				Self::validate_allowed(
					&number,
					integer.r#const.map(i128::from).as_ref(),
					&integer
						.r#enum
						.iter()
						.copied()
						.map(i128::from)
						.collect::<Vec<_>>(),
					path,
				)?;
				Self::validate_range(
					"",
					number,
					integer.minimum.map(i128::from),
					integer.maximum.map(i128::from),
					path,
				)
			}
			(LexiconKind::String(string), Value::Str(text)) => {
				Self::validate_string(string, text, path)
			}
			(LexiconKind::String(_), _) => refuse(path, "a string"),
			(
				LexiconKind::Bytes {
					min_length,
					max_length,
				},
				Value::Map(map),
			) if let Ok(Value::Str(base64)) = map.get("$bytes") => {
				// unpadded, every four characters hold three bytes
				let bytes = base64.trim_end_matches('=').len() * 3 / 4;
				Self::validate_length(
					bytes,
					"bytes",
					*min_length,
					*max_length,
					path,
				)
			}
			(LexiconKind::Bytes { .. }, _) => refuse(path, "`$bytes`"),
			(LexiconKind::CidLink, Value::Map(map)) => {
				Self::link(map, path).map(|_| ())
			}
			(LexiconKind::CidLink, _) => refuse(path, "a `$link`"),
			(LexiconKind::Blob, Value::Map(map)) => {
				Self::validate_blob(map, path)
			}
			(LexiconKind::Blob, _) => refuse(path, "a blob"),
			(LexiconKind::Array(array), Value::List(list)) => {
				Self::validate_length(
					list.len(),
					"items",
					array.min_length,
					array.max_length,
					path,
				)?;
				for (index, item) in list.iter().enumerate() {
					path.push(index.to_string().into());
					self.validate_schema(&array.items, item, path)?;
					path.pop();
				}
				Ok(())
			}
			(LexiconKind::Array(_), _) => refuse(path, "an array"),
			(LexiconKind::Ref { r#ref }, value) => {
				self.validate_ref(r#ref, value, path)
			}
			(LexiconKind::Union { refs, closed }, Value::Map(map)) => {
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
			(LexiconKind::Union { .. }, _) => refuse(path, "a union member"),
			(LexiconKind::Unknown, Value::Map(_)) => Ok(()),
			(LexiconKind::Unknown, _) => refuse(path, "an object"),
			(
				kind @ (LexiconKind::Space { .. }
				| LexiconKind::Token
				| LexiconKind::Query(_)
				| LexiconKind::Procedure(_)
				| LexiconKind::Subscription(_)
				| LexiconKind::PermissionSet(_)),
				_,
			) => {
				bevybail!(
					"{}: a `{}` describes no value",
					Self::location(path),
					kind.as_str()
				)
			}
		}
	}

	/// A string's format, lengths and allowed values.
	fn validate_string(
		string: &LexiconString,
		text: &str,
		path: &[SmolStr],
	) -> Result {
		use unicode_segmentation::UnicodeSegmentation;
		if let Some(format) =
			string.format.as_deref().and_then(StringFormat::from_name)
			&& let Err(err) = format.check(text)
		{
			bevybail!(
				"{}: `{text}` is no `{format}`: {err}",
				Self::location(path)
			);
		}
		Self::validate_allowed(
			&SmolStr::new(text),
			string.r#const.as_ref(),
			&string.r#enum,
			path,
		)?;
		Self::validate_length(
			text.len(),
			"bytes",
			string.min_length,
			string.max_length,
			path,
		)?;
		match (string.min_graphemes, string.max_graphemes) {
			(None, None) => Ok(()),
			(least, most) => Self::validate_length(
				text.graphemes(true).count(),
				"graphemes",
				least,
				most,
				path,
			),
		}
	}

	/// `value` the `only` one allowed, where there is one, and one of
	/// `allowed`, where any is.
	fn validate_allowed<T: PartialEq + core::fmt::Display>(
		value: &T,
		only: Option<&T>,
		allowed: &[T],
		path: &[SmolStr],
	) -> Result {
		let is_allowed = only.is_none_or(|only| only == value)
			&& (allowed.is_empty() || allowed.contains(value));
		match is_allowed {
			true => Ok(()),
			false => bevybail!(
				"{}: `{value}` is none of the values allowed",
				Self::location(path)
			),
		}
	}

	/// A `length` counted in `unit` within `least` and `most`.
	fn validate_length(
		length: usize,
		unit: &str,
		least: Option<usize>,
		most: Option<usize>,
		path: &[SmolStr],
	) -> Result {
		let wide = |length: usize| length as i128;
		Self::validate_range(
			&format!(" {unit}"),
			wide(length),
			least.map(wide),
			most.map(wide),
			path,
		)
	}

	/// `number`, printed with its `unit`, within `least` and `most`.
	fn validate_range(
		unit: &str,
		number: i128,
		least: Option<i128>,
		most: Option<i128>,
		path: &[SmolStr],
	) -> Result {
		if let Some(least) = least.filter(|least| number < *least) {
			bevybail!(
				"{}: {number}{unit} is less than {least}",
				Self::location(path)
			);
		}
		if let Some(most) = most.filter(|most| number > *most) {
			bevybail!(
				"{}: {number}{unit} is more than {most}",
				Self::location(path)
			);
		}
		Ok(())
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
