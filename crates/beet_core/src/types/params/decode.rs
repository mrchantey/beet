//! Schema-directed decoding: one occurrence's input read against the schema
//! at its path, never by inspecting the text alone.
//!
//! - **The JSON form**: a [`ParamInput::Json`] is the whole value at its path,
//!   typed, its kind the schema's. A [`ParamInput::Text`] is also read as JSON
//!   where the schema is composite and the text opens with that composite's
//!   bracket, `{` for a struct, map or payload enum, `[` for a list or tuple.
//! - **The text form**, for any other text: a leaf whose reflected type has a
//!   [`LiteralParser`] through it first, then by kind: a string verbatim, a
//!   bool `true` or `false`, a number the JSON number grammar untrimmed, a unit
//!   enum its variant name, a list one item, `Any` a string.

use crate::prelude::*;
use bevy::reflect::TypeInfo;
use core::any::TypeId;

/// What one occurrence assigns.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Decoded {
	/// A whole value replacing its target.
	Whole(Value),
	/// One item of the list at its target.
	Item(Value),
	/// The target made absent.
	Remove,
}

/// The schema at an occurrence's path, beside the reflected type it reads
/// into where one is known.
#[derive(Debug, Clone, Copy)]
pub(super) struct Target<'a> {
	/// The schema at the path.
	pub schema: &'a ValueSchema,
	/// The reflected type at the path, `Option` included.
	pub info: Option<&'static TypeInfo>,
	/// The path in its flag spelling, for messages.
	pub path: &'a str,
}

impl<'a> Target<'a> {
	/// This target with any `Optional` seen through, in the schema and the
	/// reflected type alike, and a newtype's reflected type seen through to
	/// its inner where the schema already is.
	pub fn unwrap(self) -> Self {
		let mut target = self;
		loop {
			match target.schema {
				ValueSchema::Optional(inner) => {
					target.schema = inner;
					target.info = target.info.map(|info| {
						reflect_ext::option_some_inner(info).unwrap_or(info)
					});
				}
				_ => break,
			}
		}
		target.info = target.info.map(Self::newtype_inner);
		target
	}

	/// A single-field tuple struct's inner type, the one a newtype's schema
	/// already describes. A newtype holding an invariant its own
	/// [`LiteralParser`] checks, ie a [`FwdPath`], is read as itself.
	fn newtype_inner(info: &'static TypeInfo) -> &'static TypeInfo {
		if LiteralParser::get(info.type_id()).is_some() {
			return info;
		}
		match info {
			TypeInfo::TupleStruct(newtype) if newtype.field_len() == 1 => {
				match newtype.field_at(0).and_then(|field| field.type_info()) {
					Some(inner) => Self::newtype_inner(inner),
					None => info,
				}
			}
			_ => info,
		}
	}

	/// The same path, another schema and type, ie a list's item.
	fn with(
		self,
		schema: &'a ValueSchema,
		info: Option<&'static TypeInfo>,
	) -> Self {
		Self {
			schema,
			info,
			path: self.path,
		}
	}

	/// The [`LiteralParser`] of the reflected type here, unless the type is a
	/// primitive, whose kind rules are the params' own.
	fn parser(&self) -> Option<(TypeId, LiteralParser)> {
		let id = self.info?.type_id();
		if Primitive::is(id) {
			return None;
		}
		LiteralParser::get(id).map(|parser| (id, parser))
	}

	/// This list target's item.
	pub fn item(self, list: &'a ListSchema) -> Self {
		self.with(
			&list.item,
			self.info.and_then(|info| match info {
				TypeInfo::List(list) => list.item_info(),
				TypeInfo::Array(array) => array.item_info(),
				_ => None,
			}),
		)
	}

	/// The text form of `value` here, which a flag, a query and a segment all
	/// hold: as its type's parser writes it, a string as it is, else its JSON.
	pub fn text(self, value: &Value) -> SmolStr {
		self.parsed_text(value).unwrap_or_else(|| match value {
			Value::Str(string) => string.clone(),
			value => value.to_json_string().into(),
		})
	}

	/// The [`text`](Self::text) of `value` where its type's parser writes one.
	pub fn parsed_text(self, value: &Value) -> Option<SmolStr> {
		self.unwrap()
			.info
			.and_then(|info| LiteralParser::get(info.type_id()))
			.and_then(|parser| parser.format(value))
	}

	/// Whether a segment of a path supplies a value here, or, `joined`, every
	/// remaining one as text holding a `/`, which no number, boolean or enum
	/// reads from.
	fn reads_segment(self, joined: bool) -> bool {
		let target = self.unwrap();
		if target.parser().is_some() {
			return true;
		}
		match target.schema {
			ValueSchema::String(_) | ValueSchema::Any | ValueSchema::Ref(_) => {
				true
			}
			ValueSchema::Bool(_)
			| ValueSchema::I64(_)
			| ValueSchema::U64(_)
			| ValueSchema::F64(_) => !joined,
			ValueSchema::Enum(schema) => {
				!joined
					&& schema
						.variants
						.iter()
						.any(|variant| variant.payload.is_none())
			}
			_ => false,
		}
	}

	/// Whether a capture under `modifier` supplies a value here: a list its
	/// items from every remaining segment, anything else one text.
	pub fn reads_capture(self, modifier: PathPatternModifier) -> bool {
		let target = self.unwrap();
		match target.schema {
			ValueSchema::List(list) if target.parser().is_none() => {
				modifier.is_greedy() && target.item(list).reads_segment(false)
			}
			_ => target.reads_segment(modifier.is_greedy()),
		}
	}

	/// How a value here is written, for a `needs a value` message: the
	/// parser's hint, the type's short name, else the schema's kind.
	pub fn kind(&self) -> SmolStr {
		let target = self.unwrap();
		if let Some((_, parser)) = target.parser()
			&& let Some(hint) = parser.hint()
		{
			return hint.into();
		}
		match target.info {
			Some(info) => info.type_path_table().short_path().into(),
			None => target.schema.to_string().to_lowercase().into(),
		}
	}

	/// Whether the schema here is nullable, ie `Optional`, `Any` or `Null`.
	fn nullable(&self) -> bool {
		matches!(
			self.schema,
			ValueSchema::Optional(_)
				| ValueSchema::Any
				| ValueSchema::Null
				| ValueSchema::Ref(_)
		)
	}
}

/// What one occurrence's `input` assigns at `target`, or why it cannot.
pub(super) fn decode(
	input: &ParamInput,
	target: Target,
) -> Result<Decoded, ParamProblem> {
	match input {
		ParamInput::Remove => Ok(Decoded::Remove),
		ParamInput::Bare => match target.unwrap().schema {
			ValueSchema::Bool(_) => Ok(Decoded::Whole(Value::Bool(true))),
			_ => Err(ParamProblem::NeedsValue {
				kind: target.kind(),
			}),
		},
		ParamInput::Json(json) => {
			let value = parse_json(json, target.path).map_err(invalid)?;
			if let ValueSchema::List(_) = target.unwrap().schema
				&& !value.is_list()
				&& !value.is_null()
			{
				return Err(invalid(format!(
					"`{}` is a list, the JSON form is an array",
					target.path
				)));
			}
			typed(value, target).map(Decoded::Whole).map_err(invalid)
		}
		ParamInput::Text(text) => decode_text(text, target),
	}
}

/// A text occurrence by the text form, see the [module](self) docs.
fn decode_text(text: &str, target: Target) -> Result<Decoded, ParamProblem> {
	let path = target.path;
	let target = target.unwrap();
	// the type's own authored spelling, ie `30s` for a `Duration`
	if let Some((_, parser)) = target.parser() {
		match parser.parse(&Value::str(text)) {
			Ok(Some(_)) => return Ok(Decoded::Whole(Value::str(text))),
			Ok(None) => {}
			Err(err) => return Err(invalid(reason(err))),
		}
	}
	let whole = |value: Value| Ok(Decoded::Whole(value));
	match target.schema {
		ValueSchema::String(_) => whole(Value::str(text)),
		ValueSchema::Bool(_) => match text {
			"true" => whole(Value::Bool(true)),
			"false" => whole(Value::Bool(false)),
			_ => Err(invalid("expected `true` or `false`")),
		},
		ValueSchema::U64(_) | ValueSchema::I64(_) | ValueSchema::F64(_) => {
			number(text, target).map(Decoded::Whole).map_err(invalid)
		}
		ValueSchema::Enum(schema)
			if text.starts_with('{')
				&& schema.variants.iter().any(|variant| variant.payload.is_some()) =>
		{
			json_text(text, target).map(Decoded::Whole)
		}
		ValueSchema::Enum(schema) => {
			unit_variant(schema, text, path).map(Decoded::Whole).map_err(invalid)
		}
		ValueSchema::Struct(_) | ValueSchema::Map(_) if text.starts_with('{') => {
			json_text(text, target).map(Decoded::Whole)
		}
		ValueSchema::Struct(_) | ValueSchema::Map(_) => Err(invalid(format!(
			"pass `{path}` as a JSON object, or set its fields with `--{path}.<field>=`"
		))),
		ValueSchema::Tuple(_) if text.starts_with('[') => {
			json_text(text, target).map(Decoded::Whole)
		}
		ValueSchema::Tuple(_) => {
			Err(invalid(format!("pass `{path}` as a JSON array")))
		}
		ValueSchema::List(_) if text.starts_with('[') => {
			parse_json(text, path)
				.map_err(|_| {
					invalid(format!(
						"invalid JSON for `{path}`, an item opening with `[` goes inside the list, ie `--{path}=[\"[x]\"]`"
					))
				})
				.and_then(|value| typed(value, target).map_err(invalid))
				.map(Decoded::Whole)
		}
		ValueSchema::List(list) => {
			let item = target.item(list);
			match item.unwrap().schema {
				ValueSchema::List(_) | ValueSchema::Tuple(_) => {
					Err(invalid(format!(
						"`{path}`'s items are lists, pass `{path}` whole"
					)))
				}
				_ => match decode_text(text, item)? {
					Decoded::Whole(value) => Ok(Decoded::Item(value)),
					other => Ok(other),
				},
			}
		}
		ValueSchema::Any | ValueSchema::Ref(_)
			if text.starts_with(['{', '[']) =>
		{
			json_text(text, target).map(Decoded::Whole)
		}
		ValueSchema::Any | ValueSchema::Ref(_) => whole(Value::str(text)),
		ValueSchema::Bytes(_) => Err(invalid(format!(
			"`{path}` takes bytes, which have no text form"
		))),
		ValueSchema::Null | ValueSchema::Entity(_) => Err(invalid(format!(
			"`{path}` has no text form, pass it as JSON with `--{path}:=`"
		))),
		ValueSchema::Optional(_) => unreachable!("unwrapped above"),
	}
}

/// Text in the JSON form, typed against `target`.
fn json_text(text: &str, target: Target) -> Result<Value, ParamProblem> {
	parse_json(text, target.path)
		.and_then(|value| typed(value, target))
		.map_err(invalid)
}

/// `text` as JSON, the error naming the param.
fn parse_json(text: &str, path: &str) -> Result<Value, String> {
	Value::parse_json(text)
		.map_err(|err| format!("invalid JSON for `{path}`: {}", reason(err)))
}

/// A number in the JSON number grammar, untrimmed, typed against `target`.
fn number(text: &str, target: Target) -> Result<Value, String> {
	let expected = || match target.schema {
		ValueSchema::U64(_) => "expected an unsigned integer".to_string(),
		ValueSchema::I64(_) => "expected an integer".to_string(),
		_ => "expected a number".to_string(),
	};
	if text.is_empty() || text.trim() != text {
		return Err(expected());
	}
	match (Value::parse_json(text), target.schema) {
		(Ok(Value::Float(_)), ValueSchema::U64(_) | ValueSchema::I64(_))
		| (Ok(Value::Int(_)), ValueSchema::U64(_)) => Err(expected()),
		(Ok(value @ (Value::Uint(_) | Value::Int(_) | Value::Float(_))), _) => {
			typed(value, target)
		}
		_ => Err(expected()),
	}
}

/// The unit variant of `schema` that `name` spells, exact first then case
/// insensitively, as its canonical name.
fn unit_variant(
	schema: &EnumSchema,
	name: &str,
	path: &str,
) -> Result<Value, String> {
	let units = || {
		schema
			.variants
			.iter()
			.filter(|variant| variant.payload.is_none())
			.map(|variant| variant.name.as_str())
	};
	if units().next().is_none() {
		return Err(format!(
			"pass `{path}` as a JSON object naming its variant"
		));
	}
	if let Some(exact) = units().find(|variant| *variant == name) {
		return Value::str(exact).xok();
	}
	let matches = units()
		.filter(|variant| variant.eq_ignore_ascii_case(name))
		.collect::<Vec<_>>();
	match matches.as_slice() {
		[one] => Value::str(*one).xok(),
		_ => Err(format!(
			"`{name}` names no variant of `{path}`, expected one of: {}",
			units().collect::<Vec<_>>().join(", ")
		)),
	}
}

/// `value`, read as JSON, checked against `target` and brought to the form a
/// resolved value holds: a number as its schema's kind, a variant by its
/// canonical name, a struct's keys by their field names.
pub(super) fn typed(value: Value, target: Target) -> Result<Value, String> {
	typed_at(value, target, target.path)
}

/// [`typed`] at the dotted `field_path`, the path its errors name.
fn typed_at(
	value: Value,
	target: Target,
	field_path: &str,
) -> Result<Value, String> {
	if value.is_null() {
		return match target.nullable() {
			true => Ok(Value::Null),
			false => Err(format!("`{field_path}` is not nullable")),
		};
	}
	let target = target.unwrap();
	if let Some((_, parser)) = target.parser() {
		match parser.parse(&value) {
			Ok(Some(_)) => return Ok(value),
			Ok(None) => {}
			Err(err) => {
				return Err(at_path(field_path, target.path, reason(err)));
			}
		}
	}
	let mismatch =
		|expected: &str| Err(at_path(field_path, target.path, expected));
	match (target.schema, value) {
		(ValueSchema::Any | ValueSchema::Ref(_), value) => Ok(value),
		(ValueSchema::Bool(_), value @ Value::Bool(_)) => Ok(value),
		(ValueSchema::Bool(_), _) => mismatch("expected `true` or `false`"),
		(ValueSchema::String(_), value @ Value::Str(_)) => Ok(value),
		(ValueSchema::String(_), _) => mismatch("expected a string"),
		(ValueSchema::U64(_), value @ (Value::Uint(_) | Value::Int(_))) => {
			match Primitive::integer(value, target.info, false) {
				Some(value) => Ok(value),
				None => mismatch(&Primitive::range_message(target.info, false)),
			}
		}
		(ValueSchema::U64(_), _) => mismatch("expected an unsigned integer"),
		(ValueSchema::I64(_), value @ (Value::Uint(_) | Value::Int(_))) => {
			match Primitive::integer(value, target.info, true) {
				Some(value) => Ok(value),
				None => mismatch(&Primitive::range_message(target.info, true)),
			}
		}
		(ValueSchema::I64(_), _) => mismatch("expected an integer"),
		(ValueSchema::F64(_), Value::Float(float)) => Ok(Value::Float(float)),
		(ValueSchema::F64(_), Value::Uint(uint)) => {
			Ok(Value::Float(uint as f64))
		}
		(ValueSchema::F64(_), Value::Int(int)) => Ok(Value::Float(int as f64)),
		(ValueSchema::F64(_), _) => mismatch("expected a number"),
		(ValueSchema::Enum(schema), Value::Str(name)) => {
			unit_variant(schema, &name, field_path)
		}
		(ValueSchema::Enum(schema), Value::Map(map)) if map.len() == 1 => {
			let (name, payload) = map.0.into_iter().next().unwrap();
			let Some(variant) =
				schema.variants.iter().find(|variant| variant.name == name)
			else {
				return Err(format!(
					"`{name}` names no variant of `{field_path}`"
				));
			};
			let Some(payload_schema) = &variant.payload else {
				return Err(format!(
					"`{name}` of `{field_path}` carries no payload"
				));
			};
			let payload = typed_at(
				payload,
				target.with(payload_schema, None),
				&format!("{field_path}.{name}"),
			)?;
			Ok(Value::Map([(name, payload)].into_iter().collect()))
		}
		(ValueSchema::Enum(_), _) => mismatch("expected a variant name"),
		(ValueSchema::Struct(schema), Value::Map(map)) => {
			let mut out = Map::default();
			for (key, value) in map.0 {
				let Some(field) = schema
					.fields
					.iter()
					.find(|field| field_name_ext::same_key(&field.key, &key))
				else {
					if schema.allow_additional {
						out.insert(key, value);
						continue;
					}
					return Err(format!("`{field_path}` has no field `{key}`"));
				};
				let info = struct_field_info(target.info, &field.key);
				let path = format!(
					"{field_path}.{}",
					field_name_ext::flag(&field.key)
				);
				let value =
					typed_at(value, target.with(&field.schema, info), &path)?;
				out.insert(field.key.clone(), value);
			}
			Ok(Value::Map(out))
		}
		(ValueSchema::Struct(_), _) => mismatch("expected a JSON object"),
		(ValueSchema::Map(schema), Value::Map(map)) => {
			let value_schema = match schema {
				MapSchema::Uniform { value } => value.as_ref(),
				MapSchema::Keyed => &ValueSchema::Any,
			};
			let info = target.info.and_then(|info| match info {
				TypeInfo::Map(map) => map.value_info(),
				_ => None,
			});
			let mut out = Map::default();
			for (key, value) in map.0 {
				let path = format!("{field_path}.{key}");
				let value =
					typed_at(value, target.with(value_schema, info), &path)?;
				out.insert(key, value);
			}
			Ok(Value::Map(out))
		}
		(ValueSchema::Map(_), _) => mismatch("expected a JSON object"),
		(ValueSchema::List(list), Value::List(items)) => {
			let item_target = target.item(list);
			items
				.into_iter()
				.map(|item| typed_at(item, item_target, field_path))
				.collect::<Result<Vec<_>, _>>()
				.map(Value::List)
		}
		(ValueSchema::List(_), _) => mismatch("expected a JSON array"),
		(ValueSchema::Tuple(tuple), Value::List(items))
			if items.len() == tuple.fields.len() =>
		{
			items
				.into_iter()
				.zip(tuple.fields.iter())
				.map(|(item, field)| {
					typed_at(item, target.with(&field.schema, None), field_path)
				})
				.collect::<Result<Vec<_>, _>>()
				.map(Value::List)
		}
		(ValueSchema::Tuple(tuple), _) => mismatch(&format!(
			"expected a JSON array of {} items",
			tuple.fields.len()
		)),
		(ValueSchema::Null, _) => mismatch("expected null"),
		(ValueSchema::Bytes(_), _) => mismatch("bytes have no JSON form"),
		(ValueSchema::Entity(_), _) => mismatch("an entity has no JSON form"),
		(ValueSchema::Optional(_), _) => unreachable!("unwrapped above"),
	}
}

/// A problem found at `field_path`, beneath the occurrence's own `path` or at it.
fn at_path(field_path: &str, path: &str, message: impl Into<String>) -> String {
	match field_path == path {
		true => message.into(),
		false => format!("at `{field_path}`: {}", message.into()),
	}
}

/// The reflected type of the struct `info`'s field `key`.
pub(super) fn struct_field_info(
	info: Option<&'static TypeInfo>,
	key: &str,
) -> Option<&'static TypeInfo> {
	match info? {
		TypeInfo::Struct(info) => info
			.iter()
			.find(|field| field.name().trim_start_matches("r#") == key)?
			.type_info(),
		_ => None,
	}
}

/// A [`ParamProblem::Invalid`] for `reason`.
fn invalid(reason: impl Into<String>) -> ParamProblem {
	ParamProblem::Invalid {
		reason: reason.into(),
	}
}

/// An error as a caller reads it: the message, without the source location a
/// `bevyhow!` carries.
pub(super) fn reason(err: BevyError) -> String {
	match err.downcast_ref::<BevyhowError>() {
		Some(err) => err.message.clone(),
		None => err.to_string(),
	}
}

/// The primitive types whose text and JSON forms are the params' own kind
/// rules, never a builtin [`LiteralParser`], which stay markup's.
pub(super) struct Primitive;

impl Primitive {
	/// Whether `id` is a primitive: a bool, a number, a string or a
	/// [`Value`].
	fn is(id: TypeId) -> bool {
		Self::integer_range(id).is_some()
			|| [
				TypeId::of::<bool>(),
				TypeId::of::<f32>(),
				TypeId::of::<f64>(),
				TypeId::of::<String>(),
				TypeId::of::<SmolStr>(),
				TypeId::of::<alloc::borrow::Cow<'static, str>>(),
				TypeId::of::<Value>(),
			]
			.contains(&id)
	}

	/// The range of the integer type `id`, `None` for any other type.
	fn integer_range(id: TypeId) -> Option<(i128, i128)> {
		macro_rules! ranges {
			($($ty:ty),*) => {$(
				if id == TypeId::of::<$ty>() {
					return Some((<$ty>::MIN as i128, <$ty>::MAX as i128));
				}
			)*};
		}
		ranges!(u8, u16, u32, u64, usize, i8, i16, i32, i64, isize);
		if id == TypeId::of::<u128>() || id == TypeId::of::<i128>() {
			return Some((i128::MIN, i128::MAX));
		}
		None
	}

	/// `value` as an integer the type `info` holds, unsigned unless
	/// `signed`: `None` when out of its range.
	fn integer(
		value: Value,
		info: Option<&'static TypeInfo>,
		signed: bool,
	) -> Option<Value> {
		let number = match value {
			Value::Uint(uint) => uint as i128,
			Value::Int(int) => int as i128,
			_ => return None,
		};
		let (min, max) = info
			.and_then(|info| Self::integer_range(info.type_id()))
			.unwrap_or(match signed {
				true => (i64::MIN as i128, i64::MAX as i128),
				false => (0, u64::MAX as i128),
			});
		if number < min || number > max {
			return None;
		}
		match signed {
			true => Some(Value::Int(number as i64)),
			false => Some(Value::Uint(number as u64)),
		}
	}

	/// The message refusing an integer out of the range of `info`.
	fn range_message(info: Option<&'static TypeInfo>, signed: bool) -> String {
		let kind = match signed {
			true => "an integer",
			false => "an unsigned integer",
		};
		match info.and_then(|info| {
			Self::integer_range(info.type_id())
				.map(|range| (info.type_path_table().short_path(), range))
		}) {
			Some((name, (min, max))) => {
				format!("expected {kind} a `{name}` holds, {min} to {max}")
			}
			None => format!("expected {kind}"),
		}
	}
}
