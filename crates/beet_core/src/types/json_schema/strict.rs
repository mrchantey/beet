//! OpenAI strict-mode normalization for [`JsonSchema`].
use crate::prelude::*;

impl JsonSchema {
	/// Sanitizes this schema for OpenAI strict mode in place.
	///
	/// - Adds `"additionalProperties": false` to all object schemas
	/// - Converts `oneOf` to `anyOf`
	/// - Ensures all properties are in `required`
	pub fn sanitize_for_strict_mode(&mut self) -> &mut Self {
		sanitize_value_for_strict_mode(self);
		self
	}

	/// Whether strict mode can spell this schema: every object it allows
	/// closed, its properties named. An open value, any JSON value or a map
	/// keyed by its entries, cannot be, so a provider takes it unsanitized
	/// and not strict.
	pub fn fits_strict_mode(&self) -> bool { fits_strict_mode(self) }
}

fn fits_strict_mode(value: &Value) -> bool {
	match value {
		Value::Map(map) => {
			let open = match map.get("type").ok() {
				Some(Value::List(types)) => {
					types.contains(&Value::str("object"))
				}
				Some(Value::Str(kind)) if kind == "object" => {
					map.get("properties").is_err()
						|| matches!(
							map.get("additionalProperties").ok(),
							Some(Value::Map(_))
						)
				}
				_ => false,
			};
			!open && map.values().all(fits_strict_mode)
		}
		Value::List(list) => list.iter().all(fits_strict_mode),
		_ => true,
	}
}

fn sanitize_value_for_strict_mode(value: &mut Value) {
	let Value::Map(obj) = value else { return };

	// recurse into nested schemas
	for key in ["properties", "items", "prefixItems", "$defs"] {
		if let Some(nested) = obj.get_mut(key) {
			match nested {
				Value::Map(map) => {
					for val in map.values_mut() {
						sanitize_value_for_strict_mode(val);
					}
				}
				Value::List(arr) => {
					for val in arr.iter_mut() {
						sanitize_value_for_strict_mode(val);
					}
				}
				_ => {}
			}
		}
	}

	// convert oneOf to anyOf (OpenAI strict mode forbids oneOf)
	if let Some(one_of) = obj.remove("oneOf") {
		obj.insert("anyOf", one_of);
	}

	// recurse into anyOf / allOf variants
	for key in ["anyOf", "allOf"] {
		if let Some(Value::List(arr)) = obj.get_mut(key) {
			for val in arr.iter_mut() {
				sanitize_value_for_strict_mode(val);
			}
		}
	}

	// ensure all properties are required (OpenAI strict mode requirement)
	if let Some(Value::Map(props)) = obj.get("properties").ok().cloned() {
		let all_keys: Vec<Value> =
			props.keys().map(|k| Value::Str(k.clone())).collect();
		if !all_keys.is_empty() {
			obj.insert("required", all_keys);
		}
	}

	// add additionalProperties: false to objects without it
	if obj.get("type").and_then(|t| t.as_str()).ok() == Some("object") {
		if !obj.contains_key("additionalProperties") {
			obj.insert("additionalProperties", false);
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// The shape an action's tool schema actually reaches a provider in: exported
	/// from reflection, then normalized. Every object, at the root and in
	/// `$defs`, must be closed and fully required, and no `oneOf` may survive.
	#[crate::test]
	fn an_exported_schema_normalizes() {
		#[derive(Reflect)]
		struct StrictInner {
			flag: bool,
		}
		#[derive(Reflect)]
		struct StrictParams {
			inner: StrictInner,
			maybe: Option<String>,
		}
		let mut schema = JsonSchema::new::<StrictParams>().unwrap();
		schema.sanitize_for_strict_mode();
		assert_strict(&schema);
	}

	/// Every object schema reachable from `value` is closed and lists all of its
	/// properties as required, and nothing is a `oneOf`.
	fn assert_strict(value: &Value) {
		match value {
			Value::Map(map) => {
				map.get("oneOf").is_ok().xpect_false();
				if let Ok(Value::Map(properties)) = map.get("properties") {
					map.get("additionalProperties")
						.unwrap()
						.clone()
						.xpect_eq(Value::Bool(false));
					map.get("required")
						.unwrap()
						.as_list()
						.unwrap()
						.len()
						.xpect_eq(properties.len());
				}
				for nested in map.values() {
					assert_strict(nested);
				}
			}
			Value::List(list) => {
				for nested in list {
					assert_strict(nested);
				}
			}
			_ => {}
		}
	}

	/// A closed schema fits strict mode; any JSON value or a map keyed by
	/// its entries, anywhere in it, does not.
	#[crate::test]
	fn an_open_value_does_not_fit_strict_mode() {
		#[derive(Reflect)]
		struct Closed {
			name: String,
			maybe: Option<u32>,
		}
		#[derive(Reflect)]
		struct Mapped {
			entries: HashMap<String, u32>,
		}
		JsonSchema::new::<Closed>()
			.unwrap()
			.fits_strict_mode()
			.xpect_true();
		JsonSchema::new::<Mapped>()
			.unwrap()
			.fits_strict_mode()
			.xpect_false();
		JsonSchema::try_from_schema(&ValueSchema::Any)
			.unwrap()
			.fits_strict_mode()
			.xpect_false();
	}

	#[crate::test]
	fn normalizes_openai_strict_mode() {
		let mut schema = JsonSchema::from_value(value!({
			"type": "object",
			"properties": {
				"name": { "type": "string" }
			},
			"oneOf": [{
				"type": "object",
				"properties": {
					"id": { "type": "integer" }
				}
			}]
		}));

		schema.sanitize_for_strict_mode();
		schema
			.get("additionalProperties")
			.unwrap()
			.xpect_eq(Value::Bool(false));
		schema.get("oneOf").is_some().xpect_false();
		let variant = schema
			.get("anyOf")
			.unwrap()
			.as_list()
			.unwrap()
			.first()
			.unwrap();
		variant
			.get("additionalProperties")
			.unwrap()
			.xpect_eq(Value::Bool(false));
		variant
			.get("required")
			.unwrap()
			.as_list()
			.unwrap()
			.contains(&Value::str("id"))
			.xpect_true();
	}
}
