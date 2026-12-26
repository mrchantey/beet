//! Read a JSON Schema document (or beet's compact prop-map shorthand), as a
//! [`Value`], into a [`ValueSchema`], the inverse of the JSON Schema form a
//! `ValueSchema` produces ([`JsonSchema::try_from_schema`]). Read through
//! beet's own [`Value`], so it needs no json feature: `Value::parse_json`
//! reads the text.
//!
//! A `$ref` names a shape by its def id, or one of the document's own `$defs`,
//! which is read where the reference stands, so no name of the document's
//! outlives it. A shape within its own is referred to by def id, so one named
//! by anything else is refused. A word naming neither a primitive nor a def id
//! is refused too.
//!
//! Two surfaces are accepted, disambiguated by structure:
//!
//! - **Standard JSON Schema**: an object carrying a `type` keyword (`"object"`,
//!   `"array"`, `"string"`, `"integer"`, `"number"`, `"boolean"`, `"null"`),
//!   or one of `properties`, `items`, `prefixItems`, `$ref`, `enum`, `oneOf`
//!   or `anyOf`. The empty object is [`ValueSchema::Any`].
//! - **Compact shorthand**: an object mapping each prop name directly to a
//!   descriptor (a primitive name string, or an object with per-field
//!   `required`/`optional`/`items`/`type`).
//!
//! What it reads, by the kind it builds:
//!
//! | keywords | lower to |
//! | --- | --- |
//! | `minimum`, `maximum`, `multipleOf` | a number's [`NumberBounds`] |
//! | `minLength`, `maxLength`, `format: "email"`, `writeOnly` | a string's constraints, `writeOnly` its `sensitive` |
//! | `enum` of strings | an [`EnumSchema`] of unit variants |
//! | `oneOf` or `anyOf` of `const` names and one-key objects | an externally tagged [`EnumSchema`] |
//! | `oneOf` or `anyOf` of `{"type":"null"}` and one schema | [`ValueSchema::Optional`] |
//! | `anyOf` of one schema | that schema, the arm an annotated `$ref` is wrapped in |
//! | `properties`, `required`, `additionalProperties` | a [`StructSchema`], or a [`MapSchema`] when only `additionalProperties` types the values |
//! | `items`, `minItems`, `maxItems`, `uniqueItems` | a [`ListSchema`] |
//! | `prefixItems` with `items: false` | a [`TupleSchema`] |
//! | `title`, `description` | a property's label and description, else a composite's name and documentation |
//! | `default` | a property's [`OnMissing::Default`] |
//!
//! JSON Schema says more than a `ValueSchema` can hold, so a constraint
//! keyword is never dropped: one with no equivalent (`pattern`,
//! `exclusiveMinimum`, `allOf`, ..), or written on a kind it cannot constrain
//! (`minimum` on a string), refuses the schema, saying which. Only an
//! annotation with nowhere to land, the `title` of a schema that is a number
//! of its own, is dropped, as JSON Schema defines annotations as never
//! affecting validation. One kind is lossy the other way: JSON Schema has one
//! `integer`, read as [`ValueSchema::I64`], so a `U64` exported reads back
//! signed.
use crate::prelude::*;

impl ValueSchema {
	/// Build a [`ValueSchema`] from a JSON Schema descriptor.
	///
	/// # Errors
	///
	/// A descriptor that is not a schema, a name nothing in it defines, or a
	/// constraint keyword that has no equivalent or cannot apply where it is
	/// written.
	pub fn from_value(value: &Value) -> Result<ValueSchema> {
		read(&Definitions::of(value), value, Position::Own)
	}

	/// Build a [`ValueSchema`] from JSON Schema text.
	pub fn from_json(text: &str) -> Result<ValueSchema> {
		Self::from_value(&Value::parse_json(text)?)
	}
}

/// Whose a descriptor's `title` and `description` are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Position {
	/// A schema of its own (the root, a list's items, an enum payload): a
	/// composite takes them as its name and documentation.
	Own,
	/// A struct property or tuple element: they are the field's, and the
	/// schema written in place takes neither.
	Field,
}

/// The shapes a JSON Schema document defines for its own `$ref`s, and those
/// already being read.
#[derive(Clone, Default)]
struct Definitions<'a> {
	shapes: Vec<&'a Map>,
	visiting: Vec<SmolStr>,
}

impl<'a> Definitions<'a> {
	/// The `$defs` of `document`, spelled `definitions` in older drafts.
	fn of(document: &'a Value) -> Self {
		Self {
			shapes: ["$defs", "definitions"]
				.into_iter()
				.filter_map(|key| document.get(key)?.as_map().ok())
				.collect(),
			visiting: default(),
		}
	}

	/// The schema a `$ref` names: the shape this document defines, read in
	/// place and named as it is defined, else the def id it spells.
	fn read(&self, reference: &str) -> Result<ValueSchema> {
		// a def id's `#` is no json pointer's, so the export escapes it
		let name = match reference.strip_prefix("#/") {
			Some(pointer) => pointer
				.rsplit('/')
				.next()
				.unwrap_or(pointer)
				.replace("%23", "#"),
			None => reference.to_string(),
		};
		let shape =
			self.shapes.iter().find_map(|shapes| shapes.get(&name).ok());
		let is_within = self.visiting.iter().any(|visited| *visited == name);
		match (shape, DefId::parse(&name)) {
			(Some(shape), _) if !is_within => {
				let mut within = self.clone();
				within.visiting.push(name.as_str().into());
				let schema = read(&within, shape, Position::Own)?;
				match schema.name() {
					Some(_) => schema,
					None => schema.with_name(name),
				}
				.xok()
			}
			(_, Ok(def)) => ValueSchema::reference(def).xok(),
			(Some(_), Err(_)) => bevybail!(
				"`{name}` contains itself, which only a def id refers to, ie \
				 `com.example.site#node`"
			),
			(None, Err(_)) => bevybail!(
				"`{name}` names no schema: this document defines no shape of \
				 that name, and it is neither a primitive nor a def id"
			),
		}
	}
}

/// JSON Schema keywords constraining a value in a way no [`ValueSchema`]
/// holds, refused wherever they appear in a schema object.
const UNSUPPORTED: &[&str] = &[
	"exclusiveMinimum",
	"exclusiveMaximum",
	"pattern",
	"const",
	"allOf",
	"not",
	"if",
	"then",
	"else",
	"dependentRequired",
	"dependentSchemas",
	"patternProperties",
	"propertyNames",
	"minProperties",
	"maxProperties",
	"contains",
	"minContains",
	"maxContains",
	"unevaluatedProperties",
	"unevaluatedItems",
];

/// The keywords that make an object a JSON Schema rather than a prop map.
const SCHEMA_KEYWORDS: &[&str] = &[
	"type",
	"properties",
	"items",
	"prefixItems",
	"$ref",
	"enum",
	"oneOf",
	"anyOf",
];

/// Read one descriptor at `position`.
fn read(
	defs: &Definitions,
	value: &Value,
	position: Position,
) -> Result<ValueSchema> {
	match value {
		// a bare string names a primitive or another shape
		Value::Str(name) => primitive_or_reference(defs, name),
		// JSON Schema `true` accepts anything, `false` accepts nothing.
		Value::Bool(true) => Ok(ValueSchema::Any),
		Value::Bool(false) => Ok(ValueSchema::Null),
		// the export's "anything"
		Value::Map(map) if map.is_empty() => Ok(ValueSchema::Any),
		Value::Map(map)
			if SCHEMA_KEYWORDS.iter().any(|keyword| map.contains(keyword)) =>
		{
			schema_object(defs, map, position)
		}
		// the compact shorthand: this object is a map of prop -> descriptor.
		Value::Map(map) => shorthand_schema(defs, map),
		other => {
			bevybail!("unsupported JSON schema descriptor: {other:?}")
		}
	}
}

/// A JSON Schema object: its kind by `type` or the structural keyword it
/// carries, then the keywords constraining that kind, its own annotations and
/// beet's `optional`/`nullable`.
fn schema_object(
	defs: &Definitions,
	map: &Map,
	position: Position,
) -> Result<ValueSchema> {
	if let Some(keyword) =
		UNSUPPORTED.iter().find(|keyword| map.contains(keyword))
	{
		bevybail!(
			"the JSON Schema keyword `{keyword}` has no equivalent in a beet schema"
		);
	}
	let mut schema = match str_field(map, "type") {
		_ if map.contains("enum") => enum_of_names(map)?,
		Some("object") => object_schema(defs, map)?,
		Some("array") => array_schema(defs, map)?,
		Some(name) => primitive_or_reference(defs, name)?,
		None if map.contains("properties") => object_schema(defs, map)?,
		None if map.contains("items") || map.contains("prefixItems") => {
			array_schema(defs, map)?
		}
		None if map.contains("oneOf") => union(defs, map, "oneOf")?,
		None if map.contains("anyOf") => union(defs, map, "anyOf")?,
		None => match str_field(map, "$ref") {
			Some(reference) => defs.read(reference)?,
			None => bevybail!("a JSON Schema object with no kind: {map:?}"),
		},
	};
	schema = constrained(schema, map)?;
	if position == Position::Own {
		named(&mut schema, map);
	}
	// `optional`/`nullable` wrap the base schema so a missing or null value passes.
	if flag(map, "optional") || flag(map, "nullable") {
		schema = ValueSchema::Optional(Box::new(schema));
	}
	Ok(schema)
}

/// `schema` with the constraint keywords `map` writes for its kind, refusing
/// one written on a kind it cannot constrain.
fn constrained(schema: ValueSchema, map: &Map) -> Result<ValueSchema> {
	let bounds = NumberBounds {
		min: number_field(map, "minimum")?,
		max: number_field(map, "maximum")?,
		step: number_field(map, "multipleOf")?,
	};
	let schema = match bounds.is_empty() {
		true => schema,
		false => bounds.apply(schema)?,
	};
	if !matches!(schema, ValueSchema::List(_))
		&& let Some(keyword) = ["minItems", "maxItems", "uniqueItems"]
			.into_iter()
			.find(|keyword| map.contains(keyword))
	{
		bevybail!(
			"`{keyword}` constrains a list, not a `{}` schema",
			schema.variant_name()
		);
	}
	string_constrained(schema, map)
}

/// `schema` with a string's length, format and `writeOnly` keywords.
fn string_constrained(
	mut schema: ValueSchema,
	map: &Map,
) -> Result<ValueSchema> {
	let min_length = usize_field(map, "minLength")?;
	let max_length = usize_field(map, "maxLength")?;
	let ValueSchema::String(string) = &mut schema else {
		if let Some(keyword) = ["minLength", "maxLength"]
			.into_iter()
			.find(|keyword| map.contains(keyword))
		{
			bevybail!(
				"`{keyword}` constrains a string, not a `{}` schema",
				schema.variant_name()
			);
		}
		return schema.xok();
	};
	if let Some(value) = min_length {
		string.constraints.push(StringConstraint::MinLength {
			value,
			behavior: ConstraintBehavior::Error,
		});
	}
	if let Some(value) = max_length {
		string.constraints.push(StringConstraint::MaxLength {
			value,
			behavior: ConstraintBehavior::Error,
		});
	}
	// `format` is an annotation in JSON Schema, read where beet checks it
	match str_field(map, "format") {
		Some("email") => string.constraints.push(StringConstraint::Email),
		Some(name) => {
			if let Some(format) = StringFormat::from_name(name) {
				string.constraints.push(StringConstraint::Format(format));
			}
		}
		None => {}
	}
	string.sensitive = flag(map, "writeOnly");
	schema.xok()
}

/// A composite's own `title` and `description` as its name and
/// documentation.
fn named(schema: &mut ValueSchema, map: &Map) {
	let title = str_field(map, "title").map(SmolStr::from);
	let description = str_field(map, "description").map(SmolStr::from);
	let (name, docs) = match schema {
		ValueSchema::Struct(schema) => {
			(&mut schema.name, &mut schema.description)
		}
		ValueSchema::Tuple(schema) => {
			(&mut schema.name, &mut schema.description)
		}
		ValueSchema::Enum(schema) => {
			(&mut schema.name, &mut schema.description)
		}
		_ => return,
	};
	*name = title.or(name.take());
	*docs = description.or(docs.take());
}

/// An `object`: a [`StructSchema`] when it declares `properties` or closes
/// itself, else a [`MapSchema`] whose values `additionalProperties` types.
fn object_schema(defs: &Definitions, map: &Map) -> Result<ValueSchema> {
	let additional = map.get("additionalProperties").ok();
	if !map.contains("properties")
		&& !matches!(additional, Some(Value::Bool(false)))
	{
		let value = match additional {
			Some(additional @ Value::Map(_)) => {
				read(defs, additional, Position::Own)?
			}
			_ => ValueSchema::Any,
		};
		return ValueSchema::Map(MapSchema::uniform(value)).xok();
	}
	let allow_additional = match additional {
		None | Some(Value::Bool(false)) => false,
		Some(Value::Bool(true)) => true,
		Some(_) => bevybail!(
			"typed `additionalProperties` beside `properties` has no equivalent in a beet schema"
		),
	};
	// a list names the required properties; a bool is the shorthand's flag
	// on this object as a field of its parent
	let required: HashSet<&str> = match map.get("required") {
		Ok(Value::List(required)) => required
			.iter()
			.map(|item| item.as_str())
			.collect::<Result<_>>()?,
		Ok(Value::Bool(_)) | Err(_) => default(),
		Ok(other) => bevybail!(
			"`required` lists property names, and `{other:?}` is not a list"
		),
	};
	let fields = match map.get("properties") {
		Ok(properties) => properties
			.as_map()?
			.iter()
			.map(|(key, descriptor)| {
				named_field(
					defs,
					key,
					descriptor,
					required.contains(key.as_str()),
				)
			})
			.collect::<Result<Vec<_>>>()?,
		Err(_) => default(),
	};
	ValueSchema::Struct(StructSchema {
		name: None,
		description: None,
		allow_additional,
		fields,
	})
	.xok()
}

/// One property, its `title` its label and its `description` its own.
fn named_field(
	defs: &Definitions,
	key: &SmolStr,
	descriptor: &Value,
	required: bool,
) -> Result<NamedFieldSchema> {
	let map = descriptor.as_map().ok();
	let annotation = |keyword: &str| {
		map.and_then(|map| str_field(map, keyword))
			.map(SmolStr::from)
	};
	NamedFieldSchema {
		key: key.clone(),
		required,
		label: annotation("title"),
		description: annotation("description"),
		on_missing: on_missing(descriptor)?,
		write: write_policy(descriptor)?,
		schema: read(defs, descriptor, Position::Field)?,
	}
	.xok()
}

/// An `array`: a [`TupleSchema`] of its `prefixItems`, else a [`ListSchema`]
/// of its `items` with the size and uniqueness constraints.
fn array_schema(defs: &Definitions, map: &Map) -> Result<ValueSchema> {
	if let Ok(prefix) = map.get("prefixItems") {
		if !matches!(map.get("items"), Ok(Value::Bool(false))) {
			bevybail!(
				"`prefixItems` reads as a tuple, so `items` must be `false`"
			);
		}
		if let Some(keyword) = ["minItems", "maxItems", "uniqueItems"]
			.into_iter()
			.find(|keyword| map.contains(keyword))
		{
			bevybail!(
				"`{keyword}` cannot apply to a tuple, its arity is fixed"
			);
		}
		let fields = prefix
			.as_list()?
			.iter()
			.map(|item| {
				UnnamedFieldSchema {
					required: true,
					description: item
						.as_map()
						.ok()
						.and_then(|map| str_field(map, "description"))
						.map(SmolStr::from),
					schema: read(defs, item, Position::Field)?,
				}
				.xok()
			})
			.collect::<Result<Vec<_>>>()?;
		return ValueSchema::Tuple(TupleSchema {
			name: None,
			description: None,
			fields,
		})
		.xok();
	}
	let item = match map.get("items") {
		Ok(items) => read(defs, items, Position::Own)?,
		Err(_) => ValueSchema::Any,
	};
	ValueSchema::List(ListSchema {
		item: Box::new(item),
		min_items: usize_field(map, "minItems")?,
		max_items: usize_field(map, "maxItems")?,
		unique: flag(map, "uniqueItems"),
	})
	.xok()
}

/// An `enum`: the names of an [`EnumSchema`]'s unit variants, so it lists
/// strings and types a string, if it says.
fn enum_of_names(map: &Map) -> Result<ValueSchema> {
	if let Some(kind) = str_field(map, "type")
		&& kind != "string"
	{
		bevybail!(
			"an `enum` lists variant names, so it cannot apply to a `{kind}`"
		);
	}
	let variants = map
		.get("enum")?
		.as_list()?
		.iter()
		.map(|name| match name {
			Value::Str(name) => VariantSchema {
				name: name.clone(),
				payload: None,
			}
			.xok(),
			other => bevybail!(
				"an `enum` lists variant names, and `{other:?}` is not a string"
			),
		})
		.collect::<Result<Vec<_>>>()?;
	ValueSchema::Enum(EnumSchema {
		name: None,
		description: None,
		variants,
	})
	.xok()
}

/// A `oneOf` or `anyOf`, by `keyword`: the one arm of an `anyOf`, the wrapper
/// the export puts an annotated `$ref` in; a null-or-schema pair, the
/// export's optional; else every arm a variant of an externally tagged enum,
/// a `const` name for a unit variant and a one-key object for one carrying a
/// payload. Both keywords read alike since the arms of each shape exclude one
/// another, and strict mode rewrites every `oneOf` as an `anyOf`.
fn union(defs: &Definitions, map: &Map, keyword: &str) -> Result<ValueSchema> {
	let arms = map.get(keyword)?.as_list()?;
	if let ([arm], "anyOf") = (arms.as_slice(), keyword) {
		return read(defs, arm, Position::Own);
	}
	let is_null = |arm: &Value| {
		arm.as_map().is_ok_and(|arm| {
			str_field(arm, "type") == Some("null") && arm.len() == 1
		})
	};
	if let [first, second] = arms.as_slice()
		&& (is_null(first) || is_null(second))
	{
		let inner = if is_null(first) { second } else { first };
		return ValueSchema::Optional(Box::new(read(
			defs,
			inner,
			Position::Own,
		)?))
		.xok();
	}
	let variants = arms
		.iter()
		.map(|arm| variant_arm(defs, keyword, arm))
		.collect::<Result<Vec<_>>>()?;
	ValueSchema::Enum(EnumSchema {
		name: None,
		description: None,
		variants,
	})
	.xok()
}

/// One arm of an externally tagged enum's `oneOf` or `anyOf`.
fn variant_arm(
	defs: &Definitions,
	keyword: &str,
	arm: &Value,
) -> Result<VariantSchema> {
	let refusal = || {
		bevyhow!(
			"`{keyword}` reads as an optional value or an externally tagged enum, and {arm:?} is neither a `const` name nor a one-key object"
		)
	};
	let arm = arm.as_map().map_err(|_| refusal())?;
	if let Ok(Value::Str(name)) = arm.get("const") {
		return VariantSchema {
			name: name.clone(),
			payload: None,
		}
		.xok();
	}
	let properties = arm
		.get("properties")
		.ok()
		.and_then(|properties| properties.as_map().ok())
		.ok_or_else(refusal)?;
	let [(name, payload)] = properties.iter().collect::<Vec<_>>()[..] else {
		return Err(refusal());
	};
	VariantSchema {
		name: name.clone(),
		payload: Some(read(defs, payload, Position::Own)?),
	}
	.xok()
}

/// The compact shorthand: an object mapping each prop name to a descriptor, with
/// a per-field `required` flag read off each descriptor.
fn shorthand_schema(defs: &Definitions, map: &Map) -> Result<ValueSchema> {
	let fields = map
		.iter()
		.map(|(key, descriptor)| {
			named_field(
				defs,
				key,
				descriptor,
				descriptor
					.as_map()
					.is_ok_and(|fields| flag(fields, "required")),
			)
		})
		.collect::<Result<Vec<_>>>()?;
	Ok(ValueSchema::Struct(StructSchema {
		name: None,
		description: None,
		allow_additional: false,
		fields,
	}))
}

/// The primitive a descriptor name declares, else the shape it refers to.
fn primitive_or_reference(
	defs: &Definitions,
	name: &str,
) -> Result<ValueSchema> {
	match ValueSchema::primitive_by_name(name) {
		Some(schema) => schema.xok(),
		None => defs.read(name),
	}
}

/// Read a field descriptor's `"default"`, the value it has when absent.
fn on_missing(descriptor: &Value) -> Result<Option<OnMissing>> {
	let Ok(map) = descriptor.as_map() else {
		return Ok(None);
	};
	map.get("default")
		.ok()
		.map(|value| OnMissing::Default(value.clone()))
		.xok()
}

/// A field's `"write"` keyword: the [`WritePolicy`] its controls write
/// under, by variant name (`"Blur"`), absent for the kind's default.
fn write_policy(descriptor: &Value) -> Result<Option<WritePolicy>> {
	let Some(policy) = descriptor
		.as_map()
		.ok()
		.and_then(|map| map.get("write").ok())
	else {
		return Ok(None);
	};
	match policy.as_str()? {
		"Input" => WritePolicy::Input,
		"Blur" => WritePolicy::Blur,
		"Action" => WritePolicy::Action,
		other => bevybail!(
			"unknown write policy `{other}`: expected `Input`, `Blur` or `Action`"
		),
	}
	.xmap(Some)
	.xok()
}

/// Read a boolean keyword, defaulting to `false` when absent or non-boolean.
fn flag(map: &Map, key: &str) -> bool {
	map.get(key)
		.and_then(|value| value.as_bool())
		.unwrap_or(false)
}

/// Read a string keyword, if present.
fn str_field<'a>(map: &'a Map, key: &str) -> Option<&'a str> {
	map.get(key).ok().and_then(|value| value.as_str().ok())
}

/// Read an unsigned-integer keyword as a `usize`, if present, refusing one
/// that is not.
fn usize_field(map: &Map, key: &str) -> Result<Option<usize>> {
	map.get(key)
		.ok()
		.map(|value| {
			value.as_u64().map(|value| value as usize).map_err(|_| {
				bevyhow!("`{key}` is a count, and `{value:?}` is not one")
			})
		})
		.transpose()
}

/// Read a numeric keyword, if present, refusing one that is not a number.
fn number_field(map: &Map, key: &str) -> Result<Option<f64>> {
	map.get(key)
		.ok()
		.map(|value| {
			value.as_f64().map_err(|_| {
				bevyhow!("`{key}` is a number, and `{value:?}` is not one")
			})
		})
		.transpose()
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	fn parse(json: &str) -> Result<ValueSchema> { ValueSchema::from_json(json) }

	#[crate::test]
	fn shorthand_struct() {
		let ValueSchema::Struct(schema) = parse(
			r#"{ "label": "string", "count": { "type": "i64", "required": true } }"#,
		)
		.unwrap() else {
			panic!("expected struct");
		};
		schema.fields.len().xpect_eq(2);
		let count = schema
			.fields
			.iter()
			.find(|field| field.key == "count")
			.unwrap();
		count.required.xpect_true();
		matches!(count.schema, ValueSchema::I64(_)).xpect_true();
	}

	/// A `write` keyword declares the field's policy; absent, the kind's
	/// default applies at the control.
	#[crate::test]
	fn write_keyword() {
		let ValueSchema::Struct(schema) = parse(
			r#"{ "label": { "type": "string", "write": "Blur" }, "note": "string" }"#,
		)
		.unwrap() else {
			panic!("expected struct");
		};
		schema.fields[0].write.xpect_eq(Some(WritePolicy::Blur));
		schema.fields[1].write.xpect_none();
	}

	#[crate::test]
	fn standard_object() {
		let ValueSchema::Struct(schema) = parse(
			r#"{
			"type": "object",
			"required": ["name"],
			"properties": {
				"name": { "type": "string" },
				"tags": { "type": "array", "items": { "type": "string" } }
			}
		}"#,
		)
		.unwrap() else {
			panic!("expected struct");
		};
		schema.fields.len().xpect_eq(2);
		let name = schema
			.fields
			.iter()
			.find(|field| field.key == "name")
			.unwrap();
		name.required.xpect_true();
		let tags = schema
			.fields
			.iter()
			.find(|field| field.key == "tags")
			.unwrap();
		matches!(tags.schema, ValueSchema::List(_)).xpect_true();
	}

	/// A `$ref` into the document's own `$defs` is read in place, named as it
	/// is defined, and a def id nothing here defines is a reference.
	#[crate::test]
	fn a_ref_is_read_in_place() {
		let schema = parse(
			r##"{
				"type": "object",
				"properties": {
					"rows": { "items": { "$ref": "#/$defs/TodoItem" } },
					"theme": { "$ref": "com.example.site#theme" }
				},
				"$defs": { "TodoItem": { "properties": { "done": "bool" } } }
			}"##,
		)
		.unwrap();
		schema
			.get_field_schema(&[
				FieldSegment::key("rows"),
				FieldSegment::index(0),
			])
			.unwrap()
			.into_owned()
			.xpect_eq(ValueSchema::Struct(StructSchema {
				name: Some("TodoItem".into()),
				fields: vec![
					NamedFieldSchema::new("done", ValueSchema::Bool(default()))
						.optional(),
				],
				..default()
			}));
		field(&schema, "theme")
			.schema
			.xpect_eq(ValueSchema::reference(def_id!(
				"com.example.site#theme"
			)));
	}

	/// A shape within its own is referred to by def id, so one with no def id
	/// is refused, as is a name nothing defines.
	#[crate::test]
	fn a_shape_containing_itself_is_named_by_def_id() {
		let nested = |name: &str| {
			format!(
				r##"{{
					"$ref": "#/$defs/{name}",
					"$defs": {{ "{name}": {{ "properties": {{
						"children": {{ "items": {{ "$ref": "#/$defs/{name}" }} }}
					}} }} }}
				}}"##
			)
		};
		parse(&nested("com.example.site#node"))
			.unwrap()
			.get_field_schema(&[
				FieldSegment::key("children"),
				FieldSegment::index(0),
			])
			.unwrap()
			.into_owned()
			.xpect_eq(ValueSchema::reference(def_id!("com.example.site#node")));
		parse(&nested("Node"))
			.unwrap_err()
			.to_string()
			.xpect_contains("`Node` contains itself");
		parse(r#"{ "type": "TodoItem" }"#)
			.unwrap_err()
			.to_string()
			.xpect_contains("`TodoItem` names no schema");
	}

	/// The field schema at `key` of a struct schema.
	fn field<'a>(schema: &'a ValueSchema, key: &str) -> &'a NamedFieldSchema {
		let ValueSchema::Struct(schema) = schema else {
			panic!("expected struct, got {schema:?}");
		};
		schema.fields.iter().find(|field| field.key == key).unwrap()
	}

	/// The numeric facts lower to the same constraints by every spelling: a
	/// standard JSON Schema, beet's shorthand and a reflected attribute.
	#[crate::test]
	fn every_spelling_of_a_bound_agrees() {
		#[derive(Reflect)]
		struct Stem {
			#[reflect(@NumberBounds::range(0., 1.).with_step(0.25))]
			height: f64,
		}
		let external = parse(
			r#"{ "type": "object", "required": ["height"], "properties": {
				"height": { "type": "number", "minimum": 0, "maximum": 1, "multipleOf": 0.25 }
			} }"#,
		)
		.unwrap();
		let authored = parse(
			r#"{ "height": { "type": "f64", "required": true, "minimum": 0, "maximum": 1, "multipleOf": 0.25 } }"#,
		)
		.unwrap();
		let reflected = ValueSchema::of::<Stem>();
		let bounds = NumberBounds::range(0., 1.).with_step(0.25);
		for schema in [&external, &authored, &reflected] {
			NumberBounds::of(&field(schema, "height").schema)
				.unwrap()
				.xpect_eq(bounds);
		}
		field(&external, "height")
			.schema
			.clone()
			.xpect_eq(field(&reflected, "height").schema.clone());
	}

	#[crate::test]
	fn integer_bounds() {
		parse(r#"{ "type": "integer", "minimum": -3, "maximum": 9 }"#)
			.unwrap()
			.xpect_eq(
				NumberBounds::range(-3., 9.)
					.apply(ValueSchema::I64(default()))
					.unwrap(),
			);
	}

	/// An `enum` of names is the unit enum a reflected one is.
	#[crate::test]
	fn enum_of_names() {
		#[derive(Reflect)]
		#[allow(dead_code)]
		enum Role {
			Engineer,
			Designer,
		}
		let ValueSchema::Enum(reflected) = ValueSchema::of::<Role>() else {
			panic!("expected enum");
		};
		for json in [
			r#"{ "type": "string", "enum": ["Engineer", "Designer"] }"#,
			r#"{ "enum": ["Engineer", "Designer"] }"#,
		] {
			let ValueSchema::Enum(read) = parse(json).unwrap() else {
				panic!("expected enum");
			};
			read.variants.clone().xpect_eq(reflected.variants.clone());
		}
	}

	/// At a property, `title` and `description` are the field's label and
	/// description; at the root, a composite's name and documentation.
	#[crate::test]
	fn titles_and_descriptions() {
		let schema = parse(
			r#"{
			"type": "object",
			"title": "Logo",
			"description": "The logo's knobs.",
			"properties": {
				"stroke_width": {
					"type": "number",
					"title": "Stroke",
					"description": "Line weight in pixels."
				},
				"stem": {
					"type": "object",
					"title": "Stem",
					"description": "The upright.",
					"properties": { "height": { "type": "number" } }
				}
			}
		}"#,
		)
		.unwrap();
		let ValueSchema::Struct(root) = &schema else {
			panic!("expected struct");
		};
		root.name.clone().xpect_eq(Some("Logo".into()));
		root.description
			.clone()
			.xpect_eq(Some("The logo's knobs.".into()));
		let stroke = field(&schema, "stroke_width");
		stroke.label.clone().xpect_eq(Some("Stroke".into()));
		stroke
			.description
			.clone()
			.xpect_eq(Some("Line weight in pixels.".into()));
		// the nested object's annotations are the field's, not its own
		let stem = field(&schema, "stem");
		stem.label.clone().xpect_eq(Some("Stem".into()));
		stem.description
			.clone()
			.xpect_eq(Some("The upright.".into()));
		stem.schema.name().xpect_none();
		stem.schema.description().xpect_none();
	}

	/// A fact refuses where it cannot apply, and a constraint with no
	/// equivalent refuses rather than being dropped.
	#[crate::test]
	fn refuses_what_it_cannot_hold() {
		for (json, expected) in [
			(
				r#"{ "type": "string", "minimum": 1 }"#,
				"cannot apply to a `String`",
			),
			(r#"{ "type": "integer", "maximum": 0.5 }"#, "not an integer"),
			(
				r#"{ "type": "number", "minimum": "zero" }"#,
				"`minimum` is a number",
			),
			(r#"{ "type": "number", "multipleOf": 0 }"#, "not positive"),
			(
				r#"{ "type": "integer", "enum": [1, 2] }"#,
				"cannot apply to a `integer`",
			),
			(r#"{ "enum": ["a", 2] }"#, "is not a string"),
			(
				r#"{ "type": "number", "minLength": 1 }"#,
				"`minLength` constrains a string",
			),
			(
				r#"{ "type": "string", "minItems": 1 }"#,
				"`minItems` constrains a list",
			),
			(
				r#"{ "type": "number", "exclusiveMinimum": 0 }"#,
				"`exclusiveMinimum`",
			),
			(r#"{ "type": "string", "pattern": "^a" }"#, "`pattern`"),
			(
				r#"{ "anyOf": [{ "type": "string" }, { "type": "number" }] }"#,
				"`anyOf` reads as",
			),
			(
				r#"{ "oneOf": [{ "type": "string" }, { "type": "number" }] }"#,
				"`oneOf` reads as",
			),
			(
				r#"{ "type": "array", "prefixItems": [{ "type": "string" }], "items": false, "minItems": 1 }"#,
				"cannot apply to a tuple",
			),
			(
				r#"{ "type": "object", "properties": {}, "additionalProperties": { "type": "string" } }"#,
				"typed `additionalProperties`",
			),
		] {
			parse(json)
				.unwrap_err()
				.to_string()
				.xpect_contains(expected);
		}
	}

	/// The empty schema and a bare `object` admit anything, and
	/// `additionalProperties` alone types a map's values.
	#[crate::test]
	fn open_objects_are_maps() {
		parse("{}").unwrap().xpect_eq(ValueSchema::Any);
		parse(r#"{ "type": "object" }"#)
			.unwrap()
			.xpect_eq(ValueSchema::Map(MapSchema::uniform(ValueSchema::Any)));
		parse(
			r#"{ "type": "object", "additionalProperties": { "type": "boolean" } }"#,
		)
		.unwrap()
		.xpect_eq(ValueSchema::Map(MapSchema::uniform(ValueSchema::Bool(
			default(),
		))));
	}

	/// Everything the export writes reads back as the schema it came from.
	#[crate::test]
	fn reads_back_what_the_export_writes() {
		let bounded =
			|schema, bounds: NumberBounds| bounds.apply(schema).unwrap();
		let schema = ValueSchema::Struct(StructSchema {
			name: Some("Logo".into()),
			description: Some("The logo's knobs.".into()),
			allow_additional: false,
			fields: vec![
				NamedFieldSchema::new(
					"stroke_width",
					bounded(
						ValueSchema::F64(default()),
						NumberBounds::range(0.5, 8.).with_step(0.5),
					),
				)
				.with_label("Stroke")
				.with_description("Line weight in pixels.")
				.with_on_missing(OnMissing::Default(Value::Float(2.))),
				NamedFieldSchema::new(
					"count",
					bounded(
						ValueSchema::I64(default()),
						NumberBounds::default().with_min(1.),
					),
				),
				NamedFieldSchema::new(
					"email",
					ValueSchema::String(
						StringSchema::default()
							.with(StringConstraint::MinLength {
								value: 3,
								behavior: ConstraintBehavior::Error,
							})
							.with(StringConstraint::MaxLength {
								value: 64,
								behavior: ConstraintBehavior::Error,
							})
							.with(StringConstraint::Email),
					),
				),
				NamedFieldSchema::new(
					"token",
					ValueSchema::String(StringSchema::default().sensitive()),
				),
				NamedFieldSchema::new(
					"note",
					ValueSchema::Optional(Box::new(ValueSchema::String(
						default(),
					))),
				)
				.optional(),
				NamedFieldSchema::new(
					"tags",
					ValueSchema::List(ListSchema {
						item: Box::new(ValueSchema::String(default())),
						min_items: Some(1),
						max_items: Some(4),
						unique: true,
					}),
				),
				NamedFieldSchema::new(
					"pair",
					ValueSchema::Tuple(TupleSchema {
						name: None,
						description: None,
						fields: vec![
							UnnamedFieldSchema {
								required: true,
								description: Some("The key.".into()),
								schema: ValueSchema::String(default()),
							},
							UnnamedFieldSchema {
								required: true,
								description: None,
								schema: ValueSchema::Bool(default()),
							},
						],
					}),
				),
				NamedFieldSchema::new(
					"flags",
					ValueSchema::Map(MapSchema::uniform(ValueSchema::Bool(
						default(),
					))),
				),
				NamedFieldSchema::new(
					"shape",
					ValueSchema::Enum(EnumSchema {
						name: None,
						description: None,
						variants: vec![
							VariantSchema {
								name: "Round".into(),
								payload: None,
							},
							VariantSchema {
								name: "Square".into(),
								payload: Some(ValueSchema::F64(default())),
							},
						],
					}),
				),
				NamedFieldSchema::new(
					"tone",
					ValueSchema::Enum(EnumSchema {
						name: None,
						description: None,
						variants: vec![
							VariantSchema {
								name: "Light".into(),
								payload: None,
							},
							VariantSchema {
								name: "Dark".into(),
								payload: None,
							},
						],
					}),
				),
			],
		});
		ValueSchema::from_value(
			&JsonSchema::try_from_schema(&schema).unwrap().into_inner(),
		)
		.unwrap()
		.xpect_eq(schema);
	}

	/// Strict mode writes every `oneOf` as an `anyOf`, which reads the same.
	#[crate::test]
	fn any_of_reads_as_one_of() {
		for keyword in ["oneOf", "anyOf"] {
			parse(&format!(
				r#"{{ "{keyword}": [{{ "type": "null" }}, {{ "type": "boolean" }}] }}"#
			))
			.unwrap()
			.xpect_eq(ValueSchema::Optional(Box::new(ValueSchema::Bool(
				default(),
			))));
			let ValueSchema::Enum(schema) = parse(&format!(
				r#"{{ "{keyword}": [
					{{ "const": "Round" }},
					{{ "type": "object", "properties": {{ "Square": {{ "type": "number" }} }} }}
				] }}"#
			))
			.unwrap() else {
				panic!("expected enum");
			};
			schema.variants[1]
				.payload
				.clone()
				.xpect_eq(Some(ValueSchema::F64(default())));
		}
	}

	/// The shorthand's `required` flag on an object-typed field is the
	/// field's, not a list of the object's own properties.
	#[crate::test]
	fn a_required_object_field_in_the_shorthand() {
		let schema = parse(
			r#"{ "stem": { "type": "object", "required": true, "properties": { "height": "f64" } } }"#,
		)
		.unwrap();
		let stem = field(&schema, "stem");
		stem.required.xpect_true();
		field(&stem.schema, "height").required.xpect_false();
	}
}
