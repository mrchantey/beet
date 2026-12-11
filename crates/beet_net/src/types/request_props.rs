//! [`RequestProps`]: a document's fields opted in as a route's inputs.
use crate::prelude::*;
use beet_core::prelude::*;

/// Opts the fields of an [`Instance`]'s document in as the inputs of the
/// route rendering it: spread on the `Instance`, its declarations derived
/// from the document's schema, so `--help`, a strict url space, a generated
/// route form and an agent tool see exactly what it reads, and no field list
/// is copied.
///
/// ```bsx
/// <Route path="logo" {PrefabPage}>
/// 	<template>
/// 		<Instance document="design/Logo.bsx" props={{mode: "auto"}}
/// 			{RequestProps{pin: ["mode"]}}/>
/// 	</template>
/// </Route>
/// ```
///
/// The request resolves over the inline props, its base: each occurrence in
/// order, then the defaults, then the pins, and the result is the props the
/// instance activates its document with. A request never writes a stored value.
///
/// - **Fields**: every field of the document's schema is an input, but the
///   pinned ones, narrowed by `only` and `except`, each name checked against
///   the schema.
/// - **Pins**: a pinned path keeps the value the inline props give and is no
///   input; the request setting it, beneath it or above it is refused.
/// - **`key`**: the root's request name, a parent segment for an object root
///   (`--logo.stem.height=0.8`) and required for a scalar or list root, which
///   reads as one param (`--count=4`, `?tags=a&tags=b`).
/// - **`body`**: a typed JSON body supplies the whole root, the occurrences
///   then overriding it.
///
/// A capture of the route's path naming an input assigns it, and a sensitive
/// field is never echoed. The request is read where the instance is built, so
/// it sits in a page built per request, a `PrefabPage`'s `<template>`
/// or a `ScenePage` document, at any depth of the documents it renders; built
/// outside a request it passes its inline props as written.
///
/// Its route declares what it reads either way: a document's request
/// instances are folded at compile into the package record's
/// [`RequestInputs`], which a route serving the document reads, and a
/// template's are declared where it is held.
///
/// [`Instance`]: beet_core::prelude::Instance
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
// read field by field, as authored: no `ReflectDeserialize`
#[cfg_attr(feature = "serde", reflect(SceneMeta))]
pub struct RequestProps {
	/// The top level fields that are inputs, every field when empty.
	#[reflect(default)]
	#[cfg_attr(
		feature = "serde",
		serde(default, skip_serializing_if = "Vec::is_empty")
	)]
	pub only: Vec<SmolStr>,
	/// The top level fields that are not inputs.
	#[reflect(default)]
	#[cfg_attr(
		feature = "serde",
		serde(default, skip_serializing_if = "Vec::is_empty")
	)]
	pub except: Vec<SmolStr>,
	/// The paths fixed to the inline props' values, dotted for a nested
	/// field, ie `stem.height`.
	#[reflect(default)]
	#[cfg_attr(
		feature = "serde",
		serde(default, skip_serializing_if = "Vec::is_empty")
	)]
	pub pin: Vec<SmolStr>,
	/// The root's request name, a parent segment for an object root and
	/// required for any other.
	#[reflect(default)]
	#[cfg_attr(
		feature = "serde",
		serde(default, skip_serializing_if = "Option::is_none")
	)]
	pub key: Option<SmolStr>,
	/// Whether a typed JSON body supplies the whole root.
	#[reflect(default)]
	#[cfg_attr(feature = "serde", serde(default))]
	pub body: bool,
	/// The request the instance is built for, captured as it is built.
	#[reflect(ignore)]
	#[cfg_attr(feature = "serde", serde(skip))]
	request: Option<PropsRequest>,
}

/// What a [`RequestProps`] reads of the request its instance is built for.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct PropsRequest {
	/// The request's params, in order.
	pub params: RequestParams,
	/// What the route's path captured.
	pub captures: PathCaptures,
	/// The request's body, where it has one.
	pub body: Option<MediaBytes>,
}

impl PropsRequest {
	/// What `parts` and `body` carry.
	pub fn new(parts: &RequestParts, body: Option<MediaBytes>) -> Self {
		Self {
			params: parts.params().clone(),
			captures: parts.captures().clone(),
			body,
		}
	}
}

impl RequestProps {
	/// The name its declarations go by, in `--help` and a conflict.
	pub const NAME: &'static str = "RequestProps";

	/// The request the instance is built for, if it is built for one.
	pub fn request(&self) -> Option<&PropsRequest> { self.request.as_ref() }

	/// Capture `request` as the one the instance is built for.
	pub fn set_request(&mut self, request: Option<PropsRequest>) {
		self.request = request;
	}

	/// The params this reads of a document of the root `schema` whose instance
	/// passes `inline`, as its route declares them.
	///
	/// ## Errors
	///
	/// Errors where the adapter does not fit the document, see
	/// [`inputs`](Self::inputs).
	pub fn declaration(
		&self,
		resolver: SchemaResolver,
		schema: &ValueSchema,
		inline: Option<&Value>,
	) -> Result<ParamsDeclaration> {
		self.inputs(resolver, schema, inline)?
			.declaration(resolver.types())
	}

	/// The contract this reads of a document of the root `schema` whose
	/// instance passes `inline`, its [`inputs`](Self::inputs), a named schema standing
	/// for a Rust type, a color among them, read by that type's parser
	/// ([`ParamContract::with_named_types`]).
	///
	/// ## Errors
	///
	/// Errors where the adapter does not fit the document, see
	/// [`inputs`](Self::inputs).
	pub fn contract(
		&self,
		resolver: SchemaResolver,
		schema: &ValueSchema,
		inline: Option<&Value>,
	) -> Result<ParamContract> {
		self.inputs(resolver, schema, inline)?
			.contract(resolver.types())
	}

	/// What this reads of a document of the root `schema` whose instance
	/// passes `inline`: one input per field, or the one `key` names, each optional,
	/// since the inline props are its base, and each pin's inline value. Each
	/// reference is followed through `resolver` but one naming a Rust type,
	/// which reads its authored spelling.
	///
	/// ## Errors
	///
	/// Errors when `only`, `except` or `pin` names no field of the schema, a
	/// pin has no inline value, a non-object root has no `key` or narrows
	/// its fields, or a field name is no param name.
	pub fn inputs(
		&self,
		resolver: SchemaResolver,
		schema: &ValueSchema,
		inline: Option<&Value>,
	) -> Result<DocumentInputs> {
		self.inputs_of(&Self::prepared(resolver, schema, 0), inline)
	}

	/// [`inputs`](Self::inputs) over the `schema` already prepared.
	fn inputs_of(
		&self,
		schema: &ValueSchema,
		inline: Option<&Value>,
	) -> Result<DocumentInputs> {
		let ValueSchema::Struct(root) = schema else {
			let Some(key) = &self.key else {
				bevybail!(
					"a document whose props are {} takes a `key`, its request name, ie `{{RequestProps{{key: \"value\"}}}}`",
					schema.to_string().to_lowercase()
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
		for name in self.only.iter().chain(&self.except) {
			Self::assert_field(root, name)?;
		}
		let pins = self
			.pin
			.iter()
			.map(|pin| self.pin_of(root, inline, pin))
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
				Self::strip_pins(&mut field, &self.pin, &[]);
				field
			})
			.collect::<Vec<_>>();
		match &self.key {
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

	/// The props an instance passing `inline` activates a document of the root
	/// `schema` with: `inline` as written where the instance is built for no
	/// request, else the request resolved over it, each value a named type
	/// read from its authored spelling into the form it stores as, ie a
	/// color's hex into the color.
	///
	/// ## Errors
	///
	/// Errors where the adapter does not fit the document, the body is no
	/// JSON value of the root's shape, or the request's params do not read.
	pub fn resolve(
		&self,
		resolver: SchemaResolver,
		schema: &ValueSchema,
		inline: Option<Value>,
	) -> Result<Option<Value>> {
		let Some(request) = &self.request else {
			return inline.xok();
		};
		let prepared = Self::prepared(resolver, schema, 0);
		let contract = self.contract(resolver, schema, inline.as_ref())?;
		let body = match (&request.body, self.body) {
			(Some(body), true) if !body.bytes().is_empty() => {
				MediaType::Json.deserialize::<Value>(body.bytes())?.xsome()
			}
			_ => None,
		};
		let params = contract
			.resolver()
			.with_captures(&request.captures)
			.with_complete(false);
		let params = match body {
			Some(body) => params.with_body(self.base(body)?),
			None => params.with_base(match inline {
				Some(inline) => self.base(inline)?,
				None => Map::default(),
			}),
		};
		let resolved = params.resolve(&request.params)?.value;
		let mut props = match &self.key {
			None => Value::Map(resolved).xsome(),
			Some(key) => resolved.0.get(key.as_str()).cloned(),
		};
		if let (Some(props), Some(types)) = (&mut props, resolver.types()) {
			Self::store(props, &prepared, types)?;
		}
		props.xok()
	}

	/// How deep [`prepared`](Self::prepared) follows references, so a
	/// recursive schema ends.
	const MAX_DEPTH: usize = 8;

	/// `schema` with each reference followed through `resolver`, but one
	/// naming a Rust type, which a param reads by that type's parser.
	fn prepared(
		resolver: SchemaResolver,
		schema: &ValueSchema,
		depth: usize,
	) -> ValueSchema {
		let prepared =
			|schema: &ValueSchema| Self::prepared(resolver, schema, depth + 1);
		match schema {
			_ if depth > Self::MAX_DEPTH => schema.clone(),
			ValueSchema::Ref(_)
				if resolver
					.types()
					.and_then(|types| schema.named_type(types))
					.is_some() =>
			{
				schema.clone()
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
	/// type through that type's parser into the form it stores as.
	fn store(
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

	/// The resolution's base holding `root`, the whole props: the map itself,
	/// or under `key`.
	fn base(&self, root: Value) -> Result<Map> {
		match (&self.key, root) {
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

	/// Refuse `name` unless it names a field of `root`.
	fn assert_field(root: &StructSchema, name: &str) -> Result {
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

	/// The dotted `pin` at its path in the resolved value, holding its inline
	/// value, each segment checked against `root`.
	fn pin_of(
		&self,
		root: &StructSchema,
		inline: Option<&Value>,
		pin: &str,
	) -> Result<ParamPin> {
		let mut schema = root;
		let mut value = inline;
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
				.iter()
				.cloned()
				.chain(segments.into_iter().map(SmolStr::from))
				.collect(),
			value: value.clone(),
		}
		.xok()
	}

	/// Remove from `field`'s schema every nested field a dotted pin names,
	/// `prefix` the path above `field`.
	fn strip_pins(
		field: &mut NamedFieldSchema,
		pins: &[SmolStr],
		prefix: &[&str],
	) {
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
			!pins
				.iter()
				.any(|pin| *pin == format!("{dotted}.{}", child.key))
		});
		for child in &mut schema.fields {
			Self::strip_pins(child, pins, &path);
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// A logo-shaped document: a mode, a nested stem and a list of tags.
	fn schema() -> ValueSchema {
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

	fn inline() -> Value {
		value!({ "mode": "light", "stem": { "height": 0.7, "width": 3 } })
	}

	/// `props` resolving the CLI `args` over `inline`.
	fn resolve(props: RequestProps, args: &str) -> Result<Option<Value>> {
		resolve_over(props, args, inline())
	}

	fn resolve_over(
		mut props: RequestProps,
		args: &str,
		inline: Value,
	) -> Result<Option<Value>> {
		props.set_request(Some(PropsRequest {
			params: CliArgs::parse(args).params,
			..default()
		}));
		props.resolve(default(), &schema(), Some(inline))
	}

	#[beet_core::test]
	fn every_field_is_an_input() {
		RequestProps::default()
			.contract(default(), &schema(), Some(&inline()))
			.unwrap()
			.fields()
			.iter()
			.map(|field| (field.key().to_string(), field.is_required()))
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				("mode".into(), false),
				("stem".into(), false),
				("tags".into(), false),
			]);
	}

	#[beet_core::test]
	fn resolves_over_the_inline_props() {
		resolve(default(), "--stem.height=0.8 --tags=a --tags=b")
			.unwrap()
			.unwrap()
			.xpect_eq(value!({
				"mode": "light",
				"stem": { "height": 0.8, "width": 3 },
				"tags": ["a", "b"]
			}));
		// a removal reverts to the document's default, not the inline value
		resolve(default(), "--mode:=")
			.unwrap()
			.unwrap()
			.get("mode")
			.unwrap()
			.clone()
			.xpect_eq(Value::str("auto"));
	}

	#[beet_core::test]
	fn passes_the_inline_props_outside_a_request() {
		RequestProps::default()
			.resolve(default(), &schema(), Some(inline()))
			.unwrap()
			.xpect_eq(Some(inline()));
	}

	#[beet_core::test]
	fn narrows_the_inputs() {
		let keys = |props: RequestProps| {
			props
				.contract(default(), &schema(), Some(&inline()))
				.unwrap()
				.fields()
				.iter()
				.map(|field| field.key().to_string())
				.collect::<Vec<_>>()
		};
		keys(RequestProps {
			only: vec!["stem".into()],
			..default()
		})
		.xpect_eq(vec!["stem".to_string()]);
		keys(RequestProps {
			except: vec!["stem".into()],
			..default()
		})
		.xpect_eq(vec!["mode".to_string(), "tags".into()]);
		RequestProps {
			only: vec!["stam".into()],
			..default()
		}
		.contract(default(), &schema(), Some(&inline()))
		.unwrap_err()
		.to_string()
		.xpect_contains("no field `stam`, did you mean `stem`?");
	}

	#[beet_core::test]
	fn pins_keep_the_inline_value() {
		let props = RequestProps {
			pin: vec!["mode".into(), "stem.height".into()],
			..default()
		};
		resolve(props.clone(), "--stem.width=9")
			.unwrap()
			.unwrap()
			.xpect_eq(value!({
				"mode": "light",
				"stem": { "height": 0.7, "width": 9 },
				"tags": []
			}));
		resolve(props.clone(), "--mode=dark")
			.unwrap_err()
			.to_string()
			.xpect_contains("`--mode` is pinned");
		resolve(props.clone(), "--stem.height=0.1")
			.unwrap_err()
			.to_string()
			.xpect_contains("`--stem.height` is pinned");
		// a pinned nested field is no input
		let contract = props
			.contract(default(), &schema(), Some(&inline()))
			.unwrap();
		let ValueSchema::Struct(stem) = contract.fields()[0].schema() else {
			panic!("stem is a struct");
		};
		stem.fields
			.iter()
			.map(|field| field.key.as_str())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["width"]);
		// a pin keeps a value the inline props must give
		RequestProps {
			pin: vec!["tags".into()],
			..default()
		}
		.contract(default(), &schema(), Some(&inline()))
		.unwrap_err()
		.to_string()
		.xpect_contains("the pin `tags` has no value in the inline props");
	}

	#[beet_core::test]
	fn a_key_is_a_parent_segment() {
		resolve(
			RequestProps {
				key: Some("logo".into()),
				..default()
			},
			"--logo.stem.height=0.8",
		)
		.unwrap()
		.unwrap()
		.get("stem")
		.unwrap()
		.clone()
		.xpect_eq(value!({ "height": 0.8, "width": 3 }));
	}

	#[beet_core::test]
	fn scalar_and_list_roots_take_a_key() {
		let count = ValueSchema::U64(default());
		let mut props = RequestProps {
			key: Some("count".into()),
			..default()
		};
		props.set_request(Some(PropsRequest {
			params: CliArgs::parse("--count=4").params,
			..default()
		}));
		props
			.resolve(default(), &count, Some(value!(1)))
			.unwrap()
			.xpect_eq(Some(value!(4)));
		let tags = ValueSchema::List(ListSchema {
			item: Box::new(ValueSchema::String(default())),
			..default()
		});
		let mut props = RequestProps {
			key: Some("tags".into()),
			..default()
		};
		props.set_request(Some(PropsRequest {
			params: RequestParams::parse_query("tags=a&tags=b"),
			..default()
		}));
		props
			.resolve(default(), &tags, Some(value!(["z"])))
			.unwrap()
			.xpect_eq(Some(value!(["a", "b"])));
		RequestProps::default()
			.contract(default(), &count, None)
			.unwrap_err()
			.to_string()
			.xpect_contains("takes a `key`");
	}

	#[cfg(feature = "json")]
	#[beet_core::test]
	fn a_body_supplies_the_root() {
		let mut props = RequestProps {
			body: true,
			..default()
		};
		props.set_request(Some(PropsRequest {
			params: CliArgs::parse("--tags=b").params,
			body: Some(MediaBytes::new_json(r#"{"mode":"dark","tags":["a"]}"#)),
			..default()
		}));
		props
			.resolve(default(), &schema(), Some(inline()))
			.unwrap()
			.unwrap()
			.xpect_eq(value!({
				"mode": "dark",
				"stem": { "height": 0.5, "width": 0 },
				"tags": ["a", "b"]
			}));
	}
}
