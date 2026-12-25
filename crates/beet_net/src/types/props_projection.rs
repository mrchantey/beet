//! [`PropsProjection`]: which of a document's fields an adapter opts in as
//! params, shared by [`RequestProps`] and [`RecordParams`].
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::reflect::TypeInfo;

/// Which fields of a root schema an adapter reads as params: every field
/// narrowed by `only` and `except`, the pinned paths left out, and the whole
/// root under `key` where it is set (design items 308 and 309).
#[derive(Debug, Clone, Copy)]
pub(crate) struct PropsProjection<'a> {
	/// The top level fields read, every field when empty.
	pub only: &'a [SmolStr],
	/// The top level fields not read.
	pub except: &'a [SmolStr],
	/// The dotted paths fixed to the base's values.
	pub pin: &'a [SmolStr],
	/// The root's request name.
	pub key: Option<&'a SmolStr>,
	/// The adapter named in a refusal, ie `RequestProps`.
	pub adapter: &'static str,
}

impl PropsProjection<'_> {
	/// How deep [`prepared`](Self::prepared) follows references, so a
	/// recursive schema ends.
	const MAX_DEPTH: usize = 8;

	/// The params of the prepared root `schema`, each pin holding its value
	/// in `base`.
	///
	/// ## Errors
	///
	/// Errors when `only`, `except` or `pin` names no field of the schema, a
	/// pin has no value in `base`, a non-object root has no `key` or narrows
	/// its fields, or a field name is no param name.
	pub fn inputs(
		&self,
		schema: &ValueSchema,
		base: Option<&Value>,
	) -> Result<DocumentInputs> {
		let ValueSchema::Struct(root) = schema else {
			let Some(key) = self.key else {
				bevybail!(
					"a document whose props are {} takes a `key`, its request name, ie `{{{}{{key: \"value\"}}}}`",
					schema.to_string().to_lowercase(),
					self.adapter
				);
			};
			if !self.only.is_empty()
				|| !self.except.is_empty()
				|| !self.pin.is_empty()
			{
				bevybail!(
					"`only`, `except` and `pin` name fields, which a document whose props are {} has none of",
					schema.to_string().to_lowercase()
				);
			}
			return DocumentInputs::new(
				[NamedFieldSchema::new(key.clone(), schema.clone())],
				[],
			);
		};
		for name in self.only.iter().chain(self.except) {
			Self::assert_field(root, name)?;
		}
		let pins = self
			.pin
			.iter()
			.map(|pin| self.pin_of(root, base, pin))
			.collect::<Result<Vec<_>>>()?;
		let fields = root
			.fields
			.iter()
			.filter(|field| {
				(self.only.is_empty() || self.only.contains(&field.key))
					&& !self.except.contains(&field.key)
					&& !self.pin.contains(&field.key)
			})
			.map(|field| {
				let mut field = field.clone();
				self.strip_pins(&mut field, &[]);
				field
			})
			.collect::<Vec<_>>();
		match self.key {
			None => DocumentInputs::new(fields, pins),
			Some(key) => DocumentInputs::new(
				[NamedFieldSchema::new(
					key.clone(),
					ValueSchema::Struct(StructSchema {
						fields,
						..root.clone()
					}),
				)],
				pins,
			),
		}
	}

	/// The resolution's base holding `root`, the whole props: the map
	/// itself, or under `key`.
	///
	/// ## Errors
	///
	/// Errors when an object root is no object.
	pub fn base(&self, root: Value) -> Result<Map> {
		match (self.key, root) {
			(Some(key), root) => {
				let mut map = Map::default();
				map.insert(key.clone(), root);
				map.xok()
			}
			(None, Value::Map(map)) => map.xok(),
			(None, other) => bevybail!(
				"the props of a document with fields are an object, not {}",
				other.kind()
			),
		}
	}

	/// The root of `resolved`, a value [`base`](Self::base) shaped.
	pub fn root(&self, mut resolved: Map) -> Option<Value> {
		match self.key {
			None => Value::Map(resolved).xsome(),
			Some(key) => resolved.0.shift_remove(key.as_str()),
		}
	}

	/// `schema` with each reference followed through `resolver`, but one
	/// naming a Rust type, which a param reads by that type's parser. A
	/// struct no parser reads has no spelling but its fields', so it is
	/// followed too, each field a param of its own (`?view.select=ada`).
	pub fn prepared(
		resolver: SchemaResolver,
		schema: &ValueSchema,
		depth: usize,
	) -> ValueSchema {
		let prepared =
			|schema: &ValueSchema| Self::prepared(resolver, schema, depth + 1);
		match schema {
			_ if depth > Self::MAX_DEPTH => schema.clone(),
			ValueSchema::Ref(_)
				if let Some(info) = resolver
					.types()
					.and_then(|types| schema.named_type(types)) =>
			{
				match LiteralParser::get(info.type_id()) {
					None if matches!(info, TypeInfo::Struct(_)) => {
						prepared(&ValueSchema::from_type_info(info))
					}
					_ => schema.clone(),
				}
			}
			ValueSchema::Ref(schema_ref) => match resolver.follow(schema_ref) {
				Some(target) => prepared(target),
				None => schema.clone(),
			},
			ValueSchema::Optional(inner) => {
				ValueSchema::Optional(Box::new(prepared(inner)))
			}
			ValueSchema::Struct(root) => ValueSchema::Struct(StructSchema {
				fields: root
					.fields
					.iter()
					.map(|field| NamedFieldSchema {
						schema: prepared(&field.schema),
						..field.clone()
					})
					.collect(),
				..root.clone()
			}),
			ValueSchema::List(list) => ValueSchema::List(ListSchema {
				item: Box::new(prepared(&list.item)),
				..list.clone()
			}),
			ValueSchema::Map(MapSchema::Uniform { value }) => {
				ValueSchema::Map(MapSchema::uniform(prepared(value)))
			}
			other => other.clone(),
		}
	}

	/// Read each text value in `value` whose prepared `schema` names a Rust
	/// type through that type's parser into the form it stores as, ie a
	/// color's hex into the color.
	///
	/// ## Errors
	///
	/// Errors when a parser refuses its text or its value does not
	/// serialize.
	pub fn store(
		value: &mut Value,
		schema: &ValueSchema,
		types: &bevy::reflect::TypeRegistry,
	) -> Result {
		if let Some(info) = schema.named_type(types) {
			if let Value::Str(_) = value
				&& let Some(parsed) =
					LiteralParser::parse_type(info.type_id(), value)?
			{
				*value =
					reflect_value_ext::reflect_to_value(parsed.as_ref(), types)
						.ok_or_else(|| {
							bevyhow!(
								"`{}` does not serialize",
								info.type_path()
							)
						})?;
			}
			return Ok(());
		}
		match (schema, value) {
			(ValueSchema::Optional(inner), value) => {
				Self::store(value, inner, types)?
			}
			(ValueSchema::Struct(root), Value::Map(map)) => {
				for field in &root.fields {
					if let Some(value) = map.0.get_mut(field.key.as_str()) {
						Self::store(value, &field.schema, types)?;
					}
				}
			}
			(ValueSchema::List(list), Value::List(items)) => {
				for item in items {
					Self::store(item, &list.item, types)?;
				}
			}
			(
				ValueSchema::Map(MapSchema::Uniform { value: schema }),
				Value::Map(map),
			) => {
				for value in map.0.values_mut() {
					Self::store(value, schema, types)?;
				}
			}
			_ => {}
		}
		Ok(())
	}

	/// Refuse `name` unless it names a field of `root`.
	pub fn assert_field(root: &StructSchema, name: &str) -> Result {
		if root.fields.iter().any(|field| field.key == name) {
			return Ok(());
		}
		let near = str_ext::closest(
			name,
			root.fields.iter().map(|field| field.key.as_str()),
		);
		match near {
			Some(near) => {
				bevybail!(
					"the document has no field `{name}`, did you mean `{near}`?"
				)
			}
			None => bevybail!("the document has no field `{name}`"),
		}
	}

	/// The dotted `pin` at its path in the resolved value, holding its value
	/// in `base`, each segment checked against `root`.
	fn pin_of(
		&self,
		root: &StructSchema,
		base: Option<&Value>,
		pin: &str,
	) -> Result<ParamPin> {
		let mut schema = root;
		let mut value = base;
		let segments = pin.split('.').collect::<Vec<_>>();
		for (index, segment) in segments.iter().enumerate() {
			Self::assert_field(schema, segment)?;
			value = value.and_then(|value| value.get(segment));
			let field = schema
				.fields
				.iter()
				.find(|field| field.key == *segment)
				.unwrap();
			if index + 1 < segments.len() {
				schema = match &field.schema {
					ValueSchema::Struct(schema) => schema,
					other => bevybail!(
						"the pin `{pin}` passes `{segment}`, which is {} rather than an object",
						other.to_string().to_lowercase()
					),
				};
			}
		}
		let Some(value) = value else {
			bevybail!(
				"the pin `{pin}` has no value in the inline props, which a pin keeps"
			);
		};
		ParamPin {
			path: self
				.key
				.into_iter()
				.cloned()
				.chain(segments.into_iter().map(SmolStr::from))
				.collect(),
			value: value.clone(),
		}
		.xok()
	}

	/// Remove from `field`'s schema every nested field a dotted pin names,
	/// `prefix` the path above `field`.
	fn strip_pins(&self, field: &mut NamedFieldSchema, prefix: &[&str]) {
		let ValueSchema::Struct(schema) = &mut field.schema else {
			return;
		};
		let path = prefix
			.iter()
			.copied()
			.chain([field.key.as_str()])
			.collect::<Vec<_>>();
		let dotted = path.join(".");
		schema.fields.retain(|child| {
			!self
				.pin
				.iter()
				.any(|pin| *pin == format!("{dotted}.{}", child.key))
		});
		for child in &mut schema.fields {
			self.strip_pins(child, &path);
		}
	}
}

/// The document every adapter's tests read.
#[cfg(test)]
pub(super) mod fixture {
	use beet_core::prelude::*;

	/// A logo-shaped document: a mode, a nested stem and a list of tags.
	pub fn schema() -> ValueSchema {
		let field = NamedFieldSchema::new;
		ValueSchema::Struct(StructSchema {
			fields: vec![
				field("mode", ValueSchema::String(default()))
					.with_on_missing(OnMissing::Default("auto".into())),
				field(
					"stem",
					ValueSchema::Struct(StructSchema {
						fields: vec![
							field("height", ValueSchema::F64(default()))
								.with_on_missing(OnMissing::Default(value!(
									0.5
								))),
							field("width", ValueSchema::U64(default()))
								.with_on_missing(OnMissing::Zero),
						],
						..default()
					}),
				)
				.with_on_missing(OnMissing::Zero),
				field(
					"tags",
					ValueSchema::List(ListSchema {
						item: Box::new(ValueSchema::String(default())),
						..default()
					}),
				)
				.with_on_missing(OnMissing::Zero),
			],
			..default()
		})
	}
}
