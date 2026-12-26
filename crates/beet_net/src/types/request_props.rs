//! [`RequestProps`]: a document's fields opted in as a route's inputs.
use super::props_projection::PropsProjection;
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
/// 		<Instance document="design/Logo.bsx" props={mode: "auto"}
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

/// What a [`RequestProps`]'s request was read by and laid over, set beside the
/// [`Props`] its instance was built with: what an address of the same page
/// with other props is written from, so a document links to itself changed.
/// A clone is built for its own request, so it is never cloned.
///
/// ```
/// # use beet_net::prelude::*;
/// # use beet_core::prelude::*;
/// let schema = ValueSchema::Struct(StructSchema {
/// 	fields: vec![NamedFieldSchema::new(
/// 		"mode",
/// 		ValueSchema::String(default()),
/// 	)],
/// 	..default()
/// });
/// let mut props = RequestProps::default();
/// props.set_request(Some(PropsRequest {
/// 	params: RequestParams::parse_query("lang=en&mode=dark"),
/// 	..default()
/// }));
/// let binding = props
/// 	.binding(default(), &schema, value!({ "mode": "auto" }))
/// 	.unwrap()
/// 	.unwrap();
/// let query = |props: Value| binding.params(&props).unwrap().to_query();
/// query(value!({ "mode": "light" })).xpect_eq("lang=en&mode=light");
/// // what the page holds with no param is left out
/// query(value!({ "mode": "auto" })).xpect_eq("lang=en");
/// // as is what its document reads a field it leaves out as
/// binding
/// 	.with_absent("size", value!(4))
/// 	.params(&value!({ "mode": "auto", "size": 4 }))
/// 	.unwrap()
/// 	.to_query()
/// 	.xpect_eq("lang=en");
/// ```
#[derive(Debug, Clone, PartialEq, Component)]
#[component(clone_behavior = Ignore)]
pub struct RequestPropsBinding {
	/// The adapter read by.
	adapter: RequestProps,
	/// What it reads.
	contract: ParamContract,
	/// The props with no request laid over them.
	base: Value,
	/// The request's params.
	params: RequestParams,
	/// What the route's path captured, which no param may set.
	captures: PathCaptures,
}

impl RequestPropsBinding {
	/// Whether an address's params set the top level `field` of the props,
	/// nothing pinned within it and the route's path not capturing it.
	pub fn reads(&self, field: &str) -> bool {
		let RequestProps {
			only,
			except,
			pin,
			key,
			..
		} = &self.adapter;
		self.captures
			.get(key.as_deref().unwrap_or(field))
			.is_none() && (only.is_empty() || only.iter().any(|only| only == field))
			&& !except.iter().any(|except| except == field)
			&& !pin.iter().any(|pin| pin.split('.').next() == Some(field))
	}

	/// This with whatever the page leaves out of its top level `field` held
	/// as `reads`, what its document reads one left out as, so an address
	/// says only what differs from it.
	pub fn with_absent(mut self, field: &str, reads: Value) -> Self {
		fn fill(held: &mut Value, reads: Value) {
			match (held, reads) {
				(held @ Value::Null, reads) => *held = reads,
				(Value::Map(held), Value::Map(reads)) => {
					for (key, reads) in reads.0 {
						fill(held.0.entry(key).or_insert(Value::Null), reads);
					}
				}
				_ => {}
			}
		}
		if let Value::Map(base) = &mut self.base {
			fill(base.0.entry(field.into()).or_insert(Value::Null), reads);
		}
		self
	}

	/// The params of the page's request with those this reads replaced, so
	/// the page is built with `props`, every other param kept in place. A
	/// field the route's path captures is the path's to say, so it is none of
	/// them.
	///
	/// ## Errors
	///
	/// Errors where the adapter reads an object and `props` is none.
	pub fn params(&self, props: &Value) -> Result<RequestParams> {
		let projection = self.adapter.projection();
		let changes = self.contract.encode_from(
			&projection.base(props.clone())?,
			&projection.base(self.base.clone())?,
		);
		self.params
			.replacing(
				|entry| self.contract.declares(&entry.key),
				changes
					.into_iter()
					.filter(|entry| {
						let root = entry.key.split('.').next();
						self.captures.get(root.unwrap_or_default()).is_none()
					})
					.collect(),
			)
			.xok()
	}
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
		self.projection()
			.inputs(&PropsProjection::prepared(resolver, schema, 0), inline)
	}

	/// What an address of the page the instance is built for is written from,
	/// `base` its complete props with no request laid over them, `None`
	/// where it is built for no request.
	///
	/// ## Errors
	///
	/// Errors where the adapter does not fit the document, see
	/// [`inputs`](Self::inputs).
	pub fn binding(
		&self,
		resolver: SchemaResolver,
		schema: &ValueSchema,
		base: Value,
	) -> Result<Option<RequestPropsBinding>> {
		let Some(request) = &self.request else {
			return None.xok();
		};
		RequestPropsBinding {
			contract: self.contract(resolver, schema, Some(&base))?,
			params: request.params.clone(),
			captures: request.captures.clone(),
			adapter: Self {
				request: None,
				..self.clone()
			},
			base,
		}
		.xsome()
		.xok()
	}

	/// The fields this reads, see [`PropsProjection`].
	fn projection(&self) -> PropsProjection<'_> {
		PropsProjection {
			only: &self.only,
			except: &self.except,
			pin: &self.pin,
			key: self.key.as_ref(),
			adapter: Self::NAME,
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
		let projection = self.projection();
		let prepared = PropsProjection::prepared(resolver, schema, 0);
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
			Some(body) => params.with_body(projection.base(body)?),
			None => params.with_base(match inline {
				Some(inline) => projection.base(inline)?,
				None => Map::default(),
			}),
		};
		let resolved = params.resolve(&request.params)?.value;
		let mut props = projection.root(resolved);
		if let (Some(props), Some(types)) = (&mut props, resolver.types()) {
			PropsProjection::store(props, &prepared, types)?;
		}
		props.xok()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	use super::super::props_projection::fixture::schema;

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

	/// What the route's path captured is no flag of an address of the page,
	/// which its route would refuse.
	#[beet_core::test]
	fn an_address_leaves_a_captured_field_to_the_path() {
		let mut captures = PathCaptures::new();
		captures.push("mode", ["dark".into()]);
		let mut props = RequestProps::default();
		props.set_request(Some(PropsRequest {
			params: RequestParams::parse_query("lang=en"),
			captures,
			body: None,
		}));
		let binding = props
			.binding(default(), &schema(), inline())
			.unwrap()
			.unwrap();
		binding
			.params(&value!({
				"mode": "dark",
				"stem": { "height": 0.7, "width": 3 },
				"tags": ["a"]
			}))
			.unwrap()
			.to_query()
			.xpect_eq("lang=en&tags=a");
		binding.reads("mode").xpect_false();
		binding.reads("tags").xpect_true();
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
		// nor may the path supply one
		props
			.declaration(default(), &schema(), Some(&inline()))
			.unwrap()
			.with_capture("mode", PathPatternModifier::Required)
			.unwrap_err()
			.to_string()
			.xpect_contains("`mode` is pinned to its inline value");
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
