//! The changes from a contract's defaults as request params, the encoder a
//! share link writes: applying what it writes to the defaults yields the value
//! exactly.
//!
//! It walks the schema in declaration order and is deterministic:
//!
//! - a struct present in both the value and the defaults recurses into dotted
//!   leaves;
//! - a value differing from its default writes `path=` its text form;
//! - a field the defaults have and the value lacks writes `path:=` where it
//!   declares no default, a removal making it absent, and nothing where it
//!   declares one, since a value lacking it reads that default;
//! - a null writes `path:=null`;
//! - a list of scalar items, none opening with `[`, writes its items repeated,
//!   an empty list `[]`;
//! - any other list, map, tuple or payload enum writes its JSON form whole, and
//!   `Any` its JSON form after the `:=` marker;
//! - a leaf whose type's [`LiteralParser`] formats it writes that text.
//!
//! No emitted path is a prefix of another.

use super::decode::Target;
use crate::prelude::*;
use bevy::reflect::TypeInfo;

impl ParamContract {
	/// The occurrences that, applied to this contract's defaults, yield
	/// `value`, see the [module](self) docs.
	pub fn encode(&self, value: &Map) -> RequestParams {
		let defaults = self
			.resolver()
			.with_complete(false)
			.resolve(&RequestParams::new())
			.map(|resolution| resolution.value)
			.unwrap_or_default();
		self.encode_from(value, &defaults)
	}

	/// The occurrences that, applied to `base`, yield `value`: from an empty
	/// base, every param `value` holds written whole, as a form's submission
	/// to a route whose base is its own.
	pub fn encode_from(&self, value: &Map, base: &Map) -> RequestParams {
		let mut params = RequestParams::new();
		for field in self.fields() {
			Encoder {
				contract: self,
				params: &mut params,
			}
			.field(
				field.flag().into(),
				field.field(),
				field.leaf(),
				Self::lookup(base, field.target()),
				Self::lookup(value, field.target()),
			);
		}
		params
	}

	/// The value at `path` of `map`.
	fn lookup<'m>(map: &'m Map, path: &[SmolStr]) -> Option<&'m Value> {
		let (first, rest) = path.split_first()?;
		let mut current = map.0.get(first.as_str())?;
		for segment in rest {
			current = current.get(segment)?;
		}
		Some(current)
	}
}

/// The occurrences under construction.
struct Encoder<'a> {
	/// The contract encoded, whose named types a nested field reads by.
	contract: &'a ParamContract,
	params: &'a mut RequestParams,
}

impl Encoder<'_> {
	/// The occurrences turning `default` into `value` at the request `path`,
	/// where `field` is declared.
	fn field(
		&mut self,
		path: String,
		field: &NamedFieldSchema,
		info: Option<&'static TypeInfo>,
		default: Option<&Value>,
		value: Option<&Value>,
	) {
		let (schema, info) = Self::unwrap(&field.schema, info);
		match (default, value) {
			(None, None) => {}
			// a value lacking a field that declares a default reads it
			(Some(_), None) if field.on_missing.is_some() => {}
			(Some(_), None) => self.params.push(path, ParamInput::Remove),
			(default, Some(Value::Null)) if default != Some(&Value::Null) => {
				self.params.push(path, ParamInput::Json("null".into()))
			}
			(Some(default), Some(value)) if default == value => {}
			(Some(Value::Map(default)), Some(Value::Map(value))) => {
				if let ValueSchema::Struct(schema) = schema {
					for field in &schema.fields {
						let child = format!(
							"{path}.{}",
							field_name_ext::flag(&field.key)
						);
						let info = info
							.and_then(|info| match info {
								TypeInfo::Struct(info) => info
									.iter()
									.find(|next| {
										next.name().trim_start_matches("r#")
											== field.key
									})?
									.type_info(),
								_ => None,
							})
							// a field declared from data names its Rust type
							.or_else(|| {
								self.contract.named_type(&field.schema)
							});
						self.field(
							child,
							field,
							info,
							default.0.get(field.key.as_str()),
							value.0.get(field.key.as_str()),
						);
					}
				} else {
					self.whole(path, schema, info, &Value::Map(value.clone()));
				}
			}
			(_, Some(value)) => self.whole(path, schema, info, value),
		}
	}

	/// The occurrences writing `value` whole at `path`.
	fn whole(
		&mut self,
		path: String,
		schema: &ValueSchema,
		info: Option<&'static TypeInfo>,
		value: &Value,
	) {
		let target = Target {
			schema,
			info,
			path: "",
		};
		let mut push = |text: SmolStr| {
			self.params.push(path.clone(), ParamInput::Text(text))
		};
		match (schema, value) {
			_ if let Some(text) = target.parsed_text(value) => push(text),
			(ValueSchema::Any | ValueSchema::Ref(_), value) => self
				.params
				.push(path, ParamInput::Json(value.to_json_string().into())),
			(ValueSchema::List(list), Value::List(items)) => {
				match Self::repeated(target.item(list), items) {
					Some(items) if items.is_empty() => push("[]".into()),
					Some(items) => items.into_iter().for_each(push),
					None => push(target.text(value)),
				}
			}
			(_, value) => push(target.text(value)),
		}
	}

	/// The text of each of `items`, a list writing as repeated items: scalars,
	/// none null and none whose text opens with `[`, which would read as the
	/// whole list.
	fn repeated(target: Target, items: &[Value]) -> Option<Vec<SmolStr>> {
		let scalar = matches!(
			target.unwrap().schema,
			ValueSchema::String(_)
				| ValueSchema::Bool(_)
				| ValueSchema::I64(_)
				| ValueSchema::U64(_)
				| ValueSchema::F64(_)
				| ValueSchema::Enum(_)
		);
		if !scalar {
			return None;
		}
		items
			.iter()
			.map(|item| match item {
				Value::Map(_) | Value::List(_) | Value::Null => None,
				item => Some(target.text(item))
					.filter(|text| !text.starts_with('[')),
			})
			.collect()
	}

	/// `schema` with any `Optional` seen through, beside its reflected type.
	fn unwrap<'s>(
		schema: &'s ValueSchema,
		info: Option<&'static TypeInfo>,
	) -> (&'s ValueSchema, Option<&'static TypeInfo>) {
		match schema {
			ValueSchema::Optional(inner) => Self::unwrap(
				inner,
				info.map(|info| {
					reflect_ext::option_some_inner(info).unwrap_or(info)
				}),
			),
			schema => (schema, info),
		}
	}
}
