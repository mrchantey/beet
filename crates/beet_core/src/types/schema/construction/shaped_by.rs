//! [`ValueSchema::shaped_by`]: the schema a value's own shape implies.
use crate::prelude::*;

impl ValueSchema {
	/// The schema `value`'s shape implies, each field defaulting to what it
	/// holds: what an inline record is read by, its type a plain value and
	/// its shape its default (design item 341).
	///
	/// - a map is a struct of its keys in order, each optional and
	///   defaulting to its value
	/// - a list is a list of its first item's shape, `Any` when empty
	/// - an integer is an `I64`, so a count may go below zero, and a float an
	///   `F64`
	/// - a null is `Any`, its shape unknown
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// let schema = ValueSchema::shaped_by(&value!({ "count": 3 }));
	/// let ValueSchema::Struct(schema) = schema else { unreachable!() };
	/// schema.fields[0].key.as_str().xpect_eq("count");
	/// ```
	pub fn shaped_by(value: &Value) -> Self {
		match value {
			Value::Null => Self::Any,
			Value::Bool(_) => Self::Bool(default()),
			Value::Int(_) | Value::Uint(_) => Self::I64(default()),
			Value::Float(_) => Self::F64(default()),
			Value::Bytes(_) => Self::Bytes(default()),
			Value::Str(_) => Self::String(default()),
			Value::List(items) => Self::List(ListSchema {
				item: Box::new(
					items.first().map(Self::shaped_by).unwrap_or(Self::Any),
				),
				min_items: None,
				max_items: None,
				unique: false,
			}),
			Value::Map(map) => Self::Struct(StructSchema {
				fields: map
					.iter()
					.map(|(key, value)| {
						NamedFieldSchema::new(
							key.clone(),
							Self::shaped_by(value),
						)
						.optional()
						.with_on_missing(OnMissing::Default(value.clone()))
					})
					.collect(),
				..default()
			}),
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// A nested default reads back as itself, its every field defaulting to
	/// what it holds.
	#[crate::test]
	fn a_default_is_its_shapes_default() {
		let value = value!({
			"count": 3,
			"stem": { "height": 0.5, "tags": ["a"] },
			"label": "hi"
		});
		ValueSchema::shaped_by(&value)
			.default_value()
			.xpect_eq(value);
	}
}
